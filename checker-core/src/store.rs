//! Отчеты проверок в SQLite (тот же файл базы, что и у суммаризации, отдельные таблицы)

use std::{path::Path, time::Duration};

use anyhow::{Context, Result};
use chrono::{DateTime, Datelike, Local, NaiveDate};
use publication_core::PublicationDocumentCard;
use shared::{CheckReportInfo, CheckResult, ReportStatus, ReportTrigger};
use sqlx::{Row, SqlitePool, sqlite::{SqliteConnectOptions, SqlitePoolOptions, SqliteRow}};
use utilites::Date;

use crate::checks::Outcome;

/// IMMEDIATE: блокировка записи берется сразу с ожиданием `busy_timeout`. Отложенная транзакция при одновременном
/// создании схемы с суммаризацией (новая база) сразу получает `database is locked`
const SCHEMA: &str = "
BEGIN IMMEDIATE;
CREATE TABLE IF NOT EXISTS check_reports (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    created_at INTEGER NOT NULL,
    finished_at INTEGER,
    date_from TEXT NOT NULL,
    date_to TEXT NOT NULL,
    trigger TEXT NOT NULL,
    status TEXT NOT NULL,
    documents INTEGER NOT NULL DEFAULT 0,
    processed INTEGER NOT NULL DEFAULT 0,
    problems INTEGER NOT NULL DEFAULT 0,
    error TEXT
);
CREATE INDEX IF NOT EXISTS check_reports_created_at ON check_reports(created_at);
CREATE INDEX IF NOT EXISTS check_reports_schedule ON check_reports(trigger, date_from);
CREATE TABLE IF NOT EXISTS check_results (
    report_id INTEGER NOT NULL,
    eo_number TEXT NOT NULL,
    doc_id TEXT NOT NULL,
    complex_name TEXT NOT NULL,
    pages_count INTEGER NOT NULL,
    check_kind TEXT NOT NULL,
    status TEXT NOT NULL,
    message TEXT,
    details TEXT,
    PRIMARY KEY(report_id, eo_number, check_kind)
);
COMMIT;";

/// колонки отчета, через macro чтобы SQL оставался статической строкой
macro_rules! report_columns
{
    () => { "id, created_at, finished_at, date_from, date_to, trigger, status, documents, processed, problems, error" };
}

pub struct ReportStore
{
    pool: SqlitePool,
}

impl ReportStore
{
    pub async fn open<P: AsRef<Path>>(path: P) -> Result<Self>
    {
        let options = SqliteConnectOptions::new()
            .filename(path)
            .create_if_missing(true)
            .journal_mode(sqlx::sqlite::SqliteJournalMode::Wal)
            // база общая с суммаризацией, ждем снятия блокировки записи
            .busy_timeout(Duration::from_secs(10));
        let pool = SqlitePoolOptions::new()
            .max_connections(2)
            .acquire_timeout(Duration::from_secs(10))
            .connect_with(options)
            .await
            .context("Не удалось открыть базу отчетов проверок")?;
        Self::with_pool(pool).await
    }

    pub async fn with_pool(pool: SqlitePool) -> Result<Self>
    {
        sqlx::raw_sql(SCHEMA).execute(&pool).await.context("Не удалось создать таблицы отчетов проверок")?;
        Ok(Self { pool })
    }

    pub async fn create_report(&self, from: NaiveDate, to: NaiveDate, trigger: ReportTrigger) -> Result<i64>
    {
        let id = sqlx::query("INSERT INTO check_reports (created_at, date_from, date_to, trigger, status) VALUES (?, ?, ?, ?, ?)")
            .bind(Local::now().timestamp())
            .bind(from.to_string())
            .bind(to.to_string())
            .bind(trigger.as_str())
            .bind(ReportStatus::Queued.as_str())
            .execute(&self.pool)
            .await
            .context("Не удалось создать отчет проверки")?
            .last_insert_rowid();
        Ok(id)
    }

    pub async fn set_running(&self, id: i64, documents: usize) -> Result<()>
    {
        sqlx::query("UPDATE check_reports SET status = ?, documents = ? WHERE id = ?")
            .bind(ReportStatus::Running.as_str())
            .bind(documents as i64)
            .bind(id)
            .execute(&self.pool)
            .await
            .context("Не удалось обновить отчет проверки")?;
        Ok(())
    }

