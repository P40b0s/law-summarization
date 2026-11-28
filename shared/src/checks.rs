//! Проверки документов: запросы и отчеты

use std::str::FromStr;
use serde::{Deserialize, Serialize};
use utilites::Date;

/// enum со строковым представлением, одинаковым в JSON и в БД
macro_rules! str_enum
{
    ($(#[$meta:meta])* $name:ident { $($(#[$vmeta:meta])* $variant:ident => $value:literal),+ $(,)? }) =>
    {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
        #[serde(rename_all = "snake_case")]
        pub enum $name { $($(#[$vmeta])* $variant),+ }
        impl $name
        {
            pub const fn as_str(&self) -> &'static str
            {
                match self { $(Self::$variant => $value),+ }
            }
        }
        impl FromStr for $name
        {
            type Err = String;
            fn from_str(s: &str) -> Result<Self, Self::Err>
            {
                match s
                {
                    $($value => Ok(Self::$variant),)+
                    _ => Err(format!(concat!("Неизвестное значение ", stringify!($name), ": {}"), s)),
                }
            }
        }
    };
}

str_enum!(
    /// Вид проверки
    CheckKind
    {
        /// пустые страницы
        BlankPages => "blank_pages",
        /// наименование из карточки против первой страницы
        Title => "title",
    }
);

str_enum!(
    /// Результат одной проверки документа
    CheckStatus
    {
        Passed => "passed",
        /// требует внимания оператора, но не обязательно ошибка
        Warning => "warning",
        Failed => "failed",
        /// проверку не удалось выполнить (не скачалась страница и т.п.)
        Error => "error",
        /// проверка не выполнялась (например, документ больше лимита страниц)
        Skipped => "skipped",
    }
);

str_enum!(
    /// Состояние отчета
    ReportStatus
    {
        Queued => "queued",
        Running => "running",
        Done => "done",
        Failed => "failed",
        /// отменен через API, результаты уже проверенных документов сохраняются
        Cancelled => "cancelled",
    }
);

str_enum!(
    /// Кто запустил проверку
    ReportTrigger
    {
        /// по расписанию (ретро проверка при старте и ночная)
        Schedule => "schedule",
        /// запрос через API
        Manual => "manual",
    }
);

/// Подробности результата, зависят от вида проверки
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CheckDetails
{
    BlankPages
    {
        /// номера пустых страниц
        blank_pages: Vec<u32>,
        /// страницы, которые не удалось скачать или прочитать
        error_pages: Vec<u32>,
        pages_checked: u32,
    },
    Title
    {
        /// похожесть наименования на ближайший фрагмент первой страницы 0..1
        title_similarity: f32,
        /// отличающиеся фрагменты (только у похожих наименований, в диапазоне `warning_similarity` и выше)
        differences: Vec<TitleDifference>,
        /// второе мнение модели по изображению страницы (только для `warning`, если включено)
        #[serde(default, skip_serializing_if = "Option::is_none")]
        model: Option<TitleModelVerdict>,
    },
}

/// Модель сравнила наименование из карточки с изображением первой страницы
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TitleModelVerdict
{
    /// наименование на странице совпадает с карточкой, отличия - ошибки распознавания
    pub matches: bool,
    /// реальные отличия по мнению модели, без квадратных скобок
    pub differences: Vec<TitleDifference>,
}

/// Отличие наименования: фрагмент из карточки и со страницы с контекстом, отличие в квадратных скобках
/// (`внесении измене[н]ий в`), пустые скобки - символов нет
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TitleDifference
{
    pub card: String,
    pub page: String,
}

/// Отчет о проверке (без результатов)
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CheckReportInfo
{
    pub id: i64,
    pub created_at: Date,
    pub finished_at: Option<Date>,
    pub date_from: Date,
    pub date_to: Date,
    pub trigger: ReportTrigger,
    pub status: ReportStatus,
    /// документов найдено
    pub documents: u32,
    /// документов проверено
    pub processed: u32,
    /// документов, у которых хотя бы одна проверка не `passed`/`skipped`
    pub problems: u32,
    pub error: Option<String>,
}

/// Результат одной проверки одного документа
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CheckResult
{
    pub eo_number: String,
    pub doc_id: String,
    pub complex_name: String,
    pub pages_count: u32,
    pub check: CheckKind,
    pub status: CheckStatus,
    pub message: Option<String>,
    pub details: Option<CheckDetails>,
}

/// Запуск проверки документов, опубликованных с `from` по `to` включительно
#[derive(Debug, Deserialize, Serialize)]
pub struct RunChecksRequest
{
    pub from: Date,
    pub to: Date,
}
#[derive(Debug, Deserialize, Serialize)]
pub struct RunChecksResponse
{
    pub report_id: i64,
}

#[derive(Debug, Deserialize, Serialize)]
pub struct CheckReportsResponse
{
    /// новые сверху
    pub reports: Vec<CheckReportInfo>,
}

#[derive(Debug, Deserialize, Serialize)]
pub struct CheckReportRequest
{
    pub id: i64,
}
/// Отмена проверки: в очереди отменяется сразу, выполняемая останавливается на текущем документе.
/// Итоговый статус приходит событием [`SseMessage::CheckReportUpdate`](crate::SseMessage::CheckReportUpdate)
#[derive(Debug, Deserialize, Serialize)]
pub struct CancelCheckRequest
{
    pub id: i64,
}

/// Повторная проверка документа из отчета: карточка заново берется с портала, страницы заново скачиваются
/// и распознаются (без кэша). Результаты документа в отчете заменяются, итог приходит событием
/// [`SseMessage::DocumentRechecked`](crate::SseMessage::DocumentRechecked)
#[derive(Debug, Deserialize, Serialize)]
pub struct RecheckDocumentRequest
{
    pub report_id: i64,
    pub eo_number: String,
}

/// Итог повторной проверки документа
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct DocumentRecheckInfo
{
    pub report_id: i64,
    pub eo_number: String,
    pub complex_name: String,
    /// все проверки `passed` / `skipped`
    pub valid: bool,
    /// проверку не удалось выполнить (документ не найден на портале и т.п.), результаты в отчете не менялись
    pub error: Option<String>,
}

#[derive(Debug, Deserialize, Serialize)]
pub struct CheckReportResponse
{
    pub report: CheckReportInfo,
    pub results: Vec<CheckResult>,
}
