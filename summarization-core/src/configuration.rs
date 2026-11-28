use serde::{Deserialize, Serialize};
pub use ai_core::AiConfiguration;

/// Настройки суммаризации: секции `[ai]`, `[processing]` и `[storage]` файла config.toml
#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct CoreConfiguration
{
    pub ai: AiConfiguration,
    #[serde(default)]
    pub processing: ProcessingConfiguration,
    #[serde(default)]
    pub storage: StorageConfiguration,
}

/// `[processing]` - расписание и ограничения обработки
#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(default)]
pub struct ProcessingConfiguration
{
    /// период проверки новых документов, мин
    pub check_period_min: u64,
    /// сколько дней назад проверять при старте
    pub retro_days: u64,
    /// документы с большим количеством страниц не обрабатываются
    pub max_pages: usize,
    /// сколько раз пытаться обработать документ, завершающийся ошибкой
    pub max_attempts: usize,
}

/// `[storage]` - база данных
#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(default)]
pub struct StorageConfiguration
{
    /// путь к файлу базы SQLite, относительный - от рабочей директории
    pub database: String,
    /// сколько дней хранить распознанный текст страниц
    pub page_cache_days: u32,
}

impl Default for ProcessingConfiguration
{
    fn default() -> Self
    {
        Self
        {
            check_period_min: 30,
            retro_days: 5,
            max_pages: 300,
            max_attempts: 3,
        }
    }
}
impl Default for StorageConfiguration
{
    fn default() -> Self
    {
        Self
        {
            database: "law_summaries.sq3".to_owned(),
            page_cache_days: 30,
        }
    }
}

impl CoreConfiguration
{
    /// Конфигурация с умолчаниями, модель задается явно
    pub fn new(model: &str) -> Self
    {
        Self
        {
            ai: AiConfiguration::new(model),
            processing: ProcessingConfiguration::default(),
            storage: StorageConfiguration::default(),
        }
    }

    /// Проверка значений, которые нельзя выразить типами. Возвращает все найденные ошибки сразу
    pub fn validate(&self) -> Vec<String>
    {
        let mut errors = Vec::new();
        self.ai.validate(&mut errors);
        let mut check = |ok: bool, message: &str| if !ok { errors.push(message.to_owned()) };
        check(self.processing.check_period_min > 0, "processing.check_period_min должен быть больше 0");
        check(self.processing.max_pages > 0, "processing.max_pages должен быть больше 0");
        check(self.processing.max_attempts > 0, "processing.max_attempts должен быть больше 0");
        check(!self.storage.database.trim().is_empty(), "storage.database не задан");
        errors
    }
}

/// Конфигурация для тестов, которые ходят в llama: модель qwen3.6
#[cfg(test)]
pub fn test_configuration() -> CoreConfiguration
{
    CoreConfiguration::new("qwen3.6")
}

#[cfg(test)]
mod tests
{
    use super::*;
    use figment::{Figment, providers::{Format, Toml}};

    fn parse(toml: &str) -> Result<CoreConfiguration, figment::Error>
    {
        Figment::new().merge(Toml::string(toml)).extract()
    }

    #[test]
    fn defaults_and_required_fields()
    {
        let config = parse("[ai]\nmodel = \"qwen\"").unwrap();
        assert_eq!(config.processing.check_period_min, 30);
        assert_eq!(config.storage.database, "law_summaries.sq3");
        assert!(config.validate().is_empty());
        // модель обязательна
        assert!(parse("[ai]\nurl = \"http://127.0.0.1:8080\"").is_err());
    }

    #[test]
    fn validation_errors()
    {
        let config = parse(r#"
            [ai]
            model = ""
            url = "10.0.0.2:8080"
            [processing]
            check_period_min = 0
        "#).unwrap();
        let errors = config.validate();
        assert_eq!(errors.len(), 3, "{errors:?}");
    }
}
