//! Пустые страницы. Без ИИ: страница PDF отрисовывается и считается доля темных пикселей без учета полей.
//! Анализ PNG (`page_ink`, картинки `GetImage`) - для сверки с прежним способом и анализа локальных файлов


use anyhow::{anyhow, bail};
use futures::StreamExt;
use publication_core::PublicationDocumentCard;
use shared::{CheckDetails, CheckKind, CheckStatus};
use tracing::warn;

use crate::{PdfDocument, checks::Outcome, configuration::BlankPageConfiguration};

/// разрешение отрисовки страниц PDF для поиска пустых: близко к картинкам `GetImage` (~78 dpi), на которых
/// подбирались пороги `[checker.blank_page]`, и в разы быстрее 300 dpi. Сверка с `GetImage` (`png_vs_pdf`,
/// 546 страниц): решения совпали везде, 75 и 100 dpi не отличаются, отрисовка ~12 мс на страницу
pub const BLANK_DPI: u32 = 75;

/// Пустые страницы по PDF документа: каждая страница отрисовывается в `BLANK_DPI` (CPU, в blocking-пуле,
/// `parallel` страниц одновременно) и считается доля темных пикселей
pub async fn run(pdf: &PdfDocument, card: &PublicationDocumentCard, cfg: BlankPageConfiguration, parallel: usize) -> Outcome
{
    let pages_count = pdf.page_count() as u32;
    if pages_count == 0
    {
        return Outcome::new(CheckKind::BlankPages, CheckStatus::Error, Some("В PDF документа 0 страниц".to_owned()), None);
    }
    let mut blank_pages = Vec::new();
    let mut pale_pages = Vec::new();
    let mut error_pages = Vec::new();
    let mut first_error = None;
    let mut pages = futures::stream::iter(1..=pages_count)
        .map(|page|
        {
            let pdf = pdf.clone();
            async move
            {
                let result = tokio::task::spawn_blocking(move || pdf_page_ink(&pdf, page, &cfg)).await
                    .map_err(|e| anyhow!("Анализ страницы прерван: {}", e))
                    .and_then(|r| r);
                (page, result)
            }
        })
        .buffer_unordered(parallel.max(1));
    while let Some((page, result)) = pages.next().await
    {
        match result
        {
            Ok(ink) if ink.is_blank(&cfg) => blank_pages.push(page),
            Ok(ink) if ink.is_pale(&cfg) => pale_pages.push(page),
            Ok(_) => (),
            Err(e) =>
            {
                warn!("Проверка пустых страниц: страница {} документа {}: {:#}", page, card.eo_number, e);
                error_pages.push(page);
                first_error.get_or_insert_with(|| format!("{:#}", e));
            }
        }
    }
    blank_pages.sort_unstable();
    pale_pages.sort_unstable();
    // плохой скан - признак документа: несколько страниц тонким шрифтом в большом документе не считаются
    if (pale_pages.len() as f32) * 100.0 < cfg.pale_pages_percent * pages_count as f32
    {
        pale_pages.clear();
    }
    error_pages.sort_unstable();
    let (status, mut message) = match (first_error, blank_pages.is_empty(), pale_pages.is_empty())
    {
        (Some(e), _, _) => (CheckStatus::Error, Some(format!("Не удалось проверить страницы {}: {}", join(&error_pages), e))),
        (None, false, _) => (CheckStatus::Failed, Some(format!("Пустые страницы: {}", join(&blank_pages)))),
        // пустых нет, но скан бледный: на таких страницах и пустые находятся ненадежно - оператор смотрит
        (None, true, false) => (CheckStatus::Warning, None),
        (None, true, true) => (CheckStatus::Passed, None),
    };
    if !pale_pages.is_empty()
    {
        let pale = format!("Плохое качество скана, бледные страницы: {}", join(&pale_pages));
        message = Some(match message { Some(m) => format!("{m}. {pale}"), None => pale });
    }
    let details = CheckDetails::BlankPages { blank_pages, error_pages, pages_checked: pages_count, pale_pages };
    Outcome::new(CheckKind::BlankPages, status, message, Some(details))
}

