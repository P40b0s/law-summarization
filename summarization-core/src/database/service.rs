use tokio::sync::mpsc;
use tracing::{error, info};

use super::commands::DbCommand;
use std::sync::Arc;

use super::connection::new_connection;
use super::documents::{DocumentsTable, DocumentsDbo};
use super::pages::PagesTable;

pub fn start_database_service(receiver: mpsc::Receiver<DbCommand>)
{
    tokio::spawn(async move 
    {
        match database_service(receiver).await
        {
            Ok(_) => info!("Database service stopped"),
            Err(e) => 
            {
                // без базы сервис бесполезен, завершаем процесс, а не оставляем его полуживым
                error!("Database service crashed: {}", e);
                std::process::exit(1);
            }
        }
    });
}

async fn database_service(mut receiver: mpsc::Receiver<DbCommand>) -> anyhow::Result<()>
{
    let pool = Arc::new(new_connection("law_summaries").await?);
    let documents = DocumentsTable::new(Arc::clone(&pool)).await?;
    let pages = PagesTable::new(pool).await?;
    while let Some(command) = receiver.recv().await 
    {
        match command 
        {
            DbCommand::SaveDocument { doc_id, eo_number, pages_count, publication_date, complex_name, summary, status, error, attempts, respond } => 
            {
                info!("Saving document {} with status {}", eo_number, status.as_str());
                let doc = DocumentsDbo {
                    doc_id,
                    eo_number,
                    summarization_text: summary,
                    complex_name,
                    checked_time: None,
                    unloaded: false,
                    publication_date,
                    pages_count,
                    status,
                    error,
                    attempts,
                };
                let result = documents.upsert(&doc).await
                    .inspect_err(|e| error!("Failed to save document: {}", e));
                respond.send(result).unwrap_or_else(|e| error!("Failed to send response for SaveDocument: {:?}", e));
            }
            DbCommand::UpdateDocument { doc_id, summary, checked_time, unloaded, respond } => 
            {
                info!("Partialy update document: {}", doc_id);
                let result = documents.partialy_update(&doc_id, summary.as_ref(), checked_time.as_ref(), unloaded).await
                    .inspect_err(|e| error!("Failed to partialy update document: {}", e));
                respond.send(result).unwrap_or_else(|e| error!("Failed to send response for UpdateDocument: {:?}", e));
            }
            DbCommand::DeleteDocument { eo_number, respond } =>
            {
                // Логика удаления документа из БД
                info!("Delete document: {}", eo_number);
                let result = documents.delete(&eo_number).await
                    .inspect_err(|e| error!("Failed to send response for DeleteDocument: {}", e));
                respond.send(result).unwrap_or_else(|e| error!("Failed to send response for DeleteDocument: {:?}", e));
            }
            DbCommand::GetDocument { eo_number, respond } =>
            {
                // Логика получения документа из БД
                info!("Get document: {}", eo_number);
                let result = documents.get_by_id(&eo_number).await
                    .inspect_err(|e| error!("Failed to send response for GetDocument: {}", e))
                    .and_then(|r| Ok(r.map(|d| d.into())));
                respond.send(result).unwrap_or_else(|e| error!("Failed to send response for GetDocument: {:?}", e));
            }
            DbCommand::GetDocuments { publication_date, respond } =>
            {
                // Логика получения документов из БД
                info!("Get documents for date: {}", publication_date);
                let result = documents.get_by_publication_date(&publication_date).await
                    .inspect_err(|e| error!("Failed to send response for GetDocuments: {}", e))
                    .and_then(|r| Ok(r.into_iter().map(|d| d.into()).collect()));
                respond.send(result).unwrap_or_else(|e| error!("Failed to send response for GetDocuments: {:?}", e));
            }
            DbCommand::GetAllDocuments { respond } =>
            {
                // Логика получения всех документов из БД
                info!("Get all documents");
                let result = documents.get_all().await
                    .inspect_err(|e| error!("Failed to send response for GetAllDocuments: {}", e))
                    .and_then(|r| Ok(r.into_iter().map(|d| d.into()).collect()));
                respond.send(result).unwrap_or_else(|e| error!("Failed to send response for GetAllDocuments: {:?}", e));
            }
            DbCommand::GetUnloadedDocuments { respond } => {
                info!("Get unloaded documents");
                let result = documents.get_unloaded().await
                    .inspect_err(|e| error!("Failed to send response for GetUnloadedDocuments: {}", e))
                    .and_then(|r| Ok(r.into_iter().map(|d| d.into()).collect()));
                respond.send(result).unwrap_or_else(|e| error!("Failed to send response for GetUnloadedDocuments: {:?}", e));
            }
            DbCommand::SetDocumentUnloaded { eo_number, unloaded, respond } => {
                info!("Set unloaded={} for {}", unloaded, eo_number);
                let result = documents.set_unloaded(&eo_number, unloaded).await
                    .inspect_err(|e| error!("Failed to set unloaded: {}", e));
                respond.send(result).unwrap_or_else(|e| error!("Failed to send response for SetDocumentUnloaded: {:?}", e));
            }
            DbCommand::SetDocumentCheckedTime { eo_number, checked_time, respond } => {
                info!("Set checked_time for {}", eo_number);
                let result = documents.set_checked_time(&eo_number, checked_time).await
                    .inspect_err(|e| error!("Failed to set checked_time: {}", e));
                respond.send(result).unwrap_or_else(|e| error!("Failed to send response for SetDocumentCheckedTime: {:?}", e));
            }
            DbCommand::SavePage { eo_number, page, text, tokens, respond } =>
            {
                let result = pages.save(&eo_number, page, &text, tokens).await
                    .inspect_err(|e| error!("Failed to save page {} of {}: {}", page, eo_number, e));
                respond.send(result).unwrap_or_else(|e| error!("Failed to send response for SavePage: {:?}", e));
            }
            DbCommand::GetPages { eo_number, respond } =>
            {
                let result = pages.get(&eo_number).await
                    .inspect_err(|e| error!("Failed to get pages of {}: {}", eo_number, e));
                respond.send(result).unwrap_or_else(|e| error!("Failed to send response for GetPages: {:?}", e));
            }
            DbCommand::CleanupPages { days, respond } =>
            {
                let result = pages.delete_older_than(days).await
                    .inspect_err(|e| error!("Failed to cleanup pages: {}", e));
                respond.send(result).unwrap_or_else(|e| error!("Failed to send response for CleanupPages: {:?}", e));
            }
            DbCommand::GetCalendarState { date_from, date_to, respond } => 
            {
                info!("Check calendar state from {} to {}", date_from.to_string(), date_to.to_string());
                let result = documents.get_calendar_info(date_from, date_to).await
                    .inspect_err(|e| error!("Failed to get calendar state: {}", e));
                respond.send(result).unwrap_or_else(|e| error!("Failed to send response for GetCalendarState: {:?}", e));
            }
        }
    }
    Ok(())
}
