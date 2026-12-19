//! Пул распознавания: N потоков, в каждом свой Tesseract (создается при первой странице потока).
//! Отрисовка и распознавание идут в потоках пула, async-рантайм не блокируется. Своих потоков ровно
//! `threads` - и экземпляров Tesseract столько же: память предсказуема (~45 МБ на поток для A4 при 300 dpi)

use std::sync::{Arc, Mutex, mpsc};

use anyhow::{Context, anyhow};
use tokio::sync::oneshot;
use tracing::{debug, info, warn};

use crate::{GrayPage, PageCleanup, PageLayout, PdfDocument, Rotation, Tesseract, TitleDetector, layout_upright, page_rotation, recognize_upright, title_layouts};

/// разрешение отрисовки страниц: Tesseract рассчитан на 300 dpi, сканы портала в основном такие
const OCR_DPI: u32 = 300;
/// разрешение быстрого поиска повернутых страниц (проверка всех страниц документа). Замер 2026-12-19
/// (1514 страниц 180 документов, `examples/orient`, эталон - 300 dpi): 0.59 с на страницу против 0.81,
/// документы с повернутыми страницами найдены все (8 из 8), но страниц пропущено 19 из 72 (у порога уверенности),
/// поэтому найденный документ перепроверяется в `OCR_DPI`. 100 dpi пропускает документы (6 из 8)
pub const ROTATION_DPI: u32 = 150;

struct Job
{
    pdf: PdfDocument,
    page: u32,
    respond: Respond,
}

/// что нужно от страницы: текст или текст с рамками символов
enum Respond
{
    Text(oneshot::Sender<anyhow::Result<String>>),
    /// `cleanup` - очистка страницы перед распознаванием
    Layout(oneshot::Sender<anyhow::Result<PageLayout>>, PageCleanup),
    /// вырезки наименования, найденные детектором ([`title_layouts`])
    TitleCrops(oneshot::Sender<anyhow::Result<Vec<PageLayout>>>, PageCleanup),
    /// только поворот страницы, в `ROTATION_DPI` или `OCR_DPI` (`precise`)
    Rotation(oneshot::Sender<anyhow::Result<Rotation>>, bool),
}

/// Распознавание страниц PDF. Клонирование дешевое, все клоны работают с одним пулом.
/// Потоки завершаются, когда удален последний клон
#[derive(Clone)]
pub struct OcrEngine
{
    jobs: mpsc::Sender<Job>,
    threads: usize,
    /// детектора нет - вырезок наименования нет
    detector: Option<Arc<TitleDetector>>,
}

impl OcrEngine
{
    /// `detector` - поиск наименования на странице для [`Self::title_layouts`], общий для всех потоков
    pub fn new(threads: usize, detector: Option<TitleDetector>) -> anyhow::Result<Self>
    {
        let detector = detector.map(Arc::new);
        let threads = threads.max(1);
        let (jobs, receiver) = mpsc::channel::<Job>();
        let receiver = Arc::new(Mutex::new(receiver));
        for n in 0..threads
        {
            let receiver = Arc::clone(&receiver);
            let detector = detector.clone();
            std::thread::Builder::new()
                .name(format!("ocr-{}", n))
                .spawn(move || worker(&receiver, detector.as_deref()))
                .context("Не удалось запустить поток распознавания")?;
        }
        info!("Распознавание страниц: Tesseract, потоков {}, детектор наименования {}", threads, if detector.is_some() { "есть" } else { "нет" });
        Ok(Self { jobs, threads, detector })
    }

    /// сколько страниц распознается одновременно
    pub fn threads(&self) -> usize
    {
        self.threads
    }

    /// Текст страницы `page` (с 1). Страницы одного документа можно распознавать параллельно
    pub async fn recognize(&self, pdf: &PdfDocument, page: u32) -> anyhow::Result<String>
    {
        let (respond, result) = oneshot::channel();
        self.send(pdf, page, Respond::Text(respond))?;
        result.await.map_err(|_| anyhow!("Поток распознавания завершился аварийно"))?
    }

