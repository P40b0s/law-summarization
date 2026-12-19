use std::{sync::Arc, time::Duration};

use reqwest::{Response, header::CONTENT_TYPE};
use reqwest_middleware::{ClientBuilder, ClientWithMiddleware};
use reqwest_retry::{RetryTransientMiddleware, policies::ExponentialBackoff};
use anyhow::Result;
use eventsource_stream::Eventsource;
use futures_util::StreamExt;
use rinf::RustSignal;
use serde::{Deserialize, de::DeserializeOwned};
use shared::{routes, CalendarRequest, DocumentPublicationDateRequest, DocumentPublicationDateResponse, PageRequest, SseMessage};
use tokio::{sync::watch, time::{Instant, sleep}};
use tracing::error;

use crate::{configuration::Configuration, signals::{CheckReportDeleted, CheckReportUpdated, CheckReportsResponse, DocumentRechecked, DocumentVerified, ServiceDocumentsProgress, ServiceHealth, ServicePagesProgress}};

/// Сервер шлет Health раз в 10 сек, но перед отправкой опрашивает llama (таймаут до 5 сек),
/// поэтому интервал между пингами плавает 5..15 сек. Считаем сервер недоступным только после
/// ~3 пропущенных пингов, иначе во время обработки значок недоступности мигает.
const HEALTH_TIMEOUT: Duration = Duration::from_secs(30);
#[derive(Deserialize, Debug, Clone)]
pub struct ServerErrorResponse
{
    err: String
}
pub struct ApiClient
{
    client: ClientWithMiddleware,
    /// отдельный клиент для SSE: без общего таймаута запроса (поток бесконечный) и без повторов (переподключение в `events_handler`)
    sse_client: reqwest::Client,
    url: String,
    health_notifier: watch::Sender<Instant>,
}
impl ApiClient
{
    pub fn new(conf: Arc<Configuration>) -> Self
    {
        let (health_notifier, health_receiver) = watch::channel(Instant::now());
        Self::health_handler(health_receiver);
        // короткие повторы: при недоступном сервере пользователь должен быстро увидеть ошибку, а не ждать минутами
        let retry_policy = ExponentialBackoff::builder()
            .retry_bounds(Duration::from_millis(500), Duration::from_secs(5))
            .build_with_max_retries(3);
        let http_client = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(60))
            .build()
            .unwrap_or_default();
        let client: ClientWithMiddleware = ClientBuilder::new(http_client)
            .with(RetryTransientMiddleware::new_with_policy(retry_policy))
            .build();
        // сервер шлет keep-alive каждые 15 сек, если за минуту ничего не пришло - соединение мертвое
        let sse_client = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(5))
            .read_timeout(Duration::from_secs(60))
            .build()
            .unwrap_or_default();
        Self
        {
            url: conf.base_url(),
            client,
            sse_client,
            health_notifier
        }
    }

    pub fn health_handler(mut receiver: tokio::sync::watch::Receiver<Instant>)
    {
        tokio::spawn(async move 
        {
            loop 
            {
                // Вычисляем, сколько времени прошло с последнего пинга
                let last_ping = *receiver.borrow();
                let elapsed = last_ping.elapsed();

                if elapsed >= HEALTH_TIMEOUT
                {
                    // Таймаут превышен! Отправляем false в Dart
                    ServiceHealth { alive: false, llama_alive: false, busy: false }.send_signal_to_dart();
                    
                    // Чтобы не спамить в Dart каждые миллисекунды после таймаута, 
                    // ждем до следующей проверки (или пока не придет новый пинг)
                    tokio::select! 
                    {
                        _ = tokio::time::sleep(HEALTH_TIMEOUT) => {}
                        _ = receiver.changed() => {}
                    }
                } 
                else 
                {
                    // Если пинг был недавно, спим ровно столько, сколько осталось до лимита
                    let time_left = HEALTH_TIMEOUT - elapsed;
                    tokio::select! 
                    {
                        _ = tokio::time::sleep(time_left) => {}
                        // Если в процессе сна пришел новый пинг — мгновенно просыпаемся и пересчитываем
                        _ = receiver.changed() => {}
                    }
                }
            }
        });
    }
    /// Возвращает PNG страницы
    pub async fn get_page(&self, req: &PageRequest) -> Result<Vec<u8>>
    {
        let url = [&self.url, routes::PAGES].concat();
        let body = serde_json::to_string(req)?;
        let response = self.client.post(url)
        .body(body)
        .header(CONTENT_TYPE, "application/json")
        .send()
        .await?;
        if response.status().is_success()
        {
            Ok(response.bytes().await?.to_vec())
        }
        else
        {
            Err(Self::error_from_response(response).await)
        }
    }

    pub async fn get_calendar(&self, req: &CalendarRequest) -> Result<shared::CalendarResponse>
    {
        let url = [&self.url, routes::CALENDAR].concat();
        let body = serde_json::to_string(req)?;
        let response = self.client.post(url)
        .body(body)
        .header(CONTENT_TYPE, "application/json")
        .send()
        .await?;
        Self::check_response(response).await
    }

    pub async fn update_document(&self, req: &shared::UpdateDocumentRequest) -> Result<shared::UpdateDocumentResponse>
    {
        let url = [&self.url, routes::DOCUMENTS_UPDATE].concat();
        let body = serde_json::to_string(req)?;
        let response = self.client.post(url)
        .body(body)
        .header(CONTENT_TYPE, "application/json")
        .send()
        .await?;
        Self::check_response(response).await
        
    }

    /// POST с JSON-телом и JSON-ответом
    async fn post_json<Req: serde::Serialize, Resp: DeserializeOwned>(&self, route: &str, req: &Req) -> Result<Resp>
    {
        let response = self.post(route, req).await?;
        Self::check_response(response).await
    }

    async fn post<Req: serde::Serialize>(&self, route: &str, req: &Req) -> Result<Response>
    {
        let url = [&self.url, route].concat();
        let body = serde_json::to_string(req)?;
        Ok(self.client.post(url)
            .body(body)
            .header(CONTENT_TYPE, "application/json")
            .send()
            .await?)
    }

    pub async fn run_checks(&self, req: &shared::RunChecksRequest) -> Result<shared::RunChecksResponse>
    {
        self.post_json(routes::CHECKS_RUN, req).await
    }

    pub async fn check_reports(&self) -> Result<shared::CheckReportsResponse>
    {
        let url = [&self.url, routes::CHECKS_REPORTS].concat();
        let response = self.client.get(url).send().await?;
        Self::check_response(response).await
    }

    pub async fn check_report(&self, req: &shared::CheckReportRequest) -> Result<shared::CheckReportResponse>
    {
        self.post_json(routes::CHECKS_REPORT, req).await
    }

    pub async fn check_stats(&self, req: &shared::CheckStatsRequest) -> Result<shared::CheckStatsResponse>
    {
        self.post_json(routes::CHECKS_STATS, req).await
    }

    /// Отмена проверки, ответ без тела; итоговый статус приходит событием SSE
    pub async fn cancel_check(&self, req: &shared::CancelCheckRequest) -> Result<()>
    {
        self.post_accepted(routes::CHECKS_CANCEL, req).await
    }

    /// Повторная проверка документа, итог приходит событием SSE
    pub async fn recheck_document(&self, req: &shared::RecheckDocumentRequest) -> Result<()>
    {
        self.post_accepted(routes::CHECKS_RECHECK, req).await
    }

    /// Отметка «сверено», ответ без тела; клиенты узнают событием SSE
    pub async fn verify_document(&self, req: &shared::VerifyDocumentRequest) -> Result<()>
    {
        self.post_accepted(routes::CHECKS_VERIFY, req).await
    }

    /// `checks` - подписанты проверок, иначе суммаризации
    pub async fn signatories(&self, checks: bool) -> Result<shared::SignatoriesSettings>
    {
        self.get_json(if checks { routes::CHECKS_SIGNATORIES } else { routes::SETTINGS_SIGNATORIES }).await
    }

    pub async fn save_signatories(&self, checks: bool, req: &shared::SignatoriesSettings) -> Result<shared::SignatoriesSettings>
    {
        self.post_json(if checks { routes::CHECKS_SIGNATORIES_SAVE } else { routes::SETTINGS_SIGNATORIES_SAVE }, req).await
    }

    pub async fn directory_signatories(&self) -> Result<Vec<shared::NamedItem>>
    {
        self.get_json(routes::DIRECTORY_SIGNATORIES).await
    }

    pub async fn directory_document_types(&self, req: &shared::DocumentTypesRequest) -> Result<Vec<shared::NamedItem>>
    {
        self.post_json(routes::DIRECTORY_DOCUMENT_TYPES, req).await
    }

    async fn get_json<Resp: DeserializeOwned>(&self, route: &str) -> Result<Resp>
    {
        let url = [&self.url, route].concat();
        let response = self.client.get(url).send().await?;
        Self::check_response(response).await
    }

    pub async fn checker_settings(&self) -> Result<shared::CheckerSettings>
    {
        let url = [&self.url, routes::CHECKS_SETTINGS].concat();
        let response = self.client.get(url).send().await?;
        Self::check_response(response).await
    }

    /// Сохранение подбираемых параметров проверок, в ответе - примененные
    pub async fn save_checker_settings(&self, req: &shared::CheckerSettings) -> Result<shared::CheckerSettings>
    {
        self.post_json(routes::CHECKS_SETTINGS_SAVE, req).await
    }

    /// Промпты суммаризации и значения по умолчанию
    pub async fn prompts(&self) -> Result<shared::PromptsResponse>
    {
        let url = [&self.url, routes::SETTINGS_PROMPTS].concat();
        let response = self.client.get(url).send().await?;
        Self::check_response(response).await
    }

    /// Сохранение промптов, в ответе - примененные
    pub async fn save_prompts(&self, req: &shared::PromptsSettings) -> Result<shared::PromptsResponse>
    {
        self.post_json(routes::SETTINGS_PROMPTS_SAVE, req).await
    }

    /// Продолжение прерванного отчета, ход приходит событиями SSE
    pub async fn resume_check(&self, req: &shared::ResumeCheckRequest) -> Result<()>
    {
        self.post_accepted(routes::CHECKS_RESUME, req).await
    }

    /// Удаление завершенного отчета, ответ без тела; клиенты узнают событием SSE
    pub async fn delete_check_report(&self, req: &shared::DeleteCheckReportRequest) -> Result<()>
    {
        self.post_accepted(routes::CHECKS_DELETE, req).await
    }

    /// POST без тела ответа
    async fn post_accepted<Req: serde::Serialize>(&self, route: &str, req: &Req) -> Result<()>
    {
        let response = self.post(route, req).await?;
        if response.status().is_success()
        {
            Ok(())
        }
        else
        {
            Err(Self::error_from_response(response).await)
        }
    }

    async fn check_response<T: DeserializeOwned>(response: Response) -> Result<T>
    {
        if response.status().is_success()
        {
            Ok(response.json().await?)
        }
        else
        {
            Err(Self::error_from_response(response).await)
        }
    }

    /// Ошибка сервера в формате `ServerErrorResponse`, или текст ответа если он не в этом формате
    /// (например отказ axum при разборе запроса)
    async fn error_from_response(response: Response) -> anyhow::Error
    {
        let status = response.status();
        let text = response.text().await.unwrap_or_default();
        match serde_json::from_str::<ServerErrorResponse>(&text)
        {
            Ok(error_response) => anyhow::anyhow!("{}", error_response.err),
            Err(_) => anyhow::anyhow!("Сервер вернул {}: {}", status, text),
        }
    }
    pub async fn get_documents_by_publication_date(&self, req: &DocumentPublicationDateRequest) -> Result<DocumentPublicationDateResponse>
    {
        let url = [&self.url, routes::DOCUMENTS_BY_PUBLICATION_DATE].concat();
        let body = serde_json::to_string(req)?;
        let response = self.client.post(url)
        .body(body)
        .header(CONTENT_TYPE, "application/json")
        .send()
        .await?;
        Self::check_response(response).await
        
    }

    pub async fn events_handler(&self) -> Result<()>
    {
        let url = [&self.url, routes::EVENTS].concat();
        let retry_interval = Duration::from_secs(5); 
        loop 
        {
            let response_result = self.sse_client
            .get(&url)
            .header("Accept", "text/event-stream")
            .header("Cache-Control", "no-cache")
            .send()
            .await;

            let response = match response_result 
            {
                Ok(res) => res,
                Err(e) => 
                {
                    error!("Ошибка сети при подключении к SSE: {}. Повтор через {:?}", e, retry_interval);
                    sleep(retry_interval).await;
                    continue; // Уходим на следующую попытку
                }
            };
            let status = response.status();
            if !status.is_success() 
            {
                // Пытаемся прочитать ошибку от сервера, но не даем ей уронить функцию
                if let Ok(error_response) = response.json::<ServerErrorResponse>().await 
                {
                    error!("Сервер вернул ошибку: {}. Повтор через {:?}", error_response.err, retry_interval);
                } 
                else 
                {
                    error!("Сервер вернул статус {}, но не удалось распарсить ответ. Повтор через {:?}", status, retry_interval);
                }
                sleep(retry_interval).await;
                continue;
            }

            // события, пришедшие пока поток был оборван, потеряны: список отчетов перечитывается
            // (кнопка «Обновить» не нужна). Подписка уже оформлена, новые события не пропадут
            match self.check_reports().await
            {
                Ok(r) => CheckReportsResponse { reports: r.reports.into_iter().map(Into::into).collect() }.send_signal_to_dart(),
                Err(e) => error!("Не удалось перечитать отчеты проверок после подключения к SSE: {}", e),
            }
            if let Err(e) = self.process_sse_stream(response).await 
            {
                error!("Поток SSE оборвался с ошибкой: {}. Переподключение через {:?}", e, retry_interval);
            } 
            else 
            {
                error!("Поток SSE был закрыт сервером. Переподключение через {:?}", retry_interval);
            }
            sleep(retry_interval).await;
        }
      

        // if !response.status().is_success()
        // {
        //     let error_response: ServerErrorResponse = response.json().await?;
        //     return Err(anyhow::anyhow!("{}", error_response.err));
        // }
        // // Обрабатываем SSE поток
        // self.process_sse_stream(response).await?;
    }

    async fn process_sse_stream(&self, response: Response) -> Result<()> 
    {
        // разбор протокола (data/event/id, многострочные data, комментарии keep-alive) делает eventsource-stream
        let mut events = response.bytes_stream().eventsource();
        while let Some(event) = events.next().await 
        {
            let event = event?;
            if event.data.is_empty()
            {
                continue;
            }
            match serde_json::from_str::<SseMessage>(&event.data)
            {
                Ok(msg) => self.process_sse_message(msg).await,
                Err(e) => error!("Ошибка парсинга JSON сообщения от сервера: {e}: {}", event.data),
            }
        }
        Ok(())
    }

    async fn process_sse_message(&self, sse_message: SseMessage)
    {
        match sse_message
        {
            SseMessage::DocsProgressInfo {count, progress} => 
            {
                ServiceDocumentsProgress
                {
                    count,
                    progress
                }.send_signal_to_dart();
            },
            SseMessage::PagesProgressInfo { count, progress } =>
            {
                ServicePagesProgress
                {
                    count,
                    progress
                }.send_signal_to_dart();
            },
            SseMessage::Health { llama_alive, busy } =>
            {
                let _ = self.health_notifier.send(Instant::now());
                ServiceHealth
                {
                    alive: true,
                    llama_alive,
                    busy
                }.send_signal_to_dart();
            },
            SseMessage::CalendarUpdate { date, state } =>
            {
                crate::signals::CalendarDateUpdated
                {
                    date,
                    state: state.into()
                }.send_signal_to_dart();
            },
            SseMessage::CheckReportUpdate { report } =>
            {
                CheckReportUpdated { report: report.into() }.send_signal_to_dart();
            },
            SseMessage::DocumentRechecked { recheck } =>
            {
                DocumentRechecked::from(recheck).send_signal_to_dart();
            },
            SseMessage::DocumentVerified { eo_number, verified_at } =>
            {
                DocumentVerified { eo_number, verified_at: verified_at.map(|d| d.format(utilites::DateFormat::Serialize)) }.send_signal_to_dart();
            }
            SseMessage::CheckReportDeleted { id } =>
            {
                CheckReportDeleted { id }.send_signal_to_dart();
            },
            SseMessage::GpuStats { gpus, error } =>
            {
                crate::signals::GpuStatsUpdated { gpus: gpus.into_iter().map(Into::into).collect(), error }.send_signal_to_dart();
            },
        }
    }
     
}

