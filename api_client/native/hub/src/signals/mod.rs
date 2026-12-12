use std::collections::HashMap;
use rinf::{DartSignal, RustSignal, RustSignalBinary, SignalPiece};
use serde::{Deserialize, Serialize};
use utilites::Date;

mod checks;
pub use checks::*;
mod settings;
pub use settings::*;
mod ui;
pub use ui::*;
mod update;
pub use update::*;


#[derive(Deserialize, Serialize, Clone, DartSignal)]
pub struct PageRequest 
{
    pub id: String,
    pub page_number: i32
}
impl From<PageRequest> for shared::PageRequest
{
    fn from(val: PageRequest) -> Self 
    {
        shared::PageRequest 
        { 
            id: val.id,
            page_number: val.page_number
        }
    }
}

/// PNG страницы передается бинарной частью сигнала
#[derive(Serialize, RustSignalBinary)]
pub struct PageResponse
{
    pub doc_id: String,
    pub page_number: i32,
}


#[derive(Deserialize, Serialize, Clone, DartSignal)]
pub struct CalendarRequest
{
    pub from: String,
}
impl TryFrom<CalendarRequest> for shared::CalendarRequest
{
    type Error = anyhow::Error;
    fn try_from(value: CalendarRequest) -> Result<Self, Self::Error> 
    {
        Ok(shared::CalendarRequest 
        {
            from: parse_date(&value.from)?
        })
    }
}

/// Разбор даты пришедшей из Dart, некорректная дата - ошибка, а не подстановка текущей даты
pub(crate) fn parse_date(value: &str) -> anyhow::Result<Date>
{
    Date::parse(value).ok_or_else(|| anyhow::anyhow!("Некорректный формат даты: `{}`", value))
}
#[derive(Serialize, Deserialize, RustSignal)]
pub struct CalendarResponse
{
    pub dates: HashMap<String, DateState>
}

impl From<shared::CalendarResponse> for CalendarResponse
{
    fn from(value: shared::CalendarResponse) -> Self 
    {
        CalendarResponse 
        { 
            dates: value.dates.into_iter().map(|d| (d.0, d.1.into())).collect()
        }
    }
}

#[derive(Serialize, Deserialize, SignalPiece)]
pub struct DateState
{
    pub checked: i32,
    pub unloaded: i32,
    pub count: i32
}
impl From<shared::DateState> for DateState
{
    fn from(val: shared::DateState) -> Self 
    {
        DateState 
        { 
            checked: val.checked,
            unloaded: val.unloaded,
            count: val.count 
        }
    }
}


#[derive(Deserialize, Serialize, DartSignal)]
pub struct DocumentPublicationDateRequest
{
    pub publication_date: String,
}
impl TryFrom<DocumentPublicationDateRequest> for shared::DocumentPublicationDateRequest
{
    type Error = anyhow::Error;
    fn try_from(value: DocumentPublicationDateRequest) -> Result<Self, Self::Error> 
    {
        Ok(shared::DocumentPublicationDateRequest
        {
            publication_date: parse_date(&value.publication_date)?
        })
    }
}
#[derive(Serialize, Deserialize, RustSignal)]
pub struct DocumentPublicationDateResponse
{
    pub documents: Vec<Document>,
    pub selected_date: String,
}
impl From<shared::DocumentPublicationDateResponse> for DocumentPublicationDateResponse
{
    fn from(value: shared::DocumentPublicationDateResponse) -> Self 
    {
        DocumentPublicationDateResponse
        {
            documents: value.documents.into_iter().map(|d| d.into()).collect(),
            selected_date: value.selected_date.format(utilites::DateFormat::SerializeDate)
        }
    }
}

#[derive(Deserialize, Serialize, DartSignal)]
pub struct UpdateDocumentRequest
{
    pub document: Document,
}

impl TryFrom<UpdateDocumentRequest> for shared::UpdateDocumentRequest
{
    type Error = anyhow::Error;
    fn try_from(value: UpdateDocumentRequest) -> Result<Self, Self::Error> 
    {
        Ok(shared::UpdateDocumentRequest { document: value.document.try_into()? })
    }
}

/// Документ сохранен на сервере, `document` - его состояние в БД
#[derive(Serialize, RustSignal)]
pub struct DocumentUpdated
{
    pub document: Document,
}

/// Документ не удалось сохранить (текст ошибки приходит отдельным `ErrorSignal`)
#[derive(Serialize, RustSignal)]
pub struct DocumentUpdateFailed
{
    pub doc_id: String,
}

