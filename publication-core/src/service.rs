use std::{sync::Arc, time::{Duration, Instant}};

use anyhow::Context;
use arc_swap::ArcSwap;
use bytes::Bytes;
use publication_client::{DocumentType, PublicationApiClient, PublicationDocumentCard, ReqwestPublicationApiClient, SignatoryAuthority};
use utilites::Date;

use crate::configuration::{PublicationConfiguration, SignatoryFilter};

/// справочник подписантов (~4000) меняется редко, перезапрашивается раз в сутки
const DIRECTORY_TTL: Duration = Duration::from_secs(24 * 3600);

pub struct PublicationService<T: PublicationApiClient>
{
    client: T,
    /// подписанты суммаризации меняются без перезапуска ([`Self::set_signatories`]), чтение без блокировок
    signatories: ArcSwap<Vec<SignatoryFilter>>,
    authorities: tokio::sync::Mutex<Option<(Instant, Arc<Vec<SignatoryAuthority>>)>>,
    /// все виды документов (для наименований в статистике), кэш как у `authorities`
    all_document_types: tokio::sync::Mutex<Option<(Instant, Arc<Vec<DocumentType>>)>>,
    /// PDF скачивается напрямую, а не через `client`: нужен лимит размера при чтении потока
    http: reqwest::Client,
    base_url: String,
}

/// Результат скачивания PDF с лимитом размера
pub enum PdfDownload
{
    Loaded(Bytes),
    /// файл больше лимита (`size` - заявленный размер или сколько прочитано до обрыва), в память не загружен
    TooLarge { size: u64 },
    /// PDF-образа на портале нет: в карточке `pdfFileLength` = 0 или `file/pdf` ответил 404
    Missing(MissingPdf),
}

/// PDF-образа нет, у документа может быть только ZIP-архив (`zip` - его размер по карточке)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MissingPdf
{
    pub zip: Option<u64>,
}
impl MissingPdf
{
    fn of(card: &PublicationDocumentCard) -> Self
    {
        Self { zip: card.zip_file_length.filter(|&len| len > 0).map(u64::from) }
    }
}
impl std::fmt::Display for MissingPdf
{
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result
    {
        match self.zip
        {
            Some(size) => write!(f, "PDF-образ документа не найден, есть только ZIP-архив ({} МБ)", size.div_ceil(1024 * 1024)),
            None => f.write_str("PDF-образ документа не найден, файлов документа нет"),
        }
    }
}
impl<T: PublicationApiClient> PublicationService<T>
{
    pub fn new(client: T, configuration: PublicationConfiguration) -> Self
    {
        Self
        {
            client,
            signatories: ArcSwap::from_pointee(configuration.signatories),
            authorities: tokio::sync::Mutex::new(None),
            all_document_types: tokio::sync::Mutex::new(None),
            http: reqwest::Client::builder()
                .connect_timeout(Duration::from_secs(30))
                // между кусками ответа, а не на весь файл: большой PDF качается долго, но без пауз
                .read_timeout(Duration::from_secs(120))
                .build()
                .unwrap_or_default(),
            base_url: configuration.base_url,
        }
    }

    /// Подписанты, документы которых суммаризируются
    pub fn signatories(&self) -> Arc<Vec<SignatoryFilter>>
    {
        self.signatories.load_full()
    }

    /// Новые подписанты (уже проверенные), применяются со следующего поиска документов
    pub fn set_signatories(&self, signatories: Vec<SignatoryFilter>)
    {
        self.signatories.store(Arc::new(signatories));
    }

    /// Справочник подписантов портала, по убыванию веса (федеральные сверху). Кэш на сутки, общий для
    /// одновременных запросов: под блокировкой портал запрашивается один раз
    pub async fn signatory_authorities(&self) -> anyhow::Result<Arc<Vec<SignatoryAuthority>>>
    {
        let mut cached = self.authorities.lock().await;
        if let Some((at, list)) = cached.as_ref() && at.elapsed() < DIRECTORY_TTL
        {
            return Ok(Arc::clone(list));
        }
        let mut list = self.client.get_signatory_authorites().await.context("Не удалось получить справочник подписантов")?;
        list.sort_by_key(|a| std::cmp::Reverse(a.weight));
        let list = Arc::new(list);
        *cached = Some((Instant::now(), Arc::clone(&list)));
        Ok(list)
    }