/// Отрисовывает страницу PDF и анализирует ее
fn pdf_page_ink(pdf: &PdfDocument, page: u32, cfg: &BlankPageConfiguration) -> anyhow::Result<PageInk>
{
    let image = pdf.render_gray(page, BLANK_DPI)?;
    gray_ink(&image.pixels, image.width as usize, image.height as usize, cfg)
}

#[cfg(test)]
thread_local!
{
    /// буфер пикселей переиспользуется между страницами
    static PIXELS: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// "Чернила" на странице без учета полей
#[derive(Debug, Clone, Copy)]
pub struct PageInk
{
    /// доля темных пикселей
    pub ratio: f32,
    /// доля по-настоящему темных (темнее `pale_threshold`) среди темных: у бледного скана почти 0
    pub dark_share: f32,
    /// рамка, в которую умещаются все темные пиксели, % от ширины и высоты страницы
    pub box_width_percent: f32,
    pub box_height_percent: f32,
}

impl PageInk
{
    /// Пустая: почти нет темных пикселей или они все умещаются в маленькую рамку (только номер страницы или отметка)
    pub fn is_blank(&self, cfg: &BlankPageConfiguration) -> bool
    {
        self.ratio < cfg.min_ink_ratio
            || (self.box_width_percent <= cfg.mark_max_width_percent && self.box_height_percent <= cfg.mark_max_height_percent)
    }

    /// Бледная: текст серый, почти без темных пикселей (плохое качество скана). Пустая страница не бледная
    pub fn is_pale(&self, cfg: &BlankPageConfiguration) -> bool
    {
        cfg.pale_enabled && !self.is_blank(cfg) && self.dark_share * 100.0 < cfg.pale_dark_percent
    }
}

/// Анализ страницы в оттенках серого (8 бит на пиксель, строки подряд): доля темных пикселей и рамка вокруг них,
/// без учета полей
pub fn gray_ink(pixels: &[u8], width: usize, height: usize, cfg: &BlankPageConfiguration) -> anyhow::Result<PageInk>
{
    if width == 0 || height == 0 || pixels.len() != width * height
    {
        bail!("Размер изображения {}x{} не совпадает с числом пикселей {}", width, height, pixels.len());
    }
    let area = Area::new(width, height, cfg.margin_percent);
    Ok(area.page_ink(&area.count::<1>(pixels, |[l]| l, cfg), height))
}

/// Анализ страницы PNG (картинки `GetImage`): для сверки с PDF и анализа локальных файлов
#[cfg(test)]
pub fn page_ink(png: &[u8], cfg: &BlankPageConfiguration) -> anyhow::Result<PageInk>
{
    use zune_png::{PngDecoder, zune_core::{bytestream::ZCursor, colorspace::ColorSpace, options::DecoderOptions}};
    let options = DecoderOptions::default().png_set_strip_to_8bit(true);
    let mut decoder = PngDecoder::new_with_options(ZCursor::new(png), options);
    decoder.decode_headers().map_err(|e| anyhow!("Некорректный PNG: {:?}", e))?;
    let (width, height) = decoder.dimensions().ok_or_else(|| anyhow!("Нет размеров изображения"))?;
    let colorspace = decoder.colorspace().ok_or_else(|| anyhow!("Нет цветового пространства"))?;
    let size = decoder.output_buffer_size().ok_or_else(|| anyhow!("Нет размера изображения"))?;
    PIXELS.with_borrow_mut(|pixels|
    {
        pixels.resize(size, 0);
        let pixels = &mut pixels[..size];
        decoder.decode_into(pixels).map_err(|e| anyhow!("Ошибка декодирования PNG: {:?}", e))?;
        let area = Area::new(width, height, cfg.margin_percent);
        let ink: Ink = match colorspace
        {
            ColorSpace::Luma => area.count::<1>(pixels, |[l]| l, cfg),
            // прозрачное считаем белым фоном
            ColorSpace::LumaA => area.count::<2>(pixels, |[l, a]| on_white(l, a), cfg),
            ColorSpace::RGB => area.count::<3>(pixels, |[r, g, b]| luma(r, g, b), cfg),
            ColorSpace::RGBA => area.count::<4>(pixels, |[r, g, b, a]| on_white(luma(r, g, b), a), cfg),
            other => bail!("Неподдерживаемое цветовое пространство PNG: {:?}", other),
        };
        Ok(area.page_ink(&ink, height))
    })
}

/// Область страницы без полей
struct Area
{
    width: usize,
    x: (usize, usize),
    y: (usize, usize),
}
impl Area
{
    fn new(width: usize, height: usize, margin_percent: u8) -> Self
    {
        let mx = width * margin_percent as usize / 100;
        let my = height * margin_percent as usize / 100;
        Self { width, x: (mx, width - mx), y: (my, height - my) }
    }
    /// Один проход по области: темные пиксели (ярче `ink_threshold` - нет) по рядам и столбцам и сколько
    /// из них темнее `pale_threshold`. `luma` - яркость пикселя
    fn count<const N: usize>(&self, pixels: &[u8], luma: impl Fn([u8; N]) -> u8, cfg: &BlankPageConfiguration) -> Ink
    {
        let (threshold, dark) = (cfg.ink_threshold, cfg.pale_threshold);
        let mut ink = Ink { pixels: 0, dark: 0, rows: vec![0; self.y.1 - self.y.0], cols: vec![0; self.x.1 - self.x.0] };
        let rows = pixels.chunks_exact(self.width * N).skip(self.y.0).take(self.y.1 - self.y.0);
        for (row, row_ink) in rows.zip(ink.rows.iter_mut())
        {
            for (&p, col_ink) in row[self.x.0 * N..self.x.1 * N].as_chunks::<N>().0.iter().zip(ink.cols.iter_mut())
            {
                let l = luma(p);
                if l < threshold
                {
                    *col_ink += 1;
                    *row_ink += 1;
                    ink.dark += usize::from(l < dark);
                }
            }
            ink.pixels += *row_ink as usize;
        }
        ink
    }

    fn page_ink(&self, ink: &Ink, height: usize) -> PageInk
    {
        let area = (self.x.1 - self.x.0) * (self.y.1 - self.y.0);
        if ink.pixels == 0 || area == 0
        {
            return PageInk { ratio: 0.0, dark_share: 0.0, box_width_percent: 0.0, box_height_percent: 0.0 };
        }
        let trim = ink.pixels * BOX_TRIM_PERCENT / 100;
        let (x, y) = (trimmed(&ink.cols, trim), trimmed(&ink.rows, trim));
        PageInk
        {
            ratio: ink.pixels as f32 / area as f32,
            dark_share: ink.dark as f32 / ink.pixels as f32,
            box_width_percent: (x.1 - x.0 + 1) as f32 * 100.0 / self.width as f32,
            box_height_percent: (y.1 - y.0 + 1) as f32 * 100.0 / height as f32,
        }
    }
}

/// Темные пиксели: сколько их в каждом ряду и столбце области
struct Ink
{
    pixels: usize,
    /// темнее `pale_threshold`
    dark: usize,
    rows: Vec<u32>,
    cols: Vec<u32>,
}

/// Сколько темных пикселей отбрасывается с каждого края при расчете рамки, %: одиночные точки
/// (пыль, остатки герба, края штампа) не растягивают рамку номера страницы на весь лист
const BOX_TRIM_PERCENT: usize = 10;

/// Границы (первый, последний индекс) после отбрасывания `trim` пикселей с каждого края гистограммы
fn trimmed(histogram: &[u32], trim: usize) -> (usize, usize)
{
    fn edge<'a>(mut iter: impl Iterator<Item = (usize, &'a u32)>, trim: usize) -> usize
    {
        let mut seen = 0;
        iter.find(|&(_, &n)| { seen += n as usize; seen > trim }).map_or(0, |(i, _)| i)
    }
    (edge(histogram.iter().enumerate(), trim), edge(histogram.iter().enumerate().rev(), trim))
}