// #[derive(Deserialize)]
// pub struct  ApiPageResponse
// {
//     pub page: Vec<u8>,
//     pub page_number: i32,
// }


// #[cfg(test)]
// mod tests
// {
//     use reqwest::header::CONTENT_TYPE;
// use reqwest_middleware::{ClientBuilder, ClientWithMiddleware};
// use reqwest_retry::{RetryTransientMiddleware, policies::ExponentialBackoff};

// use crate::signals::{PageRequest, PageResponse};

//     #[tokio::test]
//     pub async fn test_get_page()
//     {
//         let url = "http://127.0.0.1:8081/api/v1/pages";
//         let req = PageRequest
//         {
//             id: "5133ba0c-1d95-42e5-822f-c10c691b467d".to_owned(),
//             page_number: 1
//         };
//         let retry_policy = ExponentialBackoff::builder().build_with_max_retries(8);
//         let client: ClientWithMiddleware = ClientBuilder::new(reqwest::Client::new())
//             .with(RetryTransientMiddleware::new_with_policy(retry_policy))
//                 .build();
//         let body = serde_json::to_string(&req).unwrap();
//         let result: super::ApiPageResponse = client.post(url)
//         .body(body)
//         .header(CONTENT_TYPE, "application/json")
//         .send()
//         .await.unwrap()
//         .json()
//         .await.unwrap();
//         println!("{}", result.page_number);
//     }
// }