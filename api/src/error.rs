use std::fmt::Display;

use axum::{http::{HeaderMap, StatusCode}, response::{IntoResponse, Response}};
use serde::Serialize;
use thiserror::Error;
use tracing::error;
use utilites::Date;

#[derive(Error, Debug)]
pub enum AppError 
{
    #[error(transparent)]
    DeserializeError(#[from] serde_json::Error),
    #[error(transparent)]
    IoError(#[from] std::io::Error),
    #[error(transparent)]
    UtilitesError(#[from] utilites::error::Error),
    #[error("Ошибка, путь не найден")]
    PathNotFound,
    #[error("Внутренняя ошибка: {0}")]
    InternalError(String),
    #[error("Некорректный запрос: {0}")]
    BadRequest(String),
    #[error(transparent)]
    AnyhowError(#[from] anyhow::Error),
}

impl serde::Serialize for AppError 
{
	fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
	where
	S: serde::ser::Serializer,
	{
		serializer.serialize_str(self.to_string().as_ref())
	}
}

impl IntoResponse for AppError
{
    fn into_response(self) -> axum::response::Response 
    {
        let status = match &self
        {
            AppError::DeserializeError(_) | AppError::UtilitesError(_) | AppError::BadRequest(_) => StatusCode::BAD_REQUEST,
            AppError::PathNotFound => StatusCode::NOT_FOUND,
            AppError::IoError(_) | AppError::InternalError(_) | AppError::AnyhowError(_) => StatusCode::INTERNAL_SERVER_ERROR,
        };
        let body = self.to_string();
        error!("{} {:?}", status, &body);
        ServerErrorResponse::new(status, body).into_response()
    }
}

#[derive(Serialize, Debug, Clone)]
pub struct ServerErrorResponse
{
    err: String
}
impl ServerErrorResponse
{
    pub fn new(status_code: StatusCode, error: String) -> impl IntoResponse
    {
        (status_code, axum::Json(Self {err: error}))
    }
}