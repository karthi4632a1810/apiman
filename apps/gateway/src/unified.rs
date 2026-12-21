use crate::{
    adapters::{
        AssistantDelta, FinishReason, NormalizedUsage, SseParsedChunk, UnifiedAdapter,
        UnifiedChatRequest, UnifiedStreamDelta, UnifiedStreamDone,
    },
    analytics::{GatewayRequestLogEntry, spawn_record_request_log},
    policy::{
        self, BudgetOutcome, BudgetReservationHandle, evaluate_access_policy,
        load_applicable_usage_policies, reconcile_budgets, reserve_budgets,
    },
    proxy::{
        GatewayState, ReceiverBodyStream, STREAM_CHANNEL_CAPACITY, apply_provider_auth,
        authenticate_api_key, build_pinned_client, capability_enabled, check_content_length,
        check_gateway_routes, decrypt_connection_secret, extract_connection_id,
        resolve_provider_connection, spawn_touch_api_key_last_used,
    },
};
use apiman_shared::{
    http::{ApiError, RequestIds},
    ssrf::validate_base_url,
};
use axum::{
    Extension, Json,
    body::{Body, to_bytes},
    extract::State,
    http::{HeaderMap, HeaderValue, Method, StatusCode, header},
    response::{IntoResponse, Response},
};
use bytes::Bytes;
use serde_json::{Value, json};
use sqlx::PgPool;
use std::time::{Duration, Instant};
use time::OffsetDateTime;
use tokio::sync::{OwnedSemaphorePermit, mpsc};
use tokio::time::timeout;
use uuid::Uuid;

const MAX_UNIFIED_RESPONSE_BYTES: usize = 4 * 1024 * 1024;
const MAX_SSE_LINE_BYTES: usize = 256 * 1024;

