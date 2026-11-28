use std::sync::Arc;

use axum::{Router, response::IntoResponse};
use tower_http::trace::{DefaultMakeSpan, TraceLayer};

use crate::{AppState, error::AppError};

pub fn router(app_state: Arc<AppState>) -> Router
{
    // CORS не нужен: клиент нативный, браузеры к API не обращаются
    super::app_router(app_state)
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
