//! Сигналы вкладки «Проверки». Подробности результата (`CheckDetails`) разворачиваются в плоские поля,
//! чтобы экрану не разбирать вид проверки: страницы для ссылок, похожесть наименования, отличия
use rinf::{DartSignal, RustSignal, SignalPiece};
use serde::{Deserialize, Serialize};
use utilites::DateFormat;

use super::parse_date;

/// Запуск проверки документов, опубликованных с `from` по `to` включительно (`yyyy-MM-dd`)
#[derive(Deserialize, DartSignal)]
pub struct RunChecksRequest
{
    pub from: String,
    pub to: String,
}
impl TryFrom<RunChecksRequest> for shared::RunChecksRequest
{
    type Error = anyhow::Error;
    fn try_from(value: RunChecksRequest) -> Result<Self, Self::Error>
    {
        Ok(Self { from: parse_date(&value.from)?, to: parse_date(&value.to)? })
    }
}

/// Проверка поставлена в очередь
#[derive(Serialize, RustSignal)]
pub struct CheckStarted
{
    pub report_id: i64,
}

#[derive(Deserialize, DartSignal)]
pub struct CheckReportsRequest {}

/// Отчеты за срок хранения, новые сверху
#[derive(Serialize, RustSignal)]
pub struct CheckReportsResponse
{
    pub reports: Vec<CheckReport>,
}

#[derive(Deserialize, DartSignal)]
pub struct CheckReportRequest
{
    pub id: i64,
}

#[derive(Serialize, RustSignal)]
pub struct CheckReportResponse
{
    pub report: CheckReport,
    pub results: Vec<CheckResult>,
}

/// Отмена проверки, итоговый статус приходит [`CheckReportUpdated`]
#[derive(Deserialize, DartSignal)]
pub struct CancelCheckRequest
{
    pub id: i64,
}

/// Повторная проверка документа из отчета (заново с портала и без кэша распознавания)
#[derive(Deserialize, DartSignal)]
pub struct RecheckDocumentRequest
{
    pub report_id: i64,
    pub eo_number: String,
}

/// Итог повторной проверки (из SSE)
#[derive(Serialize, RustSignal)]
pub struct DocumentRechecked
{
    pub report_id: i64,
    pub eo_number: String,
    pub complex_name: String,
    /// все проверки пройдены
    pub valid: bool,
    /// проверку не удалось выполнить, результаты в отчете не менялись
    pub error: Option<String>,
}
impl From<shared::DocumentRecheckInfo> for DocumentRechecked
{
    fn from(value: shared::DocumentRecheckInfo) -> Self
    {
        Self { report_id: value.report_id, eo_number: value.eo_number, complex_name: value.complex_name, valid: value.valid, error: value.error }
    }
}

/// Отчет изменился (из SSE): поставлен в очередь, запущен, проверен очередной документ, завершен
#[derive(Serialize, RustSignal)]
pub struct CheckReportUpdated
{
    pub report: CheckReport,
}

#[derive(Serialize, SignalPiece)]
pub struct CheckReport
{
    pub id: i64,
    pub created_at: String,
    pub finished_at: Option<String>,
    pub date_from: String,
    pub date_to: String,
    pub trigger: ReportTrigger,
    pub status: ReportStatus,
    pub documents: u32,
    pub processed: u32,
    pub problems: u32,
    pub error: Option<String>,
}
impl From<shared::CheckReportInfo> for CheckReport
{
    fn from(value: shared::CheckReportInfo) -> Self
    {
        Self
        {
            id: value.id,
            created_at: value.created_at.format(DateFormat::Serialize),
            finished_at: value.finished_at.map(|d| d.format(DateFormat::Serialize)),
            date_from: value.date_from.format(DateFormat::SerializeDate),
            date_to: value.date_to.format(DateFormat::SerializeDate),
            trigger: value.trigger.into(),
            status: value.status.into(),
            documents: value.documents,
            processed: value.processed,
            problems: value.problems,
            error: value.error,
        }
    }
}