    /// Результаты проверок документа и прогресс отчета - одной транзакцией
    pub async fn save_results(&self, id: i64, card: &PublicationDocumentCard, outcomes: &[Outcome]) -> Result<()>
    {
        let mut tx = self.pool.begin().await?;
        for outcome in outcomes
        {
            let details = outcome.details.as_ref().map(serde_json::to_string).transpose()?;
            sqlx::query("INSERT OR REPLACE INTO check_results (report_id, eo_number, doc_id, complex_name, pages_count, check_kind, status, message, details) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)")
                .bind(id)
                .bind(&card.eo_number)
                .bind(&card.id)
                .bind(&card.complex_name)
                .bind(card.pages_count)
                .bind(outcome.check.as_str())
                .bind(outcome.status.as_str())
                .bind(&outcome.message)
                .bind(details)
                .execute(&mut *tx)
                .await?;
        }
        let problem = i64::from(outcomes.iter().any(Outcome::is_problem));
        sqlx::query("UPDATE check_reports SET processed = processed + 1, problems = problems + ? WHERE id = ?")
            .bind(problem)
            .bind(id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await.context("Не удалось сохранить результаты проверки")?;
        Ok(())
    }

    pub async fn finish(&self, id: i64, status: ReportStatus, error: Option<&str>) -> Result<()>
    {
        sqlx::query("UPDATE check_reports SET status = ?, error = ?, finished_at = ? WHERE id = ?")
            .bind(status.as_str())
            .bind(error)
            .bind(Local::now().timestamp())
            .bind(id)
            .execute(&self.pool)
            .await
            .context("Не удалось завершить отчет проверки")?;
        Ok(())
    }

    /// Отчеты, которые не завершились до остановки сервиса
    pub async fn interrupt_unfinished(&self) -> Result<u64>
    {
        let result = sqlx::query("UPDATE check_reports SET status = ?, error = ?, finished_at = ? WHERE status IN (?, ?)")
            .bind(ReportStatus::Failed.as_str())
            .bind("Проверка прервана остановкой сервиса")
            .bind(Local::now().timestamp())
            .bind(ReportStatus::Queued.as_str())
            .bind(ReportStatus::Running.as_str())
            .execute(&self.pool)
            .await?;
        Ok(result.rows_affected())
    }

    /// Есть ли за день отчет по расписанию, который выполнен или выполняется (неудачный проверяется заново)
    pub async fn has_scheduled(&self, day: NaiveDate) -> Result<bool>
    {
        let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM check_reports WHERE trigger = ? AND date_from = ? AND status <> ?")
            .bind(ReportTrigger::Schedule.as_str())
            .bind(day.to_string())
            .bind(ReportStatus::Failed.as_str())
            .fetch_one(&self.pool)
            .await?;
        Ok(count > 0)
    }

    /// Удаляет отчеты старше `days` дней вместе с результатами
    pub async fn delete_older_than(&self, days: u32) -> Result<u64>
    {
        let cutoff = Local::now().timestamp() - i64::from(days) * 86_400;
        let mut tx = self.pool.begin().await?;
        sqlx::query("DELETE FROM check_results WHERE report_id IN (SELECT id FROM check_reports WHERE created_at < ?)")
            .bind(cutoff)
            .execute(&mut *tx)
            .await?;
        let deleted = sqlx::query("DELETE FROM check_reports WHERE created_at < ?")
            .bind(cutoff)
            .execute(&mut *tx)
            .await?
            .rows_affected();
        tx.commit().await?;
        Ok(deleted)
    }

    /// Все отчеты, новые сверху
    pub async fn reports(&self) -> Result<Vec<CheckReportInfo>>
    {
        sqlx::query(concat!("SELECT ", report_columns!(), " FROM check_reports ORDER BY id DESC"))
            .fetch_all(&self.pool)
            .await?
            .iter()
            .map(report_from_row)
            .collect()
    }

    pub async fn report(&self, id: i64) -> Result<Option<(CheckReportInfo, Vec<CheckResult>)>>
    {
        let Some(row) = sqlx::query(concat!("SELECT ", report_columns!(), " FROM check_reports WHERE id = ?"))
            .bind(id)
            .fetch_optional(&self.pool)
            .await?
        else
        {
            return Ok(None);
        };
        let report = report_from_row(&row)?;
        let results = sqlx::query("SELECT eo_number, doc_id, complex_name, pages_count, check_kind, status, message, details FROM check_results WHERE report_id = ? ORDER BY eo_number, check_kind")
            .bind(id)
            .fetch_all(&self.pool)
            .await?
            .iter()
            .map(result_from_row)
            .collect::<Result<_>>()?;
        Ok(Some((report, results)))
    }
}

fn report_from_row(row: &SqliteRow) -> Result<CheckReportInfo>
{
    Ok(CheckReportInfo
    {
        id: row.try_get("id")?,
        created_at: timestamp_to_date(row.try_get("created_at")?)?,
        finished_at: row.try_get::<Option<i64>, _>("finished_at")?.map(timestamp_to_date).transpose()?,
        date_from: text_to_date(row.try_get("date_from")?)?,
        date_to: text_to_date(row.try_get("date_to")?)?,
        trigger: row.try_get::<&str, _>("trigger")?.parse().map_err(anyhow::Error::msg)?,
        status: row.try_get::<&str, _>("status")?.parse().map_err(anyhow::Error::msg)?,
        documents: row.try_get("documents")?,
        processed: row.try_get("processed")?,
        problems: row.try_get("problems")?,
        error: row.try_get("error")?,
    })
}

fn result_from_row(row: &SqliteRow) -> Result<CheckResult>
{
    Ok(CheckResult
    {
        eo_number: row.try_get("eo_number")?,
        doc_id: row.try_get("doc_id")?,
        complex_name: row.try_get("complex_name")?,
        pages_count: row.try_get("pages_count")?,
        check: row.try_get::<&str, _>("check_kind")?.parse().map_err(anyhow::Error::msg)?,
        status: row.try_get::<&str, _>("status")?.parse().map_err(anyhow::Error::msg)?,
        message: row.try_get("message")?,
        details: row.try_get::<Option<&str>, _>("details")?.map(serde_json::from_str).transpose()?,
    })
}

fn timestamp_to_date(ts: i64) -> Result<Date>
{
    let dt = DateTime::from_timestamp(ts, 0).with_context(|| format!("Некорректное время в отчете: {}", ts))?;
    Ok(Date::from(dt.with_timezone(&Local).naive_local()))
}

fn text_to_date(text: &str) -> Result<Date>
{
    let date: NaiveDate = text.parse().with_context(|| format!("Некорректная дата в отчете: {}", text))?;
    Ok(naive_to_date(date))
}

pub fn naive_to_date(date: NaiveDate) -> Date
{
    Date::new_date(date.day(), date.month(), date.year() as u32)
}

#[cfg(test)]
mod tests
{
    use super::*;
    use shared::{CheckDetails, CheckKind, CheckStatus};

