use std::{path::{Path, PathBuf}, sync::Arc};
use anyhow::Context;
use tracing::info;
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct CoreConfiguration
{
    #[serde(default = "ai_service_url")]
    pub ai_service_url: String,
    /// подписанты, документы которых обрабатываются (и при необходимости виды документов у каждого)
    #[serde(default = "document_signatories")]
    pub document_signatories: Vec<SignatoryFilter>,
    #[serde(default = "check_period_min")]
    pub check_period_min: usize,
    #[serde(default = "retro_days_period")]
    pub retro_days_period: usize,
    #[serde(default = "publication_api_url")]
    pub publication_api_url: String,
    #[serde(default = "publication_base_url")]
    pub publication_base_url: String,
    //максимальное количество страниц в документе которые будет обрабатывать сервис
    #[serde(default = "max_pages_count")]
    pub max_pages_count: usize,
    //максимальное время ожидания ответа от llama на один запрос (сек)
    #[serde(default = "ai_request_timeout_sec")]
    pub ai_request_timeout_sec: u64,
    //сколько раз пытаться обработать документ, завершающийся ошибкой
    #[serde(default = "max_attempts")]
    pub max_attempts: usize,
    //максимальный размер фрагмента текста документа (в токенах), который отправляется в модель одним запросом,
    //документы больше этого размера пересказываются по частям, ограничивается еще и контекстом llama
    #[serde(default = "summary_fragment_tokens")]
    pub summary_fragment_tokens: usize,
    //сколько дней хранить распознанный текст страниц
    #[serde(default = "page_cache_days")]
    pub page_cache_days: u32,
    //штраф за повторы при составлении краткого содержания, если не задан - используется настройка llama-server
    #[serde(default)]
    pub summary_repeat_penalty: Option<f32>,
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

pub fn document_signatories() -> Vec<SignatoryFilter>
{
    [
            //"Президент Российской Федерации"
            "225698f1-cfbc-4e42-9caa-32f9f7403211",
            //"Верховный Главнокомандующий Вооруженными силами Российской Федерации"
            "1049e10d-0133-4ef6-95ae-a487c0e7f653",
            //"Совет Федерации Федерального Собрания Российской Федерации"
            "730e580c-c6ad-4aca-be1a-b49f7e4694fe",
            //"Государственная Дума Федерального Собрания Российской Федерации"
            "1e57a3e5-9122-41e5-b3cf-0ab68ed3601a",
            //"Правительство Российской Федерации"
            "8005d8c9-4b6d-48d3-861a-2a37e69fccb3",
            //"Конституционный Суд Российской Федерации"
            "72b9c96e-9091-4b4e-b5eb-113a8432d2cd",
            //"Российская Федерация"
            "8fc90ffa-4caa-45ac-a2b2-41fc5df98dc5",
        ].into_iter().map(|id| SignatoryFilter::All(id.to_owned())).collect()
}
pub fn check_period_min() -> usize
{
    5
}
pub fn max_pages_count() -> usize
{
    300
}
pub fn ai_request_timeout_sec() -> u64
{
    600
}
pub fn max_attempts() -> usize
{
    3
}
pub fn summary_fragment_tokens() -> usize
{
    100_000
}
pub fn page_cache_days() -> u32
{
    30
}
pub fn retro_days_period() -> usize
{
    5
}
pub fn ai_service_url() -> String
{
    "http://10.0.0.2:8080".to_string()
}

pub fn publication_api_url() -> String
{
    "http://publication.pravo.gov.ru/api/".to_owned()
}
pub fn publication_base_url() -> String
{
    "http://publication.pravo.gov.ru/".to_owned()
}


impl Default for CoreConfiguration
{
    fn default() -> Self 
    {
        Self 
        {
            ai_service_url: ai_service_url(),
            document_signatories: document_signatories(),
            check_period_min: check_period_min(),
            retro_days_period: retro_days_period(),
            publication_api_url: publication_api_url(),
            publication_base_url: publication_base_url(),
            max_pages_count: max_pages_count(),
            ai_request_timeout_sec: ai_request_timeout_sec(),
            max_attempts: max_attempts(),
            summary_fragment_tokens: summary_fragment_tokens(),
            page_cache_days: page_cache_days(),
            summary_repeat_penalty: None,
        }
    }
}
#[cfg(test)]
mod tests
{
    use super::*;

    #[derive(Deserialize)]
    struct Wrapper
    {
        core_configuration: CoreConfiguration,
    }

    #[test]
    fn signatories_with_and_without_types()
    {
        let toml = r#"
            [core_configuration]
            document_signatories = [
                "225698f1-cfbc-4e42-9caa-32f9f7403211",
                { id = "8005d8c9-4b6d-48d3-861a-2a37e69fccb3", document_types = ["fd5a8766-f6fd-4ac2-8fd9-66f414d314ac"] },
            ]
        "#;
        let config: Wrapper = { use figment::providers::Format; figment::Figment::new().merge(figment::providers::Toml::string(toml)) }.extract().unwrap();
        let signatories = config.core_configuration.document_signatories;
        assert_eq!(signatories.len(), 2);
        assert_eq!(signatories[0].id(), "225698f1-cfbc-4e42-9caa-32f9f7403211");
        assert!(signatories[0].accepts("любой вид"));
        assert_eq!(signatories[1].id(), "8005d8c9-4b6d-48d3-861a-2a37e69fccb3");
        assert!(signatories[1].accepts("fd5a8766-f6fd-4ac2-8fd9-66f414d314ac"));
        assert!(!signatories[1].accepts("7ff5b3b5-3757-44f1-bb76-3766cabe3593"));
    }
}
