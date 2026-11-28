//! Проверки опубликованных документов (пустые страницы и др.) с отчетами, которые хранятся `report_days` дней.
//!
//! Проверки выполняются по очереди одним воркером. По расписанию: при старте и каждую ночь в `run_at`
//! проверяются прошедшие `retro_days` дней, за которые еще нет отчета (отчет по расписанию - один на день).
//! Вручную - через API за дату или период.
//! Если проверке нужна модель, она работает через `AiService` с `Priority::Low` и ждет суммаризацию.

mod checks;
pub mod configuration;
mod store;

use std::{future::Future, sync::Arc, time::Duration};

use anyhow::Context;
use bytes::Bytes;
use chrono::{Days, Local, NaiveDate, NaiveDateTime, NaiveTime, TimeDelta};
use publication_core::{PortalService, PublicationDocumentCard};
use shared::{CheckReportInfo, CheckReportResponse, ReportStatus, ReportTrigger};
use tokio::sync::mpsc;
use tracing::{error, info, warn};

pub use configuration::CheckerConfiguration;
use checks::Outcome;
use store::{ReportStore, naive_to_date};

/// очередь проверок, ожидающих воркер
const JOB_QUEUE: usize = 64;

/// Откуда берутся документы и страницы (порт). Адаптер к порталу - [`PortalService`]
pub trait DocumentSource: Send + Sync + 'static
{
    /// документы, опубликованные в этот день
    fn documents(&self, date: NaiveDate) -> impl Future<Output = anyhow::Result<Vec<PublicationDocumentCard>>> + Send;
    /// страница документа в PNG, нумерация с 1
    fn page_png(&self, doc_id: &str, page: u32) -> impl Future<Output = anyhow::Result<Bytes>> + Send;
}

impl DocumentSource for PortalService
{
    async fn documents(&self, date: NaiveDate) -> anyhow::Result<Vec<PublicationDocumentCard>>
    {
        self.search_documents(&naive_to_date(date)).await
    }
    async fn page_png(&self, doc_id: &str, page: u32) -> anyhow::Result<Bytes>
    {
        self.get_png(doc_id, page).await
    }
}

/// Распознанный текст страниц (порт). Реализация - суммаризация: кэш страниц или распознавание моделью
/// с `Priority::Low`, чтобы проверки не мешали суммаризации
pub trait PageTextSource: Send + Sync + 'static
{
    fn page_text(&self, card: &PublicationDocumentCard, page: u32) -> impl Future<Output = anyhow::Result<String>> + Send;
}

/// Проверка в очереди
struct Job
{
    report_id: i64,
    from: NaiveDate,
    to: NaiveDate,
}

pub struct CheckerService<S: DocumentSource, T: PageTextSource>
{
    source: Arc<S>,
    texts: Arc<T>,
    store: ReportStore,
    configuration: CheckerConfiguration,
    jobs: mpsc::Sender<Job>,
}

impl<S: DocumentSource, T: PageTextSource> CheckerService<S, T>
{
    /// Открывает хранилище отчетов, запускает воркер и (если включено) расписание
    pub async fn start(configuration: CheckerConfiguration, source: Arc<S>, texts: Arc<T>, database: &str) -> anyhow::Result<Arc<Self>>
    {
        let store = ReportStore::open(database).await?;
        let interrupted = store.interrupt_unfinished().await?;
        if interrupted > 0
        {
            warn!("Проверки документов: {} незавершенных отчетов помечены как прерванные", interrupted);
        }
        let (jobs, receiver) = mpsc::channel(JOB_QUEUE);
        let service = Arc::new(Self { source, texts, store, configuration, jobs });
        tokio::spawn(Arc::clone(&service).worker(receiver));
        if service.configuration.scheduled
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
        if days > i64::from(self.configuration.max_period_days)
        {
            return Err(format!("Период {} дней больше допустимого ({} дней)", days, self.configuration.max_period_days));
        }
        Ok(())
    }

    /// Ставит ручную проверку периода в очередь, возвращает id отчета
    pub async fn run_manual(&self, from: NaiveDate, to: NaiveDate) -> anyhow::Result<i64>
    {
        self.enqueue(from, to, ReportTrigger::Manual).await
    }

    pub async fn reports(&self) -> anyhow::Result<Vec<CheckReportInfo>>
    {
        self.store.reports().await
    }

    pub async fn report(&self, id: i64) -> anyhow::Result<Option<CheckReportResponse>>
    {
        Ok(self.store.report(id).await?.map(|(report, results)| CheckReportResponse { report, results }))
    }