#[derive(Serialize, SignalPiece)]
pub struct CheckResult
{
    pub eo_number: String,
    pub doc_id: String,
    pub complex_name: String,
    pub pages_count: u32,
    pub check: CheckKind,
    pub status: CheckStatus,
    pub message: Option<String>,
    /// страницы, которые нужно показать оператору: пустые, а для наименования - первая
    pub pages: Vec<u32>,
    /// страницы, которые не удалось скачать или прочитать
    pub error_pages: Vec<u32>,
    pub title_similarity: Option<f32>,
    pub differences: Vec<TitleDifference>,
    /// второе мнение модели по изображению страницы: совпадает ли наименование (`None` - не спрашивали)
    pub model_matches: Option<bool>,
    /// отличия по мнению модели, без квадратных скобок
    pub model_differences: Vec<TitleDifference>,
}
impl From<shared::CheckResult> for CheckResult
{
    fn from(value: shared::CheckResult) -> Self
    {
        let problem = !matches!(value.status, shared::CheckStatus::Passed | shared::CheckStatus::Skipped);
        let mut model_matches = None;
        let mut model_differences = Vec::new();
        let (pages, error_pages, title_similarity, differences) = match value.details
        {
            Some(shared::CheckDetails::BlankPages { blank_pages, error_pages, .. }) => (blank_pages, error_pages, None, Vec::new()),
            Some(shared::CheckDetails::Title { title_similarity, differences, model }) =>
            {
                if let Some(verdict) = model
                {
                    model_matches = Some(verdict.matches);
                    model_differences = verdict.differences.into_iter().map(Into::into).collect();
                }
                let pages = if problem { vec![1] } else { Vec::new() };
                (pages, Vec::new(), Some(title_similarity), differences.into_iter().map(Into::into).collect())
            }
            // наименование не распознано (ошибка модели) - тоже смотреть первую страницу
            None if problem && value.check == shared::CheckKind::Title => (vec![1], Vec::new(), None, Vec::new()),
            None => (Vec::new(), Vec::new(), None, Vec::new()),
        };
        Self
        {
            eo_number: value.eo_number,
            doc_id: value.doc_id,
            complex_name: value.complex_name,
            pages_count: value.pages_count,
            check: value.check.into(),
            status: value.status.into(),
            message: value.message,
            pages,
            error_pages,
            title_similarity,
            differences,
            model_matches,
            model_differences,
        }
    }
}

/// Фрагмент с отличием в квадратных скобках (`измене[н]ий`), пустые скобки - символов нет
#[derive(Serialize, SignalPiece)]
pub struct TitleDifference
{
    pub card: String,
    pub page: String,
}
impl From<shared::TitleDifference> for TitleDifference
{
    fn from(value: shared::TitleDifference) -> Self
    {
        Self { card: value.card, page: value.page }
    }
}

// enum'ы объявлены явно: `rinf gen` не видит типы, созданные макросом

#[derive(Serialize, SignalPiece)]
pub enum CheckKind { BlankPages, Title }

#[derive(Serialize, SignalPiece)]
pub enum CheckStatus { Passed, Warning, Failed, Error, Skipped }

#[derive(Serialize, SignalPiece)]
pub enum ReportStatus { Queued, Running, Done, Failed, Cancelled }

#[derive(Serialize, SignalPiece)]
pub enum ReportTrigger { Schedule, Manual }

/// `From` для enum'а сигнала с теми же вариантами, что в `shared`
macro_rules! from_shared
{
    ($name:ident { $($variant:ident),+ $(,)? }) =>
    {
        impl From<shared::$name> for $name
        {
            fn from(value: shared::$name) -> Self
            {
                match value { $(shared::$name::$variant => Self::$variant),+ }
            }
        }
    };
}

from_shared!(CheckKind { BlankPages, Title });
from_shared!(CheckStatus { Passed, Warning, Failed, Error, Skipped });
from_shared!(ReportStatus { Queued, Running, Done, Failed, Cancelled });
from_shared!(ReportTrigger { Schedule, Manual });