/// яркость по BT.601 в целых числах
#[cfg(test)]
#[inline]
fn luma(r: u8, g: u8, b: u8) -> u8
{
    ((77 * r as u32 + 150 * g as u32 + 29 * b as u32) >> 8) as u8
}

/// яркость пикселя, наложенного на белый фон
#[cfg(test)]
#[inline]
fn on_white(l: u8, a: u8) -> u8
{
    (255 - ((255 - l as u32) * a as u32) / 255) as u8
}

fn join(pages: &[u32]) -> String
{
    use std::fmt::Write;
    let mut s = String::with_capacity(pages.len() * 4);
    for (i, p) in pages.iter().enumerate()
    {
        if i > 0 { s.push_str(", "); }
        let _ = write!(s, "{}", p);
    }
    s
}

#[cfg(test)]
mod tests
{
    use super::*;
    use zune_png::{PngEncoder, zune_core::{bit_depth::BitDepth, colorspace::ColorSpace, options::EncoderOptions}};

    const W: usize = 600;
    const H: usize = 800;

    fn encode(pixels: &[u8], colorspace: ColorSpace) -> Vec<u8>
    {
        let mut out = Vec::new();
        PngEncoder::new(pixels, EncoderOptions::new(W, H, colorspace, BitDepth::Eight)).encode(&mut out).unwrap();
        out
    }

