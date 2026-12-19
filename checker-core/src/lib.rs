//! Проверки опубликованных документов (пустые страницы и др.) с отчетами, которые хранятся `report_days` дней.
//!
//! Проверяются все документы, опубликованные за день (без фильтра подписантов суммаризации, включая
//! региональные). Проверки выполняются по очереди одним воркером. По расписанию: при старте и каждую ночь в `run_at`
//! проверяются прошедшие `retro_days` дней, за которые еще нет отчета (отчет по расписанию - один на день).
//! Вручную - через API за дату или период.
//! Если проверке нужна модель, она работает через `AiService` с `Priority::Low` и ждет суммаризацию.
//! Каждое изменение отчета отправляется подписчикам [`CheckerService::subscribe`], проверку можно отменить
//! [`CheckerService::cancel`].

mod checks;
pub mod configuration;
mod store;

use std::{collections::HashSet, future::Future, sync::{Arc, Mutex}, time::Duration};

use anyhow::Context;
use futures::StreamExt;
use arc_swap::ArcSwap;
use chrono::{Days, Local, NaiveDate, NaiveDateTime, NaiveTime, TimeDelta};
use publication_core::{PdfDownload, PortalService, PublicationDocumentCard};
pub use ocr_core::{FrameSettings, PageCleanup, PageLayout, PdfDocument, Rotation};
use shared::{CheckReportInfo, CheckReportResponse, DocumentRecheckInfo, ReportStatus, ReportTrigger};
use tokio::sync::{broadcast, mpsc, watch};
use tracing::{error, info, warn};

pub use configuration::CheckerConfiguration;
use checks::Outcome;
use store::{ReportStore, naive_to_date};

/// очередь проверок, ожидающих воркер
const JOB_QUEUE: usize = 64;
/// изменения отчетов для подписчиков, отставший подписчик пропускает старые
const EVENTS: usize = 64;

/// Откуда берутся документы и страницы (порт). Адаптер к порталу - [`PortalService`]
pub trait DocumentSource: Send + Sync + 'static
{
    /// все документы, опубликованные в этот день
    fn documents(&self, date: NaiveDate) -> impl Future<Output = anyhow::Result<Vec<PublicationDocumentCard>>> + Send;
    /// актуальная карточка документа
    fn document(&self, eo_number: &str) -> impl Future<Output = anyhow::Result<PublicationDocumentCard>> + Send;
    /// PDF документа, не больше `max_bytes`
    fn pdf(&self, card: &PublicationDocumentCard, max_bytes: u64) -> impl Future<Output = anyhow::Result<PdfDownload>> + Send;
}

impl DocumentSource for PortalService
{
    async fn documents(&self, date: NaiveDate) -> anyhow::Result<Vec<PublicationDocumentCard>>
    {
        self.search_all_documents(&naive_to_date(date)).await
    }
    async fn document(&self, eo_number: &str) -> anyhow::Result<PublicationDocumentCard>
    {
        self.fetch_document(eo_number).await
    }
    async fn pdf(&self, card: &PublicationDocumentCard, max_bytes: u64) -> anyhow::Result<PdfDownload>
    {
        self.get_pdf(card, max_bytes).await
    }
}

/// Текст страниц документов (порт). Реализация - суммаризация: кэш страниц или распознавание Tesseract по PDF
/// (подстраховка страницы - модель с `Priority::Low`, чтобы проверки не мешали суммаризации)
pub trait PageModel: Send + Sync + 'static
{
    /// ответ модели на вопрос `prompt` по изображению страницы (без кэша); `schema` - JSON-схема ответа,
    /// по ней модель ограничивается при генерации (если включено в `ai.structured_output`)
    fn ask_page(&self, card: &PublicationDocumentCard, page: u32, prompt: &str, schema: Option<&serde_json::Value>) -> impl Future<Output = anyhow::Result<String>> + Send;
    /// ответ модели на вопрос `prompt` по изображению `png` (фрагмент страницы). По умолчанию - по всей
    /// первой странице ([`Self::ask_page`])
    fn ask_image(&self, card: &PublicationDocumentCard, _png: Vec<u8>, prompt: &str, schema: Option<&serde_json::Value>) -> impl Future<Output = anyhow::Result<String>> + Send
    {
        self.ask_page(card, 1, prompt, schema)
    }
    /// текст страницы из уже скачанного PDF документа. `fresh` - распознать заново, без кэша (повторная
    /// проверка: документ могли заменить)
    fn page_text(&self, card: &PublicationDocumentCard, pdf: &PdfDocument, page: u32, fresh: bool) -> impl Future<Output = anyhow::Result<String>> + Send;
    /// текст страницы с рамками символов (Tesseract, без кэша) - для подсветки отличий на изображении.
    /// `cleanup` - очистка страницы перед распознаванием (штампы, пыль скана). По умолчанию рамок нет: отличия
    /// показываются только текстом
    fn page_layout(&self, _pdf: &PdfDocument, _page: u32, _cleanup: PageCleanup) -> impl Future<Output = anyhow::Result<PageLayout>> + Send
    {
        async { Err(anyhow::anyhow!("рамки символов не поддерживаются")) }
    }
    /// распознанные вырезки наименования страницы (детектор наименования), рамки символов в долях страницы.
    /// По умолчанию детектора нет - пусто
    fn title_layouts(&self, _pdf: &PdfDocument, _page: u32, _cleanup: PageCleanup) -> impl Future<Output = anyhow::Result<Vec<PageLayout>>> + Send
    {
        async { Ok(Vec::new()) }
    }
    /// поворот, нужный странице для правильной ориентации текста (Tesseract без кэша): быстро в пониженном
    /// разрешении (часть повернутых страниц пропускается) или `precise` - в обычном.
    /// По умолчанию поворот не определяется - страницы считаются ровными
    fn page_rotation(&self, _pdf: &PdfDocument, _page: u32, _precise: bool) -> impl Future<Output = anyhow::Result<Rotation>> + Send
    {
        async { Ok(Rotation::None) }
    }
}

/// Проверка в очереди
struct Job
{
    report_id: i64,
    from: NaiveDate,
    to: NaiveDate,
}

/// Событие для подписчиков
#[derive(Debug, Clone)]
pub enum CheckerEvent
{
    /// отчет изменился
    Report(CheckReportInfo),
    /// документ проверен повторно
    Rechecked(DocumentRecheckInfo),
    /// отчет удален
    Deleted(i64),
    /// документ отмечен «сверено» (`verified_at`) или отметка снята
    Verified { eo_number: String, verified_at: Option<utilites::Date> },
}

/// Результат запроса повторной проверки
#[derive(Debug, PartialEq, Eq)]
pub enum Recheck
{
    Started,
    /// документа нет в отчете
    NotFound,
    AlreadyRunning,
}

/// Результат запроса отмены
#[derive(Debug, PartialEq, Eq)]
pub enum Cancel
{
    /// отчет был в очереди и отменен
    Cancelled,
    /// отчет выполняется, остановится на текущем документе
    Stopping,
    NotFound,
    /// отчет уже завершен с этим статусом
    Finished(ReportStatus),
}

/// Результат запроса продолжения отчета
#[derive(Debug, PartialEq, Eq)]
pub enum Resume
{
    Queued,
    NotFound,
    /// продолжаются только прерванные (`failed`) и отмененные
    NotResumable(ReportStatus),
}

/// Результат запроса удаления отчета
#[derive(Debug, PartialEq, Eq)]
pub enum Delete
{
    Deleted,
    NotFound,
    /// отчет в очереди или выполняется, сначала его нужно отменить
    Active(ReportStatus),
}

/// сколько дней периода запрашивается у портала одновременно
const DAYS_PARALLEL: usize = 4;

