#[cfg(test)]
mod logger;
mod database;
pub mod configuration;
mod requisites;

use std::{collections::HashMap, sync::Arc, time::Duration};

use anyhow::{Context, anyhow};
use futures::StreamExt;
use chrono::{Datelike, Days, NaiveDate};
pub use database::{DbCommand, PageText, start_database_service};
pub use shared::Document;
pub use configuration::{CoreConfiguration, PromptsConfiguration};
use ocr_core::OcrEngine;
pub use ocr_core::PdfDocument;
use shared::{DateState, DocumentStatus, SseMessage};
use tokio::sync::oneshot;
use publication_core::{PdfDownload, PortalService, PublicationDocumentCard};
pub use ai_core::{AiService, ChatCompletionRequest, Completion, MessageWithContent, Priority};
use ai_core::{PAGE_MAX_TOKENS, SUMMARY_MAX_TOKENS};
use tracing::{error, info, warn};
use utilites::Date;


/// запас под реквизиты и наименование документа в инструкции краткого содержания (сами промпты из
/// `[prompts]` считаются по длине)
const REQUISITES_PROMPT_TOKENS: usize = 384;

/// Пересказ части документа
struct Fragment
{
    text: String,
    tokens: usize,
}

/// Последние отправленные сообщения о прогрессе обработки
#[derive(Default)]
struct ProgressState
{
    docs: Option<SseMessage>,
    pages: Option<SseMessage>,
}

/// Документ найденный на портале и ожидающий обработки
struct PendingDocument
{
    card: PublicationDocumentCard,
    /// количество предыдущих попыток обработки
    attempts: i32,
}

/// Распознавание страниц одного документа. Tesseract по PDF: скачивается при первой странице, страницы
/// распознаются из него параллельно; PDF только в памяти и освобождается вместе с этой структурой.
/// PDF не получен или больше `ocr.max_pdf_mb` - ошибка документа. Модель - подстраховка только для отдельных
/// страниц, на которых не справились отрисовка или Tesseract
struct DocumentPages<'a>
{
    service: &'a SummarizationService,
    card: &'a PublicationDocumentCard,
    /// модель с приоритетом вызывающего подсервиса
    ai: AiService,
    pdf: tokio::sync::OnceCell<PdfDocument>,
}

impl<'a> DocumentPages<'a>
{
    fn new(service: &'a SummarizationService, card: &'a PublicationDocumentCard, ai: AiService) -> Self
    {
        Self { service, card, ai, pdf: tokio::sync::OnceCell::new() }
    }

    /// PDF уже скачан (проверки скачивают его один раз на все проверки документа)
    fn with_pdf(service: &'a SummarizationService, card: &'a PublicationDocumentCard, ai: AiService, pdf: PdfDocument) -> Self
    {
        Self { service, card, ai, pdf: tokio::sync::OnceCell::new_with(Some(pdf)) }
    }

    /// Текст страницы и его размер в токенах. Результат сохраняется в кэш страниц
    async fn recognize(&self, page: u32) -> anyhow::Result<(String, usize)>
    {
        let pdf = self.pdf.get_or_try_init(|| self.load_pdf()).await?;
        let (text, tokens) = match self.service.ocr.recognize(pdf, page).await
        {
            Ok(text) =>
            {
                let tokens = count_tokens(&self.ai, &text).await;
                (text, tokens)
            }
            Err(e) =>
            {
                warn!("Документ {}: Tesseract не распознал страницу {}, распознает модель: {:#}", self.card.eo_number, page, e);
                self.recognize_with_model(page).await?
            }
        };
        // ошибка сохранения в кэш не мешает обработке документа
        let _ = self.service.save_page(&self.card.eo_number, page, &text, tokens).await
            .inspect_err(|e| warn!("Не удалось сохранить страницу {} документа {}: {:#}", page, self.card.eo_number, e));
        Ok((text, tokens))
    }

    /// PDF документа. Ошибка скачивания или не PDF - повтор через 10 сек, больше лимита или PDF-образа нет - сразу ошибка
    async fn load_pdf(&self) -> anyhow::Result<PdfDocument>
    {
        let eo_number = &self.card.eo_number;
        let max_mb = self.service.configuration.ocr.max_pdf_mb;
        let load = || async
        {
            match self.service.publication_service.get_pdf(self.card, max_mb.saturating_mul(1024 * 1024)).await?
            {
                PdfDownload::Loaded(data) =>
                {
                    let size = data.len();
                    let pdf = PdfDocument::open(data)?;
                    info!("Документ {}: PDF {} КБ, страниц {}", eo_number, size / 1024, pdf.page_count());
                    anyhow::Ok(Ok(pdf))
                }
                PdfDownload::TooLarge { size } => Ok(Err(anyhow!("PDF документа {} больше {} МБ ({} МБ, ocr.max_pdf_mb)", eo_number, max_mb, size / (1024 * 1024)))),
                PdfDownload::Missing(missing) => Ok(Err(anyhow!("Документ {}: {}", eo_number, missing))),
            }
        };
        match load().await
        {
            Ok(result) => result,
            Err(e) =>
            {
                warn!("Документ {}: {:#}, повтор через 10 сек", eo_number, e);
                tokio::time::sleep(Duration::from_secs(10)).await;
                load().await.with_context(|| format!("Не удалось получить PDF документа {}", eo_number))?
            }
        }
    }

