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
        /// число страниц PDF против карточки, повернутые страницы
        Pages => "pages",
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
        /// бледные страницы (текст серый, почти без темных пикселей): плохое качество скана, распознавание
        /// и проверка пустых страниц на таких ненадежны. Нет в старых отчетах
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        pale_pages: Vec<u32>,
    },
    Title
    {
        /// похожесть наименования на ближайший фрагмент первой страницы 0..1
        title_similarity: f32,
        /// отличающиеся фрагменты (только у похожих наименований: в диапазоне `warning_similarity` и выше,
        /// в зоне наименования - от `model_from_similarity`)
        differences: Vec<TitleDifference>,
        /// второе мнение модели по изображению страницы (для `warning` и совпадений в зоне наименования
        /// от `model_from_similarity`, если включено)
        #[serde(default, skip_serializing_if = "Option::is_none")]
        model: Option<TitleModelVerdict>,
        /// второе мнение модели запрашивалось, но не получено (ошибка запроса или ответ не разобран)
        #[serde(default, skip_serializing_if = "Option::is_none")]
        model_error: Option<String>,
    },
    Pages
    {
        /// страниц по карточке (`pagesCount`) и в PDF документа
        card_pages: u32,
        pdf_pages: u32,
        /// страницы, текст которых повернут относительно листа (скан положен боком или вверх ногами).
        /// Пусто и при выключенной проверке поворота
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        rotated_pages: Vec<u32>,
        /// страницы, поворот которых определить не удалось
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        error_pages: Vec<u32>,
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
    /// где отличие в `complex_name` карточки: `[начало, конец)` в единицах UTF-16 (как строки клиента),
    /// пустой диапазон - на странице лишние символы в этом месте. Нет у отличий из ответа модели и в старых отчетах
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub card_span: Option<[u32; 2]>,
    /// где отличие на изображении страницы: рамки `[левый, верхний, правый, нижний]` в долях страницы (0..1),
    /// по строке на рамку. Пусто - рамок нет (страница распознана моделью, отличие из ответа модели, старый отчет)
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub page_rects: Vec<[f32; 4]>,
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
    /// страниц во всех найденных документах (0 - отчет старой версии)
    #[serde(default)]
    pub pages: u64,
    /// страниц в проверенных документах
    #[serde(default)]
    pub pages_processed: u64,
    /// из `problems` - сверено оператором (документ проверен, ошибкой не является)
    #[serde(default)]
    pub verified: u32,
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
    /// когда оператор отметил документ «сверено» (проверен, ошибкой не является); отметка общая для
    /// всех отчетов с документом и переживает повторную проверку
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verified_at: Option<Date>,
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

/// Продолжение прерванного или отмененного отчета с места остановки (проверенные документы пропускаются).
/// Ход - событиями [`SseMessage::CheckReportUpdate`](crate::SseMessage::CheckReportUpdate)
#[derive(Debug, Deserialize, Serialize)]
pub struct ResumeCheckRequest
{
    pub id: i64,
}

/// Удаление завершенного отчета вместе с результатами, всем клиентам приходит событие
/// [`SseMessage::CheckReportDeleted`](crate::SseMessage::CheckReportDeleted)
#[derive(Debug, Deserialize, Serialize)]
pub struct DeleteCheckReportRequest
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

/// Отметка оператора «сверено»: документ проверен, ошибкой не является (`verified = false` - снять).
/// Всем клиентам приходит событие [`SseMessage::DocumentVerified`](crate::SseMessage::DocumentVerified)
/// и `CheckReportUpdate` отчетов с документом (число сверенных)
#[derive(Debug, Deserialize, Serialize)]
pub struct VerifyDocumentRequest
{
    pub eo_number: String,
    pub verified: bool,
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

/// Статистика проверок за период `from`..=`to` по дате публикации документа. Документ считается один раз, по
/// последней проверке, сколько бы отчетов его ни содержали
#[derive(Debug, Deserialize, Serialize)]
pub struct CheckStatsRequest
{
    pub from: Date,
    pub to: Date,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct CheckStatsResponse
{
    /// по органу и виду документа, по убыванию доли ошибочных
    pub rows: Vec<CheckStatsRow>,
}

/// Документы органа одного вида за период. Ошибочный - хотя бы одна проверка `failed` или `warning` и документ не
/// отмечен «сверено». Не проверен - ошибок нет, но хотя бы одна проверка `error` (нет PDF и т.п.): в процент не входит
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct CheckStatsRow
{
    pub signatory_id: String,
    /// пусто - нет в справочнике портала
    pub signatory_name: String,
    pub document_type_id: String,
    pub document_type_name: String,
    pub documents: u32,
    pub problems: u32,
    pub unchecked: u32,
    /// ошибочных документов по видам проверок (документ с ошибками двух проверок - в обеих)
    pub kinds: Vec<CheckKindCount>,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct CheckKindCount
{
    pub check: CheckKind,
    pub problems: u32,
}

/// Подбираемые параметры проверок (`[checker]`): меняются через API без перезапуска и сохраняются в config.toml
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct CheckerSettings
{
    /// PDF документа больше (МБ) не скачивается: обе проверки документа - `error`
    pub max_pdf_mb: u32,
    pub blank_page: BlankPageSettings,
    pub title: TitleSettings,
    /// нет у старых клиентов - по умолчанию
    #[serde(default)]
    pub pages: PagesSettings,
}

/// `[checker.pages]` - страницы документа: число страниц PDF против карточки (всегда, без затрат) и поворот
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq)]
#[serde(default)]
pub struct PagesSettings
{
    /// поиск страниц с повернутым текстом: каждая страница распознается Tesseract в низком разрешении
    /// (дольше проверка, занимает пул распознавания суммаризации)
    pub rotation: bool,
}

impl Default for PagesSettings
{
    fn default() -> Self
    {
        Self { rotation: true }
    }
}

/// `[checker.blank_page]` - определение пустой страницы без ИИ, по доле темных пикселей
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq)]
#[serde(default)]
pub struct BlankPageSettings
{
    /// пиксель темнее (яркость 0-255) считается "чернилами". Портал сводит страницы к 16-цветной палитре
    /// с уровнями серого 128 и 192: бледный скан - текст серым 128, поэтому порог выше 128, но ниже 149
    pub ink_threshold: u8,
    /// страница пустая, если доля чернил меньше (0.0002 = 0.02% площади)
    pub min_ink_ratio: f32,
    /// поля страницы, которые не учитываются (номер страницы, следы сканирования по краям), % от размера
    pub margin_percent: u8,
    /// страница с одним номером (или другой мелкой отметкой) тоже пустая: все темные пиксели умещаются
    /// в рамку не больше этой ширины и высоты, % от размера страницы. 0 - правило отключено
    pub mark_max_width_percent: f32,
    pub mark_max_height_percent: f32,
    /// бледный скан - предупреждение «плохое качество скана». Страница бледная: текст есть (не пустая), но темнее
    /// `pale_threshold` среди него меньше `pale_dark_percent` %. У бледного скана текст серым 128 (темного 0-10%),
    /// у нормального 60-90% (серые только края букв), у таблиц тонким шрифтом 15-25% (сглаживание при 75 dpi)
    pub pale_enabled: bool,
    pub pale_threshold: u8,
    pub pale_dark_percent: f32,
    /// документ - плохого качества, если бледных страниц не меньше, % от всех: отдельные страницы тонким
    /// шрифтом в большом документе - не плохой скан
    pub pale_pages_percent: f32,
}