pub struct CheckerService<S: DocumentSource, T: PageModel>
{
    source: Arc<S>,
    texts: Arc<T>,
    store: ReportStore,
    /// подбираемые параметры меняются без перезапуска ([`CheckerService::set_settings`]), чтение без блокировок
    configuration: ArcSwap<CheckerConfiguration>,
    jobs: mpsc::Sender<Job>,
    events: broadcast::Sender<CheckerEvent>,
    /// документы (отчет, ЕО номер), которые сейчас проверяются повторно
    rechecking: Mutex<HashSet<(i64, String)>>,
    /// id выполняемого отчета, который нужно остановить. watch хранит последнее значение: отмена,
    /// пришедшая до начала ожидания воркером, не теряется
    cancel: watch::Sender<i64>,
}

impl<S: DocumentSource, T: PageModel> CheckerService<S, T>
{
    /// Открывает хранилище отчетов, запускает воркер и (если включено) расписание
    pub async fn start(configuration: CheckerConfiguration, source: Arc<S>, texts: Arc<T>, database: &str) -> anyhow::Result<Arc<Self>>
    {
        let store = ReportStore::open(database).await?;
        let interrupted = store.interrupt_unfinished().await?;
        let (jobs, receiver) = mpsc::channel(JOB_QUEUE);
        let service = Arc::new(Self
        {
            source, texts, store, jobs,
            configuration: ArcSwap::from_pointee(configuration),
            events: broadcast::channel(EVENTS).0,
            cancel: watch::Sender::new(0),
            rechecking: Mutex::new(HashSet::new()),
        });
        tokio::spawn(Arc::clone(&service).worker(receiver));
        // прерванные остановкой продолжаются с места остановки до расписания: иначе оно создало бы новые отчеты за те же дни
        if !interrupted.is_empty()
        {
            warn!("Проверки документов: продолжение {} отчетов, прерванных остановкой сервиса: {:?}", interrupted.len(), interrupted);
        }
        for id in interrupted
        {
            if let Err(e) = service.resume(id).await
            {
                error!("Не удалось продолжить отчет проверки {}: {:#}", id, e);
            }
        }
        // ротация отчетов не зависит от расписания проверок
        tokio::spawn(Arc::clone(&service).cleanup_daily());
        if service.configuration.load().scheduled
        {
            tokio::spawn(Arc::clone(&service).schedule());
        }
        Ok(service)
    }

    /// Ошибка периода ручной проверки для ответа клиенту
    pub fn validate_period(&self, from: NaiveDate, to: NaiveDate) -> Result<(), String>
    {
        let today = Local::now().date_naive();
        if from > to
        {
            return Err(format!("Начало периода {} позже конца {}", from, to));
        }
        if to > today
        {
            return Err(format!("Конец периода {} еще не наступил", to));
        }
        let days = (to - from).num_days() + 1;
        let max_period_days = self.configuration.load().max_period_days;
        if days > i64::from(max_period_days)
        {
            return Err(format!("Период {} дней больше допустимого ({} дней)", days, max_period_days));
        }
        Ok(())
    }

    /// Ставит ручную проверку периода в очередь, возвращает id отчета
    pub async fn run_manual(&self, from: NaiveDate, to: NaiveDate) -> anyhow::Result<i64>
    {
        self.enqueue(from, to, ReportTrigger::Manual).await
    }

    /// Текущие подбираемые параметры проверок
    pub fn settings(&self) -> shared::CheckerSettings
    {
        self.configuration.load().settings()
    }

    /// Новые подбираемые параметры (уже проверенные). Применяются со следующего документа, документ, который
    /// проверяется сейчас, досчитывается со старыми
    pub fn set_settings(&self, settings: shared::CheckerSettings)
    {
        self.configuration.rcu(|current| current.with_settings(&settings));
        info!("Параметры проверок изменены: {:?}", settings);
    }

    /// Подписанты проверок (пусто - все документы дня) и `exclude`: документы перечисленных не проверяются
    pub fn signatories(&self) -> (Vec<publication_core::SignatoryFilter>, bool)
    {
        let cfg = self.configuration.load();
        (cfg.signatories.clone(), cfg.signatories_exclude)
    }

    /// Новые подписанты (уже проверенные), применяются со следующего прогона
    pub fn set_signatories(&self, signatories: Vec<publication_core::SignatoryFilter>, exclude: bool)
    {
        info!("Подписанты проверок изменены: {}", match (signatories.is_empty(), exclude)
        {
            (true, _) => "все документы".to_owned(),
            (false, false) => format!("проверяются {}", signatories.len()),
            (false, true) => format!("не проверяются {}", signatories.len()),
        });
        self.configuration.rcu(|current| CheckerConfiguration { signatories: signatories.clone(), signatories_exclude: exclude, ..CheckerConfiguration::clone(current) });
    }

    /// Подписка на изменения отчетов и итоги повторных проверок
    pub fn subscribe(&self) -> broadcast::Receiver<CheckerEvent>
    {
        self.events.subscribe()
    }

    fn publish(&self, report: CheckReportInfo)
    {
        // нет подписчиков - не ошибка
        let _ = self.events.send(CheckerEvent::Report(report));
    }

    /// Повторная проверка документа из отчета, выполняется сразу (не в очереди отчетов): карточка заново
    /// берется с портала, страницы заново скачиваются и распознаются. Результаты документа в отчете заменяются,
    /// итог - событие [`CheckerEvent::Rechecked`]
    pub async fn recheck(self: &Arc<Self>, report_id: i64, eo_number: String) -> anyhow::Result<Recheck>
    {
        if !self.store.has_document(report_id, &eo_number).await?
        {
            return Ok(Recheck::NotFound);
        }
        let key = (report_id, eo_number);
        if !self.rechecking.lock().unwrap_or_else(|e| e.into_inner()).insert(key.clone())
        {
            return Ok(Recheck::AlreadyRunning);
        }
        info!("Повторная проверка документа {} из отчета {}", key.1, report_id);
        let service = Arc::clone(self);
        tokio::spawn(async move { service.run_recheck(key).await });
        Ok(Recheck::Started)
    }

    async fn run_recheck(&self, key: (i64, String))
    {
        let (report_id, eo_number) = &key;
        let result = async
        {
            let card = self.source.document(eo_number).await.context("Не удалось получить документ с портала")?;
            let outcomes = self.check_document(&card, true).await;
            let report = self.store.replace_results(*report_id, &card, &outcomes).await?;
            anyhow::Ok((card, outcomes, report))
        }.await;
        let recheck = match result
        {
            Ok((card, outcomes, report)) =>
            {
                self.publish(report);
                let valid = !outcomes.iter().any(Outcome::is_problem);
                info!("Повторная проверка документа {}: {}", eo_number, if valid { "без проблем" } else { "проблемы остались" });
                DocumentRecheckInfo { report_id: *report_id, eo_number: eo_number.clone(), complex_name: card.complex_name, valid, error: None }
            }
            Err(e) =>
            {
                warn!("Повторная проверка документа {}: {:#}", eo_number, e);
                DocumentRecheckInfo { report_id: *report_id, eo_number: eo_number.clone(), complex_name: String::new(), valid: false, error: Some(format!("{:#}", e)) }
            }
        };
        // до события: получив итог, клиент может сразу запустить проверку снова
        self.rechecking.lock().unwrap_or_else(|e| e.into_inner()).remove(&key);
        let _ = self.events.send(CheckerEvent::Rechecked(recheck));
    }