    /// Модель по изображению страницы ~78 dpi, при ошибке повтор через 10 сек
    async fn recognize_with_model(&self, page: u32) -> anyhow::Result<(String, usize)>
    {
        let completion = match self.try_model(page).await
        {
            Ok(completion) => completion,
            Err(e) =>
            {
                warn!("Ошибка распознавания страницы {} документа {}, повтор через 10 сек: {:#}", page, self.card.eo_number, e);
                tokio::time::sleep(Duration::from_secs(10)).await;
                self.try_model(page).await?
            }
        };
        if completion.truncated
        {
            warn!("Страница {} документа {} распознана не полностью: ответ обрезан по лимиту в {} токенов", page, self.card.eo_number, PAGE_MAX_TOKENS);
        }
        let tokens = completion.usage.completion_tokens as usize;
        Ok((completion.content, tokens))
    }

    async fn try_model(&self, page: u32) -> anyhow::Result<Completion>
    {
        let png = self.service.publication_service.get_png(&self.card.id, page).await?;
        let image = ai_core::png_data_url(&png);
        let prompt = self.service.prompts.load_full();
        self.ai.recognize_image(&image, &prompt.ocr, Some(0.0), None).await
    }
}

/// Токены текста по токенизатору модели, llama недоступна - оценка по символам (с запасом, фрагменты будут мельче)
async fn count_tokens(ai: &AiService, text: &str) -> usize
{
    match ai.count_tokens(text).await
    {
        Ok(tokens) => tokens,
        Err(e) =>
        {
            tracing::debug!("Токены по оценке: {:#}", e);
            ocr_core::estimate_tokens(text)
        }
    }
}

pub struct SummarizationService
{
    publication_service: Arc<PortalService>,
    events_stream: tokio::sync::broadcast::Sender<SseMessage>,
    /// текущий прогресс обработки, отправляется клиенту сразу при подписке
    progress: std::sync::Mutex<ProgressState>,
    databse_service: tokio::sync::mpsc::Sender<DbCommand>,
    ai_service: AiService,
    /// Tesseract, модель - подстраховка (см. [`DocumentPages`])
    ocr: OcrEngine,
    /// `prompts` в ней - значения при запуске, текущие - [`Self::prompts`]
    configuration: Arc<CoreConfiguration>,
    /// промпты меняются из клиента без перезапуска ([`Self::set_prompts`]), чтение без блокировок.
    /// Документ, который обрабатывается в момент замены, дальше идет с новыми
    prompts: arc_swap::ArcSwap<PromptsConfiguration>,
    /// внеочередная ретро-проверка (сменились подписанты): цикл обработки просыпается и проверяет `retro_days`
    retro_requested: std::sync::atomic::AtomicBool,
    wake: tokio::sync::Notify,

}

impl SummarizationService
{
    /// `ai_service` и `publication_service` общие с другими подсервисами: очередь к llama и приоритеты работают
    /// только если все подсервисы используют клоны одного `AiService`
    /// Возвращается после инициализации базы, ошибка базы - ошибка запуска сервиса
    pub async fn new(config: Arc<CoreConfiguration>, ai_service: AiService, publication_service: Arc<PortalService>) -> anyhow::Result<Self>
    {
        let (db_sender, db_receiver) = tokio::sync::mpsc::channel(16);
        start_database_service(db_receiver, &config.storage.database).await?;
        let detector = config.ocr.title_detector.as_deref().map(ocr_core::TitleDetector::load).transpose()?;
        let ocr = OcrEngine::new(config.ocr.threads(), detector)?;
        Ok(Self
        {
            publication_service,
            databse_service: db_sender,
            ai_service,
            ocr,
            prompts: arc_swap::ArcSwap::from_pointee(config.prompts.clone()),
            configuration: config,
            events_stream: tokio::sync::broadcast::channel(100).0,
            progress: std::sync::Mutex::new(ProgressState::default()),
            retro_requested: std::sync::atomic::AtomicBool::new(false),
            wake: tokio::sync::Notify::new(),
        })
    }
    /// Текущие промпты
    pub fn prompts(&self) -> Arc<PromptsConfiguration>
    {
        self.prompts.load_full()
    }

    /// Новые промпты (уже проверенные), применяются со следующего запроса к модели
    pub fn set_prompts(&self, prompts: PromptsConfiguration)
    {
        self.prompts.store(Arc::new(prompts));
    }

    /// Подписка на события сервиса. Вместе с подпиской возвращается текущий прогресс обработки,
    /// чтобы клиент подключившийся посреди обработки сразу ее видел
    pub fn subscribe_events(&self) -> (Vec<SseMessage>, tokio::sync::broadcast::Receiver<SseMessage>)
    {
        // подписка под той же блокировкой что и отправка прогресса - между снимком и подпиской ничего не теряется
        let state = self.progress.lock().unwrap_or_else(|e| e.into_inner());
        let snapshot = state.docs.iter().chain(state.pages.iter()).cloned().collect();
        (snapshot, self.events_stream.subscribe())
    }

    /// Отправляет прогресс обработки и запоминает его для новых подписчиков
    fn send_progress(&self, message: SseMessage)
    {
        let mut state = self.progress.lock().unwrap_or_else(|e| e.into_inner());
        match &message
        {
            SseMessage::DocsProgressInfo { .. } => state.docs = Some(message.clone()),
            SseMessage::PagesProgressInfo { .. } => state.pages = Some(message.clone()),
            _ => (),
        }
        let _ = self.events_stream.send(message);
    }