impl Default for BlankPageSettings
{
    fn default() -> Self
    {
        Self
        {
            ink_threshold: 140,
            min_ink_ratio: 0.0002,
            margin_percent: 5,
            mark_max_width_percent: 8.0,
            mark_max_height_percent: 3.0,
            pale_enabled: true,
            pale_threshold: 120,
            pale_dark_percent: 12.0,
            pale_pages_percent: 30.0,
        }
    }
}

/// `[checker.title]` - наименование из карточки против первой страницы (номер и дата не сравниваются).
/// Страница распознается моделью с низким приоритетом (ждет суммаризацию), результат идет в кэш страниц
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(default)]
pub struct TitleSettings
{
    pub enabled: bool,
    /// диапазон `[от, до)` похожести (0..1) наименования на самый похожий фрагмент первой страницы, в котором
    /// результат `warning` (с отличающимися фрагментами); не ниже верхней границы - `passed`,
    /// ниже нижней - `failed` (наименование на странице не найдено)
    pub warning_similarity: [f32; 2],
    /// для `warning` - второе мнение модели по изображению первой страницы: совпадает - `passed`,
    /// не совпадает - `failed`, ответ не получен - остается `warning`
    pub model_second_opinion: bool,
    /// ниже `warning_similarity[0]`, но не ниже этого - совпадение в зоне наименования (`preamble`, `operative`)
    /// тоже идет модели: Tesseract потерял строку наименования или в ней штамп. Совпадает - `passed`, иначе `failed`.
    /// Равно `warning_similarity[0]` - выключено
    pub model_from_similarity: f32,
    /// начало преамбулы: строка страницы, начинающаяся так (с учетом регистра), - конец зоны наименования.
    /// Наименование ищется только выше: ниже его повторяют пункт 1 и ссылки на другие акты
    pub preamble: Vec<String>,
    /// постановляющая часть: слово (без учета регистра, разрядки и переносов) - конец зоны наименования
    pub operative: Vec<String>,
    /// штампы в рамке рядом с наименованием вырезаются перед распознаванием первой страницы
    pub stamps: StampSettings,
    /// пыль скана (точки не больше стольких мм) убирается перед распознаванием первой страницы: на зашумленных
    /// сканах Tesseract читает ее как `. -. |` внутри строк. Точка и запятая текста ~0.5 мм. 0 - не убирается
    pub speck_mm: f32,
    /// уголки `┌ ┐` вокруг наименования убираются перед распознаванием первой страницы: Tesseract читает их
    /// как буквы внутри наименования
    pub erase_corners: bool,
}

