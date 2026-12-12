use std::{sync::Arc, time::{Duration, Instant}};

use anyhow::{anyhow, Context, Result};
use serde::{Deserialize, Serialize};
use reqwest::Client;
use tracing::{error, info, warn};

use crate::{configuration::AiConfiguration, scheduler::{HighPrioritySession, Priority, PriorityGate}};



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
    /// формат ответа: `{"type": "json_schema", ...}` ([`json_schema_format`]), llama-server строит по схеме грамматику
    #[serde(skip_serializing_if = "Option::is_none")]
    pub response_format: Option<serde_json::Value>,
}

/// `response_format` с JSON-схемой ответа (формат OpenAI, его понимает llama-server)
pub fn json_schema_format(name: &str, schema: &serde_json::Value) -> serde_json::Value
{
    serde_json::json!({ "type": "json_schema", "json_schema": { "name": name, "strict": true, "schema": schema } })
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

/// период повтора запроса, пока llama недоступна
const UNAVAILABLE_RETRY: Duration = Duration::from_secs(15);

/// llama не готова отвечать: 503 - загружает модель после старта, 502/504 - прокси перед ней не достучался
fn is_unavailable(status: reqwest::StatusCode) -> bool
{
    matches!(status, reqwest::StatusCode::BAD_GATEWAY | reqwest::StatusCode::SERVICE_UNAVAILABLE | reqwest::StatusCode::GATEWAY_TIMEOUT)
}

/// llama недоступна по сети: не подключиться или соединение оборвалось (машина перезагружается).
/// Таймаут ответа сюда не входит - модель работает, но долго, повтор только удвоит ожидание
fn is_connection_lost(e: &reqwest::Error) -> bool
{
    e.is_connect() || (e.is_request() && !e.is_timeout())
}

/// AI сервис для отправки запросов к OpenAI-подобному API.
/// Клонирование дешевое: клиент, настройки и очередь к слотам llama общие для всех клонов
#[derive(Clone)]
pub struct AiService {
    inner: Arc<Inner>,
    priority: Priority,
}

struct Inner {
    client: Client,
    configuration: AiConfiguration,
    gate: Arc<PriorityGate>,
}

impl AiService {
    /// Создать новый сервис, запросы по умолчанию с приоритетом `High`
    pub fn new(configuration: AiConfiguration) -> Self {
        let client = Client::builder()
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(configuration.request_timeout_sec))
            .build()
            .expect("Failed to build AI http client");
        let gate = Arc::new(PriorityGate::new(configuration.parallel));
        Self {
            inner: Arc::new(Inner { client, configuration, gate }),
            priority: Priority::High,
        }
    }

    /// Хэндл к той же модели с другим приоритетом запросов
    pub fn with_priority(&self, priority: Priority) -> Self {
        Self { inner: Arc::clone(&self.inner), priority }
    }

    pub fn priority(&self) -> Priority {
        self.priority
    }

    /// Ставит low-запросы на паузу, пока сессия жива (между запросами тоже)
    pub fn high_priority_session(&self) -> HighPrioritySession {
        self.inner.gate.open_session()
    }

    pub fn configuration(&self) -> &AiConfiguration {
        &self.inner.configuration
    }

    /// Распознать текст с изображения
    /// 
    /// # Arguments
    /// * `image_base64` - изображение в формате data:image/png;base64,...
    /// * `prompt` - текст с инструкциями для распознавания
    /// * `temperature` - параметр температуры (по умолчанию 0.0)
    /// * `schema` - JSON-схема ответа, учитывается при `ai.structured_output`
    pub async fn recognize_image(
        &self,
        image_base64: &str,
        prompt: &str,
        temperature: Option<f32>,
        schema: Option<&serde_json::Value>,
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
            model: self.inner.configuration.model.clone(),
            messages: vec![message],
            temperature: temperature.or(Some(0.0)),
            max_tokens: Some(PAGE_MAX_TOKENS),
            // в юридическом тексте постоянно повторяются "статья", "пункт", номера - штраф заставляет модель их искажать
            repeat_penalty: Some(1.0),
            response_format: schema.filter(|_| self.inner.configuration.structured_output).map(|s| json_schema_format("answer", s)),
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
            model: self.inner.configuration.model.clone(),
            messages,
            temperature: temperature.or(Some(0.0)),
            max_tokens: Some(SUMMARY_MAX_TOKENS),
            repeat_penalty: self.inner.configuration.summary_repeat_penalty,
            response_format: None,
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
        let _slot = self.inner.gate.acquire(self.priority).await;
        let url = format!("{}/v1/chat/completions", self.inner.configuration.url);
        let wait = Duration::from_secs(self.inner.configuration.unavailable_wait_min.saturating_mul(60));
        let started = Instant::now();
        let mut unavailable_since: Option<Instant> = None;
        let response = loop {
            // llama недоступна (перезагрузка машины, загрузка модели - 503): запрос повторяется, пока она не
            // поднимется, но не дольше ai.unavailable_wait_min. Слот держится - остальные запросы ждут в очереди
            let reason = match self.inner.client.post(&url).json(request).send().await {
                Ok(response) if is_unavailable(response.status()) => {
                    let status = response.status();
                    format!("{}: {}", status, response.text().await.unwrap_or_default().trim())
                }
                Ok(response) => break response,
                Err(e) if is_connection_lost(&e) => format!("{:#}", anyhow::Error::from(e)),
                Err(e) => return Err(e).context("Failed to send request to AI API"),
            };
            if started.elapsed() + UNAVAILABLE_RETRY > wait {
                return Err(anyhow!("llama недоступна {} сек (ai.unavailable_wait_min = {}): {}",
                    started.elapsed().as_secs(), self.inner.configuration.unavailable_wait_min, reason));
            }
            if unavailable_since.is_none() {
                warn!("llama недоступна, запрос повторяется каждые {} сек до {} мин: {}",
                    UNAVAILABLE_RETRY.as_secs(), self.inner.configuration.unavailable_wait_min, reason);
                unavailable_since = Some(Instant::now());
            }
            tokio::time::sleep(UNAVAILABLE_RETRY).await;
        };
        if let Some(since) = unavailable_since {
            info!("llama снова доступна, ожидание {} сек", since.elapsed().as_secs());
        }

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

    /// Число токенов текста по токенизатору модели (`/tokenize` llama-server). Слот модели не занимает
    /// и очереди не ждет: токенизация идет в HTTP-потоке сервера
    pub async fn count_tokens(&self, text: &str) -> Result<usize>
    {
        #[derive(Serialize)]
        struct Request<'a> { content: &'a str, add_special: bool }
        #[derive(Deserialize)]
        struct Response { tokens: Vec<serde::de::IgnoredAny> }
        let url = format!("{}/tokenize", self.inner.configuration.url);
        let response: Response = self.inner.client
            .post(&url)
            .timeout(Duration::from_secs(10))
            .json(&Request { content: text, add_special: false })
            .send()
            .await
            .and_then(reqwest::Response::error_for_status)
            .context("Не удалось токенизировать текст в llama")?
            .json()
            .await
            .context("Некорректный ответ /tokenize от llama")?;
        Ok(response.tokens.len())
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

        // статус не занимает слот модели и не ждет очереди
        let url = format!("{}/slots", self.inner.configuration.url);
        let mut response: Vec<SlotsStatus> = self.inner.client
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
            response_format: Some(json_schema_format("answer", &serde_json::json!({"type": "object"}))),
        };

        let json = serde_json::to_string(&request).unwrap();
        assert!(json.contains("qwen3.5"));
        assert!(json.contains("user"));
        assert!(json.contains(r#""response_format":{"json_schema":{"name":"answer","schema":{"type":"object"},"strict":true},"type":"json_schema"}"#), "{json}");
    }

    #[tokio::test]
    #[ignore = "ходит в llama-server, запуск: AI_URL=http://10.0.0.2:8080 cargo test -p ai-core count_tokens -- --ignored"]
    async fn count_tokens()
    {
        let mut configuration = AiConfiguration::new("qwen3.6");
        configuration.url = std::env::var("AI_URL").unwrap_or(configuration.url);
        let service = AiService::new(configuration);
        let text = "Постановление Правительства Российской Федерации о внесении изменений в некоторые акты";
        let tokens = service.count_tokens(text).await.unwrap();
        println!("{} символов, {} токенов, {:.2} символа на токен", text.chars().count(), tokens, text.chars().count() as f64 / tokens as f64);
        assert!(tokens > 0 && tokens < text.chars().count());
        assert_eq!(service.count_tokens("").await.unwrap(), 0);
    }
}