    /// Обработка пачки завершена - новым подписчикам прогресс больше не отправляется
    fn clear_progress(&self)
    {
        *self.progress.lock().unwrap_or_else(|e| e.into_inner()) = ProgressState::default();
    }

    pub async fn start_service(&self)
    {
        let mut interval = tokio::time::interval(Duration::from_mins(self.configuration.processing.check_period_min));
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        // первый тик срабатывает сразу, пропускаем его - сразу после старта идет ретро проверка
        interval.tick().await;
        let today = chrono::Local::now().date_naive();
        let start_date = today - Days::new(self.configuration.processing.retro_days);
        info!("Проверка данных с {} по {}", start_date, today);
        self.cleanup_pages().await;
        self.check_dates(start_date, today).await;
        loop 
        {
            tokio::select!
            {
                _ = interval.tick() => (),
                _ = self.wake.notified() => (),
            }
            // вчерашний день проверяем тоже, чтобы не потерять документы опубликованные после последней проверки перед полуночью
            let today = chrono::Local::now().date_naive();
            let days = if self.retro_requested.swap(false, std::sync::atomic::Ordering::AcqRel)
            {
                info!("Внеочередная проверка за {} дней", self.configuration.processing.retro_days);
                self.configuration.processing.retro_days
            }
            else
            {
                1
            };
            self.cleanup_pages().await;
            self.check_dates(today - Days::new(days), today).await;
        }
    }

    /// Внеочередная проверка за `retro_days` (например, добавлены подписанты): выполняется в цикле обработки
    /// сразу, если он ждет, или после текущей пачки. Обработка не идет параллельно сама с собой
    pub fn request_retro_check(&self)
    {
        self.retro_requested.store(true, std::sync::atomic::Ordering::Release);
        // notify_one хранит разрешение, если цикл сейчас занят обработкой
        self.wake.notify_one();
    }

    pub async fn start_health_check(&self)
    {
        let mut interval = tokio::time::interval(Duration::from_secs(10_u64));
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop 
        {
            // отправляем всегда, чтобы клиент отличал недоступность llama от недоступности сервера
            let message = match self.ai_service.status().await
            {
                Ok(s) => SseMessage::Health { llama_alive: true, busy: s.is_processing },
                Err(_) => SseMessage::Health { llama_alive: false, busy: false },
            };
            let _ = self.events_stream.send(message);
            interval.tick().await;
        }
    }
    /// Ищет необработанные документы за указанный диапазон дат (включительно) и обрабатывает их
    async fn check_dates(&self, from: NaiveDate, to: NaiveDate)
    {
        let mut pending = Vec::new();
        for date in from.iter_days().take_while(|d| *d <= to)
        {
            let date = Date::new_date(date.day(), date.month(), date.year() as u32);
            match self.get_documents_for_date(&date).await
            {
                Ok(mut docs) => pending.append(&mut docs),
                Err(e) => error!("Ошибка получения документов за {}: {}", date, e),
            }
        }
        self.process_documents(pending).await;
    }

    async fn process_documents(&self, documents: Vec<PendingDocument>)
    {
        let count = documents.len();
        if count == 0
        {
            return;
        }
        // суммаризация в приоритете: пока обрабатывается пачка, low-задачи (проверки) стоят на паузе
        let _session = self.ai_service.high_priority_session();
        self.send_progress(SseMessage::DocsProgressInfo { count: count as i32, progress: 0 });
        for (i, doc) in documents.into_iter().enumerate()
        {
            // если llama недоступна, откладываем обработку до следующей проверки, не расходуя попытки документов
            if let Err(e) = self.ai_service.status().await
            {
                warn!("llama недоступна, обработка {} документов отложена: {:#}", count - i, e);
                // закрываем прогресс на обработанных документах, иначе клиент будет показывать незавершенную обработку
                self.send_progress(SseMessage::DocsProgressInfo { count: i as i32, progress: i as i32 });
                break;
            }
            self.handle_document(doc).await;
            self.send_progress(SseMessage::DocsProgressInfo { count: count as i32, progress: (i + 1) as i32 });
        }
        self.clear_progress();
    }

    async fn get_documents_for_date(&self, date: &Date) -> anyhow::Result<Vec<PendingDocument>>
    {
        let result = self.publication_service.search_documents(date).await?;
        let mut for_processing = Vec::with_capacity(result.len());
        for card in result
        {
            let (db_result_sender, db_result_receiver) = oneshot::channel();
            self.databse_service.send(DbCommand::GetDocument { eo_number: card.eo_number.clone(), respond: db_result_sender }).await?;
            match db_result_receiver.await?
            {
                Ok(Some(doc)) if doc.status == DocumentStatus::Failed && (doc.attempts as usize) < self.configuration.processing.max_attempts => 
                {
                    info!("Document {} failed {} times, retrying", doc.eo_number, doc.attempts);
                    for_processing.push(PendingDocument { card, attempts: doc.attempts });
                }
                Ok(Some(_)) => (),
                Ok(None) => for_processing.push(PendingDocument { card, attempts: 0 }),
                Err(e) => 
                {
                    error!("Failed to query DB for document {}: {}", card.eo_number, e);
                }
            }
        }
        Ok(for_processing)
    }