pub async fn chat_completions(
    State(state): State<GatewayState>,
    Extension(ids): Extension<RequestIds>,
    headers: HeaderMap,
    body: Body,
) -> Response {
    if !is_json_content_type(&headers) {
        return ApiError::UnsupportedMediaType.response(ids);
    }

    let key_ctx = match authenticate_api_key(&state, ids, &headers).await {
        Ok(ctx) => ctx,
        Err(response) => return response,
    };
    let call_started = Instant::now();

    match check_content_length(&headers, state.config.max_request_body_bytes) {
        Ok(()) => {}
        Err(err) => return err.response(ids),
    }

    let body_bytes = match to_bytes(body, state.config.max_request_body_bytes).await {
        Ok(bytes) => bytes,
        Err(_) => return ApiError::PayloadTooLarge.response(ids),
    };
    let req: UnifiedChatRequest = match serde_json::from_slice(&body_bytes) {
        Ok(parsed) => parsed,
        Err(_) => return ApiError::BadRequest.response(ids),
    };
    if let Err(err) = req.validate() {
        return err.response(ids);
    }

    // Attribute only authenticated requests with a validated provider. The
    // stream pump records its own outcome once the response has finished.
    let mut log = UnifiedRequestLog {
        exchange: crate::analytics::capture(&body_bytes, None),
        pool: state.db.pool(),
        ids,
        key: &key_ctx,
        provider: &req.provider,
        connection_id: None,
        upstream_status: None,
        call_started,
    };
    if !has_unified_chat_scope(&key_ctx.scopes, &req.provider) {
        return log.failure(ApiError::ScopeDenied);
    }

    let Some((global_permit, org_permit)) = state.limiter.try_acquire(key_ctx.organization_id)
    else {
        return log.failure(ApiError::ConcurrencyLimited {
            retry_after_secs: 1,
        });
    };

    let requested_connection_id = match extract_connection_id(&headers) {
        Ok(id) => id,
        Err(err) => return log.failure(err),
    };

    let selected = match resolve_provider_connection(
        &state,
        ids,
        &key_ctx,
        &req.provider,
        requested_connection_id,
    )
    .await
    {
        Ok(conn) => conn,
        Err(response) => return log.failure_response(response, "CONNECTION_RESOLUTION_FAILED"),
    };
    log.connection_id = Some(selected.connection_id);

    if !capability_enabled(&selected.capabilities, "unified_chat") {
        return log.failure(ApiError::UnsupportedCapability);
    }
    let adapter = match UnifiedAdapter::from_adapter_key(&selected.adapter_key) {
        Ok(adapter) => adapter,
        Err(err) => return log.failure(err),
    };
    if req.stream && !capability_enabled(&selected.capabilities, "streaming") {
        return log.failure(ApiError::UnsupportedCapability);
    }

    if let Err(response) = check_gateway_routes(
        &state,
        ids,
        key_ctx.organization_id,
        selected.connection_id,
        "unified",
        &Method::POST,
    )
    .await
    {
        return log.failure_response(response, "GATEWAY_ROUTE_DENIED");
    }

    if let Err(err) = evaluate_access_policy(
        state.db.pool(),
        key_ctx.organization_id,
        key_ctx.application_id,
        selected.connection_id,
        "unified",
        &Method::POST,
        "/v1/chat/completions",
        Some(&req.model),
    )
    .await
    {
        return log.failure(err);
    }

    let usage_policies = match load_applicable_usage_policies(
        state.db.pool(),
        key_ctx.organization_id,
        key_ctx.key_id,
        key_ctx.application_id,
        selected.connection_id,
        None,
    )
    .await
    {
        Ok(policies) => policies,
        Err(err) => return log.failure(err),
    };

    if let Err(err) = policy::enforce_dragonfly_limits(
        state.dragonfly.as_deref(),
        &usage_policies,
        OffsetDateTime::now_utc(),
    )
    .await
    {
        return log.failure(err);
    }

    let reservations = match reserve_budgets(
        state.db.pool(),
        &usage_policies,
        key_ctx.organization_id,
        ids.request_id,
        key_ctx.application_id,
        key_ctx.key_id,
        selected.connection_id,
        body_bytes.len(),
        req.max_tokens,
    )
    .await
    {
        Ok(reservations) => reservations,
        Err(err) => return log.failure(err),
    };

    let Some(raw_base) = selected
        .base_url
        .as_deref()
        .or(selected.default_base_url.as_deref())
    else {
        reconcile_budgets(state.db.pool(), &reservations, BudgetOutcome::Released).await;
        return log.failure(ApiError::ProviderDisabled);
    };
    let allow_loopback = state.config.allow_loopback_upstreams;
    let Ok(base_url) = validate_base_url(raw_base, allow_loopback) else {
        reconcile_budgets(state.db.pool(), &reservations, BudgetOutcome::Released).await;
        return log.failure(ApiError::ProviderDisabled);
    };

    let (upstream_url, upstream_payload) = match adapter.build_upstream_request(&base_url, &req) {
        Ok(built) => built,
        Err(err) => {
            reconcile_budgets(state.db.pool(), &reservations, BudgetOutcome::Released).await;
            return log.failure(err);
        }
    };

    let client = match build_pinned_client(&state, ids, &upstream_url, allow_loopback).await {
        Ok(client) => client,
        Err(response) => {
            reconcile_budgets(state.db.pool(), &reservations, BudgetOutcome::Released).await;
            return log.failure_response(response, "UPSTREAM_BLOCKED");
        }
    };

    let secret = match decrypt_connection_secret(&state, ids, &key_ctx, &selected).await {
        Ok(secret) => secret,
        Err(response) => {
            reconcile_budgets(state.db.pool(), &reservations, BudgetOutcome::Released).await;
            return log.failure_response(response, "CREDENTIAL_DECRYPTION_FAILED");
        }
    };

    let mut req_builder = client
        .post(upstream_url)
        .header(reqwest::header::CONTENT_TYPE, "application/json");
    if req.stream {
        req_builder = req_builder.header(reqwest::header::ACCEPT, "text/event-stream");
    }
    req_builder = match apply_provider_auth(req_builder, &selected.auth_scheme, secret.as_str()) {
        Ok(builder) => builder,
        Err(err) => {
            drop(secret);
            reconcile_budgets(state.db.pool(), &reservations, BudgetOutcome::Released).await;
            return log.failure(err);
        }
    };
    drop(secret);

    let Ok(payload_bytes) = serde_json::to_vec(&upstream_payload) else {
        reconcile_budgets(state.db.pool(), &reservations, BudgetOutcome::Released).await;
        return log.failure(ApiError::Internal);
    };
    req_builder = req_builder.body(payload_bytes);

    let started = Instant::now();
    let upstream_response =
        match timeout(state.config.upstream_header_timeout, req_builder.send()).await {
            Ok(Ok(resp)) => resp,
            Ok(Err(_)) => {
                reconcile_budgets(state.db.pool(), &reservations, BudgetOutcome::Released).await;
                return log.failure(ApiError::UpstreamUnavailable);
            }
            Err(_) => {
                reconcile_budgets(
                    state.db.pool(),
                    &reservations,
                    BudgetOutcome::SettledEstimated,
                )
                .await;
                return log.failure(ApiError::UpstreamTimeout);
            }
        };
    let header_latency_ms = started.elapsed().as_secs_f64() * 1000.0;

    let upstream_status = upstream_response.status().as_u16();
    log.upstream_status = Some(upstream_status);
    if !upstream_response.status().is_success() {
        let retry_after = upstream_response
            .headers()
            .get(reqwest::header::RETRY_AFTER)
            .and_then(|v| v.to_str().ok());
        let err = normalize_upstream_error(upstream_status, retry_after);
        if log.exchange.is_some() {
            if let Ok(Ok(bytes)) = timeout(
                state
                    .config
                    .stream_idle_timeout
                    .min(std::time::Duration::from_millis(500)),
                read_bounded_response(upstream_response, 32768),
            )
            .await
            {
                log.exchange = crate::analytics::with_reply(log.exchange.take(), &bytes);
            }
        }
        tracing::warn!(
            service = "gateway",
            request_id = %ids.request_id,
            correlation_id = %ids.correlation_id,
            organization_id = %key_ctx.organization_id,
            application_id = %key_ctx.application_id,
            key_id = %key_ctx.key_id,
            provider_slug = %req.provider,
            connection_id = %selected.connection_id,
            upstream_status,
            header_latency_ms,
            "unified_chat_upstream_error"
        );
        let response = log.failure(err);
        reconcile_budgets(state.db.pool(), &reservations, BudgetOutcome::Released).await;
        return response;
    }

    spawn_touch_api_key_last_used(state.db.pool().clone(), key_ctx.key_id);

    if !req.stream {
        let resp_bytes = match timeout(
            state.config.stream_idle_timeout,
            read_bounded_response(upstream_response, MAX_UNIFIED_RESPONSE_BYTES),
        )
        .await
        {
            Ok(Ok(bytes)) => bytes,
            Ok(Err(err)) => {
                reconcile_budgets(
                    state.db.pool(),
                    &reservations,
                    BudgetOutcome::SettledEstimated,
                )
                .await;
                return log.failure(err);
            }
            Err(_) => {
                reconcile_budgets(
                    state.db.pool(),
                    &reservations,
                    BudgetOutcome::SettledEstimated,
                )
                .await;
                return log.failure(ApiError::UpstreamTimeout);
            }
        };
        drop((global_permit, org_permit));

        let upstream_json: Value = match serde_json::from_slice(&resp_bytes) {
            Ok(v) => v,
            Err(_) => {
                reconcile_budgets(
                    state.db.pool(),
                    &reservations,
                    BudgetOutcome::SettledEstimated,
                )
                .await;
                return log.failure(ApiError::UpstreamUnavailable);
            }
        };
        let normalized = match adapter.normalize_response(
            ids,
            &req.provider,
            selected.connection_id,
            &req.model,
            &upstream_json,
        ) {
            Ok(resp) => resp,
            Err(err) => {
                reconcile_budgets(
                    state.db.pool(),
                    &reservations,
                    BudgetOutcome::SettledEstimated,
                )
                .await;
                return log.failure(err);
            }
        };

        let outcome = match normalized.usage.as_ref() {
            Some(usage) => BudgetOutcome::SettledExact {
                prompt_tokens: usage.prompt_tokens,
                completion_tokens: usage.completion_tokens,
            },
            None => BudgetOutcome::SettledEstimated,
        };
        reconcile_budgets(state.db.pool(), &reservations, outcome).await;
        if log.exchange.is_some() {
            log.exchange = crate::analytics::with_reply(
                log.exchange.take(),
                &serde_json::to_vec(&normalized).unwrap_or_default(),
            );
        }
        log.record(StatusCode::OK, None);

        tracing::info!(
            service = "gateway",
            request_id = %ids.request_id,
            correlation_id = %ids.correlation_id,
            organization_id = %key_ctx.organization_id,
            application_id = %key_ctx.application_id,
            environment_id = %key_ctx.environment_id,
            key_id = %key_ctx.key_id,
            provider_slug = %req.provider,
            connection_id = %selected.connection_id,
            upstream_status,
            prompt_tokens = normalized.usage.as_ref().map(|u| u.prompt_tokens),
            completion_tokens = normalized.usage.as_ref().map(|u| u.completion_tokens),
            total_tokens = normalized.usage.as_ref().map(|u| u.total_tokens),
            header_latency_ms,
            "unified_chat_response"
        );

        return (StatusCode::OK, Json(normalized)).into_response();
    }

    let (tx, rx) = mpsc::channel::<Result<Bytes, std::io::Error>>(STREAM_CHANNEL_CAPACITY);
    let stream_idle_timeout = state.config.stream_idle_timeout;
    let max_stream_duration = state.config.max_stream_duration;
    let ctx = StreamPumpContext {
        exchange: log.exchange.take(),
        ids,
        adapter,
        provider_slug: req.provider,
        requested_model: req.model,
        organization_id: key_ctx.organization_id,
        application_id: key_ctx.application_id,
        application_slug: key_ctx.application_slug,
        environment_id: key_ctx.environment_id,
        key_id: key_ctx.key_id,
        connection_id: selected.connection_id,
        upstream_status,
        stream_idle_timeout,
        max_stream_duration,
        pool: state.db.pool().clone(),
        reservations,
        call_started,
    };
    tokio::spawn(async move {
        pump_unified_sse(upstream_response, tx, global_permit, org_permit, ctx).await;
    });

    let mut response =
        (StatusCode::OK, Body::from_stream(ReceiverBodyStream { rx })).into_response();
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/event-stream; charset=utf-8"),
    );
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    response
}