    /// Отметка оператора «сверено» (документ проверен, ошибкой не является) ставится или снимается.
    /// `false` - документа нет ни в одном отчете. Событие [`CheckerEvent::Verified`] и обновления отчетов с документом
    pub async fn verify(&self, eo_number: String, verified: bool) -> anyhow::Result<bool>
    {
        let Some((verified_at, reports)) = self.store.set_verified(&eo_number, verified).await?
        else
        {
            return Ok(false);
        };
        info!("Документ {}: {}", eo_number, if verified { "сверен оператором" } else { "отметка «сверено» снята" });
        let _ = self.events.send(CheckerEvent::Verified { eo_number, verified_at });
        for report in reports
        {
            self.publish(report);
        }
        Ok(true)
    }

    /// Отмена проверки: в очереди - сразу, выполняемая останавливается на текущем документе,
    /// результаты уже проверенных документов остаются в отчете
    pub async fn cancel(&self, id: i64) -> anyhow::Result<Cancel>
    {
        if let Some(report) = self.store.cancel_queued(id).await?
        {
            info!("Отчет проверки {} отменен в очереди", id);
            self.publish(report);
            return Ok(Cancel::Cancelled);
        }
        Ok(match self.store.status(id).await?
        {
            None => Cancel::NotFound,
            // Queued - воркер взял отчет между отменой в очереди и чтением статуса
            Some(ReportStatus::Running | ReportStatus::Queued) =>
            {
                info!("Отчет проверки {} останавливается", id);
                self.cancel.send_replace(id);
                Cancel::Stopping
            }
            Some(status) => Cancel::Finished(status),
        })
    }

    /// Удаление завершенного отчета (выполнен, неудачный, отменен) вместе с результатами. Отчет по расписанию
    /// за день в пределах `retro_days` при следующем запуске расписания проверяется заново
    pub async fn delete(&self, id: i64) -> anyhow::Result<Delete>
    {
        Ok(match self.store.delete_report(id).await?
        {
            None => Delete::NotFound,
            Some(Err(status)) => Delete::Active(status),
            Some(Ok(())) =>
            {
                info!("Отчет проверки {} удален", id);
                let _ = self.events.send(CheckerEvent::Deleted(id));
                Delete::Deleted
            }
        })
    }

    /// Продолжение прерванного или отмененного отчета с места остановки: документы периода берутся с портала
    /// заново, уже проверенные пропускаются, счетчики продолжаются
    pub async fn resume(&self, id: i64) -> anyhow::Result<Resume>
    {
        let Some(report) = self.store.resume(id).await?
        else
        {
            return Ok(match self.store.status(id).await?
            {
                None => Resume::NotFound,
                Some(status) => Resume::NotResumable(status),
            });
        };
        // отмена хранит id последнего отмененного отчета: без сброса продолженный отчет сразу отменился бы снова.
        // Отчет сейчас в очереди, а не выполняется - сброс не теряет отмену выполняемого
        self.cancel.send_if_modified(|cancelled| std::mem::replace(cancelled, if *cancelled == id { 0 } else { *cancelled }) == id);
        let (from, to) = (report.date_from.as_naive_datetime().date(), report.date_to.as_naive_datetime().date());
        info!("Отчет проверки {} продолжается: проверено {} из {}", id, report.processed, report.documents);
        self.send_job(report, from, to).await?;
        Ok(Resume::Queued)
    }

    pub async fn reports(&self) -> anyhow::Result<Vec<CheckReportInfo>>
    {
        self.store.reports().await
    }

    pub async fn report(&self, id: i64) -> anyhow::Result<Option<CheckReportResponse>>
    {
        Ok(self.store.report(id).await?.map(|(report, results)| CheckReportResponse { report, results }))
    }

    /// Статистика проверок за период `from..=to` (дата публикации) по органам и видам документов, наименования
    /// не заполнены. Документ считается один раз, по последней проверке
    pub async fn stats(&self, from: NaiveDate, to: NaiveDate) -> anyhow::Result<shared::CheckStatsResponse>
    {
        Ok(shared::CheckStatsResponse { rows: self.store.stats(from, to).await? })
    }

    async fn enqueue(&self, from: NaiveDate, to: NaiveDate, trigger: ReportTrigger) -> anyhow::Result<i64>
    {
        let report = self.store.create_report(from, to, trigger).await?;
        let report_id = report.id;
        self.send_job(report, from, to).await?;
        info!("Проверка документов с {} по {} поставлена в очередь, отчет {}", from, to, report_id);
        Ok(report_id)
    }

    /// Отчет в статусе `queued` - воркеру
    async fn send_job(&self, report: CheckReportInfo, from: NaiveDate, to: NaiveDate) -> anyhow::Result<()>
    {
        let report_id = report.id;
        self.publish(report);
        if let Err(e) = self.jobs.try_send(Job { report_id, from, to })
        {
            let message = match e
            {
                mpsc::error::TrySendError::Full(_) => "Очередь проверок заполнена, повторите позже",
                mpsc::error::TrySendError::Closed(_) => "Воркер проверок остановлен",
            };
            self.publish(self.store.finish(report_id, ReportStatus::Failed, Some(message)).await?);
            anyhow::bail!(message);
        }
        Ok(())
    }

    async fn worker(self: Arc<Self>, mut jobs: mpsc::Receiver<Job>)
    {
        while let Some(job) = jobs.recv().await
        {
            let report_id = job.report_id;
            let trigger = match self.store.claim(report_id).await
            {
                Ok(Some(report)) =>
                {
                    let trigger = report.trigger;
                    self.publish(report);
                    trigger
                }
                // отменен в очереди
                Ok(None) => continue,
                Err(e) =>
                {
                    error!("{:#}", e);
                    continue;
                }
            };
            let mut cancel = self.cancel.subscribe();
            let cancelled = async move
            {
                // отправитель живет в сервисе, ошибки не бывает; на всякий случай без отмены
                if cancel.wait_for(|id| *id == report_id).await.is_err()
                {
                    std::future::pending::<()>().await;
                }
            };
            // при отмене прерывается текущий документ: скачивание страниц и запрос к модели
            let (status, error) = tokio::select!
            {
                result = self.run_job(job, trigger) => match result
                {
                    Ok(warning) => (ReportStatus::Done, warning),
                    Err(e) =>
                    {
                        error!("Отчет проверки {} завершился ошибкой: {:#}", report_id, e);
                        (ReportStatus::Failed, Some(format!("{:#}", e)))
                    }
                },
                _ = cancelled =>
                {
                    info!("Отчет проверки {} отменен", report_id);
                    (ReportStatus::Cancelled, None)
                }
            };
            match self.store.finish(report_id, status, error.as_deref()).await
            {
                Ok(report) => self.publish(report),
                Err(e) => error!("{:#}", e),
            }
        }
    }

