//! Адаптеры портов подсервисов друг к другу

use std::sync::Arc;

use ai_core::Priority;
use checker_core::{PageModel, PdfDocument};
use publication_core::PublicationDocumentCard;
use summarization_core::SummarizationService;

/// Текст страниц для проверок: кэш суммаризации, иначе распознавание Tesseract из PDF, скачанного проверкой
/// (подстраховка страницы - модель с низким приоритетом), результат попадает в кэш
pub struct RecognizedPages(pub Arc<SummarizationService>);

impl PageModel for RecognizedPages
{
    async fn page_text(&self, card: &PublicationDocumentCard, pdf: &PdfDocument, page: u32, fresh: bool) -> anyhow::Result<String>
    {
        self.0.page_text(card, pdf, page, Priority::Low, fresh).await
    }
    async fn ask_page(&self, card: &PublicationDocumentCard, page: u32, prompt: &str) -> anyhow::Result<String>
    {
        self.0.ask_page(card, page, prompt, Priority::Low).await
    }
}