struct StreamPumpContext {
    exchange: Option<serde_json::Value>,
    ids: RequestIds,
    adapter: UnifiedAdapter,
    provider_slug: String,
    requested_model: String,
    organization_id: Uuid,
    application_id: Uuid,
    application_slug: String,
    environment_id: Uuid,
    key_id: Uuid,
    connection_id: Uuid,
    upstream_status: u16,
    stream_idle_timeout: Duration,
    max_stream_duration: Duration,
    pool: PgPool,
    reservations: Vec<BudgetReservationHandle>,
    call_started: Instant,
}

struct UnifiedRequestLog<'a> {
    exchange: Option<serde_json::Value>,
    pool: &'a PgPool,
    ids: RequestIds,
    key: &'a crate::proxy::ApiKeyContextRow,
    provider: &'a str,
    connection_id: Option<Uuid>,
    upstream_status: Option<u16>,
    call_started: Instant,
}

impl UnifiedRequestLog<'_> {
    fn failure(self, error: ApiError) -> Response {
        let (_, code) = error.status_and_code();
        let response = error.response(self.ids);
        self.failure_response(response, code)
    }

    fn failure_response(self, response: Response, code: &'static str) -> Response {
        self.record(response.status(), Some(code));
        response
    }

    fn record(self, status: StatusCode, error: Option<&'static str>) {
        spawn_record_request_log(
            self.pool.clone(),
            GatewayRequestLogEntry {
                documents: vec![],
                organization_id: self.key.organization_id,
                application_id: self.key.application_id,
                environment_id: Some(self.key.environment_id),
                api_key_id: Some(self.key.key_id),
                provider_connection_id: self.connection_id,
                request_id: self.ids.request_id,
                correlation_id: self.ids.correlation_id,
                provider_slug: self.provider.to_owned(),
                application_slug: self.key.application_slug.clone(),
                mode: "unified",
                method: "POST".to_owned(),
                route_path: "/v1/chat/completions".to_owned(),
                template_name: None,
                http_status: status.as_u16(),
                upstream_status: self.upstream_status,
                success: error.is_none(),
                error_code: error.map(str::to_owned),
                failure_reason: error.map(str::to_owned),
                latency_ms: i32::try_from(self.call_started.elapsed().as_millis())
                    .unwrap_or(i32::MAX),
                exchange: self.exchange,
                wati_tracking: None,
            },
        );
    }
}