#[derive(Serialize, Deserialize, SignalPiece)]
pub struct Document
{
    pub eo_number: String,
    pub publication_date: String,
    pub doc_id: String,
    pub summarization_text: Option<String>,
    pub complex_name: String,
    pub checked_time: Option<String>,
    pub unloaded: bool,
    pub pages_count: i32,
    pub status: DocumentStatus,
    pub error: Option<String>,
    pub attempts: i32,
}

#[derive(Serialize, Deserialize, SignalPiece)]
pub enum DocumentStatus
{
    Done,
    Failed,
    Skipped,
}
impl From<shared::DocumentStatus> for DocumentStatus
{
    fn from(value: shared::DocumentStatus) -> Self 
    {
        match value
        {
            shared::DocumentStatus::Done => Self::Done,
            shared::DocumentStatus::Failed => Self::Failed,
            shared::DocumentStatus::Skipped => Self::Skipped,
        }
    }
}
impl From<DocumentStatus> for shared::DocumentStatus
{
    fn from(value: DocumentStatus) -> Self 
    {
        match value
        {
            DocumentStatus::Done => Self::Done,
            DocumentStatus::Failed => Self::Failed,
            DocumentStatus::Skipped => Self::Skipped,
        }
    }
}

impl From<shared::Document> for Document
{
    fn from(val: shared::Document) -> Self 
    {
        Document 
        { 
            eo_number: val.eo_number,
            publication_date: val.publication_date.format(utilites::DateFormat::SerializeDate),
            doc_id: val.doc_id,
            summarization_text: val.summarization_text,
            complex_name: val.complex_name,
            checked_time: val.checked_time.map(|t| t.format(utilites::DateFormat::Serialize)),
            unloaded: val.unloaded,
            pages_count: val.pages_count,
            status: val.status.into(),
            error: val.error,
            attempts: val.attempts,
        }
    }
}
impl TryFrom<Document> for shared::Document
{
    type Error = anyhow::Error;
    fn try_from(value: Document) -> Result<Self, Self::Error> 
    {
        Ok(shared::Document 
        { 
            eo_number: value.eo_number,
            publication_date: parse_date(&value.publication_date)?,
            doc_id: value.doc_id,
            summarization_text: value.summarization_text,
            complex_name: value.complex_name,
            checked_time: value.checked_time.as_deref().map(parse_date).transpose()?,
            unloaded: value.unloaded,
            pages_count: value.pages_count,
            status: value.status.into(),
            error: value.error,
            attempts: value.attempts,
        })
    }
}

/// Изменилось состояние дня в календаре (сервер обработал документ за эту дату)
#[derive(Serialize, RustSignal)]
pub struct CalendarDateUpdated
{
    pub date: String,
    pub state: DateState,
}

#[derive(Serialize, RustSignal)]
pub struct ServiceDocumentsProgress
{
    pub count: i32,
    pub progress: i32,
}

#[derive(Serialize, RustSignal)]
pub struct ServicePagesProgress
{
    pub count: i32,
    pub progress: i32,
}

/// Метрики видеокарт машины с моделью (из SSE, раз в 10 сек)
#[derive(Serialize, RustSignal)]
pub struct GpuStatsUpdated
{
    pub gpus: Vec<GpuInfo>,
    /// экспортер метрик не ответил
    pub error: Option<String>,
}

#[derive(Serialize, SignalPiece)]
pub struct GpuInfo
{
    pub name: String,
    pub temperature_c: f32,
    pub utilization_percent: f32,
    pub memory_used_mb: u32,
    pub memory_total_mb: u32,
    pub power_w: f32,
    pub power_limit_w: Option<f32>,
    pub fan_percent: Option<f32>,
}
impl From<shared::GpuInfo> for GpuInfo
{
    fn from(v: shared::GpuInfo) -> Self
    {
        Self
        {
            name: v.name, temperature_c: v.temperature_c, utilization_percent: v.utilization_percent,
            memory_used_mb: v.memory_used_mb, memory_total_mb: v.memory_total_mb, power_w: v.power_w,
            power_limit_w: v.power_limit_w, fan_percent: v.fan_percent,
        }
    }
}

#[derive(Serialize, RustSignal)]
pub struct ServiceHealth
{
    /// сервер суммаризации доступен
    pub alive: bool,
    /// llama доступна
    pub llama_alive: bool,
    pub busy: bool
}




#[derive(Serialize, RustSignal)]
pub struct ErrorSignal
{
    pub error: String,
    pub severity: ErrorSeverity
}

#[derive(Serialize, Deserialize, SignalPiece)]
pub enum ErrorSeverity
{
    Error,
    Warning,
    Info,
    Success
}

impl Into<ErrorSignal> for anyhow::Error
{
    fn into(self) -> ErrorSignal 
    {
        ErrorSignal 
        {
            error: self.to_string(),
            severity: ErrorSeverity::Error
        }
    }
}

