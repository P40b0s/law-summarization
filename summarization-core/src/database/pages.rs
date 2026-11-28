
use std::sync::Arc;
use sqlx::{SqlitePool, prelude::FromRow};
use anyhow::{Context, Result};

/// Распознанный текст страницы документа.
/// Хранится чтобы при сбое продолжить обработку документа с места ошибки
/// и чтобы можно было пересоставить краткое содержание без повторного распознавания
#[derive(FromRow, Debug, Clone)]
pub struct PageText
{
    pub page: i64,
    pub text: String,
    pub tokens: i64,
}

pub struct PagesTable
{
    connection: Arc<SqlitePool>,
}

impl PagesTable
{
    fn create_code() -> &'static str
    {
        "BEGIN IMMEDIATE;
        CREATE TABLE IF NOT EXISTS pages (
        eo_number TEXT NOT NULL,
        page INTEGER NOT NULL,
        text TEXT NOT NULL,
        tokens INTEGER NOT NULL,
        created_at TEXT NOT NULL DEFAULT (datetime('now')),
        PRIMARY KEY(eo_number, page)
        );
        CREATE INDEX IF NOT EXISTS pages_created_at ON pages(created_at);
        COMMIT;"
    }

    pub async fn new(pool: Arc<SqlitePool>) -> Result<Self>
    {
        sqlx::query(Self::create_code()).execute(&*pool).await
            .context("Failed to create pages table")?;
        Ok(Self { connection: pool })
    }

    pub async fn save(&self, eo_number: &str, page: i64, text: &str, tokens: i64) -> Result<()>
    {
        sqlx::query("INSERT OR REPLACE INTO pages (eo_number, page, text, tokens) VALUES (?, ?, ?, ?)")
            .bind(eo_number)
            .bind(page)
            .bind(text)
            .bind(tokens)
            .execute(&*self.connection)
            .await
            .context("Failed to save page text")?;
        Ok(())
    }

    pub async fn get(&self, eo_number: &str) -> Result<Vec<PageText>>
    {
        let pages = sqlx::query_as::<_, PageText>("SELECT page, text, tokens FROM pages WHERE eo_number = ? ORDER BY page")
            .bind(eo_number)
            .fetch_all(&*self.connection)
            .await
            .context("Failed to fetch page texts")?;
        Ok(pages)
    }

    pub async fn get_page(&self, eo_number: &str, page: i64) -> Result<Option<PageText>>
    {
        sqlx::query_as::<_, PageText>("SELECT page, text, tokens FROM pages WHERE eo_number = ? AND page = ?")
            .bind(eo_number)
            .bind(page)
            .fetch_optional(&*self.connection)
            .await
            .context("Failed to fetch page text")
    }

    /// Удаляет страницы, распознанные раньше чем `days` дней назад, возвращает количество удаленных
    pub async fn delete_older_than(&self, days: u32) -> Result<u64>
    {
        let deleted = sqlx::query("DELETE FROM pages WHERE created_at < datetime('now', ?)")
            .bind(format!("-{} days", days))
            .execute(&*self.connection)
            .await
            .context("Failed to delete old page texts")?
            .rows_affected();
        Ok(deleted)
    }
}

#[cfg(test)]
mod tests
{
    use super::*;
    use sqlx::sqlite::SqlitePoolOptions;

    #[tokio::test]
    async fn save_get_and_cleanup()
    {
        let pool = SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
        let table = PagesTable::new(Arc::new(pool)).await.unwrap();
        table.save("1", 2, "second", 20).await.unwrap();
        table.save("1", 1, "first", 10).await.unwrap();
        table.save("1", 1, "first fixed", 11).await.unwrap();
        table.save("2", 1, "other", 5).await.unwrap();

        let pages = table.get("1").await.unwrap();
        assert_eq!(pages.iter().map(|p| (p.page, p.text.as_str(), p.tokens)).collect::<Vec<_>>(), vec![(1, "first fixed", 11), (2, "second", 20)]);

        sqlx::query("UPDATE pages SET created_at = datetime('now', '-31 days') WHERE eo_number = '1'")
            .execute(&*table.connection).await.unwrap();
        assert_eq!(table.delete_older_than(30).await.unwrap(), 2);
        assert!(table.get("1").await.unwrap().is_empty());
        assert_eq!(table.get("2").await.unwrap().len(), 1);
    }
}