async fn pump_unified_sse(
    mut upstream_response: reqwest::Response,
    tx: mpsc::Sender<Result<Bytes, std::io::Error>>,
    _global_permit: OwnedSemaphorePermit,
    _org_permit: OwnedSemaphorePermit,
    mut ctx: StreamPumpContext,
) {
    let deadline = tokio::time::Instant::now() + ctx.max_stream_duration;
    let mut buffer: Vec<u8> = Vec::with_capacity(4096);
    let mut data_lines: Vec<String> = Vec::new();

    let mut current_id = format!("chatcmpl-{}", ctx.ids.request_id);
    let mut current_model = ctx.requested_model.clone();
    let mut latest_finish: Option<FinishReason> = None;
    let mut latest_usage: Option<NormalizedUsage> = None;
    let mut sent_done = false;
    let mut stream_completed = false;
    let mut preview = Vec::new();

    loop {
        let now = tokio::time::Instant::now();
        if now >= deadline {
            let _ = tx.try_send(Ok(format_sse_error_event(
                "UPSTREAM_TIMEOUT",
                "The upstream provider stream exceeded the maximum duration.",
            )));
            break;
        }
        let step_timeout = ctx.stream_idle_timeout.min(deadline - now);
        match timeout(step_timeout, upstream_response.chunk()).await {
            Ok(Ok(Some(chunk))) => {
                if ctx.exchange.is_some() && preview.len() <= 32768 {
                    preview.extend_from_slice(&chunk[..chunk.len().min(32769 - preview.len())]);
                }
                if buffer.len().saturating_add(chunk.len()) > MAX_SSE_LINE_BYTES {
                    let _ = tx.try_send(Ok(format_sse_error_event(
                        "UPSTREAM_UNAVAILABLE",
                        "Upstream stream chunk exceeded size limit.",
                    )));
                    break;
                }
                buffer.extend_from_slice(&chunk);

                while let Some(pos) = buffer.iter().position(|&b| b == b'\n') {
                    let mut line_bytes: Vec<u8> = buffer.drain(..=pos).collect();
                    line_bytes.pop();
                    if line_bytes.last() == Some(&b'\r') {
                        line_bytes.pop();
                    }
                    let Ok(line) = String::from_utf8(line_bytes) else {
                        let _ = tx.try_send(Ok(format_sse_error_event(
                            "UPSTREAM_UNAVAILABLE",
                            "Upstream stream contained invalid UTF-8.",
                        )));
                        sent_done = true;
                        break;
                    };
                    if process_sse_line(
                        &line,
                        &mut data_lines,
                        &ctx,
                        &tx,
                        &mut current_id,
                        &mut current_model,
                        &mut latest_finish,
                        &mut latest_usage,
                        &mut sent_done,
                    )
                    .await
                    .is_err()
                    {
                        if sent_done {
                            stream_completed = true;
                        }
                        sent_done = true;
                        break;
                    }
                    if sent_done {
                        stream_completed = true;
                        break;
                    }
                }
                if sent_done {
                    break;
                }
            }
            Ok(Ok(None)) => {
                if !buffer.is_empty() {
                    if let Ok(line) = String::from_utf8(std::mem::take(&mut buffer)) {
                        let trimmed = line.trim_end_matches('\r');
                        if process_sse_line(
                            trimmed,
                            &mut data_lines,
                            &ctx,
                            &tx,
                            &mut current_id,
                            &mut current_model,
                            &mut latest_finish,
                            &mut latest_usage,
                            &mut sent_done,
                        )
                        .await
                        .is_err()
                        {
                            if sent_done {
                                stream_completed = true;
                            }
                            break;
                        }
                    }
                }
                if !sent_done && !data_lines.is_empty() {
                    let joined = data_lines.join("\n");
                    data_lines.clear();
                    if handle_sse_event_payload(
                        &joined,
                        &ctx,
                        &tx,
                        &mut current_id,
                        &mut current_model,
                        &mut latest_finish,
                        &mut latest_usage,
                        &mut sent_done,
                    )
                    .await
                    .is_err()
                    {
                        if sent_done {
                            stream_completed = true;
                        }
                        break;
                    }
                }
                if !sent_done {
                    let done_frame = format_sse_done_events(&UnifiedStreamDone {
                        id: current_id,
                        provider: ctx.provider_slug.clone(),
                        model: current_model,
                        finish_reason: latest_finish.unwrap_or(FinishReason::Stop),
                        usage: latest_usage.clone(),
                    });
                    let _ = tx.send(Ok(done_frame)).await;
                }
                stream_completed = true;
                break;
            }
            Ok(Err(_)) => {
                let _ = tx.try_send(Ok(format_sse_error_event(
                    "UPSTREAM_UNAVAILABLE",
                    "Upstream stream interrupted.",
                )));
                break;
            }
            Err(_) => {
                let _ = tx.try_send(Ok(format_sse_error_event(
                    "UPSTREAM_TIMEOUT",
                    "Upstream stream timed out waiting for data.",
                )));
                break;
            }
        }
    }

    let outcome = match latest_usage.as_ref() {
        Some(usage) => BudgetOutcome::SettledExact {
            prompt_tokens: usage.prompt_tokens,
            completion_tokens: usage.completion_tokens,
        },
        None => BudgetOutcome::SettledEstimated,
    };
    reconcile_budgets(&ctx.pool, &ctx.reservations, outcome).await;
    spawn_record_request_log(
        ctx.pool.clone(),
        GatewayRequestLogEntry {
            documents: vec![],
            organization_id: ctx.organization_id,
            application_id: ctx.application_id,
            environment_id: Some(ctx.environment_id),
            api_key_id: Some(ctx.key_id),
            provider_connection_id: Some(ctx.connection_id),
            request_id: ctx.ids.request_id,
            correlation_id: ctx.ids.correlation_id,
            provider_slug: ctx.provider_slug.clone(),
            application_slug: ctx.application_slug.clone(),
            mode: "unified",
            method: "POST".to_owned(),
            route_path: "/v1/chat/completions".to_owned(),
            template_name: None,
            http_status: if stream_completed { 200 } else { 502 },
            upstream_status: Some(ctx.upstream_status),
            success: stream_completed,
            error_code: (!stream_completed).then(|| "STREAM_INCOMPLETE".to_owned()),
            failure_reason: (!stream_completed)
                .then(|| "Unified chat stream did not finish cleanly".to_owned()),
            latency_ms: i32::try_from(ctx.call_started.elapsed().as_millis()).unwrap_or(i32::MAX),
            exchange: crate::analytics::stream_reply(
                ctx.exchange.take(),
                &preview,
                stream_completed,
            ),
            wati_tracking: None,
        },
    );
    if stream_completed {
        log_stream_completion(&ctx, latest_usage.as_ref());
    }
}