    /// белая страница с темным прямоугольником `w` x `h` в центре
    fn page(w: usize, h: usize) -> Vec<u8>
    {
        let mut pixels = vec![250u8; W * H];
        for y in (H - h) / 2..(H + h) / 2
        {
            pixels[y * W + (W - w) / 2..y * W + (W + w) / 2].fill(20);
        }
        pixels
    }

    fn analyze(pixels: &[u8], colorspace: ColorSpace) -> PageInk
    {
        page_ink(&encode(pixels, colorspace), &BlankPageConfiguration::default()).unwrap()
    }

    /// закрашивает прямоугольник `w` x `h` с левым верхним углом (x, y)
    fn fill(pixels: &mut [u8], x: usize, y: usize, w: usize, h: usize)
    {
        for row in y..y + h
        {
            pixels[row * W + x..row * W + x + w].fill(20);
        }
    }

    #[test]
    fn white_page_is_blank()
    {
        let cfg = BlankPageConfiguration::default();
        assert!(analyze(&page(0, 0), ColorSpace::Luma).is_blank(&cfg));
        // одиночные точки сканера не делают страницу непустой
        let ink = analyze(&page(3, 3), ColorSpace::Luma);
        assert!(ink.ratio < cfg.min_ink_ratio && ink.is_blank(&cfg), "{ink:?}");
    }

    #[test]
    fn line_of_text_is_not_blank()
    {
        // строка текста: 200x8 пикселей
        let ink = analyze(&page(200, 8), ColorSpace::Luma);
        assert!(!ink.is_blank(&BlankPageConfiguration::default()), "{ink:?}");
    }

    #[test]
    fn pale_scan_is_not_blank()
    {
        // портал сводит страницу к 16-цветной палитре: бледный скан (документ 0801202611230001) - текст серым 128,
        // ореол светло-серым 192
        let mut pixels = page(0, 0);
        for (i, (x, y)) in [(100, 150), (100, 200), (100, 250), (100, 300)].into_iter().enumerate()
        {
            for row in y..y + 10
            {
                pixels[row * W + x..row * W + x + 400].fill(128);
                pixels[(row + 10) * W + x..(row + 10) * W + x + 400].fill(if i % 2 == 0 { 192 } else { 250 });
            }
        }
        let ink = analyze(&pixels, ColorSpace::Luma);
        let cfg = BlankPageConfiguration::default();
        assert!(!ink.is_blank(&cfg), "{ink:?}");
        // но бледная: плохое качество скана
        assert!(ink.is_pale(&cfg), "{ink:?}");
        assert!(!ink.is_pale(&BlankPageConfiguration { pale_enabled: false, ..cfg }));
        // обычный черный текст не бледный, пустая страница тоже
        assert!(!analyze(&page(200, 8), ColorSpace::Luma).is_pale(&cfg));
        assert!(!analyze(&page(0, 0), ColorSpace::Luma).is_pale(&cfg));
        // светло-серый фон скана (192) - не текст
        let mut background = page(0, 0);
        background[W * 100..W * 700].fill(192);
        assert!(analyze(&background, ColorSpace::Luma).is_blank(&BlankPageConfiguration::default()));
    }

