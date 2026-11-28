use std::{path::Path, time::Duration};
use sqlx::{sqlite::{SqliteConnectOptions, SqlitePoolOptions}, SqlitePool};

/// `path` - файл базы, относительный путь считается от рабочей директории. Файл создается, если его нет
pub async fn new_connection<P: AsRef<Path>>(path: P) -> anyhow::Result<SqlitePool>
{
    let path = path.as_ref();
    tracing::info!("База данных: {}", std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf()).display());
    let options = SqliteConnectOptions::new()
    .filename(path)
    .create_if_missing(true)
    .journal_mode(sqlx::sqlite::SqliteJournalMode::Wal);

    let pool = SqlitePoolOptions::new()
    .max_connections(5)
    .acquire_timeout(Duration::from_secs(3))
    .connect_with(options)
    .await?;
    Ok(pool)
}