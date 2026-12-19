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

/// Статистика проверок за период (даты как у [`RunChecksRequest`]), ответ [`CheckStatsResponse`]
#[derive(Deserialize, DartSignal)]
pub struct CheckStatsRequest
{
    pub from: String,
    pub to: String,
}
impl TryFrom<CheckStatsRequest> for shared::CheckStatsRequest
{
    type Error = anyhow::Error;
    fn try_from(value: CheckStatsRequest) -> Result<Self, Self::Error>
    {
        Ok(Self { from: parse_date(&value.from)?, to: parse_date(&value.to)? })
    }
}

#[derive(Serialize, RustSignal)]
pub struct CheckStatsResponse
{
    /// по органу и виду документа, по убыванию доли ошибочных
    pub rows: Vec<CheckStatsRow>,
}

/// Документы органа одного вида за период (`shared::CheckStatsRow`)
#[derive(Serialize, SignalPiece)]
pub struct CheckStatsRow
{
    pub signatory_id: String,
    pub signatory_name: String,
    pub document_type_id: String,
    pub document_type_name: String,
    pub documents: u32,
    /// ошибочные: `failed`/`warning`, не сверенные
    pub problems: u32,
    /// не проверены (только `error`), в процент не входят
    pub unchecked: u32,
    pub kinds: Vec<CheckKindCount>,
}

#[derive(Serialize, SignalPiece)]
pub struct CheckKindCount
{
    pub check: CheckKind,
    pub problems: u32,
}

impl From<shared::CheckStatsResponse> for CheckStatsResponse
{
    fn from(value: shared::CheckStatsResponse) -> Self
    {
        let rows = value.rows.into_iter().map(|r| CheckStatsRow
        {
            signatory_id: r.signatory_id,
            signatory_name: r.signatory_name,
            document_type_id: r.document_type_id,
            document_type_name: r.document_type_name,
            documents: r.documents,
            problems: r.problems,
            unchecked: r.unchecked,
            kinds: r.kinds.into_iter().map(|k| CheckKindCount { check: k.check.into(), problems: k.problems }).collect(),
        }).collect();
        Self { rows }
    }
}

/// Отмена проверки, итоговый статус приходит [`CheckReportUpdated`]
#[derive(Deserialize, DartSignal)]
pub struct CancelCheckRequest
{
    pub id: i64,
}

#[derive(Deserialize, DartSignal)]
pub struct CheckerSettingsRequest {}

/// Подбираемые параметры проверок: ответ на запрос и на сохранение (`saved`)
#[derive(Serialize, RustSignal)]
pub struct CheckerSettingsResponse
{
    pub settings: CheckerSettings,
    /// ответ на сохранение: параметры применены и записаны в config.toml
    pub saved: bool,
}

/// Сохранение параметров, ответ [`CheckerSettingsResponse`] с `saved`, отказ - ошибка
#[derive(Deserialize, DartSignal)]
pub struct SaveCheckerSettingsRequest
{
    pub settings: CheckerSettings,
}

