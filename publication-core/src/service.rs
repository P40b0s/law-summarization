use anyhow::Context;
use bytes::Bytes;
use publication_client::{PublicationApiClient, PublicationDocumentCard, ReqwestPublicationApiClient};
use utilites::Date;

use crate::configuration::PublicationConfiguration;

pub struct PublicationService<T: PublicationApiClient>
{
    client: T,
    configuration: PublicationConfiguration,
}
impl<T: PublicationApiClient> PublicationService<T>
{
    pub fn new(client: T, configuration: PublicationConfiguration) -> Self
    {
        Self
        {
            client,
            configuration
        }
    }
    pub fn configuration(&self) -> &PublicationConfiguration
    {
        &self.configuration
    }
}

impl PublicationService<ReqwestPublicationApiClient>
{
    pub fn create_reqwest_service(configuration: PublicationConfiguration) -> Self
    {
        let client = ReqwestPublicationApiClient::new(configuration.api_url.clone(), configuration.base_url.clone());
        PublicationService::new(client, configuration)
    }
}

impl<T: PublicationApiClient> PublicationService<T>
{

    pub async fn fetch_document(&self, eo_number: &str) -> anyhow::Result<PublicationDocumentCard>
    {
        let document = self.client.get_document_by_eo_number(eo_number).await?;
        Ok(document)
    }

    pub async fn get_png(&self, doc_id: &str, number: u32) -> anyhow::Result<Bytes>
    {
        self.client.get_image_by_id(doc_id, number).await
    }
    /// Документы подписантов из конфигурации, опубликованные в день `date`.
    /// Ошибка поиска по любому подписанту - ошибка: неполный список нельзя выдавать за полный
    pub async fn search_documents(&self, date: &Date) -> anyhow::Result<Vec<PublicationDocumentCard>>
    {
        let mut documents: Vec<PublicationDocumentCard> = Vec::new();
        for signatory in &self.configuration.signatories
        {
            let docs = self.client.search_documents(date, Some(signatory.id()), None).await
                .with_context(|| format!("Не удалось получить документы за {} подписанта {}", date, signatory.id()))?;
            for doc in docs
            {
                // фильтр по видам документов подписанта, один документ может найтись у нескольких подписантов
                if signatory.accepts(&doc.document_type_id) && !documents.iter().any(|d| d.eo_number == doc.eo_number)
                {
                    documents.push(doc);
                }
            }
        }
        Ok(documents)
    }

    /// Все документы, опубликованные в день `date`, без фильтра подписантов (включая региональные)
    pub async fn search_all_documents(&self, date: &Date) -> anyhow::Result<Vec<PublicationDocumentCard>>
    {
        self.client.search_documents(date, None, None).await
            .with_context(|| format!("Не удалось получить документы за {}", date))
    }
}


#[cfg(test)]
mod tests
{
    use super::*;
    use crate::test_configuration;
    use tracing::info;

    fn service() -> PublicationService<ReqwestPublicationApiClient>
    {
        let _ = tracing_subscriber::fmt().try_init();
        PublicationService::new(ReqwestPublicationApiClient::default(), test_configuration())
    }

    #[tokio::test]
    #[ignore = "ходит на pravo.gov.ru, запуск: cargo test -- --ignored"]
    async fn test_fetch_document() 
    {
        let service = service();
        let date = Date::parse("22-05-2026").unwrap();
        let result = service.search_documents(&date).await.unwrap();
        info!("Fetched {} documents for date {}", result.len(), date);
    }

    #[tokio::test]
    #[ignore = "ходит на pravo.gov.ru, запуск: cargo test -- --ignored"]
    async fn test_get_png() 
    {
        let service = service();
        let date = Date::parse("22-05-2026").unwrap();
        let result = service.search_documents(&date).await.unwrap();
        info!("Fetched {} documents for date {}", result.len(), date);
        if let Some(doc) = result.first() 
        {
            for page in 1..=doc.pages_count
            {
                let png = service.get_png(&doc.id, page).await.unwrap();
                std::fs::write(format!("document_{}_page_{}.png", doc.id, page), &png).unwrap();
                info!("Fetched PNG for document {} page {}: {} bytes", doc.id, page, png.len());
            }
        }
    }
}
