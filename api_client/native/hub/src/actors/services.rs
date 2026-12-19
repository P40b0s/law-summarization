use std::sync::Arc;

use async_trait::async_trait;
use messages::{actor::Actor, address::Address, context::Context, handler::Notifiable};
use rinf::{DartSignal, RustSignal, RustSignalBinary, debug_print};
use tokio::{spawn, task::JoinSet};
use tracing::error;
use crate::{client::ApiClient, configuration::Configuration, signals::{DocumentTypesRequest, DocumentTypesResponse, SaveSignatoriesRequest, SignatoriesRequest, SignatoriesResponse, SignatoryDirectoryRequest, SignatoryDirectoryResponse, CancelCheckRequest, ResumeCheckRequest, CheckerSettingsRequest, CheckerSettingsResponse, SaveCheckerSettingsRequest, DeleteCheckReportRequest, DocumentRechecked, RecheckDocumentRequest, VerifyDocumentRequest, CheckReportRequest, CheckReportResponse, CheckStatsRequest, CheckStatsResponse, CheckReportsRequest, CheckReportsResponse, CheckStarted, RunChecksRequest, CalendarRequest, CalendarResponse, DocumentPublicationDateRequest, DocumentPublicationDateResponse, DocumentUpdateFailed, DocumentUpdated, ErrorSignal, PageRequest, PageResponse, UpdateDocumentRequest, PromptsRequest, PromptsResponse, SavePromptsRequest}};
/// Actor definition that will hold state in real apps.
pub struct ServicesActor 
{
  client: Arc<ApiClient>,
  _owned_tasks: JoinSet<()>
}

impl Actor for ServicesActor {}

impl ServicesActor 
{
  pub fn new(self_addr: Address<Self>, conf: Arc<Configuration>) -> Self 
  {
    let client = Arc::new(ApiClient::new(conf));
    let mut owned_tasks = JoinSet::new();
    owned_tasks.spawn(Self::listen_to_pages_request(self_addr.clone()));
    owned_tasks.spawn(Self::listen_to_calendar_request(self_addr.clone()));
    owned_tasks.spawn(Self::listen_to_documents_by_date_request(self_addr.clone()));
    owned_tasks.spawn(Self::listen_to_document_update(self_addr.clone()));
    owned_tasks.spawn(Self::listen::<RunChecksRequest>(self_addr.clone()));
    owned_tasks.spawn(Self::listen::<CheckReportsRequest>(self_addr.clone()));
    owned_tasks.spawn(Self::listen::<CheckReportRequest>(self_addr.clone()));
    owned_tasks.spawn(Self::listen::<CancelCheckRequest>(self_addr.clone()));
    owned_tasks.spawn(Self::listen::<CheckStatsRequest>(self_addr.clone()));
    owned_tasks.spawn(Self::listen::<RecheckDocumentRequest>(self_addr.clone()));
    owned_tasks.spawn(Self::listen::<VerifyDocumentRequest>(self_addr.clone()));
    owned_tasks.spawn(Self::listen::<DeleteCheckReportRequest>(self_addr.clone()));
    owned_tasks.spawn(Self::listen::<ResumeCheckRequest>(self_addr.clone()));
    owned_tasks.spawn(Self::listen::<SignatoriesRequest>(self_addr.clone()));
    owned_tasks.spawn(Self::listen::<SaveSignatoriesRequest>(self_addr.clone()));
    owned_tasks.spawn(Self::listen::<SignatoryDirectoryRequest>(self_addr.clone()));
    owned_tasks.spawn(Self::listen::<DocumentTypesRequest>(self_addr.clone()));
    owned_tasks.spawn(Self::listen::<CheckerSettingsRequest>(self_addr.clone()));
    owned_tasks.spawn(Self::listen::<SaveCheckerSettingsRequest>(self_addr.clone()));
    owned_tasks.spawn(Self::listen::<PromptsRequest>(self_addr.clone()));
    owned_tasks.spawn(Self::listen::<SavePromptsRequest>(self_addr.clone()));
    let events_client = Arc::clone(&client);
    spawn(async move {events_client.events_handler().await});
    Self 
    { 
      client,
      _owned_tasks: owned_tasks
    }
  }

  /// Пересылает сигналы из Dart актору
  async fn listen<S: DartSignal + Send + 'static>(mut self_addr: Address<Self>)
  where Self: Notifiable<S>
  {
    let receiver = S::get_dart_signal_receiver();
    while let Some(signal_pack) = receiver.recv().await
    {
      let _ = self_addr.notify(signal_pack.message).await;
    }
  }