    /// Все виды документов портала (без привязки к подписанту): для наименований по id. Кэш на сутки
    pub async fn all_document_types(&self) -> anyhow::Result<Arc<Vec<DocumentType>>>
    {
        let mut cached = self.all_document_types.lock().await;
        if let Some((at, list)) = cached.as_ref() && at.elapsed() < DIRECTORY_TTL
        {
            return Ok(Arc::clone(list));
        }
        let list = Arc::new(self.client.get_documents_types(None).await.context("Не удалось получить справочник видов документов")?);
        *cached = Some((Instant::now(), Arc::clone(&list)));
        Ok(list)
    }

    /// Виды документов подписанта, по убыванию веса
    pub async fn document_types(&self, signatory_id: &str) -> anyhow::Result<Vec<DocumentType>>
    {
        let mut types = self.client.get_documents_types(Some(signatory_id)).await
            .with_context(|| format!("Не удалось получить виды документов подписанта {}", signatory_id))?;
        types.sort_by_key(|t| std::cmp::Reverse(t.weight));
        Ok(types)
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

    /// Страница для просмотра: PNG ~78 dpi (640x905 для A4)
    pub async fn get_png(&self, doc_id: &str, number: u32) -> anyhow::Result<Bytes>
    {
        self.client.get_image_by_id(doc_id, number).await
    }

    /// PDF документа: сканы страниц в исходном разрешении (обычно 300 dpi), текстового слоя нет.
    /// PDF-образа нет (`pdfFileLength` = 0 или 404) - [`PdfDownload::Missing`].
    /// Больше `max_bytes` не загружается: размер проверяется по карточке (`pdfFileLength`, без запроса),
    /// по заголовку ответа и при чтении потока
    pub async fn get_pdf(&self, card: &PublicationDocumentCard, max_bytes: u64) -> anyhow::Result<PdfDownload>
    {
        if card.pdf_file_length == 0
        {
            return Ok(PdfDownload::Missing(MissingPdf::of(card)));
        }
        if u64::from(card.pdf_file_length) > max_bytes
        {
            return Ok(PdfDownload::TooLarge { size: u64::from(card.pdf_file_length) });
        }
        let eo_number = &card.eo_number;
        let mut url = reqwest::Url::parse(&[self.base_url.as_str(), "file/pdf"].concat())?;
        url.query_pairs_mut().append_pair("eoNumber", eo_number);
        let response = self.http.get(url).send().await
            .with_context(|| format!("Не удалось скачать PDF документа {}", eo_number))?;
        // 404 - файла нет (портал отдает HTML-страницу), повтор бесполезен
        if response.status() == reqwest::StatusCode::NOT_FOUND
        {
            return Ok(PdfDownload::Missing(MissingPdf::of(card)));
        }
        let mut response = response.error_for_status()
            .with_context(|| format!("Не удалось скачать PDF документа {}", eo_number))?;
        if let Some(size) = response.content_length().filter(|&size| size > max_bytes)
        {
            return Ok(PdfDownload::TooLarge { size });
        }
        let capacity = response.content_length().unwrap_or(0).min(max_bytes);
        let mut data = Vec::with_capacity(usize::try_from(capacity).unwrap_or(0));
        while let Some(chunk) = response.chunk().await.with_context(|| format!("Обрыв загрузки PDF документа {}", eo_number))?
        {
            let size = (data.len() + chunk.len()) as u64;
            if size > max_bytes
            {
                return Ok(PdfDownload::TooLarge { size });
            }
            data.extend_from_slice(&chunk);
        }
        Ok(PdfDownload::Loaded(Bytes::from(data)))
    }

    /// Документы подписантов из конфигурации, опубликованные в день `date`.
    /// Ошибка поиска по любому подписанту - ошибка: неполный список нельзя выдавать за полный
    pub async fn search_documents(&self, date: &Date) -> anyhow::Result<Vec<PublicationDocumentCard>>
    {
        let mut documents: Vec<PublicationDocumentCard> = Vec::new();
        // снимок: подписанты не меняются посреди поиска
        let signatories = self.signatories.load_full();
        for signatory in signatories.iter()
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
