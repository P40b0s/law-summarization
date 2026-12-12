//! Детектор наименования документа и штампа регистрации на первой странице: YOLO26n, обученный на страницах
//! портала (`law-summarization-ml/yolo`), ONNX выполняется tract (чистый Rust: собирается статически под musl,
//! onnxruntime - только динамической библиотекой). Tesseract получает вырезку наименования: штамп рядом и
//! строки соседних колонок больше не вклеиваются в наименование

use std::path::Path;

use anyhow::{Context, bail};
use tract_onnx::prelude::*;

use crate::{GrayPage, PageCleanup, PageLayout, PageSymbol, Rotation, Tesseract};

/// сторона квадратного входа модели (обучение на 640)
const INPUT: usize = 640;
/// поля при вписывании страницы в квадрат - как в Ultralytics (114 из 255)
const PAD: f32 = 114.0 / 255.0;
/// рамки с меньшей уверенностью отбрасываются
const MIN_SCORE: f32 = 0.25;
/// сколько рамок наименования пробуется: штамп без рамки модель иногда принимает за второе наименование
/// (с меньшей уверенностью)
const MAX_TITLES: usize = 2;
/// запас вокруг рамки наименования в вырезке, дюймов: рамка модели облегает текст
const CROP_PAD_INCH: f32 = 0.08;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DetectedClass
{
    Title,
    Stamp,
}

/// Найденная рамка: `rect` - левый, верхний, правый, нижний край в долях страницы
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Detection
{
    pub class: DetectedClass,
    pub score: f32,
    pub rect: [f32; 4],
}

/// Модель детектора. Выполнение потокобезопасно (`&self`), один экземпляр на все потоки распознавания
pub struct TitleDetector
{
    model: std::sync::Arc<TypedRunnableModel>,
}

impl TitleDetector
{
    /// ONNX, экспортированный Ultralytics с `end2end=True` (выход `[1, N, 6]`: x1, y1, x2, y2, уверенность, класс)
    pub fn load(path: &Path) -> anyhow::Result<Self>
    {
        let model = tract_onnx::onnx()
            .model_for_path(path)
            .with_context(|| format!("Детектор наименования: не удалось прочитать {}", path.display()))?
            .with_input_fact(0, f32::fact([1, 3, INPUT, INPUT]).into())?
            .into_optimized()?;
        let output = model.output_fact(0)?.shape.as_concrete().map(<[usize]>::to_vec);
        if !matches!(output.as_deref(), Some([1, _, 6]))
        {
            bail!("Детектор наименования {}: выход {:?} вместо [1, N, 6] - экспортируйте модель с end2end=True", path.display(), output);
        }
        Ok(Self { model: model.into_runnable()? })
    }

    /// Рамки наименования и штампов на странице (страница в правильной ориентации), по убыванию уверенности
    pub fn detect(&self, page: &GrayPage) -> anyhow::Result<Vec<Detection>>
    {
        let (w, h) = (page.width as usize, page.height as usize);
        if w == 0 || h == 0
        {
            bail!("Детектор наименования: пустая страница");
        }
        // вписывание в квадрат с сохранением пропорций, страница по центру
        let scale = (INPUT as f32 / w as f32).min(INPUT as f32 / h as f32);
        let (nw, nh) = (((w as f32 * scale).round() as usize).clamp(1, INPUT), ((h as f32 * scale).round() as usize).clamp(1, INPUT));
        let (left, top) = ((INPUT - nw) / 2, (INPUT - nh) / 2);
        let plane = INPUT * INPUT;
        let mut input = vec![PAD; 3 * plane];
        // уменьшение усреднением по площади: тонкие линии текста не пропадают, как при билинейном
        let xs: Vec<usize> = (0..=nw).map(|x| (x * w / nw).min(w)).collect();
        for oy in 0..nh
        {
            let (y0, y1) = (oy * h / nh, ((oy + 1) * h / nh).max(oy * h / nh + 1).min(h));
            for ox in 0..nw
            {
                let (x0, x1) = (xs[ox], xs[ox + 1].max(xs[ox] + 1).min(w));
                let sum: u32 = page.pixels[y0 * w..y1 * w].chunks_exact(w).map(|row| row[x0..x1].iter().map(|&p| p as u32).sum::<u32>()).sum();
                let value = sum as f32 / ((y1 - y0) * (x1 - x0)) as f32 / 255.0;
                let at = (top + oy) * INPUT + left + ox;
                input[at] = value;
                input[plane + at] = value;
                input[2 * plane + at] = value;
            }
        }
        let tensor = Tensor::from_shape(&[1, 3, INPUT, INPUT], &input)?;
        let output = self.model.run(tvec!(tensor.into_tvalue()))?;
        let rows = output[0].to_plain_array_view::<f32>()?;
        let mut found: Vec<Detection> = rows.as_slice().context("Детектор наименования: выход не непрерывный")?
            .chunks_exact(6)
            .filter(|r| r[4] >= MIN_SCORE)
            .filter_map(|r|
            {
                let class = match r[5] as u32 { 0 => DetectedClass::Title, 1 => DetectedClass::Stamp, _ => return None };
                // из координат входа в доли страницы
                let x = |v: f32| ((v - left as f32) / scale / w as f32).clamp(0.0, 1.0);
                let y = |v: f32| ((v - top as f32) / scale / h as f32).clamp(0.0, 1.0);
                let rect = [x(r[0]), y(r[1]), x(r[2]), y(r[3])];
                (rect[0] < rect[2] && rect[1] < rect[3]).then_some(Detection { class, score: r[4], rect })
            })
            .collect();
        found.sort_by(|a, b| b.score.total_cmp(&a.score));
        Ok(found)
    }
}

