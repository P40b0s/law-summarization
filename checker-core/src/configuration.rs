use chrono::NaiveTime;
use serde::{Deserialize, Serialize};
/// подбираемые параметры проверок общие с клиентом (меняются через API без перезапуска)
pub use shared::{BlankPageSettings as BlankPageConfiguration, CheckerSettings, PagesSettings as PagesConfiguration, TitleSettings as TitleConfiguration};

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
    /// сколько страниц одного документа отрисовывается одновременно при поиске пустых (CPU)
    pub pages_parallel: usize,
    /// PDF документа больше (МБ) не скачивается: обе проверки документа - `error`
    pub max_pdf_mb: u32,
    pub blank_page: BlankPageConfiguration,
    pub title: TitleConfiguration,
    pub pages: PagesConfiguration,
    /// подписанты, документы которых проверяются (как `publication.signatories`), пусто - все документы дня
    pub signatories: Vec<publication_core::SignatoryFilter>,
    /// инверсия `signatories`: документы перечисленных подписантов (видов) не проверяются, остальные - да
    pub signatories_exclude: bool,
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
            pages_parallel: 4,
            max_pdf_mb: 200,
            blank_page: BlankPageConfiguration::default(),
            title: TitleConfiguration::default(),
            pages: PagesConfiguration::default(),
            signatories: Vec::new(),
            signatories_exclude: false,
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
        check(self.pages_parallel > 0, "checker.pages_parallel должен быть больше 0");
        self.settings().validate(errors);
        if self.signatories.iter().any(|s| s.id().trim().is_empty())
        {
            errors.push("checker.signatories: пустой id подписанта".to_owned());
        }
    }

    /// Подходит ли документ под фильтр подписантов (пустой фильтр - все документы). При `signatories_exclude`
    /// подходят документы, которых нет в списке
    pub fn accepts(&self, signatory_id: &str, document_type_id: &str) -> bool
    {
        self.signatories.is_empty()
            || self.signatories.iter().any(|s| s.id() == signatory_id && s.accepts(document_type_id)) != self.signatories_exclude
    }

    /// Подбираемые параметры проверок
    pub fn settings(&self) -> CheckerSettings
    {
        CheckerSettings { max_pdf_mb: self.max_pdf_mb, blank_page: self.blank_page, title: self.title.clone(), pages: self.pages }
    }

    /// Заменяет подбираемые параметры, остальное (расписание, сроки хранения) не меняется
    pub fn with_settings(&self, settings: &CheckerSettings) -> Self
    {
        Self { max_pdf_mb: settings.max_pdf_mb, blank_page: settings.blank_page, title: settings.title.clone(), pages: settings.pages, ..self.clone() }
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
        assert_eq!(config.checker.blank_page.ink_threshold, 140);
        assert_eq!(config.checker.retro_days, 5);
        let mut errors = Vec::new();
        config.checker.validate(&mut errors);
        assert!(errors.is_empty(), "{errors:?}");
    }
}