    /// Текст страницы с рамками символов (в долях страницы) - для подсветки отличий на изображении.
    /// `cleanup` - очистка перед распознаванием (штампы, пыль скана), рамки символов остаются в координатах страницы
    pub async fn layout(&self, pdf: &PdfDocument, page: u32, cleanup: PageCleanup) -> anyhow::Result<PageLayout>
    {
        let (respond, result) = oneshot::channel();
        self.send(pdf, page, Respond::Layout(respond, cleanup))?;
        result.await.map_err(|_| anyhow!("Поток распознавания завершился аварийно"))?
    }

    /// Распознанные вырезки наименования страницы ([`title_layouts`]), рамки символов в долях страницы.
    /// Без детектора или если наименование не найдено - пусто
    pub async fn title_layouts(&self, pdf: &PdfDocument, page: u32, cleanup: PageCleanup) -> anyhow::Result<Vec<PageLayout>>
    {
        if self.detector.is_none()
        {
            return Ok(Vec::new());
        }
        let (respond, result) = oneshot::channel();
        self.send(pdf, page, Respond::TitleCrops(respond, cleanup))?;
        result.await.map_err(|_| anyhow!("Поток распознавания завершился аварийно"))?
    }

    /// Поворот, нужный странице `page` для правильной ориентации ([`page_rotation`]): `Rotation::None` - текст
    /// расположен правильно. Текст не возвращается. Страница распознается в `ROTATION_DPI` (быстро, но часть
    /// повернутых страниц у порога пропускается), `precise` - в `OCR_DPI`
    pub async fn rotation(&self, pdf: &PdfDocument, page: u32, precise: bool) -> anyhow::Result<Rotation>
    {
        let (respond, result) = oneshot::channel();
        self.send(pdf, page, Respond::Rotation(respond, precise))?;
        result.await.map_err(|_| anyhow!("Поток распознавания завершился аварийно"))?
    }

    fn send(&self, pdf: &PdfDocument, page: u32, respond: Respond) -> anyhow::Result<()>
    {
        self.jobs.send(Job { pdf: pdf.clone(), page, respond }).map_err(|_| anyhow!("Пул распознавания остановлен"))
    }
}

fn worker(receiver: &Mutex<mpsc::Receiver<Job>>, detector: Option<&TitleDetector>)
{
    let mut tesseract: Option<Tesseract> = None;
    loop
    {
        // блокировка только на время ожидания задачи, распознавание идет без нее
        let job = match receiver.lock().unwrap_or_else(|e| e.into_inner()).recv()
        {
            Ok(job) => job,
            Err(_) => return,
        };
        match job.respond
        {
            Respond::Text(respond) =>
            {
                let result = guarded(&mut tesseract, &job.pdf, job.page, OCR_DPI, |t, image|
                {
                    let (recognized, rotation) = recognize_upright(t, image)?;
                    if rotation != Rotation::None
                    {
                        debug!("Страница {} распознана с поворотом {:?}, уверенность {}", job.page, rotation, recognized.confidence);
                    }
                    Ok(recognized.text)
                });
                let _ = respond.send(result);
            }
            Respond::Layout(respond, cleanup) =>
            {
                let result = guarded(&mut tesseract, &job.pdf, job.page, OCR_DPI, |t, image|
                {
                    let (frames, corners, specks) = cleanup.apply(image);
                    if frames > 0 || corners > 0 || specks > 0
                    {
                        debug!("Страница {}: вырезано штампов в рамке {}, уголков {}, убрано пикселей пыли {}", job.page, frames, corners, specks);
                    }
                    layout_upright(t, image)
                });
                let _ = respond.send(result);
            }
            Respond::TitleCrops(respond, cleanup) =>
            {
                let result = match detector
                {
                    Some(detector) => guarded(&mut tesseract, &job.pdf, job.page, OCR_DPI, |t, image| title_layouts(t, detector, image, &cleanup)),
                    None => Ok(Vec::new()),
                };
                let _ = respond.send(result);
            }
            Respond::Rotation(respond, precise) =>
            {
                let dpi = if precise { OCR_DPI } else { ROTATION_DPI };
                let _ = respond.send(guarded(&mut tesseract, &job.pdf, job.page, dpi, |t, image| page_rotation(t, image)));
            }
        }
    }
}