    /// Проверяет документы периода. `Ok(Some)` - отчет выполнен, но не за все дни удалось получить документы
    async fn run_job(&self, job: Job, trigger: ReportTrigger) -> anyhow::Result<Option<String>>
    {
        let mut documents: Vec<PublicationDocumentCard> = Vec::new();
        let mut failed_days = Vec::new();
        // портал ответил, но документов за день нет: оператору видно, что день не пропущен из-за ошибки
        let mut empty_days = Vec::new();
        // день - ~5 запросов к порталу (по 200 документов), за период в несколько недель по очереди это минуты:
        // дни запрашиваются по несколько сразу, порядок дней сохраняется
        let mut days = futures::stream::iter(job.from.iter_days().take_while(|d| *d <= job.to))
            .map(|day| async move { (day, self.source.documents(day).await) })
            .buffered(DAYS_PARALLEL);
        while let Some((day, result)) = days.next().await
        {
            match result
            {
                Ok(docs) if docs.is_empty() => empty_days.push(day.to_string()),
                Ok(docs) => documents.extend(docs),
                Err(e) =>
                {
                    warn!("Проверка документов: не удалось получить документы за {}: {:#}", day, e);
                    failed_days.push(day.to_string());
                }
            }
        }
        drop(days);
        // документ может попасть в выдачу нескольких дней
        let mut seen = HashSet::with_capacity(documents.len());
        documents.retain(|d| seen.insert(d.eo_number.clone()));
        drop(seen);
        if documents.is_empty() && !failed_days.is_empty()
        {
            anyhow::bail!("{}", days_note(&failed_days, &empty_days).unwrap_or_default());
        }
        // продолжение прерванного отчета: проверенные документы уже в результатах
        let checked = self.store.checked_documents(job.report_id).await?;
        if !checked.is_empty()
        {
            info!("Отчет проверки {}: {} документов уже проверено, продолжение", job.report_id, checked.len());
        }
        // фильтр подписантов проверок (пусто - все документы дня, `signatories_exclude` - кроме перечисленных); снимок на весь прогон. Уже проверенные
        // остаются в отчете, даже если список подписантов сменился: их результаты в отчете и в счетчиках
        let filter = self.configuration.load_full();
        if !filter.signatories.is_empty()
        {
            let found = documents.len();
            documents.retain(|d| checked.contains(&d.eo_number) || filter.accepts(&d.signatory_authority_id, &d.document_type_id));
            info!("Отчет проверки {}: подписанты проверок{} - {} из {} документов", job.report_id,
                if filter.signatories_exclude { " (исключение)" } else { "" }, documents.len(), found);
        }
        // прогресс по страницам документов (проверяются все страницы PDF). Прогресс проверенных пересчитывается
        // так же (до обновления сервиса у длинных документов считалась только первая страница)
        let check_pages: Vec<u32> = documents.iter().map(|d| d.pages_count).collect();
        let pages: u64 = check_pages.iter().map(|&p| u64::from(p)).sum();
        let (processed, pages_processed) = documents.iter().zip(&check_pages)
            .filter(|(d, _)| checked.contains(&d.eo_number))
            .fold((0, 0u64), |(n, p), (_, &pages)| (n + 1, p + u64::from(pages)));
        info!("Отчет проверки {}: {} документов ({} страниц) с {} по {}", job.report_id, documents.len(), pages, job.from, job.to);
        self.publish(self.store.set_documents(job.report_id, documents.len(), pages, processed, pages_processed).await?);
        // по расписанию проверяются только новые документы: проверенные в других отчетах за этот день (ручной
        // проверкой и т.п.) копируются. Ручная проверка проверяет все заново - ее запускают и чтобы пересчитать
        // день с новыми параметрами
        let reusable = match trigger
        {
            ReportTrigger::Schedule => self.store.reusable_results(job.report_id, job.from, job.to).await?,
            ReportTrigger::Manual => Default::default(),
        };
        let mut copied = 0;
        for (card, &pages) in documents.iter().zip(&check_pages).filter(|(d, _)| !checked.contains(&d.eo_number))
        {
            if let Some(&source) = reusable.get(&card.eo_number)
            {
                self.publish(self.store.copy_results(job.report_id, source, card, pages).await
                    .with_context(|| format!("Документ {}", card.eo_number))?);
                copied += 1;
                continue;
            }
            let outcomes = self.check_document(card, false).await;
            let report = self.store.save_checked(job.report_id, card, pages, &outcomes).await
                .with_context(|| format!("Документ {}", card.eo_number))?;
            self.publish(report);
        }
        if copied > 0
        {
            info!("Отчет проверки {}: {} документов уже были проверены в других отчетах, результаты скопированы", job.report_id, copied);
        }
        Ok(days_note(&failed_days, &empty_days))
    }

    /// Все проверки документа по его PDF (скачивается один раз на все проверки). PDF не получен или больше
    /// `max_pdf_mb` - все проверки документа `error`. `fresh` - текст страниц распознается заново, без кэша
    async fn check_document(&self, card: &PublicationDocumentCard, fresh: bool) -> Vec<Outcome>
    {
        // снимок: параметры не меняются посреди проверки документа
        let cfg = self.configuration.load_full();
        let pdf = match self.load_pdf(card, cfg.max_pdf_mb).await
        {
            Ok(pdf) => pdf,
            Err(e) =>
            {
                let message = format!("{:#}", e);
                warn!("Проверка документа {}: {}", card.eo_number, message);
                let mut kinds = vec![shared::CheckKind::BlankPages];
                if cfg.title.enabled
                {
                    kinds.push(shared::CheckKind::Title);
                }
                kinds.push(shared::CheckKind::Pages);
                return kinds.into_iter().map(|kind| Outcome::new(kind, shared::CheckStatus::Error, Some(message.clone()), None)).collect();
            }
        };
        // пустые страницы - CPU, наименование - Tesseract и модель, поворот страниц - пул Tesseract: выполняются одновременно
        let blank = checks::blank_pages::run(&pdf, card, cfg.blank_page, cfg.pages_parallel);
        let title = async
        {
            match cfg.title.enabled
            {
                true => Some(checks::title::run(&*self.texts, card, &pdf, &cfg.title, fresh).await),
                false => None,
            }
        };
        let pages = checks::pages::run(&*self.texts, &pdf, card, cfg.pages, cfg.pages_parallel);
        let (blank, title, pages) = tokio::join!(blank, title, pages);
        let mut outcomes = Vec::with_capacity(3);
        outcomes.push(blank);
        outcomes.extend(title);
        outcomes.push(pages);
        outcomes
    }

    /// PDF документа: больше `max_pdf_mb` или PDF-образа нет (только ZIP или ничего) - ошибка сразу, ошибка загрузки или не PDF - повтор через 5 сек
    async fn load_pdf(&self, card: &PublicationDocumentCard, max_pdf_mb: u32) -> anyhow::Result<PdfDocument>
    {
        let max_bytes = u64::from(max_pdf_mb) * 1024 * 1024;
        let load = || async
        {
            match self.source.pdf(card, max_bytes).await?
            {
                PdfDownload::Loaded(data) => anyhow::Ok(Ok(PdfDocument::open(data)?)),
                PdfDownload::TooLarge { size } => Ok(Err(anyhow::anyhow!("PDF документа больше {} МБ ({} МБ, checker.max_pdf_mb), документ не проверяется",
                    max_pdf_mb, size.div_ceil(1024 * 1024)))),
                PdfDownload::Missing(missing) => Ok(Err(anyhow::anyhow!("{}, документ не проверяется", missing))),
            }
        };
        match load().await
        {
            Ok(result) => result,
            Err(e) =>
            {
                warn!("Проверка документа {}: {:#}, повтор через 5 сек", card.eo_number, e);
                tokio::time::sleep(Duration::from_secs(5)).await;
                load().await.context("Не удалось получить PDF документа")?
            }
        }
    }

    /// Ретро проверка при старте и ночная в `run_at`
    async fn schedule(self: Arc<Self>)
    {
        loop
        {
            self.enqueue_missing_days().await;
            let wait = until_next(Local::now().naive_local(), self.configuration.load().run_at);
            info!("Следующая проверка документов по расписанию через {} мин", wait.as_secs() / 60);
            tokio::time::sleep(wait).await;
        }
    }

    /// Ставит в очередь прошедшие дни, за которые нет отчета по расписанию
    async fn enqueue_missing_days(&self)
    {
        let today = Local::now().date_naive();
        let from = today - Days::new(self.configuration.load().retro_days);
        for day in from.iter_days().take_while(|d| *d < today)
        {
            match self.store.has_scheduled(day).await
            {
                Ok(true) => (),
                Ok(false) =>
                {
                    // прерванный (остановкой сервиса, ошибкой портала) продолжается, а не начинается заново
                    let result = match self.store.failed_scheduled(day).await
                    {
                        Ok(Some(id)) => self.resume(id).await.map(|_| ()),
                        Ok(None) => self.enqueue(day, day, ReportTrigger::Schedule).await.map(|_| ()),
                        Err(e) => Err(e),
                    };
                    if let Err(e) = result
                    {
                        error!("Не удалось поставить в очередь проверку за {}: {:#}", day, e);
                    }
                }
                Err(e) => error!("Ошибка чтения отчетов проверок: {:#}", e),
            }
        }
    }

