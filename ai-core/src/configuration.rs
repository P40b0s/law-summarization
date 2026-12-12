use serde::{Deserialize, Serialize};

/// `[ai]` - llama-server
#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct AiConfiguration
{
    /// адрес llama-server
    #[serde(default = "ai_url")]
    pub url: String,
    /// имя модели в запросах к llama-server
    pub model: String,
    /// таймаут одного запроса к модели, сек
    #[serde(default = "request_timeout_sec")]
    pub request_timeout_sec: u64,
    /// сколько запросов одновременно отправляется в llama (обычно совпадает с `-np` llama-server)
    #[serde(default = "parallel")]
    pub parallel: usize,
    /// максимальный размер фрагмента текста в токенах, который отправляется в модель одним запросом,
    /// документы больше пересказываются по частям, ограничивается еще и контекстом llama
    #[serde(default = "fragment_tokens")]
    pub fragment_tokens: usize,
    /// штраф за повторы при составлении краткого содержания, если не задан - используется настройка llama-server
    #[serde(default)]
    pub summary_repeat_penalty: Option<f32>,
    /// ответы в JSON (мнение по наименованию) по схеме: llama-server ограничивает вывод грамматикой из
    /// `response_format`, ответ всегда разбирается. `false` - формат только описан в промпте (если сервер
    /// или модель со схемой работают плохо)
    #[serde(default = "structured_output")]
    pub structured_output: bool,
    /// сколько ждать недоступную llama (перезагрузка машины, загрузка модели), мин: запрос повторяется,
    /// пока она не поднимется. 0 - не ждать, сразу ошибка
    #[serde(default = "unavailable_wait_min")]
    pub unavailable_wait_min: u64,
}

impl AiConfiguration
{
    /// Конфигурация с умолчаниями, модель задается явно
    pub fn new(model: &str) -> Self
    {
        Self
        {
            url: ai_url(),
            model: model.to_owned(),
            request_timeout_sec: request_timeout_sec(),
            parallel: parallel(),
            fragment_tokens: fragment_tokens(),
            summary_repeat_penalty: None,
            structured_output: structured_output(),
            unavailable_wait_min: unavailable_wait_min(),
        }
    }

    /// Проверка значений, которые нельзя выразить типами, ошибки добавляются в `errors`
    pub fn validate(&self, errors: &mut Vec<String>)
    {
        let mut check = |ok: bool, message: &str| if !ok { errors.push(message.to_owned()) };
        check(self.url.starts_with("http://") || self.url.starts_with("https://"), "ai.url должен начинаться с http:// или https://");
        check(!self.model.trim().is_empty(), "ai.model не задан");
        check(self.request_timeout_sec > 0, "ai.request_timeout_sec должен быть больше 0");
        check(self.parallel > 0, "ai.parallel должен быть больше 0");
        check(self.fragment_tokens > 0, "ai.fragment_tokens должен быть больше 0");
        check(self.summary_repeat_penalty.is_none_or(|p| p > 0.0), "ai.summary_repeat_penalty должен быть больше 0");
    }
}

fn ai_url() -> String
{
    "http://127.0.0.1:8080".to_owned()
}
fn request_timeout_sec() -> u64
{
    600
}
fn parallel() -> usize
{
    1
}
fn structured_output() -> bool
{
    true
}
fn unavailable_wait_min() -> u64
{
    30
}
fn fragment_tokens() -> usize
{
    100_000
}