    #[test]
    fn page_number_only_is_blank()
    {
        let cfg = BlankPageConfiguration::default();
        // номер "12" сверху по центре внутри рабочей области, как на портале (640x905: ~16x13 px на 45-58 px сверху)
        let mut pixels = page(0, 0);
        fill(&mut pixels, W / 2 - 8, 50, 16, 13);
        let ink = analyze(&pixels, ColorSpace::Luma);
        assert!(ink.ratio > cfg.min_ink_ratio, "по доле пикселей страница не пустая: {ink:?}");
        assert!(ink.is_blank(&cfg), "{ink:?}");
        // номер и подпись внизу - уже не пустая
        fill(&mut pixels, W / 2, 600, 150, 10);
        assert!(!analyze(&pixels, ColorSpace::Luma).is_blank(&cfg));
        // отключение правила рамки
        let strict = BlankPageConfiguration { mark_max_width_percent: 0.0, ..cfg };
        assert!(!page_ink(&encode(&page(16, 13), ColorSpace::Luma), &strict).unwrap().is_blank(&strict));
    }

    #[test]
    fn margins_are_ignored()
    {
        let mut pixels = page(0, 0);
        // номер страницы внизу, в поле
        fill(&mut pixels, W / 2 - 10, H - 20, 20, 10);
        assert_eq!(analyze(&pixels, ColorSpace::Luma).ratio, 0.0);
    }

    #[test]
    fn rgb_and_transparency()
    {
        let cfg = BlankPageConfiguration::default();
        let rgb: Vec<u8> = page(200, 8).iter().flat_map(|&l| [l, l, l]).collect();
        assert!(!analyze(&rgb, ColorSpace::RGB).is_blank(&cfg));
        // полностью прозрачный черный - это белый фон
        let transparent = vec![0u8; W * H * 4];
        assert_eq!(analyze(&transparent, ColorSpace::RGBA).ratio, 0.0);
    }

    #[test]
    fn broken_png_is_error()
    {
        assert!(page_ink(b"not a png", &BlankPageConfiguration::default()).is_err());
    }

    /// Доля чернил по страницам реальных документов - для подбора порогов. Дата: CHECK_DATE=2026-11-25,
    /// документы: CHECK_EO="0801202611230001 ..." (иначе первые CHECK_DOCS=8 до 40 страниц), порог: INK_THRESHOLD=160
    #[tokio::test]
    #[ignore = "ходит на pravo.gov.ru, запуск: cargo test -p checker-core real_pages -- --ignored --nocapture"]
    async fn real_pages()
    {
        let source = publication_core::PortalService::create_reqwest_service(publication_core::test_configuration());
        let date: chrono::NaiveDate = std::env::var("CHECK_DATE").unwrap_or_else(|_| "2026-11-25".to_owned()).parse().unwrap();
        let mut cfg = BlankPageConfiguration::default();
        if let Ok(threshold) = std::env::var("INK_THRESHOLD") { cfg.ink_threshold = threshold.parse().unwrap(); }
        let eo = std::env::var("CHECK_EO").unwrap_or_default();
        let limit: usize = std::env::var("CHECK_DOCS").map(|n| n.parse().unwrap()).unwrap_or(8);
        let docs = crate::DocumentSource::documents(&source, date).await.unwrap();
        println!("{} документов за {}, ink_threshold {}", docs.len(), date, cfg.ink_threshold);
        let selected: Vec<_> = if eo.is_empty()
        {
            docs.iter().filter(|d| d.pages_count <= 40).take(limit).collect()
        }
        else
        {
            docs.iter().filter(|d| eo.split_whitespace().any(|e| e == d.eo_number)).collect()
        };
        for doc in selected
        {
            let started = std::time::Instant::now();
            let mut ratios = Vec::new();
            for page in 1..=doc.pages_count
            {
                let png = source.get_png(&doc.id, page).await.unwrap();
                let t = std::time::Instant::now();
                let ink = page_ink(&png, &cfg).unwrap();
                ratios.push(format!("{}:{:.4}[{:.0}x{:.0}%]{}", page, ink.ratio, ink.box_width_percent, ink.box_height_percent, if ink.is_blank(&cfg) { "(ПУСТАЯ)" } else { "" }));
                if page == 1 { println!("  png {} КБ, анализ {:?}", png.len() / 1024, t.elapsed()); }
            }
            println!("{} ({} стр, {:?}): {}\n  {}", doc.eo_number, doc.pages_count, started.elapsed(), doc.complex_name.lines().next().unwrap_or(""), ratios.join(" "));
        }
    }

