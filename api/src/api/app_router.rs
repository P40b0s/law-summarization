use std::{convert::Infallible, net::SocketAddr, sync::Arc};
use axum::{Json, Router, body::Body, extract::{ConnectInfo, State}, http::{StatusCode, header}, response::{IntoResponse, Response, Sse, sse::{Event, KeepAlive}}, routing::{get, post}};
use futures::Stream;
use checker_core::{Cancel, Delete, Resume, CheckerEvent, Recheck};
use shared::{routes, CheckStatsRequest, CheckStatsResponse, PromptsResponse, PromptsSettings, CalendarRequest, CancelCheckRequest, CheckerSettings, DocumentTypesRequest, NamedItem, SignatoriesSettings, CheckReportRequest, DeleteCheckReportRequest, ResumeCheckRequest, CheckReportsResponse, RecheckDocumentRequest, VerifyDocumentRequest, DocumentPublicationDateRequest, DocumentPublicationDateResponse, PageRequest, RunChecksRequest, RunChecksResponse, SseMessage, SseMessageType, UpdateDocumentRequest};
use tokio_stream::StreamExt;
use utilites::Date;
use crate::{error::AppError, settings::SignatoriesTarget, state::AppState};

pub fn app_router(app_state: Arc<AppState>) -> Router
{
    Router::new()
        .route(routes::PAGES, post(get_page))
        .route(routes::CALENDAR, post(get_calendar))
        .route(routes::DOCUMENTS_BY_PUBLICATION_DATE, post(get_documents_by_publication_date))
        .route(routes::DOCUMENTS_UPDATE, post(update_document))
        .route(routes::EVENTS, get(sse_handler))
        .route(routes::CHECKS_RUN, post(run_checks))
        .route(routes::CHECKS_REPORTS, get(get_check_reports))
        .route(routes::CHECKS_REPORT, post(get_check_report))
        .route(routes::CHECKS_CANCEL, post(cancel_check))
        .route(routes::CHECKS_RECHECK, post(recheck_document))
        .route(routes::CHECKS_DELETE, post(delete_check_report))
        .route(routes::CHECKS_VERIFY, post(verify_document))
        .route(routes::CHECKS_RESUME, post(resume_check))
        .route(routes::SETTINGS_SIGNATORIES, get(get_signatories))
        .route(routes::SETTINGS_SIGNATORIES_SAVE, post(save_signatories))
        .route(routes::CHECKS_SIGNATORIES, get(get_checks_signatories))
        .route(routes::CHECKS_SIGNATORIES_SAVE, post(save_checks_signatories))
        .route(routes::DIRECTORY_SIGNATORIES, get(get_directory_signatories))
        .route(routes::DIRECTORY_DOCUMENT_TYPES, post(get_directory_document_types))
        .route(routes::SETTINGS_PROMPTS, get(get_prompts))
        .route(routes::SETTINGS_PROMPTS_SAVE, post(save_prompts))
        .route(routes::CHECKS_STATS, post(get_check_stats))
        .route(routes::CHECKS_SETTINGS, get(get_checker_settings))
        .route(routes::CHECKS_SETTINGS_SAVE, post(save_checker_settings))
        .with_state(app_state)
}


pub async fn get_calendar(
    ConnectInfo(_): ConnectInfo<SocketAddr>,
    State(app_state): State<Arc<AppState>>,
    Json(req): Json<CalendarRequest>)
-> Result<Response<Body>, AppError>
{
    let state = app_state.summarization_service.get_calendar_state(req.from, Date::now()).await?;
    Ok((
        StatusCode::OK,
        Json(state)
    ).into_response())
}


pub async fn get_documents_by_publication_date(
    ConnectInfo(_): ConnectInfo<SocketAddr>,
    State(app_state): State<Arc<AppState>>,
    Json(req): Json<DocumentPublicationDateRequest>)
