use std::{path::{Path, PathBuf}, sync::Arc};
use anyhow::Context;
use tracing::info;
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct CoreConfiguration
{
    #[serde(default = "ai_service_url")]
    pub ai_service_url: String,
    #[serde(default = "document_types")]
    pub document_types: Vec<String>,
    #[serde(default = "document_signatories")]
    pub document_signatories: Vec<String>,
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

pub fn document_types() -> Vec<String>
{
    vec![
            "e0c56da5-17f1-40ac-a10f-8a9a1cee0c4e".to_string(),
            "93273da3-3133-4acf-96c2-4adc1ae70e19".to_string(),
            "82a8bf1c-3bc7-47ed-827f-7affd43a7f27".to_string(),
            "0790e34b-784b-4372-884e-3282622a24bd".to_string(),
            "fd5a8766-f6fd-4ac2-8fd9-66f414d314ac".to_string(),
            "7ff5b3b5-3757-44f1-bb76-3766cabe3593".to_string(),


        ]
}
pub fn document_signatories() -> Vec<String>
{
    vec![
            //"Президент Российской Федерации"
            "225698f1-cfbc-4e42-9caa-32f9f7403211".to_string(),
            //"Верховный Главнокомандующий Вооруженными силами Российской Федерации"
            "1049e10d-0133-4ef6-95ae-a487c0e7f653".to_string(),
            //"Совет Федерации Федерального Собрания Российской Федерации"
            "730e580c-c6ad-4aca-be1a-b49f7e4694fe".to_string(),
            //"Государственная Дума Федерального Собрания Российской Федерации"
            "1e57a3e5-9122-41e5-b3cf-0ab68ed3601a".to_string(),
            //"Правительство Российской Федерации"
            "8005d8c9-4b6d-48d3-861a-2a37e69fccb3".to_string(),
            //"Конституционный Суд Российской Федерации"
            "72b9c96e-9091-4b4e-b5eb-113a8432d2cd".to_string(),
            //"Российская Федерация"
            "8fc90ffa-4caa-45ac-a2b2-41fc5df98dc5".to_string(),
        ]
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
            document_types: document_types(),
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