    /// Обрабатывает документ и сохраняет результат (успех, ошибку или пропуск) в БД
    async fn handle_document(&self, doc: PendingDocument)
    {
        let PendingDocument { card, attempts } = doc;
        // сбрасываем прогресс страниц предыдущего документа
        self.send_progress(SseMessage::PagesProgressInfo { count: card.pages_count as i32, progress: 0 });
        let (summary, status, error) = if card.pages_count as usize > self.configuration.processing.max_pages
        {
            // лимит по страницам чтобы не упал llama по лимитам токенов
            let message = format!("Документ содержит {} страниц, это больше лимита в {} страниц", card.pages_count, self.configuration.processing.max_pages);
            warn!("Document {} skipped: {}", card.eo_number, message);
            (None, DocumentStatus::Skipped, Some(message))
        }
        else
        {
            match self.summarize_document(&card).await
            {
                Ok(summary) => (Some(summary), DocumentStatus::Done, None),
                Err(e) if self.ai_service.status().await.is_err() =>
                {
                    // llama упала во время обработки, документ не помечаем, он будет обработан при следующей проверке
                    warn!("llama недоступна, документ {} будет обработан позже: {:#}", card.eo_number, e);
                    return;
                }
                Err(e) => 
                {
                    error!("Failed to process document {} (attempt {}): {:#}", card.eo_number, attempts + 1, e);
                    (None, DocumentStatus::Failed, Some(format!("{:#}", e)))
                }
            }
        };
        let attempts = if status == DocumentStatus::Skipped { attempts } else { attempts + 1 };
        let _ = self.save_document(card, summary, status, error, attempts).await
            .inspect_err(|e| error!("{e}"));
    }

    /// Максимальный размер фрагмента текста (в токенах), который отправляется в модель одним запросом
    async fn fragment_budget(&self) -> anyhow::Result<usize>
    {
        let context_size = self.ai_service.context_size().await?;
        // 10% запаса на разметку чата и неточность подсчета, плюс место под инструкцию и ответ
        let instruction = {
            let prompts = self.prompts.load();
            [&prompts.summary, &prompts.style, &prompts.ocr_note, &prompts.from_fragments]
                .into_iter()
                .chain([&prompts.fragment, &prompts.combine].into_iter().max_by_key(|p| p.len()))
                .map(String::as_str)
                .collect::<Vec<_>>()
                .join(" ")
        };
        let prompt_tokens = count_tokens(&self.ai_service, &instruction).await + REQUISITES_PROMPT_TOKENS;
        let context_limit = (context_size / 10 * 9).saturating_sub(prompt_tokens + SUMMARY_MAX_TOKENS as usize);
        let budget = context_limit.min(self.configuration.ai.fragment_tokens);
        // фрагмент должен вмещать хотя бы две страницы или два пересказа (каждый не больше лимита ответа),
        // иначе объединение пересказов не будет сокращать их количество
        if budget < 2 * PAGE_MAX_TOKENS.max(SUMMARY_MAX_TOKENS) as usize
        {
            return Err(anyhow!("Слишком маленький контекст модели ({} токенов) для обработки документов", context_size));
        }
        Ok(budget)
    }