/// Отрисовка страницы в `dpi` и распознавание `work` экземпляром потока (создается при первой странице).
/// Паника в Tesseract или hayro не убивает поток пула: задача получает ошибку, экземпляр пересоздается
fn guarded<T>(tesseract: &mut Option<Tesseract>, pdf: &PdfDocument, page: u32, dpi: u32,
    work: impl FnOnce(&mut Tesseract, &mut GrayPage) -> anyhow::Result<T>) -> anyhow::Result<T>
{
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(||
    {
        let mut image = pdf.render_gray(page, dpi)?;
        let instance = match tesseract
        {
            Some(t) => t,
            None => tesseract.insert(Tesseract::new()?),
        };
        work(instance, &mut image)
    }))
    .unwrap_or_else(|_|
    {
        *tesseract = None;
        Err(anyhow!("Сбой распознавания страницы {}", page))
    })
    .inspect_err(|e| warn!("Распознавание страницы {}: {:#}", page, e))
}

#[cfg(test)]
mod tests
{
    use super::*;
    use bytes::Bytes;

    fn fixture(name: &str) -> PdfDocument
    {
        let path = format!("{}/tests/fixtures/{}", env!("CARGO_MANIFEST_DIR"), name);
        PdfDocument::open(Bytes::from(std::fs::read(path).unwrap())).unwrap()
    }

    fn words(text: &str) -> String
    {
        text.split_whitespace().collect::<Vec<_>>().join(" ")
    }

    #[tokio::test]
    async fn recognizes_pdf_pages_in_parallel()
    {
        let engine = OcrEngine::new(2, None).unwrap();
        let (ccitt, jbig2) = (fixture("ccitt_page.pdf"), fixture("jbig2_page.pdf"));
        let (a, b, c) = tokio::join!(engine.recognize(&ccitt, 1), engine.recognize(&jbig2, 1), engine.recognize(&ccitt, 1));
        let (a, b, c) = (words(&a.unwrap()), words(&b.unwrap()), words(&c.unwrap()));
        assert!(a.contains("О признании утратившим силу пункта 34 перечня российских кредитных организаций"), "{a}");
        assert!(b.contains("Республики Марий Эл в Департаменте государственного жилищного надзора"), "{b}");
        assert_eq!(a, c, "экземпляры Tesseract в потоках дают одинаковый результат");
        // ошибка страницы не ломает пул
        assert!(engine.recognize(&ccitt, 5).await.is_err());
        assert!(engine.recognize(&ccitt, 1).await.is_ok());
        // рамки символов: тот же текст, рамки в долях страницы
        let layout = engine.layout(&ccitt, 1, PageCleanup::default()).await.unwrap();
        assert_eq!(words(&layout.text), a);
        assert!(layout.symbols.iter().all(|s| s.rect.iter().all(|v| (0.0..=1.0).contains(v)) && s.rect[0] < s.rect[2]));
        assert!(engine.layout(&ccitt, 5, PageCleanup::default()).await.is_err());
        // поворот: обычная страница - без поворота, страница с таблицей боком - поворот
        let table = fixture("rotated_table.pdf");
        for precise in [false, true]
        {
            assert_eq!(engine.rotation(&ccitt, 1, precise).await.unwrap(), Rotation::None);
            assert_eq!(engine.rotation(&table, 1, precise).await.unwrap(), Rotation::Cw90, "precise {precise}");
        }
    }
}
