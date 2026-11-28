use summarization_core::SummarizationService;
use std::sync::Arc;

pub struct AppState 
{
    pub summarization_service: Arc<SummarizationService>,
}
