//! Проверки документа. Вид проверки - `CheckKind`, диспетчеризация через `match` без динамических трейтов
pub mod blank_pages;
pub mod pages;
pub mod spelling;
pub mod title;

use shared::{CheckDetails, CheckKind, CheckStatus};

/// Результат проверки документа, данные самого документа сохраняются отдельно
#[derive(Debug)]
pub struct Outcome
{
    pub check: CheckKind,
    pub status: CheckStatus,
    pub message: Option<String>,
    pub details: Option<CheckDetails>,
}

impl Outcome
{
    pub fn new(check: CheckKind, status: CheckStatus, message: Option<String>, details: Option<CheckDetails>) -> Self
    {
        Self { check, status, message, details }
    }

    /// требует внимания оператора
    pub fn is_problem(&self) -> bool
    {
        !matches!(self.status, CheckStatus::Passed | CheckStatus::Skipped)
    }
}
