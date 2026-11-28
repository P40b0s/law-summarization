use chrono::NaiveTime;
use serde::{Deserialize, Serialize};

/// `[checker]` - проверки документов
#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(default)]
pub struct CheckerConfiguration
{
    /// проверка по расписанию: ретро проверка при старте и ночная
    pub scheduled: bool,
    /// за сколько прошедших дней проверяются документы, если за день еще нет отчета (при старте и каждую ночь)
    pub retro_days: u64,
    /// время ночной проверки (местное), проверяется прошедший день
    pub run_at: NaiveTime,
    /// сколько дней хранить отчеты
    pub report_days: u32,
    /// максимальный период ручной проверки, дней
    pub max_period_days: u32,
    /// сколько страниц одного документа скачивается одновременно
    pub download_parallel: usize,
    /// у документов длиннее пустые страницы не ищутся (`skipped`), наименование проверяется
    pub max_pages: u32,
    pub blank_page: BlankPageConfiguration,
    pub title: TitleConfiguration,
}

/// `[checker.title]` - наименование из карточки против первой страницы (номер и дата не сравниваются).
/// Страница распознается моделью с низким приоритетом (ждет суммаризацию), результат идет в кэш страниц
#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(default)]
pub struct TitleConfiguration
{
    pub enabled: bool,
    /// диапазон `[от, до)` похожести (0..1) наименования на самый похожий фрагмент первой страницы, в котором
    /// результат `warning` (с отличающимися фрагментами); не ниже верхней границы - `passed`,
    /// ниже нижней - `failed` (наименование на странице не найдено)
    pub warning_similarity: [f32; 2],
    /// для `warning` - второе мнение модели по изображению первой страницы: совпадает - `passed`,
    /// не совпадает - `failed`, ответ не получен - остается `warning`
    pub model_second_opinion: bool,
}

impl Default for TitleConfiguration
{
    fn default() -> Self
    {
        Self { enabled: true, warning_similarity: [0.75, 0.9], model_second_opinion: true }
    }
}

/// `[checker.blank_page]` - определение пустой страницы без ИИ, по доле темных пикселей
#[derive(Serialize, Deserialize, Debug, Clone, Copy)]
#[serde(default)]
pub struct BlankPageConfiguration
{
    /// пиксель темнее (яркость 0-255) считается "чернилами"
    pub ink_threshold: u8,
    /// страница пустая, если доля чернил меньше (0.0002 = 0.02% площади)
    pub min_ink_ratio: f32,
    /// поля страницы, которые не учитываются (номер страницы, следы сканирования по краям), % от размера
    pub margin_percent: u8,
    /// страница с одним номером (или другой мелкой отметкой) тоже пустая: все темные пиксели умещаются
    /// в рамку не больше этой ширины и высоты, % от размера страницы. 0 - правило отключено
    pub mark_max_width_percent: f32,
    pub mark_max_height_percent: f32,
}

impl Default for CheckerConfiguration
{
    fn default() -> Self
    {
        Self
        {
            scheduled: true,
            retro_days: 5,
            run_at: NaiveTime::from_hms_opt(2, 0, 0).expect("корректное время"),
            report_days: 60,
            max_period_days: 31,
            download_parallel: 4,
            max_pages: 1000,
            blank_page: BlankPageConfiguration::default(),
            title: TitleConfiguration::default(),
        }
    }
}

impl Default for BlankPageConfiguration
{
    fn default() -> Self
    {
        Self
        {
            ink_threshold: 128,
            min_ink_ratio: 0.0002,
            margin_percent: 5,
            mark_max_width_percent: 8.0,
            mark_max_height_percent: 3.0,
        }
    }
}

impl CheckerConfiguration
{
    /// Проверка значений, которые нельзя выразить типами, ошибки добавляются в `errors`
    pub fn validate(&self, errors: &mut Vec<String>)
    {
        let mut check = |ok: bool, message: &str| if !ok { errors.push(message.to_owned()) };
        check(self.retro_days > 0, "checker.retro_days должен быть больше 0");
        check(self.report_days > 0, "checker.report_days должен быть больше 0");
        check(self.max_period_days > 0, "checker.max_period_days должен быть больше 0");
        check(self.download_parallel > 0, "checker.download_parallel должен быть больше 0");
        check(self.max_pages > 0, "checker.max_pages должен быть больше 0");
        check(self.blank_page.ink_threshold > 0, "checker.blank_page.ink_threshold должен быть больше 0");
        check((0.0..1.0).contains(&self.blank_page.min_ink_ratio), "checker.blank_page.min_ink_ratio должен быть от 0 до 1");
        check(self.blank_page.margin_percent < 50, "checker.blank_page.margin_percent должен быть меньше 50");
        check((0.0..=100.0).contains(&self.blank_page.mark_max_width_percent), "checker.blank_page.mark_max_width_percent должен быть от 0 до 100");
        let [from, to] = self.title.warning_similarity;
        check((0.0..=1.0).contains(&from) && (0.0..=1.0).contains(&to) && from <= to,
            "checker.title.warning_similarity должен быть [от, до], 0 <= от <= до <= 1");
        check((0.0..=100.0).contains(&self.blank_page.mark_max_height_percent), "checker.blank_page.mark_max_height_percent должен быть от 0 до 100");
    }
}

#[cfg(test)]
mod tests
{
    use super::*;

    #[derive(Deserialize)]
    struct Config
    {
        checker: CheckerConfiguration,
    }

    #[test]
    fn parses_time_without_seconds()
    {
        let config: Config = serde_json::from_str(r#"{"checker": {"run_at": "03:30", "blank_page": {"min_ink_ratio": 0.001}}}"#).unwrap();
        assert_eq!(config.checker.run_at, NaiveTime::from_hms_opt(3, 30, 0).unwrap());
        assert_eq!(config.checker.blank_page.min_ink_ratio, 0.001);
        assert_eq!(config.checker.blank_page.ink_threshold, 128);
        assert_eq!(config.checker.retro_days, 5);
        let mut errors = Vec::new();
        config.checker.validate(&mut errors);
        assert!(errors.is_empty(), "{errors:?}");
    }
}
