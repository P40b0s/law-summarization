use std::{sync::Arc, time::Duration};

use anyhow::{anyhow, Context, Result};
use serde::{Deserialize, Serialize};
use reqwest::Client;
use tracing::{error, warn};

use crate::configuration::CoreConfiguration;



/// Контент с текстом
#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct TextContent {
    pub r#type: String, // "text"
    pub text: String,
}

/// Контент с изображением
#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct ImageUrlContent {
    pub r#type: String, // "image_url"
    pub image_url: ImageUrl,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct ImageUrl {
    pub url: String, // data:image/png;base64,...
}

/// Сообщение в API запросе
#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct Message {
    pub role: String, // "user", "assistant", etc
    #[serde(skip_serializing_if = "Option::is_none")]
    pub content: Option<String>, // для простого текста
}

/// Сообщение с контентом (текст + изображения)
#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct MessageWithContent {
    pub role: String,
    pub content: Vec<serde_json::Value>, // может быть текст или image_url
}

/// Запрос к OpenAI-подобному API
#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct ChatCompletionRequest {
    pub model: String,
    pub messages: Vec<MessageWithContent>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub temperature: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_tokens: Option<u32>,
    /// штраф за повтор токенов (параметр llama.cpp), если не задан - берется из настроек сервера
    #[serde(skip_serializing_if = "Option::is_none")]
    pub repeat_penalty: Option<f32>,
}