    /// Распознает документ постранично и составляет краткое содержание.
    /// Текст набирается фрагментами не больше `fragment_budget`: если очередная страница не помещается во фрагмент,
    /// накопленный фрагмент пересказывается сразу, поэтому документ любого размера обрабатывается без переполнения контекста
    async fn summarize_document(&self, card: &PublicationDocumentCard) -> anyhow::Result<String>
    {
        info!("Processing new document {}", card.eo_number);
        let budget = self.fragment_budget().await?;
        // страницы распознанные при предыдущей неудачной попытке
        let mut cached: HashMap<i64, PageText> = self.get_cached_pages(&card.eo_number).await?
            .into_iter()
            .map(|p| (p.page, p))
            .collect();
        if !cached.is_empty()
        {
            info!("Document {}: {} pages already recognized, continuing", card.eo_number, cached.len());
        }
        let mut fragments: Vec<Fragment> = Vec::new();
        let mut chunk = String::new();
        let mut chunk_tokens = 0usize;
        let mut chunk_first_page = 1;
        // страницы распознаются параллельно по числу потоков Tesseract, порядок сохраняется.
        // PDF документа скачивается один раз и освобождается вместе с `pages` после документа
        let pages = DocumentPages::new(self, card, self.ai_service.clone());
        let parallel = self.ocr.threads();
        let pages_ref = &pages;
        let mut recognized = futures::stream::iter(1..=card.pages_count)
            .map(|page|
            {
                let cached_page = cached.remove(&i64::from(page));
                async move
                {
                    match cached_page
                    {
                        Some(cached_page) => Ok((page, cached_page.text, cached_page.tokens as usize)),
                        None => pages_ref.recognize(page).await.map(|(text, tokens)| (page, text, tokens)),
                    }
                }
            })
            .buffered(parallel);
        while let Some(result) = recognized.next().await
        {
            let (page, text, page_tokens) = result?;
            if chunk_tokens > 0 && chunk_tokens + page_tokens > budget
            {
                info!("Document {}: fragment of pages {}-{} ({} tokens) is full, summarizing", card.eo_number, chunk_first_page, page - 1, chunk_tokens);
                fragments.push(self.summarize_fragment(card, &chunk, chunk_first_page, page - 1).await?);
                chunk.clear();
                chunk_tokens = 0;
                chunk_first_page = page;
            }
            chunk.push_str(&text);
            chunk.push('\n');
            chunk_tokens += page_tokens;
            info!("Document {} page {}/{} recognized, fragment tokens {}/{}", card.eo_number, page, card.pages_count, chunk_tokens, budget);
            self.send_progress(SseMessage::PagesProgressInfo
            { 
                count: card.pages_count as i32,
                progress: page as i32,
            });
        }
        drop(recognized);
        drop(pages);
        // весь документ поместился в один фрагмент
        if fragments.is_empty()
        {
            // guard промптов не держится через await
            let command = { let prompts = self.prompts.load(); format!("{} {} {} Делай на основе следующего текста: {}", requisites::summary_instruction(&prompts.summary, &card.complex_name), prompts.style, prompts.ocr_note, chunk) };
            let summary = self.ai_service.chat(vec![AiService::user_message(command)], Some(0.0)).await?;
            return Ok(requisites::ensure_requisites(&card.complex_name, summary));
        }
        fragments.push(self.summarize_fragment(card, &chunk, chunk_first_page, card.pages_count).await?);
        info!("Document {} split into {} fragments, combining", card.eo_number, fragments.len());
        // если пересказы всех фрагментов вместе не помещаются в контекст - объединяем их группами, пока не поместятся
        while fragments.len() > 1 && fragments.iter().map(|f| f.tokens).sum::<usize>() > budget
        {
            let before = fragments.len();
            let mut combined = Vec::new();
            let mut group = String::new();
            let mut group_tokens = 0usize;
            for fragment in fragments
            {
                if group_tokens > 0 && group_tokens + fragment.tokens > budget
                {
                    combined.push(self.combine_fragments(&group).await?);
                    group.clear();
                    group_tokens = 0;
                }
                group.push_str(&fragment.text);
                group.push_str("\n\n");
                group_tokens += fragment.tokens;
            }
            if group_tokens > 0
            {
                combined.push(self.combine_fragments(&group).await?);
            }
            fragments = combined;
            if fragments.len() >= before
            {
                return Err(anyhow!("Не удалось сократить пересказы фрагментов документа {}", card.eo_number));
            }
        }
        let parts = fragments.iter().map(|f| f.text.as_str()).collect::<Vec<_>>().join("\n\n");
        // guard промптов не держится через await
        let command = { let prompts = self.prompts.load(); format!("{} {} {} Пересказы: {}", requisites::summary_instruction(&prompts.summary, &card.complex_name), prompts.style, prompts.from_fragments, parts) };
        let summary = self.ai_service.chat(vec![AiService::user_message(command)], Some(0.0)).await?;
        Ok(requisites::ensure_requisites(&card.complex_name, summary))
    }

    /// Распознанный текст страницы для других подсервисов, PDF документа уже скачан ими: из кэша, иначе
    /// распознается (Tesseract, подстраховка страницы - модель с приоритетом `priority`) и сохраняется в кэш
    /// (суммаризация документа потом его использует)
    pub async fn page_text(&self, card: &PublicationDocumentCard, pdf: &PdfDocument, page: u32, priority: Priority, fresh: bool) -> anyhow::Result<String>
    {
        // fresh - распознать заново (документ могли заменить на портале), новый текст заменяет кэш
        if !fresh
        {
            let (tx, rx) = oneshot::channel();
            self.databse_service.send(DbCommand::GetPage { eo_number: card.eo_number.clone(), page: i64::from(page), respond: tx }).await?;
            if let Some(cached) = rx.await??
            {
                return Ok(cached.text);
            }
        }
        Ok(DocumentPages::with_pdf(self, card, self.ai_service.with_priority(priority), pdf.clone()).recognize(page).await?.0)
    }

    /// Текст страницы с рамками символов (Tesseract, без кэша и без подстраховки моделью) - для подсветки
    /// отличий на изображении. `cleanup` - очистка страницы перед распознаванием (штампы, пыль скана)
    pub async fn page_layout(&self, pdf: &PdfDocument, page: u32, cleanup: ocr_core::PageCleanup) -> anyhow::Result<ocr_core::PageLayout>
    {
        self.ocr.layout(pdf, page, cleanup).await
    }

    /// Распознанные вырезки наименования страницы (детектор `[ocr] title_detector`), рамки символов в долях
    /// страницы. Без детектора - пусто
    pub async fn title_layouts(&self, pdf: &PdfDocument, page: u32, cleanup: ocr_core::PageCleanup) -> anyhow::Result<Vec<ocr_core::PageLayout>>
    {
        self.ocr.title_layouts(pdf, page, cleanup).await
    }

    /// Поворот, нужный странице для правильной ориентации текста (Tesseract без кэша): быстро в пониженном
    /// разрешении или `precise` - в обычном ([`ocr_core::OcrEngine::rotation`])
    pub async fn page_rotation(&self, pdf: &PdfDocument, page: u32, precise: bool) -> anyhow::Result<ocr_core::Rotation>
    {
        self.ocr.rotation(pdf, page, precise).await
    }

    /// Вопрос модели по изображению страницы для других подсервисов, ответ не кэшируется.
    /// `schema` - JSON-схема ответа ([`ai_core::AiService::recognize_image`])
    pub async fn ask_page(&self, card: &PublicationDocumentCard, page: u32, prompt: &str, schema: Option<&serde_json::Value>, priority: Priority) -> anyhow::Result<String>
    {
        let png = self.publication_service.get_png(&card.id, page).await?;
        let image = ai_core::png_data_url(&png);
        let completion = self.ai_service.with_priority(priority).recognize_image(&image, prompt, Some(0.0), schema).await?;
        Ok(completion.content)
    }