impl Default for TitleSettings
{
    fn default() -> Self
    {
        let list = |items: &[&str]| items.iter().map(|&s| s.to_owned()).collect();
        Self
        {
            enabled: true,
            warning_similarity: [0.75, 0.9],
            model_second_opinion: true,
            model_from_similarity: 0.5,
            preamble: list(&["В соответствии", "В соответствие", "На основании", "В целях", "В связи", "Руководствуясь", "Во исполнение", "В рамках"]),
            operative: list(&["постановляет", "постановляю", "приказываю", "приказывает", "распоряжаюсь", "распоряжается"]),
            stamps: StampSettings::default(),
            speck_mm: 0.25,
            erase_corners: true,
        }
    }
}

/// `[checker.title.stamps]` - штамп в рамке (регистрация, «ЗАРЕГИСТРИРОВАНО») на первой странице: Tesseract
/// склеивает его строки со строками наименования. Рамка - связная область чернил, у которой почти все пиксели
/// по краям прямоугольника и заполнено не меньше `min_sides` сторон; закрашивается вместе с содержимым.
/// Только для сравнения наименования: текст страницы в кэше (для суммаризации) не меняется
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq)]
#[serde(default)]
pub struct StampSettings
{
    pub enabled: bool,
    /// рамка не меньше, % ширины и высоты страницы: штамп, а не подчеркивание или рамка буквы
    pub min_width_percent: f32,
    pub min_height_percent: f32,
    /// рамка не больше: рамка всей страницы или бланка - не штамп
    pub max_width_percent: f32,
    pub max_height_percent: f32,
    /// доля пикселей рамки у краев прямоугольника, %: у рамки почти все, у таблицы (внутренние линии) меньше
    pub edge_percent: f32,
    /// сторона считается есть, если заполнена не меньше, %
    pub side_fill_percent: f32,
    /// сколько сторон должно быть (3 - верх штампа бывает оборван)
    pub min_sides: u8,
    /// разрывы линии рамки до стольких мм закрываются: тонкая рамка на двухцветной странице - пунктир
    pub gap_mm: f32,
}

