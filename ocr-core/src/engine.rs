//! Пул распознавания: N потоков, в каждом свой Tesseract (создается при первой странице потока).
//! Отрисовка и распознавание идут в потоках пула, async-рантайм не блокируется. Своих потоков ровно
//! `threads` - и экземпляров Tesseract столько же: память предсказуема (~45 МБ на поток для A4 при 300 dpi)

use std::sync::{Arc, Mutex, mpsc};

use anyhow::{Context, anyhow};
use tokio::sync::oneshot;
use tracing::{debug, info, warn};

use crate::{PdfDocument, Rotation, Tesseract, recognize_upright};

/// разрешение отрисовки страниц: Tesseract рассчитан на 300 dpi, сканы портала в основном такие
const OCR_DPI: u32 = 300;

struct Job
{
    pdf: PdfDocument,
    page: u32,
    respond: oneshot::Sender<anyhow::Result<String>>,
}

/// Распознавание страниц PDF. Клонирование дешевое, все клоны работают с одним пулом.
/// Потоки завершаются, когда удален последний клон
#[derive(Clone)]
pub struct OcrEngine
{
    jobs: mpsc::Sender<Job>,
    threads: usize,
}

impl OcrEngine
{
    pub fn new(threads: usize) -> anyhow::Result<Self>
    {
        let threads = threads.max(1);
        let (jobs, receiver) = mpsc::channel::<Job>();
        let receiver = Arc::new(Mutex::new(receiver));
        for n in 0..threads
        {
            let receiver = Arc::clone(&receiver);
            std::thread::Builder::new()
                .name(format!("ocr-{}", n))
                .spawn(move || worker(&receiver))
                .context("Не удалось запустить поток распознавания")?;
        }
        info!("Распознавание страниц: Tesseract, потоков {}", threads);
        Ok(Self { jobs, threads })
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
        self.jobs.send(Job { pdf: pdf.clone(), page, respond }).map_err(|_| anyhow!("Пул распознавания остановлен"))?;
        result.await.map_err(|_| anyhow!("Поток распознавания завершился аварийно"))?
    }
}

fn worker(receiver: &Mutex<mpsc::Receiver<Job>>)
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
        // паника в Tesseract или hayro не должна убивать поток пула: задача получает ошибку, экземпляр пересоздается
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| recognize(&mut tesseract, &job.pdf, job.page)))
            .unwrap_or_else(|_|
            {
                tesseract = None;
                Err(anyhow!("Сбой распознавания страницы {}", job.page))
            });
        if let Err(e) = &result
        {
            warn!("Распознавание страницы {}: {:#}", job.page, e);
        }
        let _ = job.respond.send(result);
    }
}

fn recognize(tesseract: &mut Option<Tesseract>, pdf: &PdfDocument, page: u32) -> anyhow::Result<String>
{
    let image = pdf.render_gray(page, OCR_DPI)?;
    let tesseract = match tesseract
    {
        Some(t) => t,
        None => tesseract.insert(Tesseract::new()?),
    };
    let (recognized, rotation) = recognize_upright(tesseract, &image)?;
    if rotation != Rotation::None
    {
        debug!("Страница {} распознана с поворотом {:?}, уверенность {}", page, rotation, recognized.confidence);
    }
    Ok(recognized.text)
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
        let engine = OcrEngine::new(2).unwrap();
        let (ccitt, jbig2) = (fixture("ccitt_page.pdf"), fixture("jbig2_page.pdf"));
        let (a, b, c) = tokio::join!(engine.recognize(&ccitt, 1), engine.recognize(&jbig2, 1), engine.recognize(&ccitt, 1));
        let (a, b, c) = (words(&a.unwrap()), words(&b.unwrap()), words(&c.unwrap()));
        assert!(a.contains("О признании утратившим силу пункта 34 перечня российских кредитных организаций"), "{a}");
        assert!(b.contains("Республики Марий Эл в Департаменте государственного жилищного надзора"), "{b}");
        assert_eq!(a, c, "экземпляры Tesseract в потоках дают одинаковый результат");
        // ошибка страницы не ломает пул
        assert!(engine.recognize(&ccitt, 5).await.is_err());
        assert!(engine.recognize(&ccitt, 1).await.is_ok());
    }
}