    /// Вопрос модели по изображению `png` (фрагмент страницы) для других подсервисов, ответ не кэшируется
    pub async fn ask_image(&self, png: &[u8], prompt: &str, schema: Option<&serde_json::Value>, priority: Priority) -> anyhow::Result<String>
    {
        let image = ai_core::png_data_url(png);
        let completion = self.ai_service.with_priority(priority).recognize_image(&image, prompt, Some(0.0), schema).await?;
        Ok(completion.content)
    }

    async fn save_page(&self, eo_number: &str, page: u32, text: &str, tokens: usize) -> anyhow::Result<()>
    {
        let (tx, rx) = oneshot::channel();
        self.databse_service.send(DbCommand::SavePage { eo_number: eo_number.to_owned(), page: i64::from(page), text: text.to_owned(), tokens: tokens as i64, respond: tx }).await?;
        rx.await?
    }

    async fn get_cached_pages(&self, eo_number: &str) -> anyhow::Result<Vec<PageText>>
    {
        let (tx, rx) = oneshot::channel();
        self.databse_service.send(DbCommand::GetPages { eo_number: eo_number.to_owned(), respond: tx }).await?;
        rx.await?
    }

    /// Удаляет распознанные страницы старше `page_cache_days` дней
    async fn cleanup_pages(&self)
    {
        let (tx, rx) = oneshot::channel();
        if self.databse_service.send(DbCommand::CleanupPages { days: self.configuration.storage.page_cache_days, respond: tx }).await.is_err()
        {
            return;
        }
        match rx.await
        {
            Ok(Ok(deleted)) if deleted > 0 => info!("Удалено {} распознанных страниц старше {} дней", deleted, self.configuration.storage.page_cache_days),
            Ok(Err(e)) => error!("Ошибка очистки распознанных страниц: {:#}", e),
            _ => (),
        }
    }

    /// Пересказ части документа, сохраняет все существенные положения для итогового краткого содержания
    async fn summarize_fragment(&self, card: &PublicationDocumentCard, text: &str, first_page: u32, last_page: u32) -> anyhow::Result<Fragment>
    {
        let pages = card.pages_count;
        let document = requisites::first_line(&card.complex_name).unwrap_or("документ");
        // guard промптов не держится через await
        let command = { let prompts = self.prompts.load(); format!("{} {} {} Текст фрагмента: {}", prompts.fragment(document, first_page, last_page, pages), prompts.style, prompts.ocr_note, text) };
        let completion = self.ai_service.chat_completion(vec![AiService::user_message(command)], Some(0.0)).await?;
        Ok(Fragment
        {
            text: format!("Страницы {}-{}: {}", first_page, last_page, completion.content),
            tokens: completion.usage.completion_tokens as usize,
        })
    }

    /// Объединяет несколько пересказов последовательных фрагментов в один
    async fn combine_fragments(&self, fragments: &str) -> anyhow::Result<Fragment>
    {
        // guard промптов не держится через await
        let command = { let prompts = self.prompts.load(); format!("{} {} Пересказы: {}", prompts.combine, prompts.style, fragments) };
        let completion = self.ai_service.chat_completion(vec![AiService::user_message(command)], Some(0.0)).await?;
        Ok(Fragment
        {
            text: completion.content,
            tokens: completion.usage.completion_tokens as usize,
        })
    }

    async fn save_document(&self, card: PublicationDocumentCard, summary: Option<String>, status: DocumentStatus, error: Option<String>, attempts: i32) -> anyhow::Result<()>
    {
        let (db_result_sender, db_result_receiver) = oneshot::channel();
        self.databse_service.send(DbCommand::SaveDocument 
        { 
            doc_id: card.id.clone(),
            publication_date: card.publish_date_short.clone(),
            eo_number: card.eo_number,
            complex_name: card.complex_name,
            summary,
            status,
            error,
            attempts,
            respond: db_result_sender,
            pages_count: card.pages_count as i32
        }).await?;
        if let Err(e) = db_result_receiver.await?
        {
            return Err(anyhow!("Ошибка `{}` при добавлении документа {} в базу данных!", e, card.id));
        }
        info!("Document {} saved to DB", card.id);
        let (db_result_sender, db_result_receiver) = oneshot::channel();
        self.databse_service.send(DbCommand::GetCalendarState { date_from: card.publish_date_short.clone(), date_to: card.publish_date_short, respond: db_result_sender }).await?;
        if let Ok(mut r) = db_result_receiver.await?
            && let Some(item) = r.pop()
            {
                let _ = self.events_stream.send(SseMessage::CalendarUpdate 
                { 
                    date: item.publication_date,
                    state: DateState
                    {
                        checked: item.checked_count as i32,
                        unloaded: item.unloaded_count as i32,
                        count: item.total_count as i32,
                    } 
                });
            }
        Ok(())
    }
    pub async fn get_calendar_state(&self, date_from: Date, date_to: Date) -> anyhow::Result<shared::CalendarResponse>
    {
        let (db_result_sender, db_result_receiver) = oneshot::channel();
        self.databse_service.send(DbCommand::GetCalendarState { date_from, date_to, respond: db_result_sender }).await?;
        match db_result_receiver.await?
        {
            Ok(result) => 
            {
                let result: HashMap<String, shared::DateState> = result.into_iter().map(|s| 
                    (s.publication_date, 
                        shared::DateState 
                        { 
                            checked: s.checked_count as i32,
                            unloaded: s.unloaded_count as i32,
                            count: s.total_count as i32
                        }
                    )
                ).collect();
               Ok(shared::CalendarResponse { dates: result })
            },
            Err(e) => 
            {
                error!("Ошибка `{}` при получении статуса календаря", e);
                Err( anyhow!("Ошибка `{}` при получении статуса календаря", e))
            }
        }
    }
    pub async fn get_documents_by_publication_date(&self, date: Date) -> anyhow::Result<Vec<shared::Document>>
    {
        let (db_result_sender, db_result_receiver) = oneshot::channel();
        self.databse_service.send(DbCommand::GetDocuments { publication_date: date, respond: db_result_sender }).await?;
        match db_result_receiver.await?
        {
            Ok(result) => 
            {
               
               Ok(result)
            },
            Err(e) => 
            {
                error!("Ошибка `{}` при получении списка документов", e);
                Err( anyhow!("Ошибка `{}` при получении списка документов", e))
            }
        }
    }

