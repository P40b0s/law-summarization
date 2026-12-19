//! Страницы документа: число страниц PDF против карточки (`pagesCount`) и страницы с повернутым текстом
//! (скан альбомной таблицы положен боком или лист вверх ногами, без `/Rotate`) - читателю приходится вертеть страницу.
//! Число страниц - без затрат (PDF уже скачан), поворот - Tesseract по каждой странице через пул распознавания
//! (не больше `parallel` страниц документа в очереди пула, суммаризация не голодает). Сначала быстро в пониженном
//! разрешении: документ с повернутыми страницами находится, но часть страниц у порога пропускается (замер в
//! `ocr_core::ROTATION_DPI`), поэтому документ, где нашлась хоть одна, проверяется заново в обычном разрешении.
//! Таких документов ~4%, в среднем ~0.62 с на страницу против 0.81 в обычном разрешении

use futures::StreamExt;
use publication_core::PublicationDocumentCard;
use shared::{CheckDetails, CheckKind, CheckStatus};
use tracing::warn;

use crate::{PageModel, PdfDocument, Rotation, checks::Outcome, configuration::PagesConfiguration};

pub async fn run<T: PageModel>(texts: &T, pdf: &PdfDocument, card: &PublicationDocumentCard, cfg: PagesConfiguration, parallel: usize) -> Outcome
{
    let pdf_pages = pdf.page_count() as u32;
    let card_pages = card.pages_count;
    let mut scan = Scan::default();
    if cfg.rotation
    {
        scan = Scan::run(texts, pdf, card, false, parallel).await;
        if !scan.rotated.is_empty()
        {
            scan = Scan::run(texts, pdf, card, true, parallel).await;
        }
    }
    let (status, message) = verdict(card_pages, pdf_pages, &scan.rotated, &scan.errors, scan.first_error.as_deref());
    let details = CheckDetails::Pages { card_pages, pdf_pages, rotated_pages: scan.rotated, error_pages: scan.errors };
    Outcome::new(CheckKind::Pages, status, message, Some(details))
}

/// Поворот всех страниц документа, номера по возрастанию
#[derive(Default)]
struct Scan
{
    rotated: Vec<u32>,
    errors: Vec<u32>,
    first_error: Option<String>,
}

impl Scan
{
    async fn run<T: PageModel>(texts: &T, pdf: &PdfDocument, card: &PublicationDocumentCard, precise: bool, parallel: usize) -> Self
    {
        let mut scan = Self::default();
        let mut pages = futures::stream::iter(1..=pdf.page_count() as u32)
            .map(|page| async move { (page, texts.page_rotation(pdf, page, precise).await) })
            .buffer_unordered(parallel.max(1));
        while let Some((page, result)) = pages.next().await
        {
            match result
            {
                Ok(Rotation::None) => (),
                Ok(_) => scan.rotated.push(page),
                Err(e) =>
                {
                    warn!("Проверка поворота страниц: страница {} документа {}: {:#}", page, card.eo_number, e);
                    scan.errors.push(page);
                    scan.first_error.get_or_insert_with(|| format!("{:#}", e));
                }
            }
        }
        scan.rotated.sort_unstable();
        scan.errors.sort_unstable();
        scan
    }
}

/// Итог: число страниц не совпало - `failed` (документ опубликован не целиком или лишнее), повернутые - `warning`
/// (оформление, а не потеря текста), поворот не определен - `error`. Все найденное - в сообщении
fn verdict(card_pages: u32, pdf_pages: u32, rotated: &[u32], errors: &[u32], first_error: Option<&str>) -> (CheckStatus, Option<String>)
{
    let mut parts = Vec::new();
    if card_pages != pdf_pages
    {
        parts.push(format!("Страниц в PDF {}, в карточке {}", pdf_pages, card_pages));
    }
    if !rotated.is_empty()
    {
        parts.push(format!("Повернутые страницы: {}", join(rotated)));
    }
    if let Some(e) = first_error
    {
        parts.push(format!("Не удалось определить поворот страниц {}: {}", join(errors), e));
    }
    let status = if card_pages != pdf_pages { CheckStatus::Failed }
        else if first_error.is_some() { CheckStatus::Error }
        else if !rotated.is_empty() { CheckStatus::Warning }
        else { CheckStatus::Passed };
    (status, (!parts.is_empty()).then(|| parts.join(". ")))
}

