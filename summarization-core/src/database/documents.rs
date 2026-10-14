
use std::sync::Arc;
use serde::{Deserialize, Serialize};
use sqlx::{Row, SqlitePool, prelude::FromRow, sqlite::SqliteRow};
use tracing::{error, warn};
use anyhow::{Context, Result};
use shared::DocumentStatus;
use utilites::Date;

/// SELECT всех колонок таблицы documents, sqlx требует статическую строку запроса
macro_rules! select_documents 
{
    ($tail:literal) => 
    {
        concat!("SELECT eo_number, doc_id, summarization_text, complex_name, checked_time, unloaded, publication_date, pages_count, status, error, attempts FROM documents", $tail)
    };
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct DocumentsDbo
{
    pub eo_number: String,
    pub publication_date: Date,
    pub doc_id: String,
    pub summarization_text: Option<String>,
    pub complex_name: String,
    pub checked_time: Option<Date>,
    pub unloaded: bool,
    pub pages_count: i32,
    pub status: DocumentStatus,
    pub error: Option<String>,
    pub attempts: i32,
}

#[derive(FromRow, Debug)]
pub struct DocumentStatsRow 
{
    pub publication_date: String,
    pub total_count: i64,
    pub checked_count: i64,
    pub unloaded_count: i64,
}

impl FromRow<'_, SqliteRow> for DocumentsDbo 
{
    fn from_row(row: &SqliteRow) -> sqlx::Result<Self> 
    {
        let eo_number: String =  row.try_get("eo_number")?;
        let doc_id: String = row.try_get("doc_id")?;
        let summarization_text: Option<String> =  row.try_get("summarization_text")?;
        let complex_name: String = row.try_get("complex_name")?;
        let publication_date: String = row.try_get("publication_date")?;
        let publication_date = Date::parse(&publication_date)
            .ok_or_else(|| sqlx::Error::Decode(format!("Failed to parse publication date `{}`", publication_date).into()))?;
        let checked_time: Option<String> = row.try_get("checked_time")?;
        let checked_time = checked_time.and_then(|ct| Date::parse(ct));
        let unloaded: bool = row.try_get("unloaded")?;
        let pages_count: i32 = row.try_get("pages_count")?;
        let status: String = row.try_get("status")?;
        let status: DocumentStatus = status.parse().map_err(|e: String| sqlx::Error::Decode(e.into()))?;
        let error: Option<String> = row.try_get("error")?;
        let attempts: i32 = row.try_get("attempts")?;
        let obj = DocumentsDbo
        {
            eo_number,
            doc_id,
            summarization_text,
            complex_name,
            checked_time,
            unloaded,
            publication_date,
            pages_count,
            status,
            error,
            attempts,
        };
        Ok(obj)
    }
}

pub struct DocumentsTable
{
    connection: Arc<SqlitePool>,
}

impl DocumentsTable
{
     fn create_code() -> &'static str 
    {
        "BEGIN;
        CREATE TABLE IF NOT EXISTS documents (
        eo_number TEXT NOT NULL,
        doc_id TEXT NOT NULL,
        summarization_text TEXT,
        complex_name TEXT NOT NULL,
        checked_time TEXT,
        unloaded BOOLEAN NOT NULL DEFAULT 0,
        publication_date TEXT NOT NULL,
        pages_count INTEGER NOT NULL DEFAULT 0,
        status TEXT NOT NULL DEFAULT 'done',
        error TEXT,
        attempts INTEGER NOT NULL DEFAULT 0,
        PRIMARY KEY(eo_number)
        );
        COMMIT;"
    }

    pub async fn new(pool: Arc<SqlitePool>) -> Result<Self>
    {
        let r1 = sqlx::query(Self::create_code()).execute(&*pool).await;
        if r1.is_err()
        {
            error!("{}", r1.as_ref().err().unwrap());
            let _ = r1?;
        };
        Self::migrate(&pool).await?;
        Ok(Self
        {
            connection: pool,
        })
    }
    /// Добавляет колонки, которых нет в базах созданных старыми версиями сервиса
    async fn migrate(pool: &SqlitePool) -> Result<()>
    {
        let columns: Vec<String> = sqlx::query_scalar("SELECT name FROM pragma_table_info('documents')")
            .fetch_all(pool)
            .await
            .context("Failed to read documents table info")?;
        let migrations = [
            ("status", "ALTER TABLE documents ADD COLUMN status TEXT NOT NULL DEFAULT 'done'"),
            ("error", "ALTER TABLE documents ADD COLUMN error TEXT"),
            ("attempts", "ALTER TABLE documents ADD COLUMN attempts INTEGER NOT NULL DEFAULT 0"),
        ];
        for (column, sql) in migrations
        {
            if !columns.iter().any(|c| c == column)
            {
                warn!("Миграция базы: добавление колонки `{}`", column);
                sqlx::query(sql).execute(pool).await
                    .with_context(|| format!("Failed to add column `{}`", column))?;
            }
        }
        Ok(())
    }

    /// Добавить документ в БД или обновить результат его обработки,
    /// пользовательские поля (`checked_time`, `unloaded`) у существующего документа не меняются
    pub async fn upsert(&self, doc: &DocumentsDbo) -> Result<()>
    {
        sqlx::query(
            "INSERT INTO documents (eo_number, doc_id, summarization_text, complex_name, checked_time, unloaded, publication_date, pages_count, status, error, attempts) 
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
             ON CONFLICT(eo_number) DO UPDATE SET
                doc_id = excluded.doc_id,
                summarization_text = excluded.summarization_text,
                complex_name = excluded.complex_name,
                publication_date = excluded.publication_date,
                pages_count = excluded.pages_count,
                status = excluded.status,
                error = excluded.error,
                attempts = excluded.attempts"
        )
        .bind(&doc.eo_number)
        .bind(&doc.doc_id)
        .bind(&doc.summarization_text)
        .bind(&doc.complex_name)
        .bind(doc.checked_time.as_ref().map(|d| d.to_string()))
        .bind(doc.unloaded)
        .bind(doc.publication_date.format(utilites::DateFormat::SerializeDate))
        .bind(doc.pages_count)
        .bind(doc.status.as_str())
        .bind(&doc.error)
        .bind(doc.attempts)
        .execute(&*self.connection)
        .await
        .context("Failed to save document")?;
        Ok(())
    }

    pub async fn get_calendar_info(&self, from: Date, to: Date) -> Result<Vec<DocumentStatsRow>>
    {
        let rows: Vec<DocumentStatsRow> = sqlx::query_as::<_, DocumentStatsRow>(
        r#"
            SELECT 
                publication_date,
                COUNT(*) AS total_count,
                SUM(CASE WHEN checked_time IS NOT NULL THEN 1 ELSE 0 END) AS checked_count,
                SUM(CASE WHEN unloaded = 1 THEN 1 ELSE 0 END) AS unloaded_count
            FROM documents
            WHERE publication_date BETWEEN ? AND ?
            GROUP BY publication_date
            ORDER BY publication_date
        "#)
        .bind(from.format(utilites::DateFormat::SerializeDate))
        .bind(to.format(utilites::DateFormat::SerializeDate))
        .fetch_all(&*self.connection)
         .await
        .context("Failed to get calendar info")?;
        Ok(rows)
    }

    /// Получить документ по eo_number
    pub async fn get_by_id(&self, eo_number: &str) -> Result<Option<DocumentsDbo>>
    {
        let result = sqlx::query_as::<_, DocumentsDbo>(
            select_documents!(" WHERE eo_number = ?")
        )
        .bind(eo_number)
        .fetch_optional(&*self.connection)
        .await
        .context("Failed to fetch document")?;
        Ok(result)
    }

    /// Получить документы по дате публикации
    pub async fn get_by_publication_date(&self, publication_date: &utilites::Date) -> Result<Vec<DocumentsDbo>>
    {
        let results = sqlx::query_as::<_, DocumentsDbo>(
            select_documents!(" WHERE publication_date = ?")
        )
        .bind(publication_date.format(utilites::DateFormat::SerializeDate))
        .fetch_all(&*self.connection)
        .await
        .context("Failed to fetch documents")?;
        Ok(results)
    }

    /// Обновить документ
    pub async fn update(&self, doc: &DocumentsDbo) -> Result<()>
    {
        let rows_affected = sqlx::query(
            "UPDATE documents SET doc_id = ?, summarization_text = ?, complex_name = ?, checked_time = ?, unloaded = ?, publication_date = ? WHERE eo_number = ?"
        )
        .bind(&doc.doc_id)
        .bind(&doc.summarization_text)
        .bind(&doc.complex_name)
        .bind(doc.checked_time.as_ref().map(|d| d.to_string()))
        .bind(doc.unloaded)
        .bind(doc.publication_date.format(utilites::DateFormat::SerializeDate))
        .bind(&doc.eo_number)
        .execute(&*self.connection)
        .await
        .context("Failed to update document")?
        .rows_affected();

        if rows_affected == 0 {
            warn!("No document found with eo_number: {}", doc.eo_number);
        }
        Ok(())
    }
    pub async fn partialy_update(&self, doc_id: &str, summarization_text: Option<&String>, checked_time: Option<&Date>, unloaded: bool) -> Result<()>
    {
        let rows_affected = sqlx::query(
            // пустой summarization_text не затирает сохраненное краткое содержание
            "UPDATE documents SET summarization_text = COALESCE(?, summarization_text), checked_time = ?, unloaded = ? WHERE doc_id = ?"
        )
        .bind(summarization_text)
        .bind(checked_time.map(|d| d.to_string()))
        .bind(unloaded)
        .bind(doc_id)
        .execute(&*self.connection)
        .await
        .inspect_err(|e|error!("{e}"))
        .context("Failed to partialy update document")?
        .rows_affected();

        if rows_affected == 0 {
            warn!("No document found with id: {}", doc_id);
        }
        Ok(())
    }

    /// Удалить документ по eo_number
    pub async fn delete(&self, eo_number: &str) -> Result<()>
    {
        let rows_affected = sqlx::query("DELETE FROM documents WHERE eo_number = ?")
        .bind(eo_number)
        .execute(&*self.connection)
        .await
        .context("Failed to delete document")?
        .rows_affected();

        if rows_affected == 0 {
            warn!("No document found with eo_number: {}", eo_number);
        }
        Ok(())
    }

    /// Получить все документы
    pub async fn get_all(&self) -> Result<Vec<DocumentsDbo>>
    {
        let results = sqlx::query_as::<_, DocumentsDbo>(
            select_documents!("")
        )
        .fetch_all(&*self.connection)
        .await
        .context("Failed to fetch all documents")?;
        Ok(results)
    }

    /// Установить флаг `unloaded` для документа
    pub async fn set_unloaded(&self, eo_number: &str, unloaded: bool) -> Result<()> {
        let rows_affected = sqlx::query("UPDATE documents SET unloaded = ? WHERE eo_number = ?")
            .bind(unloaded)
            .bind(eo_number)
            .execute(&*self.connection)
            .await
            .context("Failed to set unloaded flag")?
            .rows_affected();
        if rows_affected == 0 {
            warn!("No document found with eo_number: {}", eo_number);
        }
        Ok(())
    }

    pub async fn set_summary(&self, eo_number: &str, summary: String) -> Result<()> {
        let rows_affected = sqlx::query("UPDATE documents SET summarization_text = ? WHERE eo_number = ?")
            .bind(summary)
            .bind(eo_number)
            .execute(&*self.connection)
            .await
            .context("Failed to set summary")?
            .rows_affected();
        if rows_affected == 0 {
            warn!("No document found with eo_number: {}", eo_number);
        }
        Ok(())
    }

    /// Получить все документы с `unloaded = true`
    pub async fn get_unloaded(&self) -> Result<Vec<DocumentsDbo>> {
        let results = sqlx::query_as::<_, DocumentsDbo>(
            select_documents!(" WHERE unloaded = 1")
        )
        .fetch_all(&*self.connection)
        .await
        .context("Failed to fetch unloaded documents")?;
        Ok(results)
    }

    /// Обновить поле `checked_time` (может быть `None` для очистки)
    pub async fn set_checked_time(&self, eo_number: &str, checked_time: Option<Date>) -> Result<()> {
        let rows_affected = sqlx::query("UPDATE documents SET checked_time = ? WHERE eo_number = ?")
            .bind(checked_time.as_ref().map(|d| d.to_string()))
            .bind(eo_number)
            .execute(&*self.connection)
            .await
            .context("Failed to set checked_time")?
            .rows_affected();
        if rows_affected == 0 {
            warn!("No document found with eo_number: {}", eo_number);
        }
        Ok(())
    }
}
#[cfg(test)]
mod tests
{
    use super::*;
    use sqlx::sqlite::SqlitePoolOptions;

    async fn memory_pool() -> SqlitePool
    {
        // одно соединение, иначе у каждого соединения будет своя in-memory база
        SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap()
    }

    fn dbo(status: DocumentStatus, attempts: i32) -> DocumentsDbo
    {
        DocumentsDbo
        {
            eo_number: "0001202610140001".to_owned(),
            publication_date: Date::parse("2026-10-14").unwrap(),
            doc_id: "id".to_owned(),
            summarization_text: None,
            complex_name: "name".to_owned(),
            checked_time: None,
            unloaded: false,
            pages_count: 3,
            status,
            error: Some("error".to_owned()),
            attempts,
        }
    }

    #[tokio::test]
    async fn migrates_old_schema()
    {
        let pool = memory_pool().await;
        sqlx::query("CREATE TABLE documents (eo_number TEXT NOT NULL, doc_id TEXT NOT NULL, summarization_text TEXT, complex_name TEXT NOT NULL, checked_time TEXT, unloaded BOOLEAN NOT NULL DEFAULT 0, publication_date TEXT NOT NULL, pages_count INTEGER NOT NULL DEFAULT 0, PRIMARY KEY(eo_number))")
            .execute(&pool).await.unwrap();
        sqlx::query("INSERT INTO documents (eo_number, doc_id, summarization_text, complex_name, publication_date, pages_count) VALUES ('1', 'id', 'summary', 'name', '2026-10-14', 2)")
            .execute(&pool).await.unwrap();
        let table = DocumentsTable::new(Arc::new(pool)).await.unwrap();
        let doc = table.get_by_id("1").await.unwrap().unwrap();
        assert_eq!(doc.status, DocumentStatus::Done);
        assert_eq!(doc.attempts, 0);
        assert!(doc.error.is_none());
    }

    #[tokio::test]
    async fn upsert_keeps_user_fields()
    {
        let table = DocumentsTable::new(Arc::new(memory_pool().await)).await.unwrap();
        let mut doc = dbo(DocumentStatus::Failed, 1);
        table.upsert(&doc).await.unwrap();
        table.set_unloaded(&doc.eo_number, true).await.unwrap();

        doc.status = DocumentStatus::Done;
        doc.summarization_text = Some("summary".to_owned());
        doc.error = None;
        doc.attempts = 2;
        table.upsert(&doc).await.unwrap();

        let saved = table.get_by_id(&doc.eo_number).await.unwrap().unwrap();
        assert_eq!(saved.status, DocumentStatus::Done);
        assert_eq!(saved.attempts, 2);
        assert_eq!(saved.summarization_text.as_deref(), Some("summary"));
        assert!(saved.error.is_none());
        assert!(saved.unloaded);
    }
}