    pub async fn update_document(&self, doc: Document) -> anyhow::Result<shared::UpdateDocumentResponse>
    {
        let (db_result_sender, db_result_receiver) = oneshot::channel();
        self.databse_service.send(DbCommand::UpdateDocument { doc_id: doc.doc_id.clone(), summary: doc.summarization_text, checked_time: doc.checked_time, unloaded: doc.unloaded, respond: db_result_sender }).await?;
        match db_result_receiver.await?
        {
            Ok(_) => 
            {
                let (db_result_sender, db_result_receiver) = oneshot::channel();
                self.databse_service.send(DbCommand::GetDocument { eo_number: doc.eo_number.clone(), respond: db_result_sender }).await?;
                let document = db_result_receiver.await??
                    .ok_or_else(|| anyhow!("Документ {} не найден в базе данных", doc.eo_number))?;
                let calendar = self.get_calendar_state(document.publication_date.clone(), document.publication_date.clone()).await?;
                Ok(shared::UpdateDocumentResponse { document, calendar })
            },
            Err(e) => 
            {
                error!("Ошибка `{}` при обновлении документа {}", e, doc.doc_id);
                Err( anyhow!("Ошибка `{}` при обновлении документа {}", e, doc.doc_id))
            }
        }
    }

}


// pub async fn run_service(config: Arc<CoreConfiguration>, db_sender: tokio::sync::mpsc::Sender<DbCommand>) -> anyhow::Result<()>
// {
//     //let (db_sender, db_receiver) = tokio::sync::mpsc::channel(16);
//     //let _db_service = start_database_service(db_receiver).await;
//     let client  = ReqwestPublicationApiClient::new();
//     let publication_service = PublicationService::new(client, config.clone());
//     let ai_service = ai_service::AiService::new("qwen3.6".to_owned(), config.clone());
//     loop 
//     {
//         let date = Date::now();
//         let result = publication_service.search_documents(&date).await?;
//         for card in result
//         {
//             let (db_result_sender, db_result_receiver) = oneshot::channel();
//             let _db_doc = db_sender.send(DbCommand::GetDocument { eo_number: card.eo_number.clone(), respond: db_result_sender }).await?;
//             match db_result_receiver.await?
//             {
//                 Ok(Some(doc)) => 
//                 {
//                     // document already exists in DB, skip
//                     info!("Document {} already exists in DB, skipping", doc.eo_number);
//                 }
//                 Ok(None) => 
//                 {
//                     // document not in DB, process it
//                     info!("Processing new document {}", card.eo_number);
//                     let mut texts = String::new();
//                     for page in 1..=card.pages_count
//                     {
//                         let png = publication_service.get_png(&card.id, page).await?;
//                         let image = ai_core::png_data_url(&png);
//                         let text = ai_service.recognize_image(&image, "Распознай весь текст с этого изображения. Запиши его в markdown формате, используй заголовки списки и таблицы, вместо '\n' используй кодировку юникода U+000A, без комментариев, закончи, когда текст на изображении кончится", Some(0.0)).await.unwrap();
//                         texts.push_str(&text);
//                         info!("Fetched PNG for document {} page {}: {} bytes", card.id, page, png.len());
//                     }
//                     let command = format!("Составь краткое содержание этого документа в 2-6 предложениях, начинай в подобном формате (например если федеральный закон): \"Федеральный закон № 133-ФЗ от 25 мая 2026 года... и дальше содержание документа\", не дополняй кем подписан документ и где, так же не уточняй кем принят или одобрен, нужно только краткое содержание текста. Делай на основе следующего текста: {}", texts);
//                     let message = MessageWithContent
//                     {
//                         role: "user".to_owned(),
//                         content: vec![serde_json::json!({
//                             "type": "text",
//                             "text": command
//                         })]
//                     };
//                     let summarization = ai_service.chat(vec![message], Some(0.0)).await.unwrap();
//                     let (db_result_sender, db_result_receiver) = oneshot::channel();
//                     db_sender.send(DbCommand::InsertDocument 
//                     { 
//                         doc_id: card.id.clone(),
//                         publication_date: card.publish_date_short,
//                         eo_number: card.eo_number,
//                         complex_name: card.complex_name,
//                         summary: Some(summarization),
//                         respond: db_result_sender,
//                         pages_count: card.pages_count as i32
//                     }).await?;
//                     match db_result_receiver.await?
//                     {
//                         Ok(_) => info!("Document {} saved to DB", card.id),
//                         Err(e) => error!("Failed to save document {} to DB: {}", card.id, e),
//                     }
//                 }
//                 Err(e) => 
//                 {
//                     error!("Failed to query DB for document {}: {}", card.eo_number, e);
//                 }
//             }
            
