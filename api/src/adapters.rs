//! Адаптеры портов подсервисов друг к другу

use std::sync::Arc;

use ai_core::Priority;
use checker_core::PageTextSource;
use publication_core::PublicationDocumentCard;
use summarization_core::SummarizationService;

/// Текст страниц для проверок: кэш суммаризации, иначе распознавание с низким приоритетом (результат попадает в кэш)
pub struct RecognizedPages(pub Arc<SummarizationService>);

impl PageTextSource for RecognizedPages
{
    async fn page_text(&self, card: &PublicationDocumentCard, page: u32) -> anyhow::Result<String>
    {
        self.0.page_text(card, page, Priority::Low).await
    }
}