  async fn listen_to_pages_request(mut self_addr: Address<Self>) 
  {
    let receiver = PageRequest::get_dart_signal_receiver();
    while let Some(signal_pack) = receiver.recv().await 
    {
      let message = signal_pack.message;
      let _ = self_addr.notify(message).await;
    }
  }

  async fn listen_to_calendar_request(mut self_addr: Address<Self>) 
  {
    let receiver = CalendarRequest::get_dart_signal_receiver();
    while let Some(signal_pack) = receiver.recv().await 
    {
      let message = signal_pack.message;
      let _ = self_addr.notify(message).await;
    }
  }

  async fn listen_to_documents_by_date_request(mut self_addr: Address<Self>) 
  {
    let receiver = DocumentPublicationDateRequest::get_dart_signal_receiver();
    while let Some(signal_pack) = receiver.recv().await 
    {
      let message = signal_pack.message;
      let _ = self_addr.notify(message).await;
    }
  }
  async fn listen_to_document_update(mut self_addr: Address<Self>) 
  {
    let receiver = UpdateDocumentRequest::get_dart_signal_receiver();
    while let Some(signal_pack) = receiver.recv().await 
    {
      let message = signal_pack.message;
      let _ = self_addr.notify(message).await;
    }
  }
}

/// Отправляет ошибку в Dart
fn send_error(e: anyhow::Error)
{
  error!("{:?}", e);
  let signal: ErrorSignal = e.into();
  signal.send_signal_to_dart();
}

// Запросы выполняются в отдельных задачах: медленный или повторяемый запрос (например страница)
// не должен блокировать остальные (календарь, список документов, сохранение)

#[async_trait]
impl Notifiable<PageRequest> for ServicesActor 
{
  async fn notify(&mut self, msg: PageRequest, _: &Context<Self>) 
  {
    debug_print!("request page № {} for  {}", msg.page_number, msg.id);
    let client = Arc::clone(&self.client);
    spawn(async move
    {
      let doc_id = msg.id.clone();
      let page_number = msg.page_number;
      match client.get_page(&msg.into()).await
      {
        Ok(page) => PageResponse { doc_id, page_number }.send_signal_to_dart(page),
        Err(e) => send_error(e),
      }
    });
  }
}

#[async_trait]
impl Notifiable<CalendarRequest> for ServicesActor 
{
  async fn notify(&mut self, msg: CalendarRequest, _: &Context<Self>) 
  {
    debug_print!("request calendar from date {}", msg.from);
    let client = Arc::clone(&self.client);
    spawn(async move
    {
      let result = async { client.get_calendar(&msg.try_into()?).await }.await;
      match result
      {
        Ok(calendar) => CalendarResponse::from(calendar).send_signal_to_dart(),
        Err(e) => send_error(e),
      }
    });
  }
}

#[async_trait]
impl Notifiable<DocumentPublicationDateRequest> for ServicesActor 
{
  async fn notify(&mut self, msg: DocumentPublicationDateRequest, _: &Context<Self>) 
  {
    debug_print!("request documents for publication date {}", msg.publication_date);
    let client = Arc::clone(&self.client);
    spawn(async move
    {
      let result = async { client.get_documents_by_publication_date(&msg.try_into()?).await }.await;
      match result
      {
        Ok(documents) => DocumentPublicationDateResponse::from(documents).send_signal_to_dart(),
        Err(e) => send_error(e),
      }
    });
  }
}

#[async_trait]
impl Notifiable<UpdateDocumentRequest> for ServicesActor 
{
  async fn notify(&mut self, msg: UpdateDocumentRequest, _: &Context<Self>) 
  {
    debug_print!("request update document {}", msg.document.doc_id);
    let client = Arc::clone(&self.client);
    spawn(async move
    {
      let doc_id = msg.document.doc_id.clone();
      let result = async { client.update_document(&msg.try_into()?).await }.await;
      match result
      {
        Ok(response) =>
        {
          DocumentUpdated { document: response.document.into() }.send_signal_to_dart();
          CalendarResponse::from(response.calendar).send_signal_to_dart();
        }
        Err(e) =>
        {
          DocumentUpdateFailed { doc_id }.send_signal_to_dart();
          send_error(e);
        }
      }
    });
  }
}

#[async_trait]
impl Notifiable<RunChecksRequest> for ServicesActor
{
  async fn notify(&mut self, msg: RunChecksRequest, _: &Context<Self>)
  {
    debug_print!("request run checks {} - {}", msg.from, msg.to);
    let client = Arc::clone(&self.client);
    spawn(async move
    {
      let result = async { client.run_checks(&msg.try_into()?).await }.await;
      match result
      {
        Ok(response) => CheckStarted { report_id: response.report_id }.send_signal_to_dart(),
        Err(e) => send_error(e),
      }
    });
  }
}

#[async_trait]
impl Notifiable<CheckReportsRequest> for ServicesActor
{
  async fn notify(&mut self, _: CheckReportsRequest, _: &Context<Self>)
  {
    let client = Arc::clone(&self.client);
    spawn(async move
    {
      match client.check_reports().await
      {
        Ok(response) => CheckReportsResponse { reports: response.reports.into_iter().map(Into::into).collect() }.send_signal_to_dart(),
        Err(e) => send_error(e),
      }
    });
  }
}

#[async_trait]
impl Notifiable<CheckReportRequest> for ServicesActor
{
  async fn notify(&mut self, msg: CheckReportRequest, _: &Context<Self>)
  {
    let client = Arc::clone(&self.client);
    spawn(async move
    {
      match client.check_report(&shared::CheckReportRequest { id: msg.id }).await
      {
        Ok(response) => CheckReportResponse
        {
          report: response.report.into(),
          results: response.results.into_iter().map(Into::into).collect(),
        }.send_signal_to_dart(),
        Err(e) => send_error(e),
      }
    });
  }
}

#[async_trait]
impl Notifiable<CheckStatsRequest> for ServicesActor
{
  async fn notify(&mut self, msg: CheckStatsRequest, _: &Context<Self>)
  {
    let client = Arc::clone(&self.client);
    spawn(async move
    {
      let request = match shared::CheckStatsRequest::try_from(msg)
      {
        Ok(request) => request,
        Err(e) => return send_error(e),
      };
      match client.check_stats(&request).await
      {
        Ok(response) => CheckStatsResponse::from(response).send_signal_to_dart(),
        Err(e) => send_error(e),
      }
    });
  }
}

#[async_trait]
impl Notifiable<CancelCheckRequest> for ServicesActor
{
  async fn notify(&mut self, msg: CancelCheckRequest, _: &Context<Self>)
  {
    let client = Arc::clone(&self.client);
    spawn(async move
    {
      if let Err(e) = client.cancel_check(&shared::CancelCheckRequest { id: msg.id }).await
      {
        send_error(e);
      }
    });
  }
}

#[async_trait]
impl Notifiable<CheckerSettingsRequest> for ServicesActor
{
  async fn notify(&mut self, _: CheckerSettingsRequest, _: &Context<Self>)
  {
    let client = Arc::clone(&self.client);
    spawn(async move
    {
      match client.checker_settings().await
      {
        Ok(settings) => CheckerSettingsResponse { settings: settings.into(), saved: false }.send_signal_to_dart(),
        Err(e) => send_error(e),
      }
    });
  }
}

#[async_trait]
impl Notifiable<SaveCheckerSettingsRequest> for ServicesActor
{
  async fn notify(&mut self, msg: SaveCheckerSettingsRequest, _: &Context<Self>)
  {
    let client = Arc::clone(&self.client);
    spawn(async move
    {
      match client.save_checker_settings(&msg.settings.into()).await
      {
        Ok(settings) => CheckerSettingsResponse { settings: settings.into(), saved: true }.send_signal_to_dart(),
        Err(e) => send_error(e),
      }
    });
  }
}

fn prompts_response(response: shared::PromptsResponse, saved: bool) -> PromptsResponse
{
  PromptsResponse { prompts: response.prompts.into(), defaults: response.defaults.into(), saved }
}

#[async_trait]
impl Notifiable<PromptsRequest> for ServicesActor
{
  async fn notify(&mut self, _: PromptsRequest, _: &Context<Self>)
  {
    let client = Arc::clone(&self.client);
    spawn(async move
    {
      match client.prompts().await
      {
        Ok(response) => prompts_response(response, false).send_signal_to_dart(),
        Err(e) => send_error(e),
      }
    });
  }
}

#[async_trait]
impl Notifiable<SavePromptsRequest> for ServicesActor
{
  async fn notify(&mut self, msg: SavePromptsRequest, _: &Context<Self>)
  {
    let client = Arc::clone(&self.client);
    spawn(async move
    {
      match client.save_prompts(&msg.prompts.into()).await
      {
        Ok(response) => prompts_response(response, true).send_signal_to_dart(),
        Err(e) => send_error(e),
      }
    });
  }
}

