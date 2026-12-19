use std::{collections::HashMap, str::FromStr};
use serde::{Deserialize, Serialize};
use utilites::Date;

/// Пути эндпоинтов API, общие для сервера и клиента
pub mod routes
{
    macro_rules! v1
    {
        ($path:literal) => { concat!("/api/v1", $path) };
    }
    /// POST [`PageRequest`](super::PageRequest) -> PNG страницы
    pub const PAGES: &str = v1!("/pages");
    /// POST [`CalendarRequest`](super::CalendarRequest) -> [`CalendarResponse`](super::CalendarResponse)
    pub const CALENDAR: &str = v1!("/calendar");
    /// POST [`DocumentPublicationDateRequest`](super::DocumentPublicationDateRequest) -> [`DocumentPublicationDateResponse`](super::DocumentPublicationDateResponse)
    pub const DOCUMENTS_BY_PUBLICATION_DATE: &str = v1!("/documents/publication_date");
    /// POST [`UpdateDocumentRequest`](super::UpdateDocumentRequest) -> [`UpdateDocumentResponse`](super::UpdateDocumentResponse)
    pub const DOCUMENTS_UPDATE: &str = v1!("/documents/update");
    /// GET, SSE-поток [`SseMessage`](super::SseMessage)
    pub const EVENTS: &str = v1!("/events");
    /// POST [`RunChecksRequest`](super::RunChecksRequest) -> [`RunChecksResponse`](super::RunChecksResponse), проверка ставится в очередь
    pub const CHECKS_RUN: &str = v1!("/checks/run");
    /// GET -> [`CheckReportsResponse`](super::CheckReportsResponse), отчеты за срок хранения
    pub const CHECKS_REPORTS: &str = v1!("/checks/reports");
    /// POST [`CheckReportRequest`](super::CheckReportRequest) -> [`CheckReportResponse`](super::CheckReportResponse)
    pub const CHECKS_REPORT: &str = v1!("/checks/report");
    /// POST [`CancelCheckRequest`](super::CancelCheckRequest) -> 202, 404 - нет отчета, 400 - отчет уже завершен
    pub const CHECKS_CANCEL: &str = v1!("/checks/cancel");
    /// POST [`RecheckDocumentRequest`](super::RecheckDocumentRequest) -> 202, 404 - нет документа в отчете,
    /// 400 - документ уже проверяется повторно
    pub const CHECKS_RECHECK: &str = v1!("/checks/recheck");
    /// POST [`DeleteCheckReportRequest`](super::DeleteCheckReportRequest) -> 204, 404 - нет отчета,
    /// 400 - отчет в очереди или выполняется
    pub const CHECKS_DELETE: &str = v1!("/checks/delete");
    /// POST [`VerifyDocumentRequest`](super::VerifyDocumentRequest) -> 204, 404 - документа нет ни в одном отчете
    pub const CHECKS_VERIFY: &str = v1!("/checks/verify");
    /// POST [`ResumeCheckRequest`](super::ResumeCheckRequest) -> 202, 404 - нет отчета,
    /// 400 - отчет не прерван и не отменен
    pub const CHECKS_RESUME: &str = v1!("/checks/resume");
    /// GET -> [`CheckerSettings`](super::CheckerSettings), подбираемые параметры проверок
    /// статистика ошибочных документов за период по органам и видам документов
    pub const CHECKS_STATS: &str = v1!("/checks/stats");
    pub const CHECKS_SETTINGS: &str = v1!("/checks/settings");
    /// POST [`CheckerSettings`](super::CheckerSettings) -> [`CheckerSettings`](super::CheckerSettings),
    /// применяются без перезапуска и сохраняются в config.toml; 400 - неверные значения
    pub const CHECKS_SETTINGS_SAVE: &str = v1!("/checks/settings/save");
    /// GET -> [`SignatoriesSettings`](super::SignatoriesSettings), подписанты суммаризации с наименованиями
    pub const SETTINGS_SIGNATORIES: &str = v1!("/settings/signatories");
    /// POST [`SignatoriesSettings`](super::SignatoriesSettings) -> [`SignatoriesSettings`](super::SignatoriesSettings):
    /// применяются без перезапуска (сразу внеочередная проверка за `processing.retro_days`) и сохраняются
    /// в config.toml; наименования в запросе не нужны. 400 - пустой список, дубли, неизвестный подписант
    pub const SETTINGS_SIGNATORIES_SAVE: &str = v1!("/settings/signatories/save");
    /// GET/POST - как [`SETTINGS_SIGNATORIES`] / [`SETTINGS_SIGNATORIES_SAVE`], но подписанты проверок
    /// (`checker.signatories`): пустой список - проверяются все документы дня, применяются со следующего прогона
    pub const CHECKS_SIGNATORIES: &str = v1!("/checks/signatories");
    pub const CHECKS_SIGNATORIES_SAVE: &str = v1!("/checks/signatories/save");
    /// GET -> `Vec<`[`NamedItem`](super::NamedItem)`>` - справочник подписантов портала, федеральные сверху
    pub const DIRECTORY_SIGNATORIES: &str = v1!("/directory/signatories");
    /// POST [`DocumentTypesRequest`](super::DocumentTypesRequest) -> `Vec<`[`NamedItem`](super::NamedItem)`>` - виды документов подписанта
    pub const DIRECTORY_DOCUMENT_TYPES: &str = v1!("/directory/document_types");
    /// GET -> [`PromptsResponse`](super::PromptsResponse), промпты суммаризации и значения по умолчанию
    pub const SETTINGS_PROMPTS: &str = v1!("/settings/prompts");
    /// POST [`PromptsSettings`](super::PromptsSettings) -> [`PromptsResponse`](super::PromptsResponse): применяются
    /// со следующего запроса к модели без перезапуска и сохраняются в config.toml (совпадающие со значением
    /// по умолчанию - удаляются из файла). 400 - пустой обязательный промпт, неизвестная подстановка
    pub const SETTINGS_PROMPTS_SAVE: &str = v1!("/settings/prompts/save");
    /// GET - статический каталог релизов клиента (`vpk pack`, `client.releases_dir` сервера): `releases.win.json`,
    /// пакеты `*.nupkg` для обновления и установщик `*-Setup.exe`. Клиент передает адрес с завершающим `/`
    pub const CLIENT_UPDATES: &str = "/client/updates";
}