    /// Сверка пустых страниц по PNG портала (`GetImage`) и по отрисовке PDF в CHECK_DPI (через пробел, по
    /// умолчанию "75 100"). Документы до 40 страниц за дни CHECK_DATES="2026-11-25 2026-11-26", не больше
    /// CHECK_DOCS=40 на день; CHECK_EO="..." - конкретные документы за эти дни; CHECK_SUSPECT=0.005 - сверяются
    /// только светлые по PDF страницы (поиск почти пустых по всем документам дня). Печатаются расхождения и статистика
    #[tokio::test]
    #[ignore = "ходит на pravo.gov.ru, запуск: cargo test -p checker-core --release png_vs_pdf -- --ignored --nocapture"]
    async fn png_vs_pdf()
    {
        let source = publication_core::PortalService::create_reqwest_service(publication_core::test_configuration());
        let cfg = BlankPageConfiguration::default();
        let dates = std::env::var("CHECK_DATES").unwrap_or_else(|_| "2026-11-25 2026-11-26".to_owned());
        let dpis: Vec<u32> = std::env::var("CHECK_DPI").unwrap_or_else(|_| "75 100".to_owned()).split_whitespace().map(|d| d.parse().unwrap()).collect();
        let limit: usize = std::env::var("CHECK_DOCS").map(|n| n.parse().unwrap()).unwrap_or(40);
        let eo = std::env::var("CHECK_EO").unwrap_or_default();
        let suspect: Option<f32> = std::env::var("CHECK_SUSPECT").ok().map(|v| v.parse().unwrap());
        // по dpi: страниц, совпало, пустых по PNG, пустых по PDF, сумма |разницы долей|, время отрисовки
        let mut stats = vec![(0usize, 0usize, 0usize, 0usize, 0f64, std::time::Duration::ZERO); dpis.len()];
        for date in dates.split_whitespace()
        {
            let docs = crate::DocumentSource::documents(&source, date.parse().unwrap()).await.unwrap();
            let selected: Vec<_> = if eo.is_empty()
            {
                docs.iter().filter(|d| d.pages_count <= 40 || suspect.is_some()).take(limit).collect()
            }
            else
            {
                docs.iter().filter(|d| eo.split_whitespace().any(|e| e == d.eo_number)).collect()
            };
            println!("{}: {} документов, сверяется {}", date, docs.len(), selected.len());
            for doc in selected
            {
                let pdf = match crate::DocumentSource::pdf(&source, doc, 200 * 1024 * 1024).await
                {
                    Ok(publication_core::PdfDownload::Loaded(data)) => ocr_core::PdfDocument::open(data).unwrap(),
                    other => { println!("  {}: PDF не получен: {:?}", doc.eo_number, other.err()); continue; }
                };
                assert_eq!(pdf.page_count(), doc.pages_count as usize, "{}: страниц в PDF и в карточке", doc.eo_number);
                for page in 1..=doc.pages_count
                {
                    // поиск почти пустых: PNG запрашивается только для страниц светлее CHECK_SUSPECT по PDF
                    if let Some(suspect) = suspect
                    {
                        let image = pdf.render_gray(page, dpis[0]).unwrap();
                        let ink = gray_ink(&image.pixels, image.width as usize, image.height as usize, &cfg).unwrap();
                        if ink.ratio > suspect
                        {
                            continue;
                        }
                    }
                    let png = page_ink(&source.get_png(&doc.id, page).await.unwrap(), &cfg).unwrap();
                    for (i, &dpi) in dpis.iter().enumerate()
                    {
                        let t = std::time::Instant::now();
                        let image = pdf.render_gray(page, dpi).unwrap();
                        let rendered = t.elapsed();
                        let ink = gray_ink(&image.pixels, image.width as usize, image.height as usize, &cfg).unwrap();
                        let s = &mut stats[i];
                        s.0 += 1;
                        s.1 += usize::from(png.is_blank(&cfg) == ink.is_blank(&cfg));
                        s.2 += usize::from(png.is_blank(&cfg));
                        s.3 += usize::from(ink.is_blank(&cfg));
                        s.4 += f64::from((png.ratio - ink.ratio).abs());
                        s.5 += rendered;
                        if png.is_blank(&cfg) != ink.is_blank(&cfg) || png.is_blank(&cfg) || suspect.is_some()
                        {
                            println!("  {} стр {} dpi {}: PNG {:.5} [{:.0}x{:.0}%] {} | PDF {:.5} [{:.0}x{:.0}%] {}", doc.eo_number, page, dpi,
                                png.ratio, png.box_width_percent, png.box_height_percent, if png.is_blank(&cfg) { "ПУСТАЯ" } else { "-" },
                                ink.ratio, ink.box_width_percent, ink.box_height_percent, if ink.is_blank(&cfg) { "ПУСТАЯ" } else { "-" });
                        }
                    }
                }
            }
        }
        for (dpi, (pages, same, png_blank, pdf_blank, diff, time)) in dpis.iter().zip(stats)
        {
            println!("dpi {}: страниц {}, совпало {}, пустых по PNG {}, по PDF {}, средняя разница долей {:.5}, отрисовка в среднем {:?}",
                dpi, pages, same, png_blank, pdf_blank, diff / pages.max(1) as f64, time / pages.max(1) as u32);
        }
    }