fn join(pages: &[u32]) -> String
{
    pages.iter().map(u32::to_string).collect::<Vec<_>>().join(", ")
}

#[cfg(test)]
mod tests
{
    use super::*;

    #[test]
    fn verdicts()
    {
        assert_eq!(verdict(3, 3, &[], &[], None), (CheckStatus::Passed, None));
        assert_eq!(verdict(3, 3, &[2, 3], &[], None), (CheckStatus::Warning, Some("Повернутые страницы: 2, 3".to_owned())));
        assert_eq!(verdict(3, 2, &[], &[], None), (CheckStatus::Failed, Some("Страниц в PDF 2, в карточке 3".to_owned())));
        // число страниц важнее повернутых и ошибок, но они тоже в сообщении
        assert_eq!(verdict(3, 4, &[1], &[2], Some("сбой")),
            (CheckStatus::Failed, Some("Страниц в PDF 4, в карточке 3. Повернутые страницы: 1. Не удалось определить поворот страниц 2: сбой".to_owned())));
        assert_eq!(verdict(3, 3, &[1], &[2], Some("сбой")).0, CheckStatus::Error);
    }

    /// Подставная модель: быстрый проход видит повернутыми `fast`, точный - `precise`; считает запросы
    struct Pages
    {
        fast: &'static [u32],
        precise: &'static [u32],
        calls: std::sync::Mutex<Vec<(u32, bool)>>,
    }

    impl PageModel for Pages
    {
        async fn ask_page(&self, _: &PublicationDocumentCard, _: u32, _: &str, _: Option<&serde_json::Value>) -> anyhow::Result<String>
        {
            unreachable!()
        }
        async fn page_text(&self, _: &PublicationDocumentCard, _: &PdfDocument, _: u32, _: bool) -> anyhow::Result<String>
        {
            unreachable!()
        }
        async fn page_rotation(&self, _: &PdfDocument, page: u32, precise: bool) -> anyhow::Result<Rotation>
        {
            self.calls.lock().unwrap().push((page, precise));
            let rotated = if precise { self.precise } else { self.fast };
            Ok(if rotated.contains(&page) { Rotation::Cw90 } else { Rotation::None })
        }
    }

    async fn check(fast: &'static [u32], precise: &'static [u32], rotation: bool) -> (Outcome, Vec<(u32, bool)>)
    {
        let model = Pages { fast, precise, calls: Default::default() };
        let pdf = PdfDocument::open(crate::tests::test_pdf(4, true)).unwrap();
        let mut card = crate::store::test_card("1");
        card.pages_count = 4;
        let outcome = run(&model, &pdf, &card, PagesConfiguration { rotation }, 2).await;
        let mut calls = model.calls.into_inner().unwrap();
        calls.sort_unstable();
        (outcome, calls)
    }

    #[tokio::test]
    async fn rotated_document_is_rechecked_precisely()
    {
        // быстрый проход нашел одну страницу - весь документ заново точно, итог по точному
        let (outcome, calls) = check(&[2], &[2, 3], true).await;
        assert_eq!(outcome.status, CheckStatus::Warning);
        assert_eq!(outcome.message.as_deref(), Some("Повернутые страницы: 2, 3"));
        assert!(matches!(outcome.details, Some(CheckDetails::Pages { ref rotated_pages, .. }) if rotated_pages == &[2, 3]));
        assert_eq!(calls.len(), 8);
        // ровный документ - только быстрый проход
        let (outcome, calls) = check(&[], &[1], true).await;
        assert_eq!(outcome.status, CheckStatus::Passed);
        assert!(calls.iter().all(|&(_, precise)| !precise) && calls.len() == 4);
        // поворот выключен - запросов нет, число страниц сверяется
        let (outcome, calls) = check(&[1], &[1], false).await;
        assert_eq!(outcome.status, CheckStatus::Passed);
        assert!(calls.is_empty());
    }
}
