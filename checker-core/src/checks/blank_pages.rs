//! Пустые страницы. Без ИИ: страница декодируется и считается доля темных пикселей без учета полей

use std::{cell::RefCell, time::Duration};

use anyhow::{Context, anyhow, bail};
use futures::StreamExt;
use publication_core::PublicationDocumentCard;
use shared::{CheckDetails, CheckKind, CheckStatus};
use tracing::warn;
use zune_png::{PngDecoder, zune_core::{bytestream::ZCursor, colorspace::ColorSpace, options::DecoderOptions}};

use crate::{DocumentSource, checks::Outcome, configuration::BlankPageConfiguration};

pub async fn run<S: DocumentSource>(source: &S, card: &PublicationDocumentCard, cfg: BlankPageConfiguration, parallel: usize) -> Outcome
{
    if card.pages_count == 0
    {
        return Outcome::new(CheckKind::BlankPages, CheckStatus::Error, Some("В карточке документа 0 страниц".to_owned()), None);
    }
    let mut blank_pages = Vec::new();
    let mut error_pages = Vec::new();
    let mut first_error = None;
    let mut pages = futures::stream::iter(1..=card.pages_count)
        .map(|page| async move { (page, analyze_page(source, &card.id, page, cfg).await) })
        .buffer_unordered(parallel);
    while let Some((page, result)) = pages.next().await
    {
        match result
        {
            Ok(ink) if ink.is_blank(&cfg) => blank_pages.push(page),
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
    error_pages.sort_unstable();
    let (status, message) = match (first_error, blank_pages.is_empty())
    {
        (Some(e), _) => (CheckStatus::Error, Some(format!("Не удалось проверить страницы {}: {}", join(&error_pages), e))),
        (None, false) => (CheckStatus::Failed, Some(format!("Пустые страницы: {}", join(&blank_pages)))),
        (None, true) => (CheckStatus::Passed, None),
    };
    let details = CheckDetails::BlankPages { blank_pages, error_pages, pages_checked: card.pages_count };
    Outcome::new(CheckKind::BlankPages, status, message, Some(details))
}

/// Скачивает страницу (при ошибке повторяет один раз) и анализирует ее
async fn analyze_page<S: DocumentSource>(source: &S, doc_id: &str, page: u32, cfg: BlankPageConfiguration) -> anyhow::Result<PageInk>
{
    let png = match source.page_png(doc_id, page).await
    {
        Ok(png) => png,
        Err(_) =>
        {
            tokio::time::sleep(Duration::from_secs(5)).await;
            source.page_png(doc_id, page).await?
        }
    };
    // декодирование - CPU, не занимаем рантайм
    tokio::task::spawn_blocking(move || page_ink(&png, &cfg)).await.context("Анализ страницы прерван")?
}

thread_local!
{
    /// буфер пикселей переиспользуется между страницами в потоке blocking-пула
    static PIXELS: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}

/// "Чернила" на странице без учета полей
#[derive(Debug, Clone, Copy)]
pub struct PageInk
{
    /// доля темных пикселей
    pub ratio: f32,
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
}

/// Анализ страницы: доля темных пикселей и рамка вокруг них, без учета полей
pub fn page_ink(png: &[u8], cfg: &BlankPageConfiguration) -> anyhow::Result<PageInk>
{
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
        let threshold = cfg.ink_threshold;
        let ink: Ink = match colorspace
        {
            ColorSpace::Luma => area.count::<1>(pixels, |[l]| l < threshold),
            // прозрачное считаем белым фоном
            ColorSpace::LumaA => area.count::<2>(pixels, |[l, a]| on_white(l, a) < threshold),
            ColorSpace::RGB => area.count::<3>(pixels, |[r, g, b]| luma(r, g, b) < threshold),
            ColorSpace::RGBA => area.count::<4>(pixels, |[r, g, b, a]| on_white(luma(r, g, b), a) < threshold),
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
    /// Один проход по области: количество темных пикселей и их рамка
    fn count<const N: usize>(&self, pixels: &[u8], is_ink: impl Fn([u8; N]) -> bool) -> Ink
    {
        let mut ink = Ink::default();
        let rows = pixels.chunks_exact(self.width * N).enumerate().skip(self.y.0).take(self.y.1 - self.y.0);
        for (y, row) in rows
        {
            let mut row_ink = 0;
            for (i, p) in row[self.x.0 * N..self.x.1 * N].chunks_exact(N).enumerate()
            {
                if is_ink(<[u8; N]>::try_from(p).expect("chunks_exact(N)"))
                {
                    let x = self.x.0 + i;
                    ink.x = (ink.x.0.min(x), ink.x.1.max(x));
                    row_ink += 1;
                }
            }
            if row_ink > 0
            {
                ink.pixels += row_ink;
                ink.y = (ink.y.0.min(y), ink.y.1.max(y));
            }
        }
        ink
    }

    fn page_ink(&self, ink: &Ink, height: usize) -> PageInk
    {
        let area = (self.x.1 - self.x.0) * (self.y.1 - self.y.0);
        if ink.pixels == 0 || area == 0
        {
            return PageInk { ratio: 0.0, box_width_percent: 0.0, box_height_percent: 0.0 };
        }
        PageInk
        {
            ratio: ink.pixels as f32 / area as f32,
            box_width_percent: (ink.x.1 - ink.x.0 + 1) as f32 * 100.0 / self.width as f32,
            box_height_percent: (ink.y.1 - ink.y.0 + 1) as f32 * 100.0 / height as f32,
        }
    }
}

/// Темные пиксели и их рамка (min, max)
struct Ink
{
    pixels: usize,
    x: (usize, usize),
    y: (usize, usize),
}
impl Default for Ink
{
    fn default() -> Self
    {
        Self { pixels: 0, x: (usize::MAX, 0), y: (usize::MAX, 0) }
    }
}

/// яркость по BT.601 в целых числах
#[inline]
fn luma(r: u8, g: u8, b: u8) -> u8
{
    ((77 * r as u32 + 150 * g as u32 + 29 * b as u32) >> 8) as u8
}

/// яркость пикселя, наложенного на белый фон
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
    use zune_png::{PngEncoder, zune_core::{bit_depth::BitDepth, options::EncoderOptions}};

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
        assert!(!ink.is_blank(&BlankPageConfiguration::default()), "{ink:?}");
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
        let docs = source.documents(date).await.unwrap();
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
                let png = source.page_png(&doc.id, page).await.unwrap();
                let t = std::time::Instant::now();
                let ink = page_ink(&png, &cfg).unwrap();
                ratios.push(format!("{}:{:.4}[{:.0}x{:.0}%]{}", page, ink.ratio, ink.box_width_percent, ink.box_height_percent, if ink.is_blank(&cfg) { "(ПУСТАЯ)" } else { "" }));
                if page == 1 { println!("  png {} КБ, анализ {:?}", png.len() / 1024, t.elapsed()); }
            }
            println!("{} ({} стр, {:?}): {}\n  {}", doc.eo_number, doc.pages_count, started.elapsed(), doc.complex_name.lines().next().unwrap_or(""), ratios.join(" "));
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

    #[test]
    fn joins_pages()
    {
        assert_eq!(join(&[3, 7, 12]), "3, 7, 12");
        assert_eq!(join(&[]), "");
    }
}