impl Default for StampSettings
{
    fn default() -> Self
    {
        Self
        {
            enabled: true,
            min_width_percent: 12.0,
            min_height_percent: 3.0,
            max_width_percent: 70.0,
            max_height_percent: 40.0,
            edge_percent: 90.0,
            side_fill_percent: 60.0,
            min_sides: 3,
            gap_mm: 0.17,
        }
    }
}

impl CheckerSettings
{
    /// Проверка значений, ошибки добавляются в `errors` (имена параметров как в config.toml)
    pub fn validate(&self, errors: &mut Vec<String>)
    {
        let mut check = |ok: bool, message: &str| if !ok { errors.push(message.to_owned()) };
        let blank = &self.blank_page;
        check(self.max_pdf_mb > 0, "checker.max_pdf_mb должен быть больше 0");
        check(blank.ink_threshold > 0, "checker.blank_page.ink_threshold должен быть больше 0");
        check((0.0..1.0).contains(&blank.min_ink_ratio), "checker.blank_page.min_ink_ratio должен быть от 0 до 1");
        check(blank.margin_percent < 50, "checker.blank_page.margin_percent должен быть меньше 50");
        check((0.0..=100.0).contains(&blank.mark_max_width_percent), "checker.blank_page.mark_max_width_percent должен быть от 0 до 100");
        check((0.0..=100.0).contains(&blank.mark_max_height_percent), "checker.blank_page.mark_max_height_percent должен быть от 0 до 100");
        check(blank.pale_threshold > 0 && blank.pale_threshold <= blank.ink_threshold,
            "checker.blank_page.pale_threshold должен быть больше 0 и не больше ink_threshold");
        check((0.0..=100.0).contains(&blank.pale_dark_percent), "checker.blank_page.pale_dark_percent должен быть от 0 до 100");
        check((0.0..=100.0).contains(&blank.pale_pages_percent), "checker.blank_page.pale_pages_percent должен быть от 0 до 100");
        let [from, to] = self.title.warning_similarity;
        check((0.0..=1.0).contains(&from) && (0.0..=1.0).contains(&to) && from <= to,
            "checker.title.warning_similarity должен быть [от, до], 0 <= от <= до <= 1");
        check((0.0..=from).contains(&self.title.model_from_similarity),
            "checker.title.model_from_similarity должен быть от 0 до нижней границы warning_similarity");
        check(self.title.preamble.iter().chain(&self.title.operative).all(|s| !s.trim().is_empty()),
            "checker.title.preamble и checker.title.operative не должны содержать пустых строк");
        let stamps = &self.title.stamps;
        let percent = |v: f32| (0.0..=100.0).contains(&v);
        check([stamps.min_width_percent, stamps.min_height_percent, stamps.max_width_percent, stamps.max_height_percent].into_iter().all(percent)
            && stamps.min_width_percent <= stamps.max_width_percent && stamps.min_height_percent <= stamps.max_height_percent,
            "checker.title.stamps: размеры рамки от 0 до 100%, минимум не больше максимума");
        check(percent(stamps.edge_percent) && percent(stamps.side_fill_percent), "checker.title.stamps: edge_percent и side_fill_percent от 0 до 100");
        check((1..=4).contains(&stamps.min_sides), "checker.title.stamps.min_sides должен быть от 1 до 4");
        check((0.0..=5.0).contains(&stamps.gap_mm), "checker.title.stamps.gap_mm должен быть от 0 до 5");
        check((0.0..=2.0).contains(&self.title.speck_mm), "checker.title.speck_mm должен быть от 0 до 2");
    }
}