#[allow(clippy::too_many_arguments)]
async fn process_sse_line(
    line: &str,
    data_lines: &mut Vec<String>,
    ctx: &StreamPumpContext,
    tx: &mpsc::Sender<Result<Bytes, std::io::Error>>,
    current_id: &mut String,
    current_model: &mut String,
    latest_finish: &mut Option<FinishReason>,
    latest_usage: &mut Option<NormalizedUsage>,
    sent_done: &mut bool,
) -> Result<(), ()> {
    if line.is_empty() {
        if !data_lines.is_empty() {
            let joined = data_lines.join("\n");
            data_lines.clear();
            handle_sse_event_payload(
                &joined,
                ctx,
                tx,
                current_id,
                current_model,
                latest_finish,
                latest_usage,
                sent_done,
            )
            .await?;
        }
        return Ok(());
    }
    if line.starts_with(':') {
        return Ok(());
    }
    if let Some(rest) = line.strip_prefix("data:") {
        let value = rest.strip_prefix(' ').unwrap_or(rest);
        if data_lines
            .iter()
            .map(String::len)
            .sum::<usize>()
            .saturating_add(value.len())
            > MAX_SSE_LINE_BYTES
        {
            let _ = tx.try_send(Ok(format_sse_error_event(
                "UPSTREAM_UNAVAILABLE",
                "Upstream stream event exceeded size limit.",
            )));
            return Err(());
        }
        data_lines.push(value.to_owned());
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
async fn handle_sse_event_payload(
    raw_data: &str,
    ctx: &StreamPumpContext,
    tx: &mpsc::Sender<Result<Bytes, std::io::Error>>,
    current_id: &mut String,
    current_model: &mut String,
    latest_finish: &mut Option<FinishReason>,
    latest_usage: &mut Option<NormalizedUsage>,
    sent_done: &mut bool,
) -> Result<(), ()> {
    match ctx.adapter.parse_sse_data(raw_data) {
        Ok(SseParsedChunk::Done) => {
            *sent_done = true;
            let done_frame = format_sse_done_events(&UnifiedStreamDone {
                id: current_id.clone(),
                provider: ctx.provider_slug.clone(),
                model: current_model.clone(),
                finish_reason: latest_finish.unwrap_or(FinishReason::Stop),
                usage: latest_usage.clone(),
            });
            tx.send(Ok(done_frame)).await.map_err(|_| ())?;
            Ok(())
        }
        Ok(SseParsedChunk::Delta {
            id,
            model,
            role,
            content,
            finish_reason,
            usage,
        }) => {
            if let Some(id_val) = id {
                *current_id = id_val;
            }
            if let Some(model_val) = model {
                *current_model = model_val;
            }
            if let Some(reason) = finish_reason {
                *latest_finish = Some(reason);
            }
            if let Some(usage_val) = usage.clone() {
                *latest_usage = Some(usage_val);
            }

            if content.is_some() || finish_reason.is_some() || usage.is_some() {
                let delta_frame = format_sse_delta_event(&UnifiedStreamDelta {
                    id: current_id.clone(),
                    provider: ctx.provider_slug.clone(),
                    model: current_model.clone(),
                    delta: AssistantDelta {
                        role,
                        content: content.unwrap_or_default(),
                    },
                    finish_reason,
                    usage,
                });
                tx.send(Ok(delta_frame)).await.map_err(|_| ())?;
            }
            Ok(())
        }
        Err(_) => {
            let _ = tx.try_send(Ok(format_sse_error_event(
                "UPSTREAM_UNAVAILABLE",
                "Upstream stream produced a malformed chunk.",
            )));
            Err(())
        }
    }
}

fn log_stream_completion(ctx: &StreamPumpContext, usage: Option<&NormalizedUsage>) {
    tracing::info!(
        service = "gateway",
        request_id = %ctx.ids.request_id,
        correlation_id = %ctx.ids.correlation_id,
        organization_id = %ctx.organization_id,
        application_id = %ctx.application_id,
        environment_id = %ctx.environment_id,
        key_id = %ctx.key_id,
        provider_slug = %ctx.provider_slug,
        connection_id = %ctx.connection_id,
        upstream_status = ctx.upstream_status,
        prompt_tokens = usage.map(|u| u.prompt_tokens),
        completion_tokens = usage.map(|u| u.completion_tokens),
        total_tokens = usage.map(|u| u.total_tokens),
        "unified_chat_stream_completed"
    );
}

fn format_sse_delta_event(delta: &UnifiedStreamDelta) -> Bytes {
    let encoded = serde_json::to_string(delta).expect("delta JSON serialization cannot fail");
    Bytes::from(format!("event: delta\ndata: {encoded}\n\n"))
}

fn format_sse_done_events(done: &UnifiedStreamDone) -> Bytes {
    let encoded = serde_json::to_string(done).expect("done JSON serialization cannot fail");
    Bytes::from(format!("event: done\ndata: {encoded}\n\ndata: [DONE]\n\n"))
}

fn format_sse_error_event(code: &'static str, message: &'static str) -> Bytes {
    let payload = json!({
        "error": {
            "code": code,
            "message": message,
        }
    });
    Bytes::from(format!("event: error\ndata: {payload}\n\n"))
}

async fn read_bounded_response(
    mut response: reqwest::Response,
    limit: usize,
) -> Result<Vec<u8>, ApiError> {
    if let Some(len) = response.content_length() {
        if len > limit as u64 {
            return Err(ApiError::UpstreamUnavailable);
        }
    }
    let mut out = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|_| ApiError::UpstreamUnavailable)?
    {
        if out.len().saturating_add(chunk.len()) > limit {
            return Err(ApiError::UpstreamUnavailable);
        }
        out.extend_from_slice(&chunk);
    }
    Ok(out)
}

pub(crate) fn is_json_content_type(headers: &HeaderMap) -> bool {
    let values: Vec<&HeaderValue> = headers.get_all(header::CONTENT_TYPE).iter().collect();
    if values.len() != 1 {
        return false;
    }
    let Some(raw) = values[0].to_str().ok() else {
        return false;
    };
    raw.split(';')
        .next()
        .is_some_and(|media| media.trim().eq_ignore_ascii_case("application/json"))
}

pub(crate) fn has_unified_chat_scope(scopes: &Value, provider_slug: &str) -> bool {
    let Some(items) = scopes.as_array() else {
        return false;
    };
    let expected = format!("chat:{provider_slug}");
    items.iter().any(|item| {
        item.as_str()
            .is_some_and(|s| s == "chat:completions" || s == "chat:all" || s == expected)
    })
}

pub(crate) fn normalize_upstream_error(status: u16, retry_after: Option<&str>) -> ApiError {
    match status {
        400 | 422 => ApiError::BadRequest,
        429 => {
            let secs = retry_after
                .and_then(|s| s.trim().parse::<u64>().ok())
                .map(|s| s.clamp(1, 300))
                .unwrap_or(1);
            ApiError::TooManyRequests {
                retry_after_secs: secs,
            }
        }
        504 => ApiError::UpstreamTimeout,
        _ => ApiError::UpstreamUnavailable,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_unified_chat_scopes_and_content_type() {
        assert!(has_unified_chat_scope(
            &json!(["chat:completions"]),
            "openrouter"
        ));
        assert!(has_unified_chat_scope(&json!(["chat:all"]), "gemini"));
        assert!(has_unified_chat_scope(&json!(["chat:sarvam"]), "sarvam"));
        assert!(!has_unified_chat_scope(
            &json!(["proxy:openrouter"]),
            "openrouter"
        ));

        let mut json_headers = HeaderMap::new();
        json_headers.insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("application/json; charset=utf-8"),
        );
        assert!(is_json_content_type(&json_headers));

        let mut bad_headers = HeaderMap::new();
        bad_headers.insert(header::CONTENT_TYPE, HeaderValue::from_static("text/plain"));
        assert!(!is_json_content_type(&bad_headers));
    }

    #[test]
    fn normalizes_upstream_errors_and_formats_sse_frames() {
        match normalize_upstream_error(429, Some("7")) {
            ApiError::TooManyRequests { retry_after_secs } => assert_eq!(retry_after_secs, 7),
            other => panic!("unexpected: {other:?}"),
        }
        match normalize_upstream_error(429, Some("9999")) {
            ApiError::TooManyRequests { retry_after_secs } => assert_eq!(retry_after_secs, 300),
            other => panic!("unexpected: {other:?}"),
        }
        assert!(matches!(
            normalize_upstream_error(400, None),
            ApiError::BadRequest
        ));
        assert!(matches!(
            normalize_upstream_error(504, None),
            ApiError::UpstreamTimeout
        ));
        assert!(matches!(
            normalize_upstream_error(500, None),
            ApiError::UpstreamUnavailable
        ));

        let delta = format_sse_delta_event(&UnifiedStreamDelta {
            id: "id-1".to_owned(),
            provider: "openrouter".to_owned(),
            model: "gpt-4o".to_owned(),
            delta: AssistantDelta {
                role: Some("assistant"),
                content: "hi".to_owned(),
            },
            finish_reason: None,
            usage: None,
        });
        let delta_str = std::str::from_utf8(&delta).unwrap();
        assert!(delta_str.starts_with("event: delta\ndata: "));
        assert!(delta_str.ends_with("\n\n"));

        let done = format_sse_done_events(&UnifiedStreamDone {
            id: "id-1".to_owned(),
            provider: "openrouter".to_owned(),
            model: "gpt-4o".to_owned(),
            finish_reason: FinishReason::Stop,
            usage: Some(NormalizedUsage {
                prompt_tokens: 2,
                completion_tokens: 1,
                total_tokens: 3,
                exact: true,
            }),
        });
        let done_str = std::str::from_utf8(&done).unwrap();
        assert!(done_str.contains("event: done\ndata: "));
        assert!(done_str.ends_with("data: [DONE]\n\n"));
    }
}
