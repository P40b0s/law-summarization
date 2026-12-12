use std::{path::Path, sync::Arc};

use axum::{Router, response::IntoResponse};
use shared::routes;
use tower_http::{services::ServeDir, trace::{DefaultMakeSpan, TraceLayer}};

use crate::{AppState, error::AppError};

/// `client_releases` - каталог релизов клиента ([`routes::CLIENT_UPDATES`])
pub fn router(app_state: Arc<AppState>, client_releases: &Path) -> Router
{
    // CORS не нужен: клиент нативный, браузеры к API не обращаются
    super::app_router(app_state)
        .nest_service(routes::CLIENT_UPDATES, ServeDir::new(client_releases))
        .fallback(handler_404)
        .layer(
            TraceLayer::new_for_http()
                .make_span_with(DefaultMakeSpan::default().include_headers(true)),
        )
}


async fn handler_404() -> impl IntoResponse 
{
    AppError::PathNotFound
}