/// `shared::CheckerSettings` в плоском виде для экрана, проценты и доли как есть
#[derive(Serialize, Deserialize, SignalPiece)]
pub struct CheckerSettings
{
    pub max_pdf_mb: u32,
    pub ink_threshold: u8,
    pub min_ink_ratio: f32,
    pub margin_percent: u8,
    pub mark_max_width_percent: f32,
    pub mark_max_height_percent: f32,
    /// бледный скан - предупреждение «плохое качество скана»
    pub pale_enabled: bool,
    pub pale_threshold: u8,
    pub pale_dark_percent: f32,
    pub pale_pages_percent: f32,
    pub title_enabled: bool,
    /// ниже - `failed`
    pub warning_from: f32,
    /// не ниже - `passed`
    pub warning_to: f32,
    pub model_second_opinion: bool,
    /// с этой похожести совпадение в зоне наименования ниже `warning_from` тоже идет модели
    pub model_from: f32,
    /// начала преамбулы и слова постановляющей части - границы зоны наименования
    pub title_preamble: Vec<String>,
    pub title_operative: Vec<String>,
    /// штампы в рамке на первой странице (`shared::StampSettings`)
    pub stamps_enabled: bool,
    pub stamps_min_width_percent: f32,
    pub stamps_min_height_percent: f32,
    pub stamps_max_width_percent: f32,
    pub stamps_max_height_percent: f32,
    pub stamps_edge_percent: f32,
    pub stamps_side_fill_percent: f32,
    pub stamps_min_sides: u8,
    pub stamps_gap_mm: f32,
    /// пыль скана не больше стольких мм убирается, 0 - нет
    pub speck_mm: f32,
    /// уголки вокруг наименования убираются
    pub erase_corners: bool,
    /// поиск страниц с повернутым текстом (`shared::PagesSettings`)
    pub pages_rotation: bool,
}
impl From<shared::CheckerSettings> for CheckerSettings
{
    fn from(value: shared::CheckerSettings) -> Self
    {
        let (blank, title) = (value.blank_page, value.title);
        Self
        {
            max_pdf_mb: value.max_pdf_mb,
            ink_threshold: blank.ink_threshold,
            min_ink_ratio: blank.min_ink_ratio,
            margin_percent: blank.margin_percent,
            mark_max_width_percent: blank.mark_max_width_percent,
            mark_max_height_percent: blank.mark_max_height_percent,
            pale_enabled: blank.pale_enabled,
            pale_threshold: blank.pale_threshold,
            pale_dark_percent: blank.pale_dark_percent,
            pale_pages_percent: blank.pale_pages_percent,
            title_enabled: title.enabled,
            warning_from: title.warning_similarity[0],
            warning_to: title.warning_similarity[1],
            model_second_opinion: title.model_second_opinion,
            model_from: title.model_from_similarity,
            stamps_enabled: title.stamps.enabled,
            stamps_min_width_percent: title.stamps.min_width_percent,
            stamps_min_height_percent: title.stamps.min_height_percent,
            stamps_max_width_percent: title.stamps.max_width_percent,
            stamps_max_height_percent: title.stamps.max_height_percent,
            stamps_edge_percent: title.stamps.edge_percent,
            stamps_side_fill_percent: title.stamps.side_fill_percent,
            stamps_min_sides: title.stamps.min_sides,
            stamps_gap_mm: title.stamps.gap_mm,
            speck_mm: title.speck_mm,
            erase_corners: title.erase_corners,
            title_preamble: title.preamble,
            title_operative: title.operative,
            pages_rotation: value.pages.rotation,
        }
    }
}
impl From<CheckerSettings> for shared::CheckerSettings
{
    fn from(value: CheckerSettings) -> Self
    {
        Self
        {
            max_pdf_mb: value.max_pdf_mb,
            blank_page: shared::BlankPageSettings
            {
                ink_threshold: value.ink_threshold,
                min_ink_ratio: value.min_ink_ratio,
                margin_percent: value.margin_percent,
                mark_max_width_percent: value.mark_max_width_percent,
                mark_max_height_percent: value.mark_max_height_percent,
                pale_enabled: value.pale_enabled,
                pale_threshold: value.pale_threshold,
                pale_dark_percent: value.pale_dark_percent,
                pale_pages_percent: value.pale_pages_percent,
            },
            title: shared::TitleSettings
            {
                enabled: value.title_enabled,
                warning_similarity: [value.warning_from, value.warning_to],
                model_second_opinion: value.model_second_opinion,
                model_from_similarity: value.model_from,
                preamble: value.title_preamble,
                operative: value.title_operative,
                speck_mm: value.speck_mm,
                erase_corners: value.erase_corners,
                stamps: shared::StampSettings
                {
                    enabled: value.stamps_enabled,
                    min_width_percent: value.stamps_min_width_percent,
                    min_height_percent: value.stamps_min_height_percent,
                    max_width_percent: value.stamps_max_width_percent,
                    max_height_percent: value.stamps_max_height_percent,
                    edge_percent: value.stamps_edge_percent,
                    side_fill_percent: value.stamps_side_fill_percent,
                    min_sides: value.stamps_min_sides,
                    gap_mm: value.stamps_gap_mm,
                },
            },
            pages: shared::PagesSettings { rotation: value.pages_rotation },
        }
    }
}

/// Продолжение прерванного или отмененного отчета, ход приходит [`CheckReportUpdated`]
#[derive(Deserialize, DartSignal)]
pub struct ResumeCheckRequest
{
    pub id: i64,
}

/// Удаление завершенного отчета, итог приходит [`CheckReportDeleted`]
#[derive(Deserialize, DartSignal)]
pub struct DeleteCheckReportRequest
{
    pub id: i64,
}

/// Отчет удален (из SSE)
#[derive(Serialize, RustSignal)]
pub struct CheckReportDeleted
{
    pub id: i64,
}

/// Отметка «сверено» (документ проверен, ошибкой не является) ставится или снимается, итог - [`DocumentVerified`]
#[derive(Deserialize, DartSignal)]
pub struct VerifyDocumentRequest
{
    pub eo_number: String,
    pub verified: bool,
}

