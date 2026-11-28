use checker_core::CheckerService;
use crate::{adapters::RecognizedPages, settings::SettingsService};
use publication_core::PortalService;
use summarization_core::SummarizationService;
use std::sync::Arc;

pub struct AppState 
{
    pub summarization_service: Arc<SummarizationService>,
    pub publication_service: Arc<PortalService>,
    pub checker_service: Arc<CheckerService<PortalService, RecognizedPages>>,
    pub settings_service: SettingsService,
    /// последние метрики GPU (`SseMessage::GpuStats`), `None` - еще не было или не настроено
    pub gpu: tokio::sync::watch::Receiver<Option<shared::SseMessage>>,
}
