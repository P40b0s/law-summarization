use serde::{Deserialize, Serialize};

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

impl PublicationConfiguration
{
    /// Конфигурация с адресами портала по умолчанию
    pub fn new(signatories: Vec<SignatoryFilter>) -> Self
    {
        Self
        {
            api_url: publication_api_url(),
            base_url: publication_base_url(),
            signatories,
        }
    }

    /// Проверка значений, которые нельзя выразить типами, ошибки добавляются в `errors`
    pub fn validate(&self, errors: &mut Vec<String>)
    {
        let mut check = |ok: bool, message: &str| if !ok { errors.push(message.to_owned()) };
        check(!self.signatories.is_empty(), "publication.signatories пуст - нечего обрабатывать");
        check(self.signatories.iter().all(|s| !s.id().trim().is_empty()), "publication.signatories: пустой id подписанта");
    }
}

fn publication_api_url() -> String
{
    "http://publication.pravo.gov.ru/api/".to_owned()
}
fn publication_base_url() -> String
{
    "http://publication.pravo.gov.ru/".to_owned()
}

/// Конфигурация для тестов, которые ходят на портал: Правительство РФ
pub fn test_configuration() -> PublicationConfiguration
{
    PublicationConfiguration::new(vec![SignatoryFilter::All("8005d8c9-4b6d-48d3-861a-2a37e69fccb3".to_owned())])
}

#[cfg(test)]
mod tests
{
    use super::*;
    use figment::{Figment, providers::{Format, Toml}};

    #[test]
    fn signatories_with_and_without_types()
    {
        let config: PublicationConfiguration = Figment::new().merge(Toml::string(r#"
            signatories = [
                "225698f1-cfbc-4e42-9caa-32f9f7403211",
                { id = "8005d8c9-4b6d-48d3-861a-2a37e69fccb3", document_types = ["fd5a8766-f6fd-4ac2-8fd9-66f414d314ac"] },
            ]
        "#)).extract().unwrap();
        let signatories = config.signatories;
        assert_eq!(signatories.len(), 2);
        assert_eq!(signatories[0].id(), "225698f1-cfbc-4e42-9caa-32f9f7403211");
        assert!(signatories[0].accepts("любой вид"));
        assert_eq!(signatories[1].id(), "8005d8c9-4b6d-48d3-861a-2a37e69fccb3");
        assert!(signatories[1].accepts("fd5a8766-f6fd-4ac2-8fd9-66f414d314ac"));
        assert!(!signatories[1].accepts("7ff5b3b5-3757-44f1-bb76-3766cabe3593"));
    }

    #[test]
    fn empty_signatories_is_error()
    {
        let mut errors = Vec::new();
        PublicationConfiguration::new(vec![]).validate(&mut errors);
        assert_eq!(errors.len(), 1);
    }
}