    /// Анализ локальных PNG: CHECK_PNG="a.png b.png"
    #[test]
    #[ignore = "нужны локальные PNG, запуск: CHECK_PNG=\"a.png b.png\" cargo test -p checker-core local_pages -- --ignored --nocapture"]
    fn local_pages()
    {
        let cfg = BlankPageConfiguration::default();
        for path in std::env::var("CHECK_PNG").unwrap().split_whitespace()
        {
            let ink = page_ink(&std::fs::read(path).unwrap(), &cfg).unwrap();
            println!("{}: {:?} пустая: {}", path, ink, ink.is_blank(&cfg));
        }
    }

    #[tokio::test]
    async fn blank_pages_from_pdf()
    {
        let cfg = BlankPageConfiguration::default();
        let card = crate::store::test_card("1");
        let white = PdfDocument::open(crate::tests::test_pdf(3, false)).unwrap();
        let outcome = run(&white, &card, cfg, 2).await;
        assert_eq!(outcome.status, CheckStatus::Failed);
        assert_eq!(outcome.message.as_deref(), Some("Пустые страницы: 1, 2, 3"));
        assert_eq!(outcome.details, Some(CheckDetails::BlankPages { blank_pages: vec![1, 2, 3], error_pages: vec![], pages_checked: 3, pale_pages: vec![] }));
        let text = PdfDocument::open(crate::tests::test_pdf(2, true)).unwrap();
        assert_eq!(run(&text, &card, cfg, 2).await.status, CheckStatus::Passed);
    }

