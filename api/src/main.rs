mod logger;
mod error;
mod state;
use summarization_core::SummarizationService;
use std::{net::SocketAddr, sync::Arc};
use tracing::info;
mod api;
use state::AppState;
use api::router;
mod configuration;
use crate::{configuration::Configuration};


#[tokio::main]
async fn main() -> anyhow::Result<()> 
{
    logger::init();
    let configuration = Configuration::new()?;
    let addr = configuration.address();
    let summarization_service = Arc::new(SummarizationService::new(Arc::new(configuration.core())));
    let background_service = Arc::clone(&summarization_service);
    let health_service = Arc::clone(&summarization_service);
    tokio::spawn(async move  { background_service.start_service().await } );
    tokio::spawn(async move  { health_service.start_health_check().await } );
    let app_state = AppState { summarization_service };
    info!("Апи сервера доступно на {}", &addr);
    let listener = tokio::net::TcpListener::bind(addr).await?;
    axum::serve(listener, router(Arc::new(app_state)).into_make_service_with_connect_info::<SocketAddr>()).await?;
    Ok(())
}