    /// Удаление отчетов старше `report_days` при старте и раз в сутки
    async fn cleanup_daily(self: Arc<Self>)
    {
        let mut interval = tokio::time::interval(Duration::from_secs(24 * 3600));
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop
        {
            interval.tick().await;
            self.cleanup().await;
        }
    }

    async fn cleanup(&self)
    {
        let report_days = self.configuration.load().report_days;
        match self.store.delete_older_than(report_days).await
        {
            Ok(0) => (),
            Ok(deleted) => info!("Удалено {} отчетов проверок старше {} дней", deleted, report_days),
            Err(e) => error!("Ошибка удаления старых отчетов проверок: {:#}", e),
        }
    }
}

/// Сколько ждать до ближайшего `at` (сегодня, если еще не наступило, иначе завтра)
fn until_next(now: NaiveDateTime, at: NaiveTime) -> Duration
{
    let mut next = now.date().and_time(at);
    if next <= now
    {
        next += TimeDelta::days(1);
    }
    (next - now).to_std().unwrap_or(Duration::from_secs(60))
}

/// Примечание отчета о днях без документов: не получены (ошибка портала) и пустые (портал ответил, документов нет)
fn days_note(failed: &[String], empty: &[String]) -> Option<String>
{
    let failed = (!failed.is_empty()).then(|| format!("Не удалось получить документы за {}", failed.join(", ")));
    let empty = (!empty.is_empty()).then(|| format!("Документов за {} не найдено", empty.join(", ")));
    match (failed, empty)
    {
        (Some(failed), Some(empty)) => Some(format!("{failed}. {empty}")),
        (failed, empty) => failed.or(empty),
    }
}

#[cfg(test)]
mod tests
{
    #[test]
    fn days_note_separates_failed_and_empty()
    {
        let days = |d: &[&str]| d.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(super::days_note(&[], &[]), None);
        assert_eq!(super::days_note(&[], &days(&["2026-03-29"])).as_deref(), Some("Документов за 2026-03-29 не найдено"));
        assert_eq!(super::days_note(&days(&["2026-03-31"]), &days(&["2026-03-29", "2026-03-30"])).as_deref(),
            Some("Не удалось получить документы за 2026-03-31. Документов за 2026-03-29, 2026-03-30 не найдено"));
    }

    use bytes::Bytes;
    /// PDF из `pages` страниц 300x400 pt: белые или с темным блоком на большую часть листа ("текст")
    pub(crate) fn test_pdf(pages: usize, ink: bool) -> Bytes
    {
        let content = if ink { "0 g 40 60 220 280 re f" } else { "" };
        let mut objects = vec![
            "<< /Type /Catalog /Pages 2 0 R >>".to_owned(),
            format!("<< /Type /Pages /Kids [{}] /Count {} >>", (0..pages).map(|i| format!("{} 0 R", 3 + 2 * i)).collect::<Vec<_>>().join(" "), pages),
        ];
        for i in 0..pages
        {
            objects.push(format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 400] /Contents {} 0 R /Resources << >> >>", 4 + 2 * i));
            objects.push(format!("<< /Length {} >>\nstream\n{}\nendstream", content.len(), content));
        }
        let mut pdf = String::from("%PDF-1.4\n");
        let mut offsets = Vec::with_capacity(objects.len());
        for (i, object) in objects.iter().enumerate()
        {
            offsets.push(pdf.len());
            pdf.push_str(&format!("{} 0 obj\n{}\nendobj\n", i + 1, object));
        }
        let xref = pdf.len();
        pdf.push_str(&format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1));
        for offset in offsets
        {
            pdf.push_str(&format!("{:010} 00000 n \n", offset));
        }
        pdf.push_str(&format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{}\n%%EOF\n", objects.len() + 1, xref));
        Bytes::from(pdf)
    }

    #[test]
    fn test_pdf_renders()
    {
        let blank = PdfDocument::open(test_pdf(3, false)).unwrap();
        assert_eq!(blank.page_count(), 3);
        let page = blank.render_gray(2, 72).unwrap();
        assert_eq!((page.width, page.height), (300, 400));
        assert!(page.pixels.iter().all(|&p| p == 255));
        let page = PdfDocument::open(test_pdf(1, true)).unwrap().render_gray(1, 72).unwrap();
        assert!(page.pixels.iter().filter(|&&p| p < 128).count() > 50_000);
    }

    use super::*;

    fn dt(s: &str) -> NaiveDateTime
    {
        NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M").unwrap()
    }

    /// документы находятся, а страницы не скачиваются никогда - проверка документа "висит"
    struct Stuck;
    impl DocumentSource for Stuck
    {
        async fn documents(&self, _: NaiveDate) -> anyhow::Result<Vec<PublicationDocumentCard>>
        {
            Ok(vec![store::test_card("1"), store::test_card("2")])
        }
        async fn document(&self, eo_number: &str) -> anyhow::Result<PublicationDocumentCard>
        {
            Ok(store::test_card(eo_number))
        }
        async fn pdf(&self, _: &PublicationDocumentCard, _: u64) -> anyhow::Result<publication_core::PdfDownload>
        {
            std::future::pending().await
        }
    }
    impl PageModel for Stuck
    {
        async fn page_text(&self, _: &PublicationDocumentCard, _: &PdfDocument, _: u32, _: bool) -> anyhow::Result<String>
        {
            std::future::pending().await
        }
        async fn ask_page(&self, _: &PublicationDocumentCard, _: u32, _: &str, _: Option<&serde_json::Value>) -> anyhow::Result<String>
        {
            std::future::pending().await
        }
    }

    async fn wait_for(events: &mut broadcast::Receiver<CheckerEvent>, what: impl Fn(&CheckReportInfo) -> bool) -> CheckReportInfo
    {
        tokio::time::timeout(Duration::from_secs(10), async
        {
            loop
            {
                if let CheckerEvent::Report(report) = events.recv().await.unwrap()
                    && what(&report)
                {
                    return report;
                }
            }
        }).await.expect("событие отчета не пришло")
    }

    #[tokio::test]
    async fn cancel_queued_and_running()
    {
        let path = std::env::temp_dir().join(format!("checker-cancel-{}.sq3", std::process::id()));
        let configuration = CheckerConfiguration { scheduled: false, ..CheckerConfiguration::default() };
        let source = Arc::new(Stuck);
        let service = CheckerService::start(configuration, Arc::clone(&source), source, path.to_str().unwrap()).await.unwrap();
        let mut events = service.subscribe();
        let day = Local::now().date_naive() - Days::new(1);

        let running = service.run_manual(day, day).await.unwrap();
        let queued = service.run_manual(day, day).await.unwrap();
        wait_for(&mut events, |r| r.id == running && r.documents == 2).await;

        assert_eq!(service.cancel(queued).await.unwrap(), Cancel::Cancelled);
        let report = wait_for(&mut events, |r| r.id == queued && r.status != ReportStatus::Queued).await;
        assert_eq!(report.status, ReportStatus::Cancelled);

        assert_eq!(service.cancel(running).await.unwrap(), Cancel::Stopping);
        let report = wait_for(&mut events, |r| r.id == running && r.status != ReportStatus::Running).await;
        assert_eq!((report.status, report.processed), (ReportStatus::Cancelled, 0));
        assert_eq!(service.cancel(running).await.unwrap(), Cancel::Finished(ReportStatus::Cancelled));
        assert_eq!(service.cancel(running + 100).await.unwrap(), Cancel::NotFound);

        // воркер свободен, отмененный в очереди отчет пропущен - следующая проверка запускается
        let next = service.run_manual(day, day).await.unwrap();
        wait_for(&mut events, |r| r.id == next && r.status == ReportStatus::Running).await;
        for suffix in ["", "-wal", "-shm"]
        {
            let _ = std::fs::remove_file(format!("{}{}", path.display(), suffix));
        }
    }