-> Result<Response<Body>, AppError>
{
    let result = app_state.summarization_service.get_documents_by_publication_date(req.publication_date.clone()).await?;
    Ok((
        StatusCode::OK,
        Json(DocumentPublicationDateResponse { documents: result, selected_date: req.publication_date })
    ).into_response())
}

pub async fn update_document(
    ConnectInfo(_): ConnectInfo<SocketAddr>,
    State(app_state): State<Arc<AppState>>,
    Json(req): Json<UpdateDocumentRequest>)
-> Result<Response<Body>, AppError>
{
    let result = app_state.summarization_service.update_document(req.document).await?;
    Ok((
        StatusCode::OK,
        Json(result)
    ).into_response())
}

pub async fn get_page(
    ConnectInfo(_): ConnectInfo<SocketAddr>,
    State(app_state): State<Arc<AppState>>,
    Json(req): Json<PageRequest>)
-> Result<Response<Body>, AppError>
{
    let page_number = u32::try_from(req.page_number)
        .map_err(|_| AppError::BadRequest(format!("Некорректный номер страницы: {}", req.page_number)))?;
    let page = app_state.publication_service.get_png(&req.id, page_number).await?;
    Ok((
        StatusCode::OK,
        [(header::CONTENT_TYPE, "image/png")],
        page,
    ).into_response())
}



/// Ставит проверку документов за период в очередь, отчет готов когда его статус `done`
pub async fn run_checks(
    State(app_state): State<Arc<AppState>>,
    Json(req): Json<RunChecksRequest>)
-> Result<Response<Body>, AppError>
{
    let (from, to) = (req.from.as_naive_datetime().date(), req.to.as_naive_datetime().date());
    let checker = &app_state.checker_service;
    checker.validate_period(from, to).map_err(AppError::BadRequest)?;
    let report_id = checker.run_manual(from, to).await?;
    Ok((StatusCode::ACCEPTED, Json(RunChecksResponse { report_id })).into_response())
}

pub async fn get_check_reports(State(app_state): State<Arc<AppState>>) -> Result<Response<Body>, AppError>
{
    let reports = app_state.checker_service.reports().await?;
    Ok((StatusCode::OK, Json(CheckReportsResponse { reports })).into_response())
}

pub async fn get_check_report(
    State(app_state): State<Arc<AppState>>,
    Json(req): Json<CheckReportRequest>)
-> Result<Response<Body>, AppError>
{
    let report = app_state.checker_service.report(req.id).await?
        .ok_or_else(|| AppError::NotFound(format!("отчет проверки {}", req.id)))?;
    Ok((StatusCode::OK, Json(report)).into_response())
}

/// Статистика проверок за период по органам и видам документов, наименования - из справочников портала
/// (кэш на сутки; справочник недоступен - наименования пустые, клиент показывает id)
pub async fn get_check_stats(
    State(app_state): State<Arc<AppState>>,
    Json(req): Json<CheckStatsRequest>)
-> Result<Json<CheckStatsResponse>, AppError>
{
    let (from, to) = (req.from.as_naive_datetime().date(), req.to.as_naive_datetime().date());
    if from > to
    {
        return Err(AppError::BadRequest(format!("Начало периода {} позже конца {}", from, to)));
    }
    let mut stats = app_state.checker_service.stats(from, to).await?;
    if stats.rows.is_empty()
    {
        return Ok(Json(stats));
    }
    let publication = &app_state.publication_service;
    let (authorities, types) = tokio::join!(publication.signatory_authorities(), publication.all_document_types());
    let authorities = authorities.inspect_err(|e| tracing::warn!("Статистика проверок: {:#}", e)).ok();
    let types = types.inspect_err(|e| tracing::warn!("Статистика проверок: {:#}", e)).ok();
    for row in &mut stats.rows
    {
        if let Some(a) = authorities.as_ref().and_then(|list| list.iter().find(|a| a.id == row.signatory_id))
        {
            row.signatory_name.clone_from(&a.name);
        }
        if let Some(t) = types.as_ref().and_then(|list| list.iter().find(|t| t.id == row.document_type_id))
        {
            row.document_type_name.clone_from(&t.name);
        }
    }
    Ok(Json(stats))
}