/// Ответ от API
#[derive(Debug, Serialize, Deserialize)]
pub struct ChatCompletionResponse {
    pub id: String,
    pub object: String,
    pub created: u64,
    pub model: String,
    pub choices: Vec<Choice>,
    pub usage: Usage,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Choice {
    pub index: u32,
    pub message: Message,
    pub finish_reason: String,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Usage {
    pub prompt_tokens: u32,
    pub completion_tokens: u32,
    pub total_tokens: u32,
}

/// лимит ответа на распознавание одной страницы
pub const PAGE_MAX_TOKENS: u32 = 2048;
/// лимит ответа с кратким содержанием
pub const SUMMARY_MAX_TOKENS: u32 = 2048;

/// Ответ модели
#[derive(Debug)]
pub struct Completion
{
    pub content: String,
    /// ответ обрезан по `max_tokens`
    pub truncated: bool,
    pub usage: Usage,
}

/// AI сервис для отправки запросов к OpenAI-подобному API
#[derive(Clone)]
pub struct AiService {
    client: Client,
    model: String,
    configuration: Arc<CoreConfiguration>,
}

impl AiService {
    /// Создать новый сервис
    pub fn new(model: String, configuration: Arc<CoreConfiguration>) -> Self {
        let client = Client::builder()
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(configuration.ai_request_timeout_sec))
            .build()
            .expect("Failed to build AI http client");
        Self {
            client,
            model,
            configuration,
        }
    }

    /// Распознать текст с изображения
    /// 
    /// # Arguments
    /// * `image_base64` - изображение в формате data:image/png;base64,...
    /// * `prompt` - текст с инструкциями для распознавания
    /// * `temperature` - параметр температуры (по умолчанию 0.0)
    pub async fn recognize_image(
        &self,
        image_base64: &str,
        prompt: &str,
        temperature: Option<f32>,
    ) -> Result<Completion> {
        let text_content = serde_json::json!({
            "type": "text",
            "text": prompt
        });

        let image_content = serde_json::json!({
            "type": "image_url",
            "image_url": {
                "url": image_base64
            }
        });

        let message = MessageWithContent {
            role: "user".to_string(),
            content: vec![text_content, image_content],
        };

        let request = ChatCompletionRequest {
            model: self.model.clone(),
            messages: vec![message],
            temperature: temperature.or(Some(0.0)),
            max_tokens: Some(PAGE_MAX_TOKENS),
            // в юридическом тексте постоянно повторяются "статья", "пункт", номера - штраф заставляет модель их искажать
            repeat_penalty: Some(1.0),
        };
        self.send(&request).await
    }

    /// Отправить общий запрос к API
    pub async fn chat(
        &self,
        messages: Vec<MessageWithContent>,
        temperature: Option<f32>,
    ) -> Result<String> {
        Ok(self.chat_completion(messages, temperature).await?.content)
    }

    /// То же что `chat`, но вместе с ответом возвращает статистику токенов
    pub async fn chat_completion(
        &self,
        messages: Vec<MessageWithContent>,
        temperature: Option<f32>,
    ) -> Result<Completion> {
        let request = ChatCompletionRequest {
            model: self.model.clone(),
            messages,
            temperature: temperature.or(Some(0.0)),
            max_tokens: Some(SUMMARY_MAX_TOKENS),
            repeat_penalty: self.configuration.summary_repeat_penalty,
        };
        let completion = self.send(&request).await?;
        if completion.truncated
        {
            warn!("Ответ модели обрезан по лимиту в {} токенов", SUMMARY_MAX_TOKENS);
        }
        Ok(completion)
    }

    /// Простое текстовое сообщение от пользователя
    pub fn user_message(text: String) -> MessageWithContent
    {
        MessageWithContent
        {
            role: "user".to_owned(),
            content: vec![serde_json::json!({
                "type": "text",
                "text": text
            })]
        }
    }

    async fn send(&self, request: &ChatCompletionRequest) -> Result<Completion>
    {
        let url = format!("{}/v1/chat/completions", self.configuration.ai_service_url);
        let response = self.client
            .post(&url)
            .json(request)
            .send()
            .await
            .context("Failed to send request to AI API")?;

        let status = response.status();
        if !status.is_success() {
            let error_text = response.text().await.unwrap_or_default();
            return Err(anyhow!("AI API returned {}: {}", status, error_text));
        }

        let response_data: ChatCompletionResponse = response
            .json()
            .await
            .context("Failed to parse AI API response")?;

        let choice = response_data.choices
            .into_iter()
            .next()
            .ok_or_else(|| anyhow!("No choices in AI API response"))?;
        let content = choice.message.content
            .ok_or_else(|| anyhow!("No content in AI response"))?;

        Ok(Completion
        {
            content,
            truncated: choice.finish_reason == "length",
            usage: response_data.usage,
        })
    }

    /// Размер контекста одного слота llama (с учетом `-np`)
    pub async fn context_size(&self) -> Result<usize>
    {
        let status = self.status().await?;
        usize::try_from(status.n_ctx).context("Некорректный размер контекста от llama")
    }

     /// Проверка статуса
    pub async fn status(
        &self,
    ) -> Result<SlotsStatus> {

        let url = format!("{}/slots", self.configuration.ai_service_url);
        let mut response: Vec<SlotsStatus> = self.client
            .get(&url)
            .timeout(Duration::from_secs(5))
            .send()
            .await?
            .json()
            .await
            .inspect_err(|e| error!("Ошибка запроса статуса llama! {}", e))
            .context("Failed to send request to AI API")?;
        response.pop().ok_or(anyhow!("Ошибка, массив статусов не заполнен"))
    }
}


#[derive(Debug, Deserialize)]
pub struct SlotsStatus
{
    pub id: i32,
    pub n_ctx: i32,
    pub speculative: bool,
    pub is_processing: bool
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_request_serialization() {
        let text_content = serde_json::json!({
            "type": "text",
            "text": "Hello"
        });

        let message = MessageWithContent {
            role: "user".to_string(),
            content: vec![text_content],
        };

        let request = ChatCompletionRequest {
            model: "qwen3.5".to_string(),
            messages: vec![message],
            temperature: Some(0.0),
            max_tokens: None,
            repeat_penalty: None,
        };

        let json = serde_json::to_string(&request).unwrap();
        assert!(json.contains("qwen3.5"));
        assert!(json.contains("user"));
    }
}
