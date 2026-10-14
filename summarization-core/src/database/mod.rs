mod connection;
mod documents;
mod commands;
mod service;
mod pages;
use std::collections::HashMap;

pub use commands::DbCommand;
pub use pages::PageText;
use documents::DocumentsDbo;
pub use service::start_database_service;
use shared::Document;

// #[derive(Debug, Serialize, Deserialize)]
// pub struct Document
// {
//     pub doc_id: String,
//     pub eo_number: String,
//     pub complex_name: String,
//     pub summarization_text: Option<String>,
//     pub publication_date: utilites::Date,
//     pub checked_time: Option<utilites::Date>,
//     pub unloaded: bool,
//     pub pages_count: i32,
// }
impl From<DocumentsDbo> for Document
{
    fn from(dbo: DocumentsDbo) -> Self 
    {
        Self
        {
            doc_id: dbo.doc_id,
            eo_number: dbo.eo_number,
            complex_name: dbo.complex_name,
            summarization_text: dbo.summarization_text,
            publication_date: dbo.publication_date,
            checked_time: dbo.checked_time,
            unloaded: dbo.unloaded,
            pages_count: dbo.pages_count,
            status: dbo.status,
            error: dbo.error,
            attempts: dbo.attempts,
        }
    }
}





