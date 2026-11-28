use serde::{Deserialize, Serialize};

/// Настройки ядра: секции `[ai]`, `[publication]`, `[processing]` и `[storage]` файла config.toml
#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct CoreConfiguration
{
    pub ai: AiConfiguration,
    pub publication: PublicationConfiguration,
    #[serde(default)]
    pub processing: ProcessingConfiguration,
    #[serde(default)]
    pub storage: StorageConfiguration,
}

/// `[ai]` - llama-server
#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct AiConfiguration
{
    /// адрес llama-server
    #[serde(default = "ai_url")]
    pub url: String,
    /// имя модели в запросах к llama-server
    pub model: String,
    /// таймаут одного запроса к модели, сек
    #[serde(default = "request_timeout_sec")]
    pub request_timeout_sec: u64,
    /// максимальный размер фрагмента текста в токенах, который отправляется в модель одним запросом,
    /// документы больше пересказываются по частям, ограничивается еще и контекстом llama
    #[serde(default = "fragment_tokens")]
    pub fragment_tokens: usize,
    /// штраф за повторы при составлении краткого содержания, если не задан - используется настройка llama-server
    #[serde(default)]
    pub summary_repeat_penalty: Option<f32>,
}

/// `[publication]` - портал publication.pravo.gov.ru
#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct PublicationConfiguration
{
    #[serde(default = "publication_api_url")]
    pub api_url: String,
    #[serde(default = "publication_base_url")]
    pub base_url: String,
    /// подписанты, документы которых обрабатываются (и при необходимости виды документов у каждого)
    pub signatories: Vec<SignatoryFilter>,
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

/// Подписант, документы которого обрабатываются.
/// В конфиге - просто id (все виды документов подписанта) или таблица с id и списком видов:
/// `"8005d8c9-..."` или `{ id = "8005d8c9-...", document_types = ["fd5a8766-..."] }`
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(untagged)]
pub enum SignatoryFilter
{
    All(String),
    Types
    {
        id: String,
        /// пустой список - все виды документов
        #[serde(default)]
        document_types: Vec<String>,
    },
}
impl SignatoryFilter
{
    pub fn id(&self) -> &str
    {
        match self
        {
            Self::All(id) | Self::Types { id, .. } => id,
        }
    }
    /// Подходит ли вид документа под фильтр подписанта
    pub fn accepts(&self, document_type_id: &str) -> bool
    {
        match self
        {
            Self::All(_) => true,
            Self::Types { document_types, .. } => document_types.is_empty() || document_types.iter().any(|t| t == document_type_id),
        }
    }
}

fn ai_url() -> String
{
    "http://127.0.0.1:8080".to_owned()
}
fn request_timeout_sec() -> u64
{
    600
}
fn fragment_tokens() -> usize
{
    100_000
}
fn publication_api_url() -> String
{
    "http://publication.pravo.gov.ru/api/".to_owned()
}
fn publication_base_url() -> String
{
    "http://publication.pravo.gov.ru/".to_owned()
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
    /// Конфигурация с умолчаниями, модель и подписанты задаются явно
    pub fn new(model: &str, signatories: Vec<SignatoryFilter>) -> Self
    {
        Self
        {
            ai: AiConfiguration
            {
                url: ai_url(),
                model: model.to_owned(),
                request_timeout_sec: request_timeout_sec(),
                fragment_tokens: fragment_tokens(),
                summary_repeat_penalty: None,
            },
            publication: PublicationConfiguration
            {
                api_url: publication_api_url(),
                base_url: publication_base_url(),
                signatories,
            },
            processing: ProcessingConfiguration::default(),
            storage: StorageConfiguration::default(),
        }
    }

    /// Проверка значений, которые нельзя выразить типами. Возвращает все найденные ошибки сразу
    pub fn validate(&self) -> Vec<String>
    {
        let mut errors = Vec::new();
        let mut check = |ok: bool, message: &str| if !ok { errors.push(message.to_owned()) };
        check(self.ai.url.starts_with("http://") || self.ai.url.starts_with("https://"), "ai.url должен начинаться с http:// или https://");
        check(!self.ai.model.trim().is_empty(), "ai.model не задан");
        check(self.ai.request_timeout_sec > 0, "ai.request_timeout_sec должен быть больше 0");
        check(self.ai.fragment_tokens > 0, "ai.fragment_tokens должен быть больше 0");
        check(self.ai.summary_repeat_penalty.is_none_or(|p| p > 0.0), "ai.summary_repeat_penalty должен быть больше 0");
        check(!self.publication.signatories.is_empty(), "publication.signatories пуст - нечего обрабатывать");
        check(self.publication.signatories.iter().all(|s| !s.id().trim().is_empty()), "publication.signatories: пустой id подписанта");
        check(self.processing.check_period_min > 0, "processing.check_period_min должен быть больше 0");
        check(self.processing.max_pages > 0, "processing.max_pages должен быть больше 0");
        check(self.processing.max_attempts > 0, "processing.max_attempts должен быть больше 0");
        check(!self.storage.database.trim().is_empty(), "storage.database не задан");
        errors
    }
}

/// Конфигурация для тестов, которые ходят на портал и в llama: Правительство РФ, модель qwen3.6
#[cfg(test)]
pub fn test_configuration() -> CoreConfiguration
{
    CoreConfiguration::new("qwen3.6", vec![SignatoryFilter::All("8005d8c9-4b6d-48d3-861a-2a37e69fccb3".to_owned())])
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
    fn signatories_with_and_without_types()
    {
        let config = parse(r#"
            [ai]
            model = "qwen"
            [publication]
            signatories = [
                "225698f1-cfbc-4e42-9caa-32f9f7403211",
                { id = "8005d8c9-4b6d-48d3-861a-2a37e69fccb3", document_types = ["fd5a8766-f6fd-4ac2-8fd9-66f414d314ac"] },
            ]
        "#).unwrap();
        let signatories = config.publication.signatories;
        assert_eq!(signatories.len(), 2);
        assert_eq!(signatories[0].id(), "225698f1-cfbc-4e42-9caa-32f9f7403211");
        assert!(signatories[0].accepts("любой вид"));
        assert_eq!(signatories[1].id(), "8005d8c9-4b6d-48d3-861a-2a37e69fccb3");
        assert!(signatories[1].accepts("fd5a8766-f6fd-4ac2-8fd9-66f414d314ac"));
        assert!(!signatories[1].accepts("7ff5b3b5-3757-44f1-bb76-3766cabe3593"));
    }

    #[test]
    fn defaults_and_required_fields()
    {
        let config = parse("[ai]\nmodel = \"qwen\"\n[publication]\nsignatories = [\"x\"]").unwrap();
        assert_eq!(config.processing.check_period_min, 30);
        assert_eq!(config.storage.database, "law_summaries.sq3");
        assert!(config.validate().is_empty());
        // модель и подписанты обязательны
        assert!(parse("[publication]\nsignatories = [\"x\"]").is_err());
        assert!(parse("[ai]\nmodel = \"qwen\"").is_err());
    }

    #[test]
    fn validation_errors()
    {
        let config = parse(r#"
            [ai]
            model = ""
            url = "10.0.0.2:8080"
            [publication]
            signatories = []
            [processing]
            check_period_min = 0
        "#).unwrap();
        let errors = config.validate();
        assert_eq!(errors.len(), 4, "{errors:?}");
    }
}