    /// Реальный скан (CCITT, 300 dpi) в `BLANK_DPI`: со стертыми строками текста (остатки герба и выносных
    /// элементов остаются) - пустая; кусок строки размером с номер страницы и точки пыли - пустая (рамка
    /// без крайних точек); одна строка текста - не пустая
    #[test]
    fn scan_with_erased_text()
    {
        let cfg = BlankPageConfiguration::default();
        let pdf = PdfDocument::open(bytes::Bytes::from_static(include_bytes!("../../../ocr-core/tests/fixtures/ccitt_page.pdf"))).unwrap();
        let page = pdf.render_gray(1, BLANK_DPI).unwrap();
        let (w, h) = (page.width as usize, page.height as usize);
        let ink = |pixels: &[u8]| gray_ink(pixels, w, h, &cfg).unwrap();
        let original = ink(&page.pixels);
        assert!(!original.is_blank(&cfg), "{original:?}");
        // строки текста: ряды, где темных пикселей больше 1% ширины, с запасом 4 ряда (выносные элементы букв, края герба)
        let dark = |y: usize| page.pixels[y * w..(y + 1) * w].iter().filter(|&&p| p < cfg.ink_threshold).count();
        let text: Vec<bool> = (0..h).map(|y| (y.saturating_sub(4)..(y + 5).min(h)).any(|r| dark(r) > w / 100)).collect();
        let erase = |keep: &dyn Fn(usize, usize) -> bool| -> Vec<u8>
        {
            let mut pixels = page.pixels.clone();
            for y in (0..h).filter(|&y| text[y])
            {
                for x in (0..w).filter(|&x| !keep(x, y))
                {
                    pixels[y * w + x] = 255;
                }
            }
            pixels
        };
        let noise = page.pixels.iter().zip(&erase(&|_, _| false)).filter(|(a, b)| a == b && **a < cfg.ink_threshold).count();
        println!("{}x{}, исходная {:?}, темных пикселей вне строк {}", w, h, original, noise);

        let blank = ink(&erase(&|_, _| false));
        assert!(blank.is_blank(&cfg), "без текста: {blank:?}");

        // самая насыщенная строка текста (не герб)
        let densest = (0..h).max_by_key(|&y| dark(y)).unwrap();
        // границы строки - по рядам без запаса (с запасом соседние строки сливаются в абзац)
        let first = (0..densest).rev().find(|&y| dark(y) == 0).unwrap() + 1;
        let line_end = (densest..h).find(|&y| dark(y) == 0).unwrap();
        // "номер страницы": кусок этой строки 4% ширины из середины на белом листе + 5 точек пыли по краям области
        let area = Area::new(w, h, cfg.margin_percent);
        let mut numbered = vec![255u8; w * h];
        for y in first..line_end
        {
            let row = y * w + w / 2..y * w + w / 2 + w / 25;
            numbered[row.clone()].copy_from_slice(&page.pixels[row]);
        }
        for (x, y) in [(area.x.0, area.y.0), (area.x.1 - 1, area.y.0), (area.x.0, area.y.1 - 1), (area.x.1 - 1, area.y.1 - 1), (w / 4, h / 4)]
        {
            numbered[y * w + x] = 0;
        }
        let number = ink(&numbered);
        // решает рамка (без отбрасывания крайних точек она была бы во всю область), а не доля
        assert!(number.box_width_percent <= cfg.mark_max_width_percent && number.box_height_percent <= cfg.mark_max_height_percent
            && number.is_blank(&cfg), "номер страницы: {number:?}");

        let line = ink(&erase(&|_, y| (first..line_end).contains(&y)));
        println!("без текста {blank:?}\nномер {number:?}\nстрока ({first}..{line_end}) {line:?}");
        assert!(!line.is_blank(&cfg), "одна строка: {line:?}");
    }

    #[test]
    fn joins_pages()
    {
        assert_eq!(join(&[3, 7, 12]), "3, 7, 12");
        assert_eq!(join(&[]), "");
    }
}
