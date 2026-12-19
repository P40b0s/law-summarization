//! Отчеты проверок в SQLite (тот же файл базы, что и у суммаризации, отдельные таблицы)

use std::{path::Path, time::Duration};

use anyhow::{Context, Result};
use chrono::{DateTime, Datelike, Local, NaiveDate};
use publication_core::PublicationDocumentCard;
use shared::{CheckKind, CheckKindCount, CheckReportInfo, CheckResult, CheckStatsRow, CheckStatus, ReportStatus, ReportTrigger};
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
    error TEXT,
    pages INTEGER NOT NULL DEFAULT 0,
    pages_processed INTEGER NOT NULL DEFAULT 0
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
CREATE TABLE IF NOT EXISTS verified_documents (
    eo_number TEXT PRIMARY KEY,
    verified_at INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS check_stats (
    eo_number TEXT PRIMARY KEY,
    publish_date TEXT NOT NULL,
    signatory_id TEXT NOT NULL,
    document_type_id TEXT NOT NULL,
    problem_kinds TEXT NOT NULL,
    error INTEGER NOT NULL,
    checked_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS check_stats_publish_date ON check_stats(publish_date);
COMMIT;";

/// колонки отчета, через macro чтобы SQL оставался статической строкой. `verified` - проблемные документы
/// отчета, сверенные оператором (считается при чтении: отметка общая для всех отчетов с документом)
macro_rules! report_columns
{
    () => { "id, created_at, finished_at, date_from, date_to, trigger, status, documents, processed, problems, error, pages, pages_processed, \
        (SELECT COUNT(DISTINCT c.eo_number) FROM check_results c JOIN verified_documents v ON v.eo_number = c.eo_number \
        WHERE c.report_id = check_reports.id AND c.status IN ('warning', 'failed', 'error')) AS verified" };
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
        migrate(&pool).await?;
        Ok(Self { pool })
    }

    /// Новый отчет в очереди
    pub async fn create_report(&self, from: NaiveDate, to: NaiveDate, trigger: ReportTrigger) -> Result<CheckReportInfo>
    {
        let row = sqlx::query(concat!("INSERT INTO check_reports (created_at, date_from, date_to, trigger, status) VALUES (?, ?, ?, ?, ?) RETURNING ", report_columns!()))
            .bind(Local::now().timestamp())
            .bind(from.to_string())
            .bind(to.to_string())
            .bind(trigger.as_str())
            .bind(ReportStatus::Queued.as_str())
            .fetch_one(&self.pool)
            .await
            .context("Не удалось создать отчет проверки")?;
        report_from_row(&row)
    }

    /// Воркер берет отчет из очереди. `None` - отчет уже не в очереди (отменен)
    pub async fn claim(&self, id: i64) -> Result<Option<CheckReportInfo>>
    {
        sqlx::query(concat!("UPDATE check_reports SET status = ? WHERE id = ? AND status = ? RETURNING ", report_columns!()))
            .bind(ReportStatus::Running.as_str())
            .bind(id)
            .bind(ReportStatus::Queued.as_str())
            .fetch_optional(&self.pool)
            .await
            .context("Не удалось запустить отчет проверки")?
            .as_ref()
            .map(report_from_row)
            .transpose()
    }

    /// Отмена отчета в очереди. `None` - отчет не в очереди
    pub async fn cancel_queued(&self, id: i64) -> Result<Option<CheckReportInfo>>
    {
        sqlx::query(concat!("UPDATE check_reports SET status = ?, finished_at = ? WHERE id = ? AND status = ? RETURNING ", report_columns!()))
            .bind(ReportStatus::Cancelled.as_str())
            .bind(Local::now().timestamp())
            .bind(id)
            .bind(ReportStatus::Queued.as_str())
            .fetch_optional(&self.pool)
            .await
            .context("Не удалось отменить отчет проверки")?
            .as_ref()
            .map(report_from_row)
            .transpose()
    }

    /// Продолжение прерванного (`failed`) или отмененного отчета: снова в очередь, результаты и счетчики
    /// остаются. `None` - отчета нет или он не прерван и не отменен
    pub async fn resume(&self, id: i64) -> Result<Option<CheckReportInfo>>
    {
        sqlx::query(concat!("UPDATE check_reports SET status = ?, error = NULL, finished_at = NULL WHERE id = ? AND status IN (?, ?) RETURNING ", report_columns!()))
            .bind(ReportStatus::Queued.as_str())
            .bind(id)
            .bind(ReportStatus::Failed.as_str())
            .bind(ReportStatus::Cancelled.as_str())
            .fetch_optional(&self.pool)
            .await
            .context("Не удалось продолжить отчет проверки")?
            .as_ref()
            .map(report_from_row)
            .transpose()
    }

    /// Последний прерванный отчет по расписанию за день - продолжается вместо нового
    pub async fn failed_scheduled(&self, day: NaiveDate) -> Result<Option<i64>>
    {
        Ok(sqlx::query_scalar("SELECT id FROM check_reports WHERE trigger = ? AND date_from = ? AND status = ? ORDER BY id DESC LIMIT 1")
            .bind(ReportTrigger::Schedule.as_str())
            .bind(day.to_string())
            .bind(ReportStatus::Failed.as_str())
            .fetch_optional(&self.pool)
            .await?)
    }

    /// Документы, проверенные в других отчетах за пересекающийся период: ЕО номер -> последний такой отчет.
    /// Документы, у которых там есть проверка с ошибкой выполнения (`error`), не берутся - их нужно проверить заново
    pub async fn reusable_results(&self, id: i64, from: NaiveDate, to: NaiveDate) -> Result<std::collections::HashMap<String, i64>>
    {
        let rows: Vec<(String, i64)> = sqlx::query_as("SELECT c.eo_number, MAX(c.report_id) FROM check_results c \
            JOIN check_reports r ON r.id = c.report_id \
            WHERE r.id <> ? AND r.date_from <= ? AND r.date_to >= ? \
            AND NOT EXISTS (SELECT 1 FROM check_results e WHERE e.report_id = c.report_id AND e.eo_number = c.eo_number AND e.status = ?) \
            GROUP BY c.eo_number")
            .bind(id)
            .bind(to.to_string())
            .bind(from.to_string())
            .bind(CheckStatus::Error.as_str())
            .fetch_all(&self.pool)
            .await
            .context("Не удалось найти проверенные документы")?;
        Ok(rows.into_iter().collect())
    }

    /// Результаты документа из отчета `source` в отчет `id`, прогресс отчета - как после проверки документа
    pub async fn copy_results(&self, id: i64, source: i64, card: &PublicationDocumentCard, pages: u32) -> Result<CheckReportInfo>
    {
        let mut tx = self.pool.begin().await?;
        sqlx::query("INSERT OR REPLACE INTO check_results (report_id, eo_number, doc_id, complex_name, pages_count, check_kind, status, message, details) \
            SELECT ?, eo_number, doc_id, complex_name, pages_count, check_kind, status, message, details FROM check_results WHERE report_id = ? AND eo_number = ?")
            .bind(id)
            .bind(source)
            .bind(&card.eo_number)
            .execute(&mut *tx)
            .await?;
        let row = sqlx::query(concat!("UPDATE check_reports SET processed = processed + 1, pages_processed = pages_processed + ?, \
            problems = problems + EXISTS (SELECT 1 FROM check_results WHERE report_id = ? AND eo_number = ? AND status IN (?, ?, ?)) \
            WHERE id = ? RETURNING ", report_columns!()))
            .bind(pages)
            .bind(id)
            .bind(&card.eo_number)
            .bind(CheckStatus::Warning.as_str())
            .bind(CheckStatus::Failed.as_str())
            .bind(CheckStatus::Error.as_str())
            .bind(id)
            .fetch_one(&mut *tx)
            .await?;
        tx.commit().await.context("Не удалось скопировать результаты проверки")?;
        report_from_row(&row)
    }

    /// ЕО номера уже проверенных документов отчета: при продолжении они пропускаются
    pub async fn checked_documents(&self, id: i64) -> Result<std::collections::HashSet<String>>
    {
        Ok(sqlx::query_scalar("SELECT DISTINCT eo_number FROM check_results WHERE report_id = ?")
            .bind(id)
            .fetch_all(&self.pool)
            .await?
            .into_iter()
            .collect())
    }

    pub async fn status(&self, id: i64) -> Result<Option<ReportStatus>>
    {
        sqlx::query_scalar::<_, String>("SELECT status FROM check_reports WHERE id = ?")
            .bind(id)
            .fetch_optional(&self.pool)
            .await?
            .map(|s| s.parse().map_err(anyhow::Error::msg))
            .transpose()
    }

    /// Найденные документы, сколько их страниц будет проверено и прогресс по уже проверенным (`processed`,
    /// `pages_processed` - из них). Прогресс перезаписывается, а не продолжается: при продолжении отчета
    /// после обновления сервиса или смены параметров (max_pages, подписанты) накопленные счетчики могли
    /// считаться по-другому. Документы с проблемами пересчитываются по результатам
    pub async fn set_documents(&self, id: i64, documents: usize, pages: u64, processed: usize, pages_processed: u64) -> Result<CheckReportInfo>
    {
        let row = sqlx::query(concat!("UPDATE check_reports SET documents = ?, pages = ?, processed = ?, pages_processed = ?, \
            problems = (SELECT COUNT(DISTINCT eo_number) FROM check_results WHERE report_id = ? AND status IN (?, ?, ?)) \
            WHERE id = ? RETURNING ", report_columns!()))
            .bind(documents as i64)
            .bind(pages as i64)
            .bind(processed as i64)
            .bind(pages_processed as i64)
            .bind(id)
            .bind(CheckStatus::Warning.as_str())
            .bind(CheckStatus::Failed.as_str())
            .bind(CheckStatus::Error.as_str())
            .bind(id)
            .fetch_one(&self.pool)
            .await
            .context("Не удалось обновить отчет проверки")?;
        report_from_row(&row)
    }

    /// Результаты проверок документа и прогресс отчета (все страницы документа проверены)
    #[cfg(test)]
    pub async fn save_results(&self, id: i64, card: &PublicationDocumentCard, outcomes: &[Outcome]) -> Result<CheckReportInfo>
    {
        self.save_checked(id, card, card.pages_count, outcomes).await
    }

    /// Результаты проверок документа и прогресс отчета - одной транзакцией. `pages` - сколько страниц документа
    /// проверялось (у длинных документов только первая)
    pub async fn save_checked(&self, id: i64, card: &PublicationDocumentCard, pages: u32, outcomes: &[Outcome]) -> Result<CheckReportInfo>
    {
        let mut tx = self.pool.begin().await?;
        insert_results(&mut tx, id, card, outcomes).await?;
        let problem = i64::from(outcomes.iter().any(Outcome::is_problem));
        let row = sqlx::query(concat!("UPDATE check_reports SET processed = processed + 1, problems = problems + ?, \
            pages_processed = pages_processed + ? WHERE id = ? RETURNING ", report_columns!()))
            .bind(problem)
            .bind(pages)
            .bind(id)
            .fetch_one(&mut *tx)
            .await?;
        tx.commit().await.context("Не удалось сохранить результаты проверки")?;
        report_from_row(&row)
    }

    /// Статистика за период `from..=to` (дата публикации) по органам и видам документов (без наименований).
    /// Сверенный документ определяется при запросе: снятие отметки возвращает его в ошибочные
    pub async fn stats(&self, from: NaiveDate, to: NaiveDate) -> Result<Vec<CheckStatsRow>>
    {
        let groups: Vec<(String, String, String, bool, bool, i64)> = sqlx::query_as("SELECT s.signatory_id, s.document_type_id, s.problem_kinds, \
            s.error, v.eo_number IS NOT NULL, COUNT(*) FROM check_stats s LEFT JOIN verified_documents v ON v.eo_number = s.eo_number \
            WHERE s.publish_date BETWEEN ? AND ? GROUP BY 1, 2, 3, 4, 5")
            .bind(from.to_string())
            .bind(to.to_string())
            .fetch_all(&self.pool)
            .await
            .context("Не удалось прочитать статистику проверок")?;
        Ok(stats_rows(groups.into_iter().map(|(s, t, k, e, v, n)| (s, t, k, e, v, u32::try_from(n).unwrap_or(u32::MAX)))))
    }

    /// Есть ли документ в результатах отчета
    pub async fn has_document(&self, id: i64, eo_number: &str) -> Result<bool>
    {
        let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM check_results WHERE report_id = ? AND eo_number = ?")
            .bind(id)
            .bind(eo_number)
            .fetch_one(&self.pool)
            .await?;
        Ok(count > 0)
    }

    /// Результаты повторной проверки документа заменяют прежние, число проблем отчета пересчитывается
    pub async fn replace_results(&self, id: i64, card: &PublicationDocumentCard, outcomes: &[Outcome]) -> Result<CheckReportInfo>
    {
        let mut tx = self.pool.begin().await?;
        sqlx::query("DELETE FROM check_results WHERE report_id = ? AND eo_number = ?")
            .bind(id)
            .bind(&card.eo_number)
            .execute(&mut *tx)
            .await?;
        insert_results(&mut tx, id, card, outcomes).await?;
        let row = sqlx::query(concat!("UPDATE check_reports SET problems = (SELECT COUNT(DISTINCT eo_number) FROM check_results \
            WHERE report_id = ? AND status IN (?, ?, ?)) WHERE id = ? RETURNING ", report_columns!()))
            .bind(id)
            .bind(CheckStatus::Warning.as_str())
            .bind(CheckStatus::Failed.as_str())
            .bind(CheckStatus::Error.as_str())
            .bind(id)
            .fetch_one(&mut *tx)
            .await?;
        tx.commit().await.context("Не удалось сохранить результаты повторной проверки")?;
        report_from_row(&row)
    }

    pub async fn finish(&self, id: i64, status: ReportStatus, error: Option<&str>) -> Result<CheckReportInfo>
    {
        let row = sqlx::query(concat!("UPDATE check_reports SET status = ?, error = ?, finished_at = ? WHERE id = ? RETURNING ", report_columns!()))
            .bind(status.as_str())
            .bind(error)
            .bind(Local::now().timestamp())
            .bind(id)
            .fetch_one(&self.pool)
            .await
            .context("Не удалось завершить отчет проверки")?;
        report_from_row(&row)
    }

    /// Отчеты, которые не завершились до остановки сервиса, помечаются прерванными (`failed`); их id по порядку
    /// создания - для продолжения
    pub async fn interrupt_unfinished(&self) -> Result<Vec<i64>>
    {
        let mut ids: Vec<i64> = sqlx::query_scalar("UPDATE check_reports SET status = ?, error = ?, finished_at = ? WHERE status IN (?, ?) RETURNING id")
            .bind(ReportStatus::Failed.as_str())
            .bind("Проверка прервана остановкой сервиса")
            .bind(Local::now().timestamp())
            .bind(ReportStatus::Queued.as_str())
            .bind(ReportStatus::Running.as_str())
            .fetch_all(&self.pool)
            .await?;
        ids.sort_unstable();
        Ok(ids)
    }

    /// Есть ли за день отчет по расписанию: выполнен, выполняется или отменен оператором (неудачный и прерванный
    /// остановкой сервиса проверяются заново)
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
        // отметки «сверено» документов, которых не осталось ни в одном отчете
        sqlx::query("DELETE FROM verified_documents WHERE eo_number NOT IN (SELECT eo_number FROM check_results)")
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(deleted)
    }

    /// Удаляет завершенный отчет вместе с результатами. `None` - отчета нет, `Some(status)` - отчет еще
    /// выполняется или в очереди и не удален. Проверка статуса и удаление - одним запросом, без гонки с воркером
    pub async fn delete_report(&self, id: i64) -> Result<Option<Result<(), ReportStatus>>>
    {
        let mut tx = self.pool.begin().await?;
        let deleted = sqlx::query("DELETE FROM check_reports WHERE id = ? AND status NOT IN (?, ?)")
            .bind(id)
            .bind(ReportStatus::Queued.as_str())
            .bind(ReportStatus::Running.as_str())
            .execute(&mut *tx)
            .await
            .context("Не удалось удалить отчет проверки")?
            .rows_affected();
        if deleted == 0
        {
            drop(tx);
            return self.status(id).await.map(|status| status.map(Err));
        }
        sqlx::query("DELETE FROM check_results WHERE report_id = ?")
            .bind(id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await.context("Не удалось удалить результаты отчета проверки")?;
        Ok(Some(Ok(())))
    }

    /// Отметка оператора «сверено» (документ проверен, ошибкой не является) - ставится или снимается,
    /// общая для всех отчетов с документом. Возвращает время отметки (`None` - снята) и отчеты с документом
    /// (у них изменилось число сверенных); документа нет ни в одном отчете - `None`
    pub async fn set_verified(&self, eo_number: &str, verified: bool) -> Result<Option<(Option<Date>, Vec<CheckReportInfo>)>>
    {
        let mut tx = self.pool.begin().await?;
        let known: Option<i64> = sqlx::query_scalar("SELECT 1 FROM check_results WHERE eo_number = ? LIMIT 1")
            .bind(eo_number)
            .fetch_optional(&mut *tx)
            .await?;
        if known.is_none()
        {
            return Ok(None);
        }
        let verified_at = if verified
        {
            // повторная отметка не сдвигает время первой
            let at: i64 = sqlx::query_scalar("INSERT INTO verified_documents (eo_number, verified_at) VALUES (?, ?) \
                ON CONFLICT(eo_number) DO UPDATE SET verified_at = verified_at RETURNING verified_at")
                .bind(eo_number)
                .bind(Local::now().timestamp())
                .fetch_one(&mut *tx)
                .await?;
            Some(timestamp_to_date(at)?)
        }
        else
        {
            sqlx::query("DELETE FROM verified_documents WHERE eo_number = ?").bind(eo_number).execute(&mut *tx).await?;
            None
        };
        let reports = sqlx::query(concat!("SELECT ", report_columns!(), " FROM check_reports \
            WHERE id IN (SELECT report_id FROM check_results WHERE eo_number = ?) ORDER BY id DESC"))
            .bind(eo_number)
            .fetch_all(&mut *tx)
            .await?
            .iter()
            .map(report_from_row)
            .collect::<Result<_>>()?;
        tx.commit().await.context("Не удалось сохранить отметку «сверено»")?;
        Ok(Some((verified_at, reports)))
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
        // последние проверенные документы сверху (и перепроверенные: их результаты вставлены заново),
        // проверки одного документа рядом, в постоянном порядке
        let results = sqlx::query("SELECT c.eo_number, doc_id, complex_name, pages_count, check_kind, status, message, details, v.verified_at \
            FROM check_results c LEFT JOIN verified_documents v ON v.eo_number = c.eo_number \
            WHERE report_id = ? ORDER BY MAX(c.rowid) OVER (PARTITION BY c.eo_number) DESC, check_kind")
            .bind(id)
            .fetch_all(&self.pool)
            .await?
            .iter()
            .map(result_from_row)
            .collect::<Result<_>>()?;
        Ok(Some((report, results)))
    }
}

/// Колонки, которых нет в базах старых версий
async fn migrate(pool: &SqlitePool) -> Result<()>
{
    let columns: Vec<String> = sqlx::query_scalar("SELECT name FROM pragma_table_info('check_reports')")
        .fetch_all(pool)
        .await
        .context("Не удалось прочитать структуру check_reports")?;
    let migrations = [
        ("pages", "ALTER TABLE check_reports ADD COLUMN pages INTEGER NOT NULL DEFAULT 0"),
        ("pages_processed", "ALTER TABLE check_reports ADD COLUMN pages_processed INTEGER NOT NULL DEFAULT 0"),
    ];
    for (column, sql) in migrations
    {
        if !columns.iter().any(|c| c == column)
        {
            tracing::warn!("Миграция базы отчетов проверок: добавление колонки `{}`", column);
            sqlx::query(sql).execute(pool).await.with_context(|| format!("Не удалось добавить колонку `{}`", column))?;
        }
    }
    Ok(())
}

/// Результаты документа в отчет и в статистику. Статистика - строка на документ (`eo_number` - ключ): повторная
/// проверка, ручной и ночной отчеты с тем же документом перезаписывают ее последним результатом, а не добавляют.
/// Не удаляется вместе с отчетами
async fn insert_results(tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>, id: i64, card: &PublicationDocumentCard, outcomes: &[Outcome]) -> Result<()>
{
    // виды проверок с `failed`/`warning` через запятую с краев (`,title,pages,`): сверка вида - `instr`, без JSON
    let mut problem_kinds = String::from(",");
    for outcome in outcomes.iter().filter(|o| matches!(o.status, CheckStatus::Failed | CheckStatus::Warning))
    {
        problem_kinds.push_str(outcome.check.as_str());
        problem_kinds.push(',');
    }
    let error = outcomes.iter().any(|o| o.status == CheckStatus::Error);
    sqlx::query("INSERT INTO check_stats (eo_number, publish_date, signatory_id, document_type_id, problem_kinds, error, checked_at) \
        VALUES (?, ?, ?, ?, ?, ?, ?) ON CONFLICT(eo_number) DO UPDATE SET publish_date = excluded.publish_date, \
        signatory_id = excluded.signatory_id, document_type_id = excluded.document_type_id, problem_kinds = excluded.problem_kinds, \
        error = excluded.error, checked_at = excluded.checked_at")
        .bind(&card.eo_number)
        .bind(card.publish_date_short.as_naive_datetime().date().to_string())
        .bind(&card.signatory_authority_id)
        .bind(&card.document_type_id)
        .bind(&problem_kinds)
        .bind(error)
        .bind(Local::now().timestamp())
        .execute(&mut **tx)
        .await?;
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
            .execute(&mut **tx)
            .await?;
    }
    Ok(())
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
        pages: row.try_get::<i64, _>("pages")? as u64,
        pages_processed: row.try_get::<i64, _>("pages_processed")? as u64,
        verified: row.try_get("verified")?,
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
        verified_at: row.try_get::<Option<i64>, _>("verified_at")?.map(timestamp_to_date).transpose()?,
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

/// Строки статистики из групп (орган, вид, виды проверок с ошибками, есть `error`, сверено, документов),
/// по убыванию доли ошибочных среди проверенных, затем числа ошибочных. Наименования не заполняются
fn stats_rows(groups: impl IntoIterator<Item = (String, String, String, bool, bool, u32)>) -> Vec<CheckStatsRow>
{
    let mut rows: Vec<CheckStatsRow> = Vec::new();
    let mut index = std::collections::HashMap::new();
    for (signatory_id, document_type_id, problem_kinds, error, verified, count) in groups
    {
        let at = *index.entry((signatory_id.clone(), document_type_id.clone())).or_insert_with(||
        {
            rows.push(CheckStatsRow { signatory_id, signatory_name: String::new(), document_type_id, document_type_name: String::new(),
                documents: 0, problems: 0, unchecked: 0, kinds: Vec::new() });
            rows.len() - 1
        });
        let row = &mut rows[at];
        row.documents += count;
        // сверенный оператором - не ошибка и проверен
        if verified
        {
            continue;
        }
        let kinds: Vec<CheckKind> = problem_kinds.split(',').filter_map(|k| k.parse().ok()).collect();
        if kinds.is_empty()
        {
            row.unchecked += if error { count } else { 0 };
            continue;
        }
        row.problems += count;
        for check in kinds
        {
            match row.kinds.iter_mut().find(|k| k.check == check)
            {
                Some(k) => k.problems += count,
                None => row.kinds.push(CheckKindCount { check, problems: count }),
            }
        }
    }
    let share = |r: &CheckStatsRow| f64::from(r.problems) / f64::from((r.documents - r.unchecked).max(1));
    rows.sort_by(|a, b| share(b).total_cmp(&share(a)).then(b.problems.cmp(&a.problems)).then(b.documents.cmp(&a.documents)));
    rows
}

pub fn naive_to_date(date: NaiveDate) -> Date
{
    Date::new_date(date.day(), date.month(), date.year() as u32)
}

/// карточка документа для тестов
#[cfg(test)]
pub(crate) fn test_card(eo: &str) -> PublicationDocumentCard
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

#[cfg(test)]
mod tests
{
    use super::*;
    use shared::{CheckDetails, CheckKind};
    use crate::store::test_card as card;

    async fn store() -> ReportStore
    {
        // одно соединение: у каждого соединения к :memory: своя база
        let pool = SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
        ReportStore::with_pool(pool).await.unwrap()
    }

    #[tokio::test]
    async fn report_lifecycle()
    {
        let store = store().await;
        let day = NaiveDate::from_ymd_opt(2026, 11, 20).unwrap();
        let id = store.create_report(day, day, ReportTrigger::Schedule).await.unwrap().id;
        assert!(store.has_scheduled(day).await.unwrap());
        assert_eq!(store.claim(id).await.unwrap().unwrap().status, ReportStatus::Running);
        assert!(store.claim(id).await.unwrap().is_none(), "отчет берется из очереди один раз");
        store.set_documents(id, 2, 6, 0, 0).await.unwrap();
        let blank = Outcome::new(CheckKind::BlankPages, CheckStatus::Failed, Some("Пустые страницы: 2".to_owned()),
            Some(CheckDetails::BlankPages { blank_pages: vec![2], error_pages: vec![], pages_checked: 3, pale_pages: vec![] }));
        store.save_results(id, &card("1"), &[blank]).await.unwrap();
        let progress = store.save_results(id, &card("2"), &[Outcome::new(CheckKind::BlankPages, CheckStatus::Passed, None, None)]).await.unwrap();
        assert_eq!((progress.documents, progress.processed, progress.problems), (2, 2, 1));
        assert_eq!((progress.pages, progress.pages_processed), (6, 6));
        assert_eq!(store.finish(id, ReportStatus::Done, None).await.unwrap().status, ReportStatus::Done);

        let (report, results) = store.report(id).await.unwrap().unwrap();
        assert_eq!((report.documents, report.processed, report.problems), (2, 2, 1));
        assert_eq!(report.status, ReportStatus::Done);
        // последний проверенный сверху
        assert_eq!(results.iter().map(|r| r.eo_number.as_str()).collect::<Vec<_>>(), ["2", "1"]);
        assert_eq!(results[1].details, Some(CheckDetails::BlankPages { blank_pages: vec![2], error_pages: vec![], pages_checked: 3, pale_pages: vec![] }));
        assert_eq!(store.reports().await.unwrap().len(), 1);

        // повторная проверка: проблемный документ стал валидным
        assert!(store.has_document(id, "1").await.unwrap());
        assert!(!store.has_document(id, "3").await.unwrap());
        let fixed = Outcome::new(CheckKind::BlankPages, CheckStatus::Passed, None,
            Some(CheckDetails::BlankPages { blank_pages: vec![], error_pages: vec![], pages_checked: 3, pale_pages: vec![] }));
        let report = store.replace_results(id, &card("1"), &[fixed]).await.unwrap();
        assert_eq!((report.processed, report.problems), (2, 0));
        let (_, results) = store.report(id).await.unwrap().unwrap();
        // перепроверенный поднимается наверх
        assert_eq!((results.len(), results[0].eo_number.as_str(), results[0].status), (2, "1", CheckStatus::Passed));
        let broken = Outcome::new(CheckKind::BlankPages, CheckStatus::Error, Some("нет страницы".to_owned()), None);
        assert_eq!(store.replace_results(id, &card("2"), &[broken]).await.unwrap().problems, 1);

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
        assert_eq!(store.interrupt_unfinished().await.unwrap().len(), 1);
        assert!(!store.has_scheduled(day).await.unwrap(), "прерванный отчет должен проверяться заново");
        // ручная проверка не заменяет проверку по расписанию
        store.create_report(day, day, ReportTrigger::Manual).await.unwrap();
        assert!(!store.has_scheduled(day).await.unwrap());
    }

    #[tokio::test]
    async fn cancel_queued_report()
    {
        let store = store().await;
        let day = NaiveDate::from_ymd_opt(2026, 11, 22).unwrap();
        let id = store.create_report(day, day, ReportTrigger::Schedule).await.unwrap().id;
        let cancelled = store.cancel_queued(id).await.unwrap().unwrap();
        assert_eq!(cancelled.status, ReportStatus::Cancelled);
        assert!(cancelled.finished_at.is_some());
        assert!(store.claim(id).await.unwrap().is_none(), "отмененный отчет воркер пропускает");
        assert!(store.cancel_queued(id).await.unwrap().is_none());
        assert_eq!(store.status(id).await.unwrap(), Some(ReportStatus::Cancelled));
        assert_eq!(store.status(id + 1).await.unwrap(), None);
        assert!(store.has_scheduled(day).await.unwrap(), "отмененная оператором проверка по расписанию не повторяется");
    }

    #[tokio::test]
    async fn migrates_reports_without_pages()
    {
        let pool = SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
        sqlx::raw_sql("CREATE TABLE check_reports (id INTEGER PRIMARY KEY AUTOINCREMENT, created_at INTEGER NOT NULL, finished_at INTEGER, \
            date_from TEXT NOT NULL, date_to TEXT NOT NULL, trigger TEXT NOT NULL, status TEXT NOT NULL, documents INTEGER NOT NULL DEFAULT 0, \
            processed INTEGER NOT NULL DEFAULT 0, problems INTEGER NOT NULL DEFAULT 0, error TEXT); \
            INSERT INTO check_reports (created_at, date_from, date_to, trigger, status) VALUES (0, '2026-11-20', '2026-11-20', 'manual', 'done');")
            .execute(&pool).await.unwrap();
        let store = ReportStore::with_pool(pool).await.unwrap();
        let reports = store.reports().await.unwrap();
        assert_eq!((reports[0].pages, reports[0].pages_processed), (0, 0));
    }

    #[tokio::test]
    async fn resume_interrupted_report()
    {
        let store = store().await;
        let day = NaiveDate::from_ymd_opt(2026, 11, 24).unwrap();
        let id = store.create_report(day, day, ReportTrigger::Schedule).await.unwrap().id;
        assert!(store.resume(id).await.unwrap().is_none(), "в очереди продолжать нечего");
        store.claim(id).await.unwrap();
        store.set_documents(id, 3, 9, 0, 0).await.unwrap();
        store.save_results(id, &card("1"), &[Outcome::new(CheckKind::BlankPages, CheckStatus::Failed, None, None)]).await.unwrap();
        assert!(store.resume(id).await.unwrap().is_none(), "выполняемый не продолжается");
        store.interrupt_unfinished().await.unwrap();
        assert_eq!(store.failed_scheduled(day).await.unwrap(), Some(id));

        let resumed = store.resume(id).await.unwrap().unwrap();
        assert_eq!((resumed.status, resumed.error, resumed.finished_at), (ReportStatus::Queued, None, None));
        assert_eq!((resumed.processed, resumed.problems, resumed.pages_processed), (1, 1, 3), "счетчики продолжаются");
        assert_eq!(store.checked_documents(id).await.unwrap(), ["1".to_owned()].into());
        assert!(store.has_scheduled(day).await.unwrap(), "продолженный отчет - отчет за день");
        assert_eq!(store.failed_scheduled(day).await.unwrap(), None);
        // отмененный тоже продолжается
        store.cancel_queued(id).await.unwrap();
        assert!(store.resume(id).await.unwrap().is_some());
    }

    #[tokio::test]
    async fn stats_count_document_once()
    {
        let store = store().await;
        let day = NaiveDate::from_ymd_opt(2026, 11, 20).unwrap();
        let failed = |kind| Outcome::new(kind, CheckStatus::Failed, None, None);
        let passed = |kind| Outcome::new(kind, CheckStatus::Passed, None, None);
        let first = store.create_report(day, day, ReportTrigger::Schedule).await.unwrap().id;
        let second = store.create_report(day, day, ReportTrigger::Manual).await.unwrap().id;
        // документ 1 в двух отчетах: в статистике один раз, по последней проверке
        store.save_results(first, &card("1"), &[failed(CheckKind::Title), passed(CheckKind::Pages)]).await.unwrap();
        store.save_results(second, &card("1"), &[failed(CheckKind::BlankPages), failed(CheckKind::Pages)]).await.unwrap();
        store.save_results(first, &card("2"), &[passed(CheckKind::Title)]).await.unwrap();
        store.save_results(first, &card("3"), &[Outcome::new(CheckKind::Title, CheckStatus::Error, None, None)]).await.unwrap();
        let mut other = card("4");
        other.document_type_id = "t2".to_owned();
        store.save_results(first, &other, &[Outcome::new(CheckKind::Title, CheckStatus::Warning, None, None)]).await.unwrap();

        let nov = |from, to| (NaiveDate::from_ymd_opt(2026, 11, from).unwrap(), NaiveDate::from_ymd_opt(2026, 11, to).unwrap());
        let (from, to) = nov(1, 30);
        let rows = store.stats(from, to).await.unwrap();
        assert_eq!(rows.len(), 2);
        // вид t2: 1 из 1 - выше, чем t: 1 из 2 проверенных (документ 3 не проверен)
        assert_eq!((rows[0].document_type_id.as_str(), rows[0].documents, rows[0].problems), ("t2", 1, 1));
        let row = &rows[1];
        assert_eq!((row.signatory_id.as_str(), row.documents, row.problems, row.unchecked), ("s", 3, 1, 1));
        let mut kinds: Vec<_> = row.kinds.iter().map(|k| (k.check, k.problems)).collect();
        kinds.sort_by_key(|(k, _)| k.as_str());
        assert_eq!(kinds, [(CheckKind::BlankPages, 1), (CheckKind::Pages, 1)], "по последней проверке, без title из первой");

        // повторная проверка исправленного документа - уже не ошибочный
        store.replace_results(second, &card("1"), &[passed(CheckKind::BlankPages)]).await.unwrap();
        assert_eq!(store.stats(from, to).await.unwrap()[1].problems, 0);
        // сверенный - не ошибочный, снятие отметки возвращает
        store.set_verified("4", true).await.unwrap();
        assert_eq!(store.stats(from, to).await.unwrap().iter().map(|r| r.problems).sum::<u32>(), 0);
        store.set_verified("4", false).await.unwrap();
        assert_eq!(store.stats(from, to).await.unwrap().iter().map(|r| r.problems).sum::<u32>(), 1);
        // удаление отчетов статистику не трогает; границы периода включаются, вне периода - пусто
        store.delete_report(first).await.unwrap();
        assert_eq!(store.stats(from, to).await.unwrap().iter().map(|r| r.documents).sum::<u32>(), 4);
        let (day, _) = nov(20, 20);
        assert_eq!(store.stats(day, day).await.unwrap().iter().map(|r| r.documents).sum::<u32>(), 4);
        let (from, to) = nov(21, 30);
        assert!(store.stats(from, to).await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn verified_document_in_all_reports()
    {
        let store = store().await;
        let day = NaiveDate::from_ymd_opt(2026, 11, 23).unwrap();
        let failed = |message: &str| [Outcome::new(CheckKind::Title, CheckStatus::Warning, Some(message.to_owned()), None)];
        let first = store.create_report(day, day, ReportTrigger::Schedule).await.unwrap().id;
        store.save_results(first, &card("1"), &failed("штамп")).await.unwrap();
        store.save_results(first, &card("2"), &failed("опечатка")).await.unwrap();
        let second = store.create_report(day, day, ReportTrigger::Manual).await.unwrap().id;
        store.save_results(second, &card("1"), &failed("штамп")).await.unwrap();

        assert!(store.set_verified("нет такого", true).await.unwrap().is_none());
        let (at, reports) = store.set_verified("1", true).await.unwrap().unwrap();
        assert!(at.is_some());
        // оба отчета с документом, сверенный - один из проблемных
        assert_eq!(reports.iter().map(|r| (r.id, r.problems, r.verified)).collect::<Vec<_>>(), [(second, 1, 1), (first, 2, 1)]);
        let (_, results) = store.report(first).await.unwrap().unwrap();
        let verified = |eo: &str| results.iter().find(|r| r.eo_number == eo).unwrap().verified_at.is_some();
        assert!(verified("1") && !verified("2"));
        // повторная отметка не меняет время, повторная проверка отметку не снимает
        assert_eq!(store.set_verified("1", true).await.unwrap().unwrap().0, at);
        store.replace_results(first, &card("1"), &failed("штамп")).await.unwrap();
        assert_eq!(store.reports().await.unwrap().iter().map(|r| r.verified).collect::<Vec<_>>(), [1, 1]);

        let (at, reports) = store.set_verified("1", false).await.unwrap().unwrap();
        assert!(at.is_none());
        assert!(reports.iter().all(|r| r.verified == 0));
    }

    #[tokio::test]
    async fn reuse_results_of_other_reports()
    {
        let store = store().await;
        let day = NaiveDate::from_ymd_opt(2026, 11, 25).unwrap();
        let other_day = NaiveDate::from_ymd_opt(2026, 11, 26).unwrap();
        // ручная за период с этим днем: документ 1 с проблемой, документ 2 с ошибкой выполнения
        let manual = store.create_report(day - chrono::Days::new(1), day, ReportTrigger::Manual).await.unwrap().id;
        store.save_results(manual, &card("1"), &[Outcome::new(CheckKind::BlankPages, CheckStatus::Failed, Some("пусто".to_owned()), None),
            Outcome::new(CheckKind::Title, CheckStatus::Passed, None, None)]).await.unwrap();
        store.save_results(manual, &card("2"), &[Outcome::new(CheckKind::Title, CheckStatus::Error, None, None)]).await.unwrap();
        // другой день - не подходит
        let unrelated = store.create_report(other_day, other_day, ReportTrigger::Manual).await.unwrap().id;
        store.save_results(unrelated, &card("3"), &[Outcome::new(CheckKind::BlankPages, CheckStatus::Passed, None, None)]).await.unwrap();

        let scheduled = store.create_report(day, day, ReportTrigger::Schedule).await.unwrap().id;
        let reusable = store.reusable_results(scheduled, day, day).await.unwrap();
        assert_eq!(reusable, [("1".to_owned(), manual)].into(), "с ошибкой и за другой день не берутся");

        let report = store.copy_results(scheduled, manual, &card("1"), 3).await.unwrap();
        assert_eq!((report.processed, report.problems, report.pages_processed), (1, 1, 3));
        let (_, results) = store.report(scheduled).await.unwrap().unwrap();
        assert_eq!(results.len(), 2);
        assert_eq!((results[0].status, results[0].message.as_deref()), (CheckStatus::Failed, Some("пусто")));
    }

    #[tokio::test]
    async fn delete_finished_report_only()
    {
        let store = store().await;
        let day = NaiveDate::from_ymd_opt(2026, 11, 23).unwrap();
        let id = store.create_report(day, day, ReportTrigger::Schedule).await.unwrap().id;
        assert_eq!(store.delete_report(id).await.unwrap(), Some(Err(ReportStatus::Queued)));
        store.claim(id).await.unwrap();
        assert_eq!(store.delete_report(id).await.unwrap(), Some(Err(ReportStatus::Running)));
        store.save_results(id, &card("1"), &[Outcome::new(CheckKind::BlankPages, CheckStatus::Passed, None, None)]).await.unwrap();
        store.finish(id, ReportStatus::Done, None).await.unwrap();

        assert_eq!(store.delete_report(id).await.unwrap(), Some(Ok(())));
        assert!(store.report(id).await.unwrap().is_none());
        let left: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM check_results").fetch_one(&store.pool).await.unwrap();
        assert_eq!(left, 0);
        assert_eq!(store.delete_report(id).await.unwrap(), None);
        assert!(!store.has_scheduled(day).await.unwrap(), "удаленный отчет по расписанию проверяется заново");
    }
}
