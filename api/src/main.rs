mod logger;
mod error;
mod state;
use ai_core::AiService;
use adapters::RecognizedPages;
use checker_core::CheckerService;
use publication_core::PortalService;
use summarization_core::SummarizationService;
use std::{net::SocketAddr, sync::Arc};
use tracing::info;
mod api;
use state::AppState;
use api::router;
mod configuration;
mod adapters;
mod settings;
mod gpu;
use crate::{configuration::Configuration};


#[tokio::main]
async fn main() -> anyhow::Result<()> 
{
    logger::init();
    let configuration = Configuration::new()?;
    let addr = configuration.address();
    // общие сервисы создаются один раз: очередь к llama с приоритетами работает только на клонах одного AiService
    let ai_service = AiService::new(configuration.ai.clone());
    let publication_service = Arc::new(PortalService::create_reqwest_service(configuration.publication.clone()));
    let summarization_service = Arc::new(SummarizationService::new(Arc::new(configuration.core()), ai_service, Arc::clone(&publication_service)).await?);
    let background_service = Arc::clone(&summarization_service);
    let health_service = Arc::clone(&summarization_service);
    tokio::spawn(async move  { background_service.start_service().await } );
    tokio::spawn(async move  { health_service.start_health_check().await } );
    let checker_service = CheckerService::start(configuration.checker.clone(), Arc::clone(&publication_service), Arc::new(RecognizedPages(Arc::clone(&summarization_service))), &configuration.storage.database).await?;
    let settings_service = settings::SettingsService::new(Arc::clone(&checker_service), Arc::clone(&publication_service), Arc::clone(&summarization_service));
    let gpu = gpu::start(configuration.gpu.metrics_url.clone());
    let app_state = AppState { summarization_service, publication_service, checker_service, settings_service, gpu };
    info!("Апи сервера доступно на {}", &addr);
    let listener = tokio::net::TcpListener::bind(addr).await?;
    axum::serve(listener, router(Arc::new(app_state), &configuration.client.releases_dir).into_make_service_with_connect_info::<SocketAddr>()).await?;
    Ok(())
}