    #[tokio::test]
    async fn recheck_document_once_at_a_time()
    {
        let path = std::env::temp_dir().join(format!("checker-recheck-{}.sq3", std::process::id()));
        let configuration = CheckerConfiguration { scheduled: false, ..CheckerConfiguration::default() };
        let source = Arc::new(Stuck);
        let service = CheckerService::start(configuration, Arc::clone(&source), source, path.to_str().unwrap()).await.unwrap();
        let day = Local::now().date_naive() - Days::new(1);
        let report = service.store.create_report(day, day, ReportTrigger::Manual).await.unwrap();
        let outcome = Outcome::new(shared::CheckKind::BlankPages, shared::CheckStatus::Error, None, None);
        service.store.save_results(report.id, &store::test_card("1"), &[outcome]).await.unwrap();

        assert_eq!(service.recheck(report.id, "2".to_owned()).await.unwrap(), Recheck::NotFound);
        assert_eq!(service.recheck(report.id + 1, "1".to_owned()).await.unwrap(), Recheck::NotFound);
        assert_eq!(service.recheck(report.id, "1".to_owned()).await.unwrap(), Recheck::Started);
        // страницы "скачиваются" бесконечно - документ еще проверяется
        assert_eq!(service.recheck(report.id, "1".to_owned()).await.unwrap(), Recheck::AlreadyRunning);
        for suffix in ["", "-wal", "-shm"]
        {
            let _ = std::fs::remove_file(format!("{}{}", path.display(), suffix));
        }
    }

    /// два документа с белыми страницами, считает скачанные страницы
    struct Counting(std::sync::atomic::AtomicUsize);
    impl DocumentSource for Counting
    {
        async fn documents(&self, _: NaiveDate) -> anyhow::Result<Vec<PublicationDocumentCard>>
        {
            Ok(vec![store::test_card("1"), store::test_card("2")])
        }
        async fn document(&self, eo_number: &str) -> anyhow::Result<PublicationDocumentCard>
        {
            Ok(store::test_card(eo_number))
        }
        async fn pdf(&self, _: &PublicationDocumentCard, _: u64) -> anyhow::Result<publication_core::PdfDownload>
        {
            self.0.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            Ok(publication_core::PdfDownload::Loaded(test_pdf(3, false)))
        }
    }
    impl PageModel for Counting
    {
        async fn page_text(&self, _: &PublicationDocumentCard, _: &PdfDocument, _: u32, _: bool) -> anyhow::Result<String>
        {
            anyhow::bail!("наименование не проверяется")
        }
        async fn ask_page(&self, _: &PublicationDocumentCard, _: u32, _: &str, _: Option<&serde_json::Value>) -> anyhow::Result<String>
        {
            anyhow::bail!("наименование не проверяется")
        }
    }

    #[tokio::test]
    async fn resume_skips_checked_documents()
    {
        let path = std::env::temp_dir().join(format!("checker-resume-{}.sq3", std::process::id()));
        let mut configuration = CheckerConfiguration { scheduled: false, ..CheckerConfiguration::default() };
        configuration.title.enabled = false;
        let source = Arc::new(Counting(std::sync::atomic::AtomicUsize::new(0)));
        let service = CheckerService::start(configuration, Arc::clone(&source), Arc::clone(&source), path.to_str().unwrap()).await.unwrap();
        let mut events = service.subscribe();
        let day = Local::now().date_naive() - Days::new(1);
        // отчет прервался после первого документа, перед этим его отменяли
        let id = service.store.create_report(day, day, ReportTrigger::Manual).await.unwrap().id;
        service.store.claim(id).await.unwrap();
        service.store.set_documents(id, 2, 6, 0, 0).await.unwrap();
        // до обновления сервиса прогресс считался по-другому: проверенных страниц больше, чем у документа
        service.store.save_checked(id, &store::test_card("1"), 5000, &[Outcome::new(shared::CheckKind::BlankPages, shared::CheckStatus::Passed, None, None)]).await.unwrap();
        service.store.finish(id, ReportStatus::Cancelled, None).await.unwrap();
        service.cancel.send_replace(id);

        assert_eq!(service.resume(id).await.unwrap(), Resume::Queued);
        let report = wait_for(&mut events, |r| r.id == id && r.status != ReportStatus::Queued && r.status != ReportStatus::Running).await;
        assert_eq!(report.status, ReportStatus::Done, "старая отмена не должна останавливать продолженный отчет");
        assert_eq!((report.documents, report.processed, report.pages, report.pages_processed), (2, 2, 6, 6), "прогресс проверенных пересчитан");
        assert_eq!(source.0.load(std::sync::atomic::Ordering::Relaxed), 1, "скачан PDF только непроверенного документа");
        assert_eq!(service.resume(id).await.unwrap(), Resume::NotResumable(ReportStatus::Done));
        assert_eq!(service.resume(id + 100).await.unwrap(), Resume::NotFound);
        for suffix in ["", "-wal", "-shm"]
        {
            let _ = std::fs::remove_file(format!("{}{}", path.display(), suffix));
        }
    }

    #[tokio::test]
    async fn scheduled_checks_only_new_documents()
    {
        let path = std::env::temp_dir().join(format!("checker-reuse-{}.sq3", std::process::id()));
        let mut configuration = CheckerConfiguration { scheduled: false, ..CheckerConfiguration::default() };
        configuration.title.enabled = false;
        let source = Arc::new(Counting(std::sync::atomic::AtomicUsize::new(0)));
        let service = CheckerService::start(configuration, Arc::clone(&source), Arc::clone(&source), path.to_str().unwrap()).await.unwrap();
        let mut events = service.subscribe();
        let day = Local::now().date_naive() - Days::new(1);
        // днем вручную проверен документ 1, к ночи опубликован документ 2
        let manual = service.store.create_report(day, day, ReportTrigger::Manual).await.unwrap().id;
        service.store.save_results(manual, &store::test_card("1"), &[Outcome::new(shared::CheckKind::BlankPages, shared::CheckStatus::Failed, None, None)]).await.unwrap();
        service.store.finish(manual, ReportStatus::Done, None).await.unwrap();

        let scheduled = service.enqueue(day, day, ReportTrigger::Schedule).await.unwrap();
        let report = wait_for(&mut events, |r| r.id == scheduled && r.status == ReportStatus::Done).await;
        // документ 1 - скопированная проблема, документ 2 - белые страницы тестового источника
        assert_eq!((report.documents, report.processed, report.problems, report.pages_processed), (2, 2, 2, 6));
        assert_eq!(source.0.load(std::sync::atomic::Ordering::Relaxed), 1, "проверен только новый документ");

        // ручная проверка того же дня - все заново
        let again = service.run_manual(day, day).await.unwrap();
        wait_for(&mut events, |r| r.id == again && r.status == ReportStatus::Done).await;
        assert_eq!(source.0.load(std::sync::atomic::Ordering::Relaxed), 3);
        for suffix in ["", "-wal", "-shm"]
        {
            let _ = std::fs::remove_file(format!("{}{}", path.display(), suffix));
        }
    }

