use summarization_core::SummarizationService;
use std::sync::Arc;


use crate::{configuration::Configuration};

#[derive(Clone)]
pub struct AppState 
{
    pub configuration: Arc<Configuration>,
    pub summarization_service: Arc<SummarizationService>,
}
