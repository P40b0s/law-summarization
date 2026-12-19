//! Адаптеры портов подсервисов друг к другу

use std::sync::Arc;

use ai_core::Priority;
use checker_core::{PageLayout, PageModel, PdfDocument, Rotation};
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
    async fn ask_page(&self, card: &PublicationDocumentCard, page: u32, prompt: &str, schema: Option<&serde_json::Value>) -> anyhow::Result<String>
    {
        self.0.ask_page(card, page, prompt, schema, Priority::Low).await
    }
    async fn ask_image(&self, _: &PublicationDocumentCard, png: Vec<u8>, prompt: &str, schema: Option<&serde_json::Value>) -> anyhow::Result<String>
    {
        self.0.ask_image(&png, prompt, schema, Priority::Low).await
    }
    async fn page_layout(&self, pdf: &PdfDocument, page: u32, cleanup: checker_core::PageCleanup) -> anyhow::Result<PageLayout>
    {
        self.0.page_layout(pdf, page, cleanup).await
    }
    async fn title_layouts(&self, pdf: &PdfDocument, page: u32, cleanup: checker_core::PageCleanup) -> anyhow::Result<Vec<PageLayout>>
    {
        self.0.title_layouts(pdf, page, cleanup).await
    }
    async fn page_rotation(&self, pdf: &PdfDocument, page: u32, precise: bool) -> anyhow::Result<Rotation>
    {
        self.0.page_rotation(pdf, page, precise).await
    }
}