/// Отметка «сверено» поставлена (`verified_at`) или снята (из SSE, всем клиентам)
#[derive(Serialize, RustSignal)]
pub struct DocumentVerified
{
    pub eo_number: String,
    pub verified_at: Option<String>,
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
    /// страниц во всех документах, 0 - отчет старой версии (не считалось)
    pub pages: u32,
    pub pages_processed: u32,
    /// из `problems` - сверено оператором
    pub verified: u32,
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
            // u64 в Dart - отдельный тип Uint64, столько страниц не бывает
            pages: u32::try_from(value.pages).unwrap_or(u32::MAX),
            pages_processed: u32::try_from(value.pages_processed).unwrap_or(u32::MAX),
            verified: value.verified,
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
    /// страницы, которые нужно показать оператору: пустые, повернутые, а для наименования - первая
    pub pages: Vec<u32>,
    /// страницы, которые не удалось скачать или прочитать
    pub error_pages: Vec<u32>,
    /// бледные страницы: плохое качество скана
    pub pale_pages: Vec<u32>,
    pub title_similarity: Option<f32>,
    pub differences: Vec<TitleDifference>,
    /// второе мнение модели по изображению страницы: совпадает ли наименование (`None` - не спрашивали)
    pub model_matches: Option<bool>,
    /// отличия по мнению модели, без квадратных скобок
    pub model_differences: Vec<TitleDifference>,
    /// второе мнение модели спрашивалось, но не получено: причина
    pub model_error: Option<String>,
    /// когда документ отмечен «сверено» (проверен оператором, ошибкой не является)
    pub verified_at: Option<String>,
}
/// так сервер дописывает в сообщение причину, по которой нет мнения модели
const MODEL_ERROR: &str = "Мнение модели не получено: ";