mod checks;
pub use checks::*;
mod prompts;
pub use prompts::*;

#[derive(Deserialize, Serialize)]
pub struct PageRequest
{
    pub id: String,
    pub page_number: i32
}

#[derive(Deserialize, Serialize)]
pub struct CalendarRequest
{
    pub from: Date,
}
#[derive(Serialize, Deserialize)]
pub struct CalendarResponse
{
    pub dates: HashMap<String, DateState>
}
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct DateState
{
    pub checked: i32,
    pub unloaded: i32,
    pub count: i32
}

#[derive(Deserialize, Serialize)]
pub struct DocumentPublicationDateRequest
{
    pub publication_date: Date,
}
#[derive(Serialize, Deserialize)]
pub struct DocumentPublicationDateResponse
{
    pub documents: Vec<Document>,
    pub selected_date: Date,
}

#[derive(Debug, Deserialize, Serialize)]
pub struct UpdateDocumentRequest
{
    pub document: Document,
}
/// Сохраненный документ (в том виде, в каком он теперь лежит в БД) и состояние календаря на его дату
#[derive(Serialize, Deserialize)]
pub struct UpdateDocumentResponse
{
    pub document: Document,
    pub calendar: CalendarResponse,
}


#[derive(Debug, Serialize, Deserialize)]
pub struct Document
{
    pub doc_id: String,
    pub eo_number: String,
    pub complex_name: String,
    pub summarization_text: Option<String>,
    pub publication_date: utilites::Date,
    pub checked_time: Option<utilites::Date>,
    pub unloaded: bool,
    pub pages_count: i32,
    pub status: DocumentStatus,
    /// текст последней ошибки обработки (для `Failed` и `Skipped`)
    pub error: Option<String>,
    /// сколько раз сервис пытался обработать документ
    pub attempts: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DocumentStatus
{
    /// краткое содержание готово
    Done,
    /// обработка завершилась ошибкой, будет повторена если не исчерпан лимит попыток
    Failed,
    /// документ не обрабатывался (например превышен лимит страниц)
    Skipped,
}
impl DocumentStatus
{
    pub fn as_str(&self) -> &'static str
    {
        match self
        {
            Self::Done => "done",
            Self::Failed => "failed",
            Self::Skipped => "skipped",
        }
    }
}
impl FromStr for DocumentStatus
{
    type Err = String;
    fn from_str(s: &str) -> Result<Self, Self::Err> 
    {
        match s
        {
            "done" => Ok(Self::Done),
            "failed" => Ok(Self::Failed),
            "skipped" => Ok(Self::Skipped),
            _ => Err(format!("Неизвестный статус документа: {}", s))
        }
    }
}


#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum SseMessage
{
    DocsProgressInfo
    {
        count: i32,
        progress: i32,
    },
    PagesProgressInfo
    {
        count: i32,
        progress: i32
    },
    Health
    {
        /// llama отвечает на запросы
        llama_alive: bool,
        busy: bool
    },
    CalendarUpdate
    {
        date: String,
        state: DateState
    },
    /// Отчет проверки изменился: поставлен в очередь, запущен, проверен очередной документ, завершен.
    /// Текущее состояние при подключении не отправляется: клиент подписывается, затем запрашивает список отчетов
    CheckReportUpdate
    {
        report: CheckReportInfo
    },
    /// Документ проверен повторно (после события приходит и `CheckReportUpdate` с новым числом проблем)
    DocumentRechecked
    {
        recheck: DocumentRecheckInfo
    },
    /// Документ отмечен «сверено» (`verified_at`) или отметка снята (`None`)
    DocumentVerified
    {
        eo_number: String,
        verified_at: Option<Date>,
    },
    /// Отчет проверки удален вместе с результатами
    CheckReportDeleted
    {
        id: i64
    },
    /// Метрики видеокарт машины с моделью (раз в 10 сек, если задан `gpu.metrics_url`). Последнее значение
    /// отправляется и сразу при подключении
    GpuStats
    {
        gpus: Vec<GpuInfo>,
        /// экспортер не ответил, `gpus` пуст
        error: Option<String>,
    }
}

/// Состояние одной видеокарты
#[derive(Debug, Clone, PartialEq, Default, Deserialize, Serialize)]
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


#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum SseMessageType
{
    Info
}
impl AsRef<str> for SseMessageType
{
    fn as_ref(&self) -> &str 
    {
        match self 
        {
            Self::Info => "info"    
        }
    }
}

impl FromStr for SseMessageType
{
    type Err = String;
    fn from_str(s: &str) -> Result<Self, Self::Err> 
    {
        match s
        {
            "info" => Ok(SseMessageType::Info),
            _ => Err(format!("Неизвестное значение: {}", s))
        }
    }
}
/// Элемент справочника портала (подписант, вид документа)
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct NamedItem
{
    pub id: String,
    pub name: String,
}

/// Подписанты суммаризации (`publication.signatories`) или проверок (`checker.signatories`)
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct SignatoriesSettings
{
    pub signatories: Vec<SignatorySettings>,
    /// только у проверок (`checker.signatories_exclude`): документы перечисленных подписантов не проверяются,
    /// проверяются все остальные
    #[serde(default)]
    pub exclude: bool,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct SignatorySettings
{
    pub id: String,
    /// из справочника портала, пусто - не найден или справочник недоступен
    #[serde(default)]
    pub name: String,
    /// виды документов, пусто - все виды подписанта
    #[serde(default)]
    pub document_types: Vec<NamedItem>,
}

#[derive(Debug, Deserialize, Serialize)]
pub struct DocumentTypesRequest
{
    pub signatory_id: String,
}