    #[tokio::test]
    async fn signatories_filter_documents()
    {
        use publication_core::SignatoryFilter;
        let path = std::env::temp_dir().join(format!("checker-signatories-{}.sq3", std::process::id()));
        let mut configuration = CheckerConfiguration { scheduled: false, ..CheckerConfiguration::default() };
        configuration.title.enabled = false;
        let source = Arc::new(Counting(std::sync::atomic::AtomicUsize::new(0)));
        let service = CheckerService::start(configuration, Arc::clone(&source), Arc::clone(&source), path.to_str().unwrap()).await.unwrap();
        let mut events = service.subscribe();
        let day = Local::now().date_naive() - Days::new(1);
        // у тестовых карточек подписант "s", вид "t"
        for (filter, exclude, expected) in [
            (vec![], false, 2),
            (vec![], true, 2),
            (vec![SignatoryFilter::All("другой".to_owned())], false, 0),
            (vec![SignatoryFilter::All("другой".to_owned())], true, 2),
            (vec![SignatoryFilter::All("s".to_owned())], true, 0),
            (vec![SignatoryFilter::Types { id: "s".to_owned(), document_types: vec!["другой".to_owned()] }], false, 0),
            (vec![SignatoryFilter::Types { id: "s".to_owned(), document_types: vec!["другой".to_owned()] }], true, 2),
            (vec![SignatoryFilter::Types { id: "s".to_owned(), document_types: vec!["t".to_owned()] }], false, 2),
            (vec![SignatoryFilter::Types { id: "s".to_owned(), document_types: vec!["t".to_owned()] }], true, 0),
        ]
        {
            service.set_signatories(filter.clone(), exclude);
            assert_eq!(service.signatories(), (filter.clone(), exclude));
            let id = service.run_manual(day, day).await.unwrap();
            let report = wait_for(&mut events, |r| r.id == id && r.status == ReportStatus::Done).await;
            assert_eq!(report.documents, expected, "{filter:?} exclude={exclude}");
        }
        for suffix in ["", "-wal", "-shm"]
        {
            let _ = std::fs::remove_file(format!("{}{}", path.display(), suffix));
        }
    }