    async fn store() -> ReportStore
    {
        // одно соединение: у каждого соединения к :memory: своя база
        let pool = SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
        ReportStore::with_pool(pool).await.unwrap()
    }

    fn card(eo: &str) -> PublicationDocumentCard
    {
        // from_str: даты в карточке десериализуются из заимствованной строки
        let mut card: PublicationDocumentCard = serde_json::from_str(&serde_json::json!({
            "eoNumber": eo, "hasSvg": false, "zipFileLength": null, "publishDateShort": "2026-11-20T00:00:00",
            "complexName": "Указ Президента Российской Федерации от 20.11.2026 № 1", "pagesCount": 3, "pdfFileLength": 1,
            "jdRegNumber": null, "jdRegDate": "", "title": "", "viewDate": "2026-11-20T00:00:00", "id": "id",
            "number": "1", "documentTypeId": "t", "signatoryAuthorityId": "s", "documentDate": "2026-11-20T00:00:00"
        }).to_string()).unwrap_or_else(|e| panic!("карточка документа изменилась, поправьте тест: {e}"));
        card.eo_number = eo.to_owned();
        card
    }

    #[tokio::test]
    async fn report_lifecycle()
    {
        let store = store().await;
        let day = NaiveDate::from_ymd_opt(2026, 11, 20).unwrap();
        let id = store.create_report(day, day, ReportTrigger::Schedule).await.unwrap();
        assert!(store.has_scheduled(day).await.unwrap());
        store.set_running(id, 2).await.unwrap();
        let blank = Outcome::new(CheckKind::BlankPages, CheckStatus::Failed, Some("Пустые страницы: 2".to_owned()),
            Some(CheckDetails::BlankPages { blank_pages: vec![2], error_pages: vec![], pages_checked: 3 }));
        store.save_results(id, &card("1"), &[blank]).await.unwrap();
        store.save_results(id, &card("2"), &[Outcome::new(CheckKind::BlankPages, CheckStatus::Passed, None, None)]).await.unwrap();
        store.finish(id, ReportStatus::Done, None).await.unwrap();

        let (report, results) = store.report(id).await.unwrap().unwrap();
        assert_eq!((report.documents, report.processed, report.problems), (2, 2, 1));
        assert_eq!(report.status, ReportStatus::Done);
        assert_eq!(results.len(), 2);
        assert_eq!(results[0].details, Some(CheckDetails::BlankPages { blank_pages: vec![2], error_pages: vec![], pages_checked: 3 }));
        assert_eq!(store.reports().await.unwrap().len(), 1);

        assert_eq!(store.delete_older_than(30).await.unwrap(), 0);
        // отчет 31-дневной давности
        sqlx::query("UPDATE check_reports SET created_at = created_at - 86400 * 31").execute(&store.pool).await.unwrap();
        assert_eq!(store.delete_older_than(30).await.unwrap(), 1);
        assert!(store.report(id).await.unwrap().is_none());
        let left: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM check_results").fetch_one(&store.pool).await.unwrap();
        assert_eq!(left, 0);
    }

    #[tokio::test]
    async fn failed_and_interrupted_scheduled_reports_are_rerun()
    {
        let store = store().await;
        let day = NaiveDate::from_ymd_opt(2026, 11, 21).unwrap();
        store.create_report(day, day, ReportTrigger::Schedule).await.unwrap();
        assert_eq!(store.interrupt_unfinished().await.unwrap(), 1);
        assert!(!store.has_scheduled(day).await.unwrap(), "прерванный отчет должен проверяться заново");
        // ручная проверка не заменяет проверку по расписанию
        store.create_report(day, day, ReportTrigger::Manual).await.unwrap();
        assert!(!store.has_scheduled(day).await.unwrap());
    }
}