//         }
//         ShedulerNew::start(Duration::from_mins(config.check_period_min as u64)).await?;    
//     }
// }


#[cfg(test)]
mod tests
{
    use super::*;
    use crate::configuration::test_configuration;
    use arc_swap::ArcSwap;
    use tracing::info;
use utilites::Date;
    use std::sync::Arc;



    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    /// Распознавание страницы Tesseract по PDF с портала; PDF больше лимита - ошибка
    #[tokio::test]
    #[ignore = "ходит на pravo.gov.ru, запуск: cargo test -p summarization-core tesseract_page_text -- --ignored"]
    async fn tesseract_page_text()
    {
        crate::logger::init();
        let portal = Arc::new(PortalService::create_reqwest_service(publication_core::test_configuration()));
        let card = portal.fetch_document("0001202611240012").await.unwrap();
        let database = std::env::temp_dir().join(format!("tesseract_page_text_{}.sq3", std::process::id()));
        let mut config = test_configuration();
        config.storage.database = database.display().to_string();
        // модель недоступна: ответ должен прийти от Tesseract
        config.ai.url = "http://127.0.0.1:9".to_owned();
        let service = SummarizationService::new(Arc::new(config.clone()), AiService::new(config.ai.clone()), Arc::clone(&portal)).await.unwrap();
        let pages = DocumentPages::new(&service, &card, service.ai_service.clone());
        let (text, tokens) = pages.recognize(1).await.unwrap();
        let words = text.split_whitespace().collect::<Vec<_>>().join(" ");
        assert!(words.contains("О признании утратившим силу пункта 34 перечня российских кредитных организаций"), "{words}");
        assert_eq!(tokens, ocr_core::estimate_tokens(&text));
        // текст попал в кэш, PDF для кэша не нужен
        let pdf = pages.pdf.get().unwrap().clone();
        assert_eq!(service.page_text(&card, &pdf, 1, Priority::Low, false).await.unwrap(), text);
        // распознавание из готового PDF (как в проверках)
        assert_eq!(service.page_text(&card, &pdf, 1, Priority::Low, true).await.unwrap(), text);

        // PDF больше лимита - ошибка документа, модель не подключается (сразу, без повтора)
        config.ocr.max_pdf_mb = 0;
        config.storage.database = format!("{}_2", database.display());
        let service = SummarizationService::new(Arc::new(config.clone()), AiService::new(config.ai.clone()), portal).await.unwrap();
        let start = std::time::Instant::now();
        let error = format!("{:#}", DocumentPages::new(&service, &card, service.ai_service.clone()).recognize(1).await.unwrap_err());
        assert!(error.contains("больше 0 МБ") && !error.contains("AI API"), "{error}");
        assert!(start.elapsed() < Duration::from_secs(10), "без повтора: {:?}", start.elapsed());
        let _ = std::fs::remove_file(&database);
        let _ = std::fs::remove_file(&config.storage.database);
    }

    #[tokio::test]
    #[ignore = "ходит на pravo.gov.ru и в llama, запуск: cargo test -- --ignored"]
    async fn test_recognition()
    {
        crate::logger::init();
        let config = ArcSwap::new(Arc::new(test_configuration()));
        let service = PortalService::create_reqwest_service(publication_core::test_configuration());
        let date = Date::parse("24-06-2026").unwrap();
        let result = service.search_documents(&date).await.unwrap();
        info!("Fetched {} documents for date {}", result.len(), date);
        let ai_service = AiService::new(config.load().ai.clone());
        for doc in result
        {
            let mut texts = String::new();
            for page in 1..=doc.pages_count
            {
                let png = service.get_png(&doc.id, page).await.unwrap();
                let image = ai_core::png_data_url(&png);
                let text = ai_service.recognize_image(&image, "Распознай весь текст с этого изображения. Запиши его в markdown формате, используй заголовки списки и таблицы, вместо '\n' используй кодировку юникода U+000A, без комментариев, закончи, когда текст на изображении кончится", Some(0.0), None).await.unwrap().content;
                std::fs::write(format!("document_{}_page_{}.png", doc.number, page), &png).unwrap();
                std::fs::write(format!("document_{}_page_{}.md", doc.number, page), &text).unwrap();
                texts.push_str(&text);
                info!("Fetched PNG for document {} page {}: {} bytes", doc.number, page, png.len());
            }
            let command = format!("Составь краткое содержание этого документа в 2-6 предложениях, начинай в подобном формате (например если федеральный закон): \"Федеральный закон № 133-ФЗ от 25 мая 2026 года... и дальше содержание документа\", не дополняй кем подписан документ и где, так же не уточняй кем принят или одобрен, нужно только краткое содержание текста. Делай на основе следующего текста: {}", texts);
            let message = MessageWithContent
            {
                role: "user".to_owned(),
                content: vec![serde_json::json!({
                    "type": "text",
                    "text": command
                })]
            };
            let summarization = ai_service.chat(vec![message], Some(0.0)).await.unwrap();
            texts.clear();
            std::fs::write(format!("document_{}_summarization.md", doc.id), &summarization).unwrap();
        }

    }

}