/// Отмена проверки, итоговый статус приходит событием `CheckReportUpdate`
pub async fn cancel_check(
    State(app_state): State<Arc<AppState>>,
    Json(req): Json<CancelCheckRequest>)
-> Result<Response<Body>, AppError>
{
    match app_state.checker_service.cancel(req.id).await?
    {
        Cancel::Cancelled | Cancel::Stopping => Ok(StatusCode::ACCEPTED.into_response()),
        Cancel::NotFound => Err(AppError::NotFound(format!("отчет проверки {}", req.id))),
        Cancel::Finished(status) => Err(AppError::BadRequest(format!("отчет проверки {} уже завершен: {}", req.id, status.as_str()))),
    }
}

/// Продолжение прерванного или отмененного отчета, ход - событиями `CheckReportUpdate`
pub async fn resume_check(
    State(app_state): State<Arc<AppState>>,
    Json(req): Json<ResumeCheckRequest>)
-> Result<Response<Body>, AppError>
{
    match app_state.checker_service.resume(req.id).await?
    {
        Resume::Queued => Ok(StatusCode::ACCEPTED.into_response()),
        Resume::NotFound => Err(AppError::NotFound(format!("отчет проверки {}", req.id))),
        Resume::NotResumable(status) => Err(AppError::BadRequest(format!("отчет проверки {} не прерван и не отменен: {}", req.id, status.as_str()))),
    }
}

pub async fn get_signatories(State(app_state): State<Arc<AppState>>) -> Json<SignatoriesSettings>
{
    Json(app_state.settings_service.signatories(SignatoriesTarget::Summarization).await)
}

pub async fn get_checks_signatories(State(app_state): State<Arc<AppState>>) -> Json<SignatoriesSettings>
{
    Json(app_state.settings_service.signatories(SignatoriesTarget::Checks).await)
}

/// Подписанты проверок: пусто - все документы дня, применяются со следующего прогона
pub async fn save_checks_signatories(
    State(app_state): State<Arc<AppState>>,
    Json(settings): Json<SignatoriesSettings>)
-> Result<Json<SignatoriesSettings>, AppError>
{
    Ok(Json(app_state.settings_service.save_signatories(SignatoriesTarget::Checks, settings).await?))
}

/// Подписанты суммаризации: применяются сразу (внеочередная проверка за `retro_days`) и сохраняются в config.toml
pub async fn save_signatories(
    State(app_state): State<Arc<AppState>>,
    Json(settings): Json<SignatoriesSettings>)
-> Result<Json<SignatoriesSettings>, AppError>
{
    Ok(Json(app_state.settings_service.save_signatories(SignatoriesTarget::Summarization, settings).await?))
}

pub async fn get_directory_signatories(State(app_state): State<Arc<AppState>>) -> Result<Json<Vec<NamedItem>>, AppError>
{
    Ok(Json(app_state.settings_service.directory_signatories().await?))
}

pub async fn get_directory_document_types(
    State(app_state): State<Arc<AppState>>,
    Json(req): Json<DocumentTypesRequest>)
-> Result<Json<Vec<NamedItem>>, AppError>
{
    Ok(Json(app_state.settings_service.directory_document_types(&req.signatory_id).await?))
}

pub async fn get_prompts(State(app_state): State<Arc<AppState>>) -> Json<PromptsResponse>
{
    Json(app_state.settings_service.prompts())
}

pub async fn save_prompts(
    State(app_state): State<Arc<AppState>>,
    Json(prompts): Json<PromptsSettings>)
-> Result<Json<PromptsResponse>, AppError>
{
    Ok(Json(app_state.settings_service.save_prompts(prompts).await?))
}

pub async fn get_checker_settings(State(app_state): State<Arc<AppState>>) -> Json<CheckerSettings>
{
    Json(app_state.settings_service.checker())
}

/// Подбираемые параметры проверок: применяются со следующего документа и сохраняются в config.toml
pub async fn save_checker_settings(
    State(app_state): State<Arc<AppState>>,
    Json(settings): Json<CheckerSettings>)
-> Result<Json<CheckerSettings>, AppError>
{
    Ok(Json(app_state.settings_service.save_checker(settings).await?))
}

/// Удаление завершенного отчета, клиенты узнают событием `CheckReportDeleted`
pub async fn delete_check_report(
    State(app_state): State<Arc<AppState>>,
    Json(req): Json<DeleteCheckReportRequest>)
-> Result<Response<Body>, AppError>
{
    match app_state.checker_service.delete(req.id).await?
    {
        Delete::Deleted => Ok(StatusCode::NO_CONTENT.into_response()),
        Delete::NotFound => Err(AppError::NotFound(format!("отчет проверки {}", req.id))),
        Delete::Active(status) => Err(AppError::BadRequest(format!("отчет проверки {} еще не завершен ({}), сначала отмените его", req.id, status.as_str()))),
    }
}

/// Отметка «сверено» документа (общая для всех отчетов), клиенты узнают событием `DocumentVerified`
pub async fn verify_document(
    State(app_state): State<Arc<AppState>>,
    Json(req): Json<VerifyDocumentRequest>)
-> Result<Response<Body>, AppError>
{
    if app_state.checker_service.verify(req.eo_number, req.verified).await?
    {
        Ok(StatusCode::NO_CONTENT.into_response())
    }
    else
    {
        Err(AppError::NotFound("документ в отчетах проверок".to_owned()))
    }
}

/// Повторная проверка документа из отчета, итог приходит событием `DocumentRechecked`
pub async fn recheck_document(
    State(app_state): State<Arc<AppState>>,
    Json(req): Json<RecheckDocumentRequest>)
-> Result<Response<Body>, AppError>
{
    match app_state.checker_service.recheck(req.report_id, req.eo_number).await?
    {
        Recheck::Started => Ok(StatusCode::ACCEPTED.into_response()),
        Recheck::NotFound => Err(AppError::NotFound(format!("документ в отчете проверки {}", req.report_id))),
        Recheck::AlreadyRunning => Err(AppError::BadRequest("документ уже проверяется повторно".to_owned())),
    }
}

async fn sse_handler(
     State(app_state): State<Arc<AppState>>,
) -> Sse<impl Stream<Item = Result<Event, Infallible>>> 
{
    let (snapshot, rx) = app_state.summarization_service.subscribe_events();
    let checks = app_state.checker_service.subscribe();
    // сначала текущий прогресс обработки, потом новые события; отставший подписчик пропускает старые события
    let summarization = tokio_stream::iter(snapshot)
        .chain(tokio_stream::wrappers::BroadcastStream::new(rx).filter_map(Result::ok));
    let checks = tokio_stream::wrappers::BroadcastStream::new(checks)
        .filter_map(|event| event.ok().map(|event| match event
        {
            CheckerEvent::Report(report) => SseMessage::CheckReportUpdate { report },
            CheckerEvent::Rechecked(recheck) => SseMessage::DocumentRechecked { recheck },
            CheckerEvent::Deleted(id) => SseMessage::CheckReportDeleted { id },
            CheckerEvent::Verified { eo_number, verified_at } => SseMessage::DocumentVerified { eo_number, verified_at },
        }));
    // последнее значение сразу, затем каждое обновление
    let gpu = tokio_stream::wrappers::WatchStream::new(app_state.gpu.clone()).filter_map(|message| message);
    let stream = summarization.merge(checks).merge(gpu).map(|sse_message|
    {
        Ok(Event::default()
            .event(SseMessageType::Info)
            .data(serde_json::to_string(&sse_message).unwrap())
            .id(chrono::Utc::now().timestamp().to_string()))
    });
    // комментарий-пинг раз в 15 сек не дает прокси закрыть простаивающее соединение
    Sse::new(stream).keep_alive(KeepAlive::default())
}