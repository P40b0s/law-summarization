use tokio::sync::oneshot;
use utilites::Date;

use crate::database::documents;

pub enum DbCommand 
{
    // Document commands
    /// Сохранить результат обработки документа (insert или update)
    SaveDocument 
    {
        doc_id: String,
        publication_date: utilites::Date,
        eo_number: String,
        complex_name: String,
        summary: Option<String>,
        pages_count: i32,
        status: shared::DocumentStatus,
        error: Option<String>,
        attempts: i32,
        respond: oneshot::Sender<anyhow::Result<()>>,
    },
    UpdateDocument 
    {
        doc_id: String,
        summary: Option<String>,
        unloaded: bool,
        checked_time: Option<Date>,
        respond: oneshot::Sender<anyhow::Result<()>>,
    },
    DeleteDocument 
    {
        eo_number: String,
        respond: oneshot::Sender<anyhow::Result<()>>,
    },
    GetDocument 
    {
        eo_number: String,
        respond: oneshot::Sender<anyhow::Result<Option<super::Document>>>,
    },
    GetDocuments
    {
        publication_date: Date,
        respond: oneshot::Sender<anyhow::Result<Vec<super::Document>>>,
    },
    GetAllDocuments 
    {
        respond: oneshot::Sender<anyhow::Result<Vec<super::Document>>>,
    },
    GetUnloadedDocuments 
    {
        respond: oneshot::Sender<anyhow::Result<Vec<super::Document>>>,
    },
    SetDocumentUnloaded 
    {
        eo_number: String,
        unloaded: bool,
        respond: oneshot::Sender<anyhow::Result<()>>,
    },
    SetDocumentCheckedTime 
    {
        eo_number: String,
        checked_time: Option<utilites::Date>,
        respond: oneshot::Sender<anyhow::Result<()>>,
    },
    /// Сохранить распознанный текст страницы
    SavePage
    {
        eo_number: String,
        page: i64,
        text: String,
        tokens: i64,
        respond: oneshot::Sender<anyhow::Result<()>>,
    },
    /// Получить ранее распознанные страницы документа
    GetPages
    {
        eo_number: String,
        respond: oneshot::Sender<anyhow::Result<Vec<super::PageText>>>,
    },
    /// Распознанный текст одной страницы, если он есть в кэше
    GetPage
    {
        eo_number: String,
        page: i64,
        respond: oneshot::Sender<anyhow::Result<Option<super::PageText>>>,
    },
    /// Удалить распознанные страницы старше указанного количества дней
    CleanupPages
    {
        days: u32,
        respond: oneshot::Sender<anyhow::Result<u64>>,
    },
    GetCalendarState 
    {
        date_from: Date,
        date_to: Date,
        respond: oneshot::Sender<anyhow::Result<Vec<documents::DocumentStatsRow>>>,
    },
}