    #[tokio::test]
    async fn restart_resumes_unfinished_reports()
    {
        let path = std::env::temp_dir().join(format!("checker-restart-{}.sq3", std::process::id()));
        let day = Local::now().date_naive() - Days::new(1);
        // до остановки: отчет по расписанию выполнялся, первый документ проверен
        let id = {
            let store = ReportStore::open(&path).await.unwrap();
            let id = store.create_report(day, day, ReportTrigger::Schedule).await.unwrap().id;
            store.claim(id).await.unwrap();
            store.set_documents(id, 2, 6, 0, 0).await.unwrap();
            store.save_results(id, &store::test_card("1"), &[Outcome::new(shared::CheckKind::BlankPages, shared::CheckStatus::Passed, None, None)]).await.unwrap();
            id
        };
        let mut configuration = CheckerConfiguration { retro_days: 1, ..CheckerConfiguration::default() };
        configuration.title.enabled = false;
        let source = Arc::new(Counting(std::sync::atomic::AtomicUsize::new(0)));
        let service = CheckerService::start(configuration, Arc::clone(&source), Arc::clone(&source), path.to_str().unwrap()).await.unwrap();
        let report = tokio::time::timeout(Duration::from_secs(10), async
        {
            loop
            {
                let (report, _) = service.store.report(id).await.unwrap().unwrap();
                if report.status == ReportStatus::Done { return report; }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        }).await.expect("отчет не продолжился");
        assert_eq!((report.processed, report.pages_processed), (2, 6));
        assert_eq!(source.0.load(std::sync::atomic::Ordering::Relaxed), 1, "проверен только оставшийся документ");
        // расписание не создало за тот же день новый отчет
        assert_eq!(service.reports().await.unwrap().len(), 1);
        for suffix in ["", "-wal", "-shm"]
        {
            let _ = std::fs::remove_file(format!("{}{}", path.display(), suffix));
        }
    }

    /// документ исправили: страницы с текстом
    struct Fixed;
    impl DocumentSource for Fixed
    {
        async fn documents(&self, _: NaiveDate) -> anyhow::Result<Vec<PublicationDocumentCard>>
        {
            Ok(vec![store::test_card("1")])
        }
        async fn document(&self, eo_number: &str) -> anyhow::Result<PublicationDocumentCard>
        {
            Ok(store::test_card(eo_number))
        }
        async fn pdf(&self, _: &PublicationDocumentCard, _: u64) -> anyhow::Result<publication_core::PdfDownload>
        {
            Ok(publication_core::PdfDownload::Loaded(test_pdf(3, true)))
        }
    }
    impl PageModel for Fixed
    {
        async fn page_text(&self, _: &PublicationDocumentCard, _: &PdfDocument, _: u32, fresh: bool) -> anyhow::Result<String>
        {
            assert!(fresh, "повторная проверка распознает страницы заново");
            Ok(String::new())
        }
        async fn ask_page(&self, _: &PublicationDocumentCard, _: u32, _: &str, _: Option<&serde_json::Value>) -> anyhow::Result<String>
        {
            anyhow::bail!("не нужна: наименования нет")
        }
    }

    #[tokio::test]
    async fn recheck_fixed_document_becomes_valid()
    {
        let path = std::env::temp_dir().join(format!("checker-recheck-fixed-{}.sq3", std::process::id()));
        let configuration = CheckerConfiguration { scheduled: false, ..CheckerConfiguration::default() };
        let source = Arc::new(Fixed);
        let service = CheckerService::start(configuration, Arc::clone(&source), source, path.to_str().unwrap()).await.unwrap();
        let mut events = service.subscribe();
        let day = Local::now().date_naive() - Days::new(1);
        let report = service.store.create_report(day, day, ReportTrigger::Manual).await.unwrap();
        let blank = Outcome::new(shared::CheckKind::BlankPages, shared::CheckStatus::Failed, Some("Пустые страницы: 2".to_owned()), None);
        assert_eq!(service.store.save_results(report.id, &store::test_card("1"), &[blank]).await.unwrap().problems, 1);

        assert_eq!(service.recheck(report.id, "1".to_owned()).await.unwrap(), Recheck::Started);
        let recheck = tokio::time::timeout(Duration::from_secs(10), async
        {
            loop
            {
                if let CheckerEvent::Rechecked(recheck) = events.recv().await.unwrap()
                {
                    return recheck;
                }
            }
        }).await.expect("итог повторной проверки не пришел");
        assert!(recheck.valid && recheck.error.is_none(), "{recheck:?}");
        let response = service.report(report.id).await.unwrap().unwrap();
        assert_eq!(response.report.problems, 0);
        assert!(response.results.iter().all(|r| r.status != shared::CheckStatus::Failed), "{:?}", response.results);
        // повторная проверка завершена - можно запускать снова
        assert_eq!(service.recheck(report.id, "1".to_owned()).await.unwrap(), Recheck::Started);
        for suffix in ["", "-wal", "-shm"]
        {
            let _ = std::fs::remove_file(format!("{}{}", path.display(), suffix));
        }
    }

    /// PDF больше лимита (размер из карточки, без запроса) - обе проверки документа `error`
    struct TooLarge;
    impl DocumentSource for TooLarge
    {
        async fn documents(&self, _: NaiveDate) -> anyhow::Result<Vec<PublicationDocumentCard>>
        {
            Ok(vec![store::test_card("1")])
        }
        async fn document(&self, eo_number: &str) -> anyhow::Result<PublicationDocumentCard>
        {
            Ok(store::test_card(eo_number))
        }
        async fn pdf(&self, _: &PublicationDocumentCard, max_bytes: u64) -> anyhow::Result<publication_core::PdfDownload>
        {
            assert_eq!(max_bytes, 2 * 1024 * 1024);
            Ok(publication_core::PdfDownload::TooLarge { size: 300 * 1024 * 1024 })
        }
    }
    impl PageModel for TooLarge
    {
        async fn page_text(&self, _: &PublicationDocumentCard, _: &PdfDocument, _: u32, _: bool) -> anyhow::Result<String>
        {
            panic!("без PDF наименование не проверяется")
        }
        async fn ask_page(&self, _: &PublicationDocumentCard, _: u32, _: &str, _: Option<&serde_json::Value>) -> anyhow::Result<String>
        {
            panic!("без PDF наименование не проверяется")
        }
    }

    #[tokio::test]
    async fn too_large_pdf_is_error()
    {
        let path = std::env::temp_dir().join(format!("checker-max-pdf-{}.sq3", std::process::id()));
        let configuration = CheckerConfiguration { scheduled: false, max_pdf_mb: 2, ..CheckerConfiguration::default() };
        let source = Arc::new(TooLarge);
        let service = CheckerService::start(configuration, Arc::clone(&source), source, path.to_str().unwrap()).await.unwrap();
        let started = std::time::Instant::now();
        let outcomes = service.check_document(&store::test_card("1"), false).await;
        assert!(started.elapsed() < Duration::from_secs(5), "без повтора");
        assert_eq!(outcomes.iter().map(|o| o.check).collect::<Vec<_>>(), [shared::CheckKind::BlankPages, shared::CheckKind::Title, shared::CheckKind::Pages]);
        for outcome in &outcomes
        {
            assert_eq!(outcome.status, shared::CheckStatus::Error);
            assert!(outcome.message.as_deref().unwrap().contains("больше 2 МБ (300 МБ"), "{:?}", outcome.message);
        }
        for suffix in ["", "-wal", "-shm"]
        {
            let _ = std::fs::remove_file(format!("{}{}", path.display(), suffix));
        }
    }

    /// PDF-образа нет (только ZIP или ничего) - обе проверки `error` сразу, без повтора
    struct NoPdf(publication_core::MissingPdf);
    impl DocumentSource for NoPdf
    {
        async fn documents(&self, _: NaiveDate) -> anyhow::Result<Vec<PublicationDocumentCard>>
        {
            Ok(vec![store::test_card("1")])
        }
        async fn document(&self, eo_number: &str) -> anyhow::Result<PublicationDocumentCard>
        {
            Ok(store::test_card(eo_number))
        }
        async fn pdf(&self, _: &PublicationDocumentCard, _: u64) -> anyhow::Result<publication_core::PdfDownload>
        {
            Ok(publication_core::PdfDownload::Missing(self.0))
        }
    }
    impl PageModel for NoPdf
    {
        async fn page_text(&self, _: &PublicationDocumentCard, _: &PdfDocument, _: u32, _: bool) -> anyhow::Result<String>
        {
            panic!("без PDF наименование не проверяется")
        }
        async fn ask_page(&self, _: &PublicationDocumentCard, _: u32, _: &str, _: Option<&serde_json::Value>) -> anyhow::Result<String>
        {
            panic!("без PDF наименование не проверяется")
        }
    }

    #[tokio::test]
    async fn missing_pdf_is_error()
    {
        for (zip, expected) in [(Some(5 * 1024 * 1024), "есть только ZIP-архив (5 МБ)"), (None, "файлов документа нет")]
        {
            let path = std::env::temp_dir().join(format!("checker-no-pdf-{}-{}.sq3", std::process::id(), zip.is_some()));
            let configuration = CheckerConfiguration { scheduled: false, ..CheckerConfiguration::default() };
            let source = Arc::new(NoPdf(publication_core::MissingPdf { zip }));
            let service = CheckerService::start(configuration, Arc::clone(&source), source, path.to_str().unwrap()).await.unwrap();
            let started = std::time::Instant::now();
            let outcomes = service.check_document(&store::test_card("1"), false).await;
            assert!(started.elapsed() < Duration::from_secs(5), "без повтора");
            assert_eq!(outcomes.iter().map(|o| o.check).collect::<Vec<_>>(), [shared::CheckKind::BlankPages, shared::CheckKind::Title, shared::CheckKind::Pages]);
            for outcome in &outcomes
            {
                assert_eq!(outcome.status, shared::CheckStatus::Error);
                let message = outcome.message.as_deref().unwrap();
                assert!(message.starts_with("PDF-образ документа не найден") && message.contains(expected), "{}", message);
            }
            for suffix in ["", "-wal", "-shm"]
            {
                let _ = std::fs::remove_file(format!("{}{}", path.display(), suffix));
            }
        }
    }

    /// Выгрузка PDF документов за дни в каталог (`<eo>.pdf`) - выборка для замеров распознавания и ориентации
    /// (`cargo run -p ocr-core --release --example orient -- <каталог>`). Дни: PDF_DAYS="2026-11-25 2026-11-26",
    /// не больше PDF_DOCS=60 документов на день (по одному от органа), PDF_MAX_PAGES=60 страниц у документа.
    /// Число страниц PDF сверяется с карточкой, расхождения печатаются
    #[tokio::test]
    #[ignore = "ходит на pravo.gov.ru, запуск: PDF_DIR=... cargo test -p checker-core download_pdfs -- --ignored --nocapture"]
    async fn download_pdfs()
    {
        let dir = std::path::PathBuf::from(std::env::var("PDF_DIR").expect("PDF_DIR - каталог для PDF"));
        std::fs::create_dir_all(&dir).unwrap();
        let days = std::env::var("PDF_DAYS").unwrap_or_else(|_| "2026-11-25 2026-11-26".to_owned());
        let limit: usize = std::env::var("PDF_DOCS").map(|n| n.parse().unwrap()).unwrap_or(60);
        let max_pages: u32 = std::env::var("PDF_MAX_PAGES").map(|n| n.parse().unwrap()).unwrap_or(60);
        let source = publication_core::PortalService::create_reqwest_service(publication_core::test_configuration());
        let (mut saved, mut pages) = (0, 0);
        for day in days.split_whitespace()
        {
            let docs = DocumentSource::documents(&source, day.parse().unwrap()).await.unwrap();
            let mut authorities = HashSet::new();
            let selected: Vec<_> = docs.iter()
                .filter(|d| d.pages_count <= max_pages && authorities.insert(d.signatory_authority_id.clone()))
                .take(limit).collect();
            println!("{}: документов {}, выгружается {}", day, docs.len(), selected.len());
            for doc in selected
            {
                let path = dir.join(format!("{}.pdf", doc.eo_number));
                let data = match DocumentSource::pdf(&source, doc, 200 * 1024 * 1024).await
                {
                    Ok(PdfDownload::Loaded(data)) => data,
                    other => { println!("  {}: PDF не получен: {:?}", doc.eo_number, other.err()); continue; }
                };
                let count = PdfDocument::open(data.clone()).map(|pdf| pdf.page_count()).unwrap_or(0);
                if count != doc.pages_count as usize
                {
                    println!("  {}: страниц в PDF {}, в карточке {}", doc.eo_number, count, doc.pages_count);
                }
                std::fs::write(&path, &data).unwrap();
                saved += 1;
                pages += count;
            }
        }
        println!("сохранено {} PDF, {} страниц в {}", saved, pages, dir.display());
    }

    #[test]
    fn next_run_time()
    {
        let at = NaiveTime::from_hms_opt(2, 0, 0).unwrap();
        assert_eq!(until_next(dt("2026-11-28 01:30"), at), Duration::from_secs(30 * 60));
        assert_eq!(until_next(dt("2026-11-28 02:00"), at), Duration::from_secs(24 * 3600));
        assert_eq!(until_next(dt("2026-11-28 15:00"), at), Duration::from_secs(11 * 3600));
    }
}