    async fn enqueue(&self, from: NaiveDate, to: NaiveDate, trigger: ReportTrigger) -> anyhow::Result<i64>
    {
        let report_id = self.store.create_report(from, to, trigger).await?;
        if let Err(e) = self.jobs.try_send(Job { report_id, from, to })
        {
            let message = match e
            {
                mpsc::error::TrySendError::Full(_) => "Очередь проверок заполнена, повторите позже",
                mpsc::error::TrySendError::Closed(_) => "Воркер проверок остановлен",
            };
            self.store.finish(report_id, ReportStatus::Failed, Some(message)).await?;
            anyhow::bail!(message);
        }
        info!("Проверка документов с {} по {} поставлена в очередь, отчет {}", from, to, report_id);
        Ok(report_id)
    }

    async fn worker(self: Arc<Self>, mut jobs: mpsc::Receiver<Job>)
    {
        while let Some(job) = jobs.recv().await
        {
            let report_id = job.report_id;
            let (status, error) = match self.run_job(job).await
            {
                Ok(warning) => (ReportStatus::Done, warning),
                Err(e) =>
                {
                    error!("Отчет проверки {} завершился ошибкой: {:#}", report_id, e);
                    (ReportStatus::Failed, Some(format!("{:#}", e)))
                }
            };
            if let Err(e) = self.store.finish(report_id, status, error.as_deref()).await
            {
                error!("{:#}", e);
            }
        }
    }

    /// Проверяет документы периода. `Ok(Some)` - отчет выполнен, но не за все дни удалось получить документы
    async fn run_job(&self, job: Job) -> anyhow::Result<Option<String>>
    {
        let mut documents: Vec<PublicationDocumentCard> = Vec::new();
        let mut failed_days = Vec::new();
        for day in job.from.iter_days().take_while(|d| *d <= job.to)
        {
            match self.source.documents(day).await
            {
                Ok(docs) => for doc in docs
                {
                    if !documents.iter().any(|d| d.eo_number == doc.eo_number)
                    {
                        documents.push(doc);
                    }
                },
                Err(e) =>
                {
                    warn!("Проверка документов: не удалось получить документы за {}: {:#}", day, e);
                    failed_days.push(day.to_string());
                }
            }
        }
        if documents.is_empty() && !failed_days.is_empty()
        {
            anyhow::bail!("Не удалось получить документы за {}", failed_days.join(", "));
        }
        info!("Отчет проверки {}: {} документов с {} по {}", job.report_id, documents.len(), job.from, job.to);
        self.store.set_running(job.report_id, documents.len()).await?;
        for card in &documents
        {
            let outcomes = self.check_document(card).await;
            self.store.save_results(job.report_id, card, &outcomes).await
                .with_context(|| format!("Документ {}", card.eo_number))?;
        }
        Ok((!failed_days.is_empty()).then(|| format!("Не удалось получить документы за {}", failed_days.join(", "))))
    }

    /// Все проверки документа, документы любого размера проверяются целиком
    async fn check_document(&self, card: &PublicationDocumentCard) -> Vec<Outcome>
    {
        let cfg = &self.configuration;
        // пустые страницы - сеть и CPU, наименование - модель: выполняются одновременно
        let blank = checks::blank_pages::run(&*self.source, card, cfg.blank_page, cfg.download_parallel);
        if !cfg.title.enabled
        {
            return vec![blank.await];
        }
        let (blank, title) = tokio::join!(blank, checks::title::run(&*self.texts, card, &cfg.title));
        vec![blank, title]
    }

    /// Ретро проверка при старте и ночная в `run_at`
    async fn schedule(self: Arc<Self>)
    {
        loop
        {
            self.cleanup().await;
            self.enqueue_missing_days().await;
            let wait = until_next(Local::now().naive_local(), self.configuration.run_at);
            info!("Следующая проверка документов по расписанию через {} мин", wait.as_secs() / 60);
            tokio::time::sleep(wait).await;
        }
    }

    /// Ставит в очередь прошедшие дни, за которые нет отчета по расписанию
    async fn enqueue_missing_days(&self)
    {
        let today = Local::now().date_naive();
        let from = today - Days::new(self.configuration.retro_days);
        for day in from.iter_days().take_while(|d| *d < today)
        {
            match self.store.has_scheduled(day).await
            {
                Ok(true) => (),
                Ok(false) =>
                {
                    if let Err(e) = self.enqueue(day, day, ReportTrigger::Schedule).await
                    {
                        error!("Не удалось поставить в очередь проверку за {}: {:#}", day, e);
                    }
                }
                Err(e) => error!("Ошибка чтения отчетов проверок: {:#}", e),
            }
        }
    }

    async fn cleanup(&self)
    {
        match self.store.delete_older_than(self.configuration.report_days).await
        {
            Ok(0) => (),
            Ok(deleted) => info!("Удалено {} отчетов проверок старше {} дней", deleted, self.configuration.report_days),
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

#[cfg(test)]
mod tests
{
    use super::*;

    fn dt(s: &str) -> NaiveDateTime
    {
        NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M").unwrap()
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