/// Распознанные вырезки наименования (до [`MAX_TITLES`], по убыванию уверенности детектора): штампы, найденные
/// детектором, внутри вырезки забеливаются (кроме самой рамки наименования). Рамки символов - в долях страницы,
/// как у [`crate::layout_upright`]. Страница очищается `cleanup` после поиска рамок (модель обучена на неочищенных)
pub fn title_layouts(tesseract: &mut Tesseract, detector: &TitleDetector, page: &mut GrayPage, cleanup: &PageCleanup) -> anyhow::Result<Vec<PageLayout>>
{
    let detections = detector.detect(page)?;
    if !detections.iter().any(|d| d.class == DetectedClass::Title)
    {
        return Ok(Vec::new());
    }
    cleanup.apply(page);
    let (w, h) = (page.width as f32, page.height as f32);
    let px = |rect: [f32; 4]| [(rect[0] * w).floor() as usize, (rect[1] * h).floor() as usize, (rect[2] * w).ceil() as usize, (rect[3] * h).ceil() as usize];
    let (pad_x, pad_y) = (CROP_PAD_INCH * page.ppi as f32 / w, CROP_PAD_INCH * page.ppi as f32 / h);
    let mut layouts = Vec::with_capacity(MAX_TITLES);
    for title in detections.iter().filter(|d| d.class == DetectedClass::Title).take(MAX_TITLES)
    {
        let [l, t, r, b] = px([title.rect[0] - pad_x, title.rect[1] - pad_y, title.rect[2] + pad_x, title.rect[3] + pad_y].map(|v| v.clamp(0.0, 1.0)));
        let (r, b) = (r.min(page.width as usize), b.min(page.height as usize));
        if l >= r || t >= b
        {
            continue;
        }
        let mut crop = GrayPage { pixels: Vec::with_capacity((r - l) * (b - t)), width: (r - l) as u32, height: (b - t) as u32, ppi: page.ppi };
        for row in page.pixels.chunks_exact(page.width as usize).skip(t).take(b - t)
        {
            crop.pixels.extend_from_slice(&row[l..r]);
        }
        let keep = px(title.rect);
        for stamp in detections.iter().filter(|d| d.class == DetectedClass::Stamp)
        {
            let [sl, st, sr, sb] = px(stamp.rect);
            for y in st.max(t)..sb.min(b)
            {
                for x in sl.max(l)..sr.min(r)
                {
                    if !(keep[0]..keep[2]).contains(&x) || !(keep[1]..keep[3]).contains(&y)
                    {
                        crop.pixels[(y - t) * (r - l) + (x - l)] = 255;
                    }
                }
            }
        }
        let layout = tesseract.recognize_layout(&crop.image())?;
        let symbols = layout.symbols.iter()
            .map(|s| PageSymbol
            {
                offset: s.offset,
                rect: [(l as u32 + s.rect[0]) as f32 / w, (t as u32 + s.rect[1]) as f32 / h, (l as u32 + s.rect[2]) as f32 / w, (t as u32 + s.rect[3]) as f32 / h],
            })
            .collect();
        layouts.push(PageLayout { text: layout.text, symbols, rotation: Rotation::None });
    }
    Ok(layouts)
}

#[cfg(test)]
mod tests
{
    use super::*;
    use crate::PdfDocument;

    /// Модель не в репозитории: TITLE_DETECTOR=<путь к .onnx> cargo test -p ocr-core --release detects_title -- --ignored --nocapture
    #[test]
    #[ignore = "нужна модель детектора: TITLE_DETECTOR=<путь к .onnx>"]
    fn detects_title()
    {
        let detector = TitleDetector::load(Path::new(&std::env::var("TITLE_DETECTOR").unwrap())).unwrap();
        let path = format!("{}/tests/fixtures/ccitt_page.pdf", env!("CARGO_MANIFEST_DIR"));
        let pdf = PdfDocument::open(bytes::Bytes::from(std::fs::read(path).unwrap())).unwrap();
        let mut page = pdf.render_gray(1, 300).unwrap();
        let started = std::time::Instant::now();
        let found = detector.detect(&page).unwrap();
        println!("детектор {:?}: {found:?}", started.elapsed());
        let title = found.iter().find(|d| d.class == DetectedClass::Title).expect("наименование не найдено");
        assert!(title.rect[1] < 0.5 && title.rect[0] < title.rect[2], "{title:?}");
        let started = std::time::Instant::now();
        let layouts = title_layouts(&mut Tesseract::new().unwrap(), &detector, &mut page, &PageCleanup::default()).unwrap();
        println!("вырезки {:?}: {:?}", started.elapsed(), layouts.iter().map(|l| &l.text).collect::<Vec<_>>());
        assert!(layouts[0].text.contains("О признании утратившим силу"), "{}", layouts[0].text);
        assert!(layouts[0].symbols.iter().all(|s| s.rect.iter().all(|v| (0.0..=1.0).contains(v))));
    }
}