/// Запись в файл прямо в обработчике, без отдельной задачи: актор обрабатывает сообщения по очереди,
/// поэтому быстрые переключения не пишут файл одновременно и последнее изменение остается последним
#[async_trait]
impl Notifiable<SignatoriesRequest> for ServicesActor
{
  async fn notify(&mut self, msg: SignatoriesRequest, _: &Context<Self>)
  {
    let client = Arc::clone(&self.client);
    spawn(async move
    {
      let checks = msg.checks;
      match client.signatories(checks).await
      {
        Ok(s) => SignatoriesResponse { checks, exclude: s.exclude, signatories: s.signatories.into_iter().map(Into::into).collect(), saved: false }.send_signal_to_dart(),
        Err(e) => send_error(e),
      }
    });
  }
}

#[async_trait]
impl Notifiable<SaveSignatoriesRequest> for ServicesActor
{
  async fn notify(&mut self, msg: SaveSignatoriesRequest, _: &Context<Self>)
  {
    let client = Arc::clone(&self.client);
    spawn(async move
    {
      let checks = msg.checks;
      let req = shared::SignatoriesSettings { signatories: msg.signatories.into_iter().map(Into::into).collect(), exclude: msg.exclude };
      match client.save_signatories(checks, &req).await
      {
        Ok(s) => SignatoriesResponse { checks, exclude: s.exclude, signatories: s.signatories.into_iter().map(Into::into).collect(), saved: true }.send_signal_to_dart(),
        Err(e) => send_error(e),
      }
    });
  }
}

#[async_trait]
impl Notifiable<SignatoryDirectoryRequest> for ServicesActor
{
  async fn notify(&mut self, _: SignatoryDirectoryRequest, _: &Context<Self>)
  {
    let client = Arc::clone(&self.client);
    spawn(async move
    {
      match client.directory_signatories().await
      {
        Ok(items) => SignatoryDirectoryResponse { items: items.into_iter().map(Into::into).collect() }.send_signal_to_dart(),
        Err(e) => send_error(e),
      }
    });
  }
}

#[async_trait]
impl Notifiable<DocumentTypesRequest> for ServicesActor
{
  async fn notify(&mut self, msg: DocumentTypesRequest, _: &Context<Self>)
  {
    let client = Arc::clone(&self.client);
    spawn(async move
    {
      let signatory_id = msg.signatory_id;
      match client.directory_document_types(&shared::DocumentTypesRequest { signatory_id: signatory_id.clone() }).await
      {
        Ok(items) => DocumentTypesResponse { signatory_id, items: items.into_iter().map(Into::into).collect() }.send_signal_to_dart(),
        Err(e) => send_error(e),
      }
    });
  }
}

#[async_trait]
impl Notifiable<ResumeCheckRequest> for ServicesActor
{
  async fn notify(&mut self, msg: ResumeCheckRequest, _: &Context<Self>)
  {
    let client = Arc::clone(&self.client);
    spawn(async move
    {
      if let Err(e) = client.resume_check(&shared::ResumeCheckRequest { id: msg.id }).await
      {
        send_error(e);
      }
    });
  }
}

#[async_trait]
impl Notifiable<DeleteCheckReportRequest> for ServicesActor
{
  async fn notify(&mut self, msg: DeleteCheckReportRequest, _: &Context<Self>)
  {
    let client = Arc::clone(&self.client);
    spawn(async move
    {
      if let Err(e) = client.delete_check_report(&shared::DeleteCheckReportRequest { id: msg.id }).await
      {
        send_error(e);
      }
    });
  }
}

#[async_trait]
impl Notifiable<VerifyDocumentRequest> for ServicesActor
{
  async fn notify(&mut self, msg: VerifyDocumentRequest, _: &Context<Self>)
  {
    let client = Arc::clone(&self.client);
    spawn(async move
    {
      let req = shared::VerifyDocumentRequest { eo_number: msg.eo_number, verified: msg.verified };
      if let Err(e) = client.verify_document(&req).await
      {
        send_error(e);
      }
    });
  }
}

#[async_trait]
impl Notifiable<RecheckDocumentRequest> for ServicesActor
{
  async fn notify(&mut self, msg: RecheckDocumentRequest, _: &Context<Self>)
  {
    let client = Arc::clone(&self.client);
    spawn(async move
    {
      let req = shared::RecheckDocumentRequest { report_id: msg.report_id, eo_number: msg.eo_number };
      // отказ сервера - тоже итог: экран снимает признак проверки и показывает ошибку
      if let Err(e) = client.recheck_document(&req).await
      {
        error!("{:?}", e);
        DocumentRechecked
        {
          report_id: req.report_id,
          eo_number: req.eo_number,
          complex_name: String::new(),
          valid: false,
          error: Some(e.to_string()),
        }.send_signal_to_dart();
      }
    });
  }
}