impl From<shared::CheckResult> for CheckResult
{
    fn from(value: shared::CheckResult) -> Self
    {
        let problem = !matches!(value.status, shared::CheckStatus::Passed | shared::CheckStatus::Skipped);
        let mut model_matches = None;
        let mut model_differences = Vec::new();
        let mut model_error = None;
        let mut pale_pages = Vec::new();
        let (pages, error_pages, title_similarity, differences) = match value.details
        {
            Some(shared::CheckDetails::BlankPages { blank_pages, error_pages, pale_pages: pale, .. }) =>
            {
                pale_pages = pale;
                (blank_pages, error_pages, None, Vec::new())
            }
            Some(shared::CheckDetails::Pages { rotated_pages, error_pages, .. }) => (rotated_pages, error_pages, None, Vec::new()),
            Some(shared::CheckDetails::Title { title_similarity, differences, model, model_error: error }) =>
            {
                // в результатах до появления model_error причина есть только в тексте сообщения
                model_error = error.or_else(|| value.message.as_deref()
                    .and_then(|m| m.split_once(MODEL_ERROR))
                    .map(|(_, e)| e.to_owned()));
                if let Some(verdict) = model
                {
                    model_matches = Some(verdict.matches);
                    model_differences = verdict.differences.into_iter().map(Into::into).collect();
                }
                let pages = if problem { vec![1] } else { Vec::new() };
                let complex_name = value.complex_name.as_str();
                let differences = differences.into_iter().map(|d| TitleDifference::new(d, complex_name)).collect();
                (pages, Vec::new(), Some(title_similarity), differences)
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
            pale_pages,
            title_similarity,
            differences,
            model_matches,
            model_differences,
            model_error,
            verified_at: value.verified_at.map(|d| d.format(DateFormat::Serialize)),
        }
    }
}

/// Фрагмент с отличием в квадратных скобках (`измене[н]ий`), пустые скобки - символов нет
#[derive(Serialize, SignalPiece)]
pub struct TitleDifference
{
    pub card: String,
    pub page: String,
    /// где отличие в `complex_name` - для подсветки в наименовании карточки
    pub card_span: Option<CardSpan>,
    /// где отличие на изображении первой страницы (доли страницы), пусто - рамок нет
    pub page_rects: Vec<PageRect>,
}

/// Рамка на изображении страницы в долях ее ширины и высоты (0..1)
#[derive(Serialize, SignalPiece, Debug, PartialEq)]
pub struct PageRect
{
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}
impl From<[f32; 4]> for PageRect
{
    fn from([left, top, right, bottom]: [f32; 4]) -> Self
    {
        Self { left, top, right, bottom }
    }
}

/// Диапазон `[start, end)` в строке клиента (единицы UTF-16, как индексы `String` в Dart), пустой - место,
/// где на странице лишние символы
#[derive(Serialize, SignalPiece, Debug, PartialEq)]
pub struct CardSpan
{
    pub start: u32,
    pub end: u32,
}

impl TitleDifference
{
    /// Отличие наименования; в старых отчетах диапазона нет - ищется по фрагменту с контекстом
    fn new(value: shared::TitleDifference, complex_name: &str) -> Self
    {
        let card_span = value.card_span.map(|[start, end]| CardSpan { start, end })
            .or_else(|| find_span(complex_name, &value.card));
        let page_rects = value.page_rects.into_iter().map(Into::into).collect();
        Self { card: value.card, page: value.page, card_span, page_rects }
    }
}

/// отличия из ответа модели - без диапазона: модель пересказывает своими словами
impl From<shared::TitleDifference> for TitleDifference
{
    fn from(value: shared::TitleDifference) -> Self
    {
        Self { card: value.card, page: value.page, card_span: None, page_rects: Vec::new() }
    }
}

/// Место отличия `fragment` (`внесении измене[н]ий в`, пробелы схлопнуты, markdown убран - как на сервере)
/// в `complex_name`: первое вхождение контекста с отличием
fn find_span(complex_name: &str, fragment: &str) -> Option<CardSpan>
{
    let open = fragment.find('[')?;
    let close = open + fragment[open..].find(']')?;
    let (before, diff, after) = (&fragment[..open], &fragment[open + 1..close], &fragment[close + 1..]);
    // наименование так же схлопнуто: символ и его смещение в UTF-16
    let mut text: Vec<(char, u32)> = Vec::with_capacity(complex_name.len() / 2);
    let mut utf16 = 0u32;
    for c in complex_name.chars()
    {
        match c
        {
            '*' | '#' | '`' | '_' => (),
            c if c.is_whitespace() => if text.last().is_some_and(|&(last, _)| last != ' ') { text.push((' ', utf16)) },
            c => text.push((c, utf16)),
        }
        utf16 += c.len_utf16() as u32;
    }
    let needle: Vec<char> = before.chars().chain(diff.chars()).chain(after.chars()).collect();
    if needle.is_empty()
    {
        return None;
    }
    let at = text.windows(needle.len()).position(|w| w.iter().map(|&(c, _)| c).eq(needle.iter().copied()))?;
    let start = at + before.chars().count();
    let end = start + diff.chars().count();
    let offset = |i: usize| text.get(i).map_or(utf16, |&(_, o)| o);
    // конец - сразу за последним символом отличия, а не на начале следующего (между ними могут быть пробелы)
    let end_offset = if end > start { text[end - 1].1 + text[end - 1].0.len_utf16() as u32 } else { offset(start) };
    Some(CardSpan { start: offset(start), end: end_offset })
}

// enum'ы объявлены явно: `rinf gen` не видит типы, созданные макросом

#[derive(Serialize, SignalPiece)]
pub enum CheckKind { BlankPages, Title, Pages }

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

from_shared!(CheckKind { BlankPages, Title, Pages });
from_shared!(CheckStatus { Passed, Warning, Failed, Error, Skipped });
from_shared!(ReportStatus { Queued, Running, Done, Failed, Cancelled });
from_shared!(ReportTrigger { Schedule, Manual });

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests
{
    use super::*;

    const NAME: &str = "Постановление Правительства Российской Федерации от 25.11.2026 № 1576\n \"О внесении изменений в некоторые  акты\nПравительства\"";

    fn cut(span: &CardSpan) -> String
    {
        let units: Vec<u16> = NAME.encode_utf16().collect();
        String::from_utf16(&units[span.start as usize..span.end as usize]).unwrap()
    }

    #[test]
    fn finds_span_in_old_reports()
    {
        let span = find_span(NAME, "внесении измене[н]ий в некоторые").unwrap();
        assert_eq!(cut(&span), "н");
        assert_eq!(&NAME[..NAME.char_indices().nth(span.start as usize).unwrap().0], "Постановление Правительства Российской Федерации от 25.11.2026 № 1576\n \"О внесении измене");
        // контекст через схлопнутые пробелы и перенос
        let span = find_span(NAME, "некоторые [акты] Правительства").unwrap();
        assert_eq!(cut(&span), "акты");
        // пустое отличие - место вставки
        let span = find_span(NAME, "в некоторые[] акты").unwrap();
        assert_eq!(span.start, span.end);
        assert_eq!(find_span(NAME, "чего-то [нет] здесь"), None);
        assert_eq!(find_span(NAME, "без скобок"), None);
    }

    #[test]
    fn server_span_wins()
    {
        let d = TitleDifference::new(shared::TitleDifference { card: "x[y]z".to_owned(), page: String::new(), card_span: Some([3, 4]), page_rects: vec![[0.1, 0.2, 0.3, 0.4]] }, NAME);
        assert_eq!(d.card_span, Some(CardSpan { start: 3, end: 4 }));
        assert_eq!(d.page_rects, [PageRect { left: 0.1, top: 0.2, right: 0.3, bottom: 0.4 }]);
    }
}
