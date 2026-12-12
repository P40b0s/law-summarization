//! Клиент llama-server (OpenAI-подобное API) с приоритетным доступом к слотам модели.
//! Общий для всех подсервисов: суммаризация работает с `Priority::High`, проверки - с `Priority::Low`.

mod client;
mod configuration;
mod scheduler;

use base64::{Engine, engine::general_purpose::STANDARD};

pub use client::{json_schema_format, AiService, ChatCompletionRequest, Completion, Message, MessageWithContent, SlotsStatus, Usage, PAGE_MAX_TOKENS, SUMMARY_MAX_TOKENS};
pub use configuration::AiConfiguration;
pub use scheduler::{HighPrioritySession, Priority};

/// PNG в формате data url для запроса распознавания
pub fn png_data_url(png: &[u8]) -> String
{
    const PREFIX: &str = "data:image/png;base64,";
    let mut url = String::with_capacity(PREFIX.len() + png.len().div_ceil(3) * 4);
    url.push_str(PREFIX);
    STANDARD.encode_string(png, &mut url);
    url
}
