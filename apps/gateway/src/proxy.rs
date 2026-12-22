use crate::{
    analytics::{
        GatewayRequestLogEntry, extract_wati_send_tracking, extract_wati_template_name,
        inspect_wati_response, normalize_route_path, spawn_record_request_log,
    },
    config::GatewayConfig,
    database::Database,
    dragonfly::DragonflyClient,
    policy::{
        BudgetOutcome, BudgetReservationHandle, enforce_dragonfly_limits, evaluate_access_policy,
        extract_transparent_model, load_applicable_usage_policies, reconcile_budgets,
        reserve_budgets,
    },
    wati_media::{WatiTemplateCache, verify_wati_media_urls},
};
use apiman_shared::{
    crypto::{CredentialAad, hash_api_key, hash_app_password},
    http::{ApiError, RequestIds},
    ssrf::{join_upstream_url, resolve_and_check_ssrf, validate_base_url},
};
use axum::{
    Extension,
    body::{Body, to_bytes},
    extract::{Path, State},
    http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode, Uri, header},
    response::{IntoResponse, Response},
};
use bytes::Bytes;
use futures_core::Stream;
use reqwest::redirect::Policy;
use serde_json::Value;
use sqlx::FromRow;
use std::{
    collections::HashMap,
    net::IpAddr,
    pin::Pin,
    sync::{Arc, Mutex},
    task::{Context, Poll},
    time::{Duration, Instant},
};
use time::OffsetDateTime;
use tokio::sync::{OwnedSemaphorePermit, Semaphore, mpsc};
use tokio::time::timeout;
use uuid::Uuid;
use zeroize::Zeroizing;

pub(crate) const DB_QUERY_TIMEOUT: Duration = Duration::from_secs(3);
pub(crate) const STREAM_CHANNEL_CAPACITY: usize = 8;
const MAX_FORWARDED_HEADER_BYTES: usize = 4096;
const PROXY_ALLOWED_METHODS_HEADER: &str = "GET, HEAD, POST, PUT, PATCH, DELETE, OPTIONS";
const UPSTREAM_DNS_CACHE_TTL: Duration = Duration::from_secs(60);
const UPSTREAM_POOL_IDLE_TIMEOUT: Duration = Duration::from_secs(90);
const UPSTREAM_POOL_MAX_IDLE_PER_HOST: usize = 32;
const UPSTREAM_TCP_KEEPALIVE: Duration = Duration::from_secs(30);
const UPSTREAM_CLIENT_CACHE_MAX_ENTRIES: usize = 64;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct UpstreamClientKey {
    scheme: String,
    host: String,
    port: u16,
    allow_loopback: bool,
}

struct CachedUpstreamClient {
    client: reqwest::Client,
    expires_at: Instant,
}

/// Reuses SSRF-verified, DNS-pinned `reqwest::Client` instances per upstream
/// origin so warm calls keep TCP/TLS connections alive instead of paying a
/// fresh DNS lookup + handshake on every request.
#[derive(Clone, Default)]
pub struct UpstreamClientPool {
    entries: Arc<Mutex<HashMap<UpstreamClientKey, CachedUpstreamClient>>>,
}

impl UpstreamClientPool {
    fn get_fresh(&self, key: &UpstreamClientKey, now: Instant) -> Option<reqwest::Client> {
        let guard = self
            .entries
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard
            .get(key)
            .filter(|entry| now < entry.expires_at)
            .map(|entry| entry.client.clone())
    }

    fn insert(&self, key: UpstreamClientKey, client: reqwest::Client, now: Instant) {
        let mut guard = self
            .entries
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if guard.len() >= UPSTREAM_CLIENT_CACHE_MAX_ENTRIES {
            guard.retain(|_, entry| now < entry.expires_at);
            if guard.len() >= UPSTREAM_CLIENT_CACHE_MAX_ENTRIES {
                guard.clear();
            }
        }
        guard.insert(
            key,
            CachedUpstreamClient {
                client,
                expires_at: now + UPSTREAM_DNS_CACHE_TTL,
            },
        );
    }
}

#[derive(Clone)]
pub struct GatewayState {
    pub environment: String,
    pub db: Database,
    pub config: Arc<GatewayConfig>,
    pub limiter: Arc<ConcurrencyLimiter>,
    pub dragonfly: Option<Arc<DragonflyClient>>,
    pub upstream_clients: UpstreamClientPool,
    pub(crate) wati_template_cache: WatiTemplateCache,
}

pub struct ConcurrencyLimiter {
    global: Arc<Semaphore>,
    per_org_limit: usize,
    per_org: Mutex<HashMap<Uuid, Arc<Semaphore>>>,
}

impl ConcurrencyLimiter {
    pub fn new(global_limit: usize, per_org_limit: usize) -> Self {
        Self {
            global: Arc::new(Semaphore::new(global_limit)),
            per_org_limit,
            per_org: Mutex::new(HashMap::new()),
        }
    }

    pub async fn drain(&self, capacity: usize) {
        let _permits = self.global.acquire_many(capacity as u32).await;
    }

    pub fn try_acquire(
        &self,
        organization_id: Uuid,
    ) -> Option<(OwnedSemaphorePermit, OwnedSemaphorePermit)> {
        let global_permit = Arc::clone(&self.global).try_acquire_owned().ok()?;

        let org_sem = {
            let mut guard = self
                .per_org
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if guard.len() > 64 {
                let limit = self.per_org_limit;
                guard
                    .retain(|_, sem| Arc::strong_count(sem) > 1 || sem.available_permits() < limit);
            }
            guard
                .entry(organization_id)
                .or_insert_with(|| Arc::new(Semaphore::new(self.per_org_limit)))
                .clone()
        };

        let org_permit = org_sem.try_acquire_owned().ok()?;
        Some((global_permit, org_permit))
    }
}

pub(crate) struct ReceiverBodyStream {
    pub(crate) rx: mpsc::Receiver<Result<Bytes, std::io::Error>>,
}

impl Stream for ReceiverBodyStream {
    type Item = Result<Bytes, std::io::Error>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        self.rx.poll_recv(cx)
    }
}

#[derive(FromRow)]
pub(crate) struct ApiKeyContextRow {
    pub(crate) key_id: Uuid,
    pub(crate) application_id: Uuid,
    pub(crate) application_slug: String,
    pub(crate) environment_id: Uuid,
    pub(crate) key_status: String,
    pub(crate) expires_at: Option<OffsetDateTime>,
    pub(crate) scopes: Value,
    pub(crate) organization_id: Uuid,
    pub(crate) app_status: String,
    pub(crate) env_status: String,
    pub(crate) org_status: String,
}

#[derive(FromRow)]
pub(crate) struct AssignedConnectionRow {
    pub(crate) assignment_status: String,
    pub(crate) connection_id: Uuid,
    pub(crate) provider_id: Uuid,
    pub(crate) connection_status: String,
    pub(crate) base_url: Option<String>,
    pub(crate) credential_ciphertext: Vec<u8>,
    pub(crate) encryption_key_version: String,
    pub(crate) provider_status: String,
    pub(crate) adapter_key: String,
    pub(crate) auth_scheme: String,
    pub(crate) default_base_url: Option<String>,
    pub(crate) capabilities: Value,
}

#[derive(FromRow)]
struct TransparentRouteRow {
    status: String,
    allowed_methods: Vec<String>,
}

pub async fn transparent_proxy_root(
    State(state): State<GatewayState>,
    Extension(ids): Extension<RequestIds>,
    Path(provider): Path<String>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: Body,
) -> Response {
    handle_transparent_proxy(
        state,
        ids,
        provider,
        None,
        String::new(),
        method,
        uri,
        headers,
        body,
    )
    .await
}

pub async fn transparent_proxy_path(
    State(state): State<GatewayState>,
    Extension(ids): Extension<RequestIds>,
    Path((provider, path)): Path<(String, String)>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: Body,
) -> Response {
    handle_transparent_proxy(state, ids, provider, None, path, method, uri, headers, body).await
}

pub async fn transparent_proxy_app_root(
    State(state): State<GatewayState>,
    Extension(ids): Extension<RequestIds>,
    Path((provider, app_slug)): Path<(String, String)>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: Body,
) -> Response {
    if matches!(provider.as_str(), "api" | "health") || !is_valid_provider_slug(&app_slug) {
        return ApiError::NotFound.response(ids);
    }
    handle_transparent_proxy(
        state,
        ids,
        provider,
        Some(app_slug),
        String::new(),
        method,
        uri,
        headers,
        body,
    )
    .await
}

fn strip_app_proxy_prefix(provider: &str, path: String) -> String {
    // Displayed app gateway URLs use `/{provider}/{app}/api/...`; strip the `/api/`
    // prefix for non-WATI providers whose upstream APIs do not begin with `/api/`.
    if provider != "wati" {
        if let Some(rest) = path.strip_prefix("api/") {
            return rest.to_owned();
        }
        if path == "api" {
            return String::new();
        }
    }
    path
}

pub async fn transparent_proxy_app_path(
    State(state): State<GatewayState>,
    Extension(ids): Extension<RequestIds>,
    Path((provider, app_slug, path)): Path<(String, String, String)>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: Body,
) -> Response {
    if matches!(provider.as_str(), "api" | "health") || !is_valid_provider_slug(&app_slug) {
        return ApiError::NotFound.response(ids);
    }
    let upstream_path = strip_app_proxy_prefix(&provider, path);
    handle_transparent_proxy(
        state,
        ids,
        provider,
        Some(app_slug),
        upstream_path,
        method,
        uri,
        headers,
        body,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
async fn handle_transparent_proxy(
    state: GatewayState,
    ids: RequestIds,
    provider: String,
    app_slug: Option<String>,
    suffix_path: String,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: Body,
) -> Response {
    let call_started = Instant::now();
    if !is_supported_proxy_method(&method) {
        return method_not_allowed_with_allow(ids, PROXY_ALLOWED_METHODS_HEADER);
    }
    if !is_valid_provider_slug(&provider) {
        return ApiError::NotFound.response(ids);
    }

    let key_ctx = if let Some(ref target_app) = app_slug {
        match authenticate_app_scoped_credential(&state, ids, &headers, target_app).await {
            Ok(ctx) => ctx,
            Err(response) => return response,
        }
    } else {
        match authenticate_api_key(&state, ids, &headers).await {
            Ok(ctx) => ctx,
            Err(response) => return response,
        }
    };
    let operation = if provider == "wati" {
        apiman_shared::wati::find(method.as_str(), &suffix_path)
    } else {
        None
    };
    // Keep phone numbers, message IDs and other path parameters out of analytics.
    let route_path = if provider == "wati" {
        operation.map_or("/other", |op| op.path).to_owned()
    } else {
        normalize_route_path(&suffix_path)
    };
    let initial_template = if provider == "wati" {
        extract_wati_template_name(&uri, b"")
    } else {
        None
    };

    if !has_proxy_scope(&key_ctx.scopes, &provider) {
        emit_api_error_log(
            &state,
            ids,
            &key_ctx,
            None,
            &provider,
            &method,
            &route_path,
            initial_template,
            &ApiError::ScopeDenied,
            call_started,
        );
        return ApiError::ScopeDenied.response(ids);
    }

    match check_content_length(&headers, state.config.max_request_body_bytes) {
        Ok(()) => {}
        Err(err) => {
            emit_api_error_log(
                &state,
                ids,
                &key_ctx,
                None,
                &provider,
                &method,
                &route_path,
                initial_template,
                &err,
                call_started,
            );
            return err.response(ids);
        }
    }

    let Some((global_permit, org_permit)) = state.limiter.try_acquire(key_ctx.organization_id)
    else {
        let err = ApiError::ConcurrencyLimited {
            retry_after_secs: 1,
        };
        emit_api_error_log(
            &state,
            ids,
            &key_ctx,
            None,
            &provider,
            &method,
            &route_path,
            initial_template,
            &err,
            call_started,
        );
        return err.response(ids);
    };

    let requested_connection_id = match extract_connection_id(&headers) {
        Ok(id) => id,
        Err(err) => {
            emit_api_error_log(
                &state,
                ids,
                &key_ctx,
                None,
                &provider,
                &method,
                &route_path,
                initial_template,
                &err,
                call_started,
            );
            return err.response(ids);
        }
    };

    let selected = match resolve_provider_connection(
        &state,
        ids,
        &key_ctx,
        &provider,
        requested_connection_id,
    )
    .await
    {
        Ok(conn) => conn,
        Err(response) => {
            emit_status_error_log(
                &state,
                ids,
                &key_ctx,
                None,
                &provider,
                &method,
                &route_path,
                initial_template,
                response.status(),
                "CONNECTION_RESOLUTION_FAILED",
                "Failed to resolve provider connection",
                call_started,
            );
            return response;
        }
    };

    if !capability_enabled(&selected.capabilities, "transparent_proxy") {
        emit_api_error_log(
            &state,
            ids,
            &key_ctx,
            Some(selected.connection_id),
            &provider,
            &method,
            &route_path,
            initial_template,
            &ApiError::UnsupportedCapability,
            call_started,
        );
        return ApiError::UnsupportedCapability.response(ids);
    }
    if requests_sse(&headers) && !capability_enabled(&selected.capabilities, "streaming") {
        emit_api_error_log(
            &state,
            ids,
            &key_ctx,
            Some(selected.connection_id),
            &provider,
            &method,
            &route_path,
            initial_template,
            &ApiError::UnsupportedCapability,
            call_started,
        );
        return ApiError::UnsupportedCapability.response(ids);
    }

    if let Err(response) = check_gateway_routes(
        &state,
        ids,
        key_ctx.organization_id,
        selected.connection_id,
        "transparent",
        &method,
    )
    .await
    {
        emit_status_error_log(
            &state,
            ids,
            &key_ctx,
            Some(selected.connection_id),
            &provider,
            &method,
            &route_path,
            initial_template,
            response.status(),
            "GATEWAY_ROUTE_DENIED",
            "Gateway route check failed",
            call_started,
        );
        return response;
    }

    let Some(raw_base) = selected
        .base_url
        .as_deref()
        .or(selected.default_base_url.as_deref())
    else {
        emit_api_error_log(
            &state,
            ids,
            &key_ctx,
            Some(selected.connection_id),
            &provider,
            &method,
            &route_path,
            initial_template,
            &ApiError::ProviderDisabled,
            call_started,
        );
        return ApiError::ProviderDisabled.response(ids);
    };
    let allow_loopback = state.config.allow_loopback_upstreams;
    let Ok(conn_base_url) = validate_base_url(raw_base, allow_loopback) else {
        emit_api_error_log(
            &state,
            ids,
            &key_ctx,
            Some(selected.connection_id),
            &provider,
            &method,
            &route_path,
            initial_template,
            &ApiError::ProviderDisabled,
            call_started,
        );
        return ApiError::ProviderDisabled.response(ids);
    };
    let base_url = if provider == "wati" {
        // Axum already decoded the path once. Reject ambiguous double encodings.
        if suffix_path.contains('%') {
            emit_api_error_log(
                &state,
                ids,
                &key_ctx,
                Some(selected.connection_id),
                &provider,
                &method,
                &route_path,
                initial_template,
                &ApiError::BadRequest,
                call_started,
            );
            return ApiError::BadRequest.response(ids);
        }
        apiman_shared::wati::base_for(conn_base_url.clone(), &suffix_path)
    } else {
        conn_base_url.clone()
    };
    // Upstream credential administration is never an application operation.
    if provider == "wati"
        && suffix_path
            .trim_matches('/')
            .split('/')
            .any(|p| p.eq_ignore_ascii_case("rotateToken"))
    {
        emit_api_error_log(
            &state,
            ids,
            &key_ctx,
            Some(selected.connection_id),
            &provider,
            &method,
            &route_path,
            initial_template,
            &ApiError::RouteDenied,
            call_started,
        );
        return ApiError::RouteDenied.response(ids);
    }
    let Ok(upstream_url) = join_upstream_url(&base_url, &suffix_path, uri.query()) else {
        emit_api_error_log(
            &state,
            ids,
            &key_ctx,
            Some(selected.connection_id),
            &provider,
            &method,
            &route_path,
            initial_template,
            &ApiError::BadRequest,
            call_started,
        );
        return ApiError::BadRequest.response(ids);
    };

    let body_bytes = match to_bytes(body, state.config.max_request_body_bytes).await {
        Ok(bytes) => bytes,
        Err(_) => {
            emit_api_error_log(
                &state,
                ids,
                &key_ctx,
                Some(selected.connection_id),
                &provider,
                &method,
                &route_path,
                initial_template,
                &ApiError::PayloadTooLarge,
                call_started,
            );
            return ApiError::PayloadTooLarge.response(ids);
        }
    };
    let template_name = if provider == "wati" {
        extract_wati_template_name(&uri, &body_bytes)
    } else {
        None
    };

    let transparent_model = extract_transparent_model(&body_bytes);
    if let Err(err) = evaluate_access_policy(
        state.db.pool(),
        key_ctx.organization_id,
        key_ctx.application_id,
        selected.connection_id,
        "transparent",
        &method,
        &suffix_path,
        transparent_model.as_deref(),
    )
    .await
    {
        emit_api_error_log(
            &state,
            ids,
            &key_ctx,
            Some(selected.connection_id),
            &provider,
            &method,
            &route_path,
            template_name,
            &err,
            call_started,
        );
        return err.response(ids);
    }

    let mut documents = Vec::new();
    if provider == "wati" {
        match verify_wati_media_urls(
            &state,
            ids,
            &key_ctx,
            &selected,
            &conn_base_url,
            allow_loopback,
            &method,
            operation.map(|op| op.id),
            &route_path,
            &uri,
            headers
                .get(header::CONTENT_TYPE)
                .and_then(|v| v.to_str().ok()),
            &body_bytes,
            template_name.as_deref(),
        )
        .await
        {
            Ok(urls) => {
                if crate::archive::enabled(key_ctx.organization_id)
                    && crate::analytics::is_wati_send_route(&route_path)
                {
                    documents = crate::archive::prepare(
                        &uri,
                        &suffix_path,
                        headers
                            .get(header::CONTENT_TYPE)
                            .and_then(|v| v.to_str().ok()),
                        &body_bytes,
                        urls,
                    );
                }
            }
            Err(failure) => {
                let (status, code) = failure.error.status_and_code();
                emit_status_error_log(
                    &state,
                    ids,
                    &key_ctx,
                    Some(selected.connection_id),
                    &provider,
                    &method,
                    &route_path,
                    template_name,
                    status,
                    code,
                    &failure.log_reason,
                    call_started,
                );
                return failure.error.response(ids);
            }
        }
    }

    let usage_policies = match load_applicable_usage_policies(
        state.db.pool(),
        key_ctx.organization_id,
        key_ctx.key_id,
        key_ctx.application_id,
        selected.connection_id,
        operation.map(|op| op.id),
    )
    .await
    {
        Ok(list) => list,
        Err(err) => {
            emit_api_error_log(
                &state,
                ids,
                &key_ctx,
                Some(selected.connection_id),
                &provider,
                &method,
                &route_path,
                template_name,
                &err,
                call_started,
            );
            return err.response(ids);
        }
    };

    if let Err(err) = enforce_dragonfly_limits(
        state.dragonfly.as_deref(),
        &usage_policies,
        OffsetDateTime::now_utc(),
    )
    .await
    {
        emit_api_error_log(
            &state,
            ids,
            &key_ctx,
            Some(selected.connection_id),
            &provider,
            &method,
            &route_path,
            template_name,
            &err,
            call_started,
        );
        return err.response(ids);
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
        None,
    )
    .await
    {
        Ok(handles) => handles,
        Err(err) => {
            emit_api_error_log(
                &state,
                ids,
                &key_ctx,
                Some(selected.connection_id),
                &provider,
                &method,
                &route_path,
                template_name,
                &err,
                call_started,
            );
            return err.response(ids);
        }
    };

    let client = match build_pinned_client(&state, ids, &upstream_url, allow_loopback).await {
        Ok(client) => client,
        Err(response) => {
            reconcile_budgets(state.db.pool(), &reservations, BudgetOutcome::Released).await;
            emit_status_error_log(
                &state,
                ids,
                &key_ctx,
                Some(selected.connection_id),
                &provider,
                &method,
                &route_path,
                template_name,
                response.status(),
                "UPSTREAM_BLOCKED",
                "Upstream SSRF check or client creation failed",
                call_started,
            );
            return response;
        }
    };

    let secret = match decrypt_connection_secret(&state, ids, &key_ctx, &selected).await {
        Ok(secret) => secret,
        Err(response) => {
            reconcile_budgets(state.db.pool(), &reservations, BudgetOutcome::Released).await;
            emit_status_error_log(
                &state,
                ids,
                &key_ctx,
                Some(selected.connection_id),
                &provider,
                &method,
                &route_path,
                template_name,
                response.status(),
                "CREDENTIAL_DECRYPTION_FAILED",
                "Failed to decrypt provider connection credential",
                call_started,
            );
            return response;
        }
    };

    let Ok(req_method) = reqwest::Method::from_bytes(method.as_str().as_bytes()) else {
        drop(secret);
        reconcile_budgets(state.db.pool(), &reservations, BudgetOutcome::Released).await;
        emit_api_error_log(
            &state,
            ids,
            &key_ctx,
            Some(selected.connection_id),
            &provider,
            &method,
            &route_path,
            template_name,
            &ApiError::MethodNotAllowed,
            call_started,
        );
        return ApiError::MethodNotAllowed.response(ids);
    };

    let mut req_builder = client.request(req_method, upstream_url);
    for (name, value) in &headers {
        if !is_safe_request_header(name.as_str()) {
            continue;
        }
        if !is_valid_header_bytes(value.as_bytes()) {
            continue;
        }
        if let (Ok(req_name), Ok(req_value)) = (
            reqwest::header::HeaderName::from_bytes(name.as_str().as_bytes()),
            reqwest::header::HeaderValue::from_bytes(value.as_bytes()),
        ) {
            req_builder = req_builder.header(req_name, req_value);
        }
    }

    req_builder = match apply_provider_auth(req_builder, &selected.auth_scheme, secret.as_str()) {
        Ok(builder) => builder,
        Err(err) => {
            drop(secret);
            reconcile_budgets(state.db.pool(), &reservations, BudgetOutcome::Released).await;
            emit_api_error_log(
                &state,
                ids,
                &key_ctx,
                Some(selected.connection_id),
                &provider,
                &method,
                &route_path,
                template_name,
                &err,
                call_started,
            );
            return err.response(ids);
        }
    };
    drop(secret);

    let mut exchange = crate::analytics::capture(
        &body_bytes,
        (provider == "wati").then_some((&uri, &suffix_path)),
    );
    if provider == "wati" {
        if let Some(record) = exchange.as_mut() {
            if let Some(name) = template_name.as_deref() {
                if let Some(body) = state
                    .wati_template_cache
                    .template_body(selected.connection_id, name)
                    .await
                {
                    record["request"]["templateBody"] = body;
                }
            }
            if let Some(file) = crate::analytics::upload_metadata(
                headers
                    .get(header::CONTENT_TYPE)
                    .and_then(|v| v.to_str().ok()),
                &body_bytes,
            ) {
                record["request"]["attachment"] = file;
            }
        }
    }
    if !body_bytes.is_empty() {
        req_builder = req_builder.body(body_bytes);
    }

    let started = Instant::now();
    let upstream_response =
        match timeout(state.config.upstream_header_timeout, req_builder.send()).await {
            Ok(Ok(resp)) => resp,
            Ok(Err(_)) => {
                reconcile_budgets(state.db.pool(), &reservations, BudgetOutcome::Released).await;
                emit_api_error_log(
                    &state,
                    ids,
                    &key_ctx,
                    Some(selected.connection_id),
                    &provider,
                    &method,
                    &route_path,
                    template_name,
                    &ApiError::UpstreamUnavailable,
                    call_started,
                );
                return ApiError::UpstreamUnavailable.response(ids);
            }
            Err(_) => {
                reconcile_budgets(
                    state.db.pool(),
                    &reservations,
                    BudgetOutcome::SettledEstimated,
                )
                .await;
                emit_api_error_log(
                    &state,
                    ids,
                    &key_ctx,
                    Some(selected.connection_id),
                    &provider,
                    &method,
                    &route_path,
                    template_name,
                    &ApiError::UpstreamTimeout,
                    call_started,
                );
                return ApiError::UpstreamTimeout.response(ids);
            }
        };
    let header_latency_ms = started.elapsed().as_secs_f64() * 1000.0;

    spawn_touch_api_key_last_used(state.db.pool().clone(), key_ctx.key_id);

    let upstream_status = upstream_response.status().as_u16();
    let upstream_content_type = upstream_response
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);
    let status = StatusCode::from_u16(upstream_status).unwrap_or(StatusCode::BAD_GATEWAY);

    tracing::info!(
        service = "gateway",
        request_id = %ids.request_id,
        correlation_id = %ids.correlation_id,
        organization_id = %key_ctx.organization_id,
        application_id = %key_ctx.application_id,
        environment_id = %key_ctx.environment_id,
        key_id = %key_ctx.key_id,
        provider_slug = %provider,
        connection_id = %selected.connection_id,
        upstream_status,
        header_latency_ms,
        "transparent_proxy_response"
    );

    let mut response_headers = HeaderMap::new();
    copy_safe_response_headers(upstream_response.headers(), &mut response_headers);

    let (tx, rx) = mpsc::channel::<Result<Bytes, std::io::Error>>(STREAM_CHANNEL_CAPACITY);
    let stream_idle_timeout = state.config.stream_idle_timeout;
    let max_stream_duration = state.config.max_stream_duration;
    let pool_for_budget = state.db.pool().clone();
    let analytics_ctx = StreamAnalyticsContext {
        documents,
        exchange,
        organization_id: key_ctx.organization_id,
        application_id: key_ctx.application_id,
        application_slug: key_ctx.application_slug,
        environment_id: key_ctx.environment_id,
        api_key_id: key_ctx.key_id,
        provider_connection_id: selected.connection_id,
        request_id: ids.request_id,
        correlation_id: ids.correlation_id,
        provider_slug: provider,
        method: method.to_string(),
        route_path,
        template_name,
        http_status: status.as_u16(),
        upstream_status,
        content_type: upstream_content_type,
        call_started,
    };
    tokio::spawn(async move {
        pump_upstream_body(
            upstream_response,
            tx,
            global_permit,
            org_permit,
            stream_idle_timeout,
            max_stream_duration,
            pool_for_budget,
            reservations,
            analytics_ctx,
        )
        .await;
    });

    let body = Body::from_stream(ReceiverBodyStream { rx });
    let mut response = (status, body).into_response();
    *response.headers_mut() = response_headers;
    response
}

struct StreamAnalyticsContext {
    documents: Vec<crate::archive::Input>,
    exchange: Option<serde_json::Value>,
    organization_id: Uuid,
    application_id: Uuid,
    application_slug: String,
    environment_id: Uuid,
    api_key_id: Uuid,
    provider_connection_id: Uuid,
    request_id: Uuid,
    correlation_id: Uuid,
    provider_slug: String,
    method: String,
    route_path: String,
    template_name: Option<String>,
    http_status: u16,
    upstream_status: u16,
    content_type: Option<String>,
    call_started: Instant,
}

#[allow(clippy::too_many_arguments)]
fn emit_api_error_log(
    state: &GatewayState,
    ids: RequestIds,
    key_ctx: &ApiKeyContextRow,
    provider_connection_id: Option<Uuid>,
    provider: &str,
    method: &Method,
    route_path: &str,
    template_name: Option<String>,
    err: &ApiError,
    call_started: Instant,
) {
    let (status, code) = err.status_and_code();
    emit_status_error_log(
        state,
        ids,
        key_ctx,
        provider_connection_id,
        provider,
        method,
        route_path,
        template_name,
        status,
        code,
        code,
        call_started,
    );
}

#[allow(clippy::too_many_arguments)]
fn emit_status_error_log(
    state: &GatewayState,
    ids: RequestIds,
    key_ctx: &ApiKeyContextRow,
    provider_connection_id: Option<Uuid>,
    provider: &str,
    method: &Method,
    route_path: &str,
    template_name: Option<String>,
    status: StatusCode,
    error_code: &str,
    failure_reason: &str,
    call_started: Instant,
) {
    spawn_record_request_log(
        state.db.pool().clone(),
        GatewayRequestLogEntry {
            organization_id: key_ctx.organization_id,
            application_id: key_ctx.application_id,
            environment_id: Some(key_ctx.environment_id),
            api_key_id: Some(key_ctx.key_id),
            provider_connection_id,
            request_id: ids.request_id,
            correlation_id: ids.correlation_id,
            provider_slug: provider.to_owned(),
            application_slug: key_ctx.application_slug.clone(),
            mode: "transparent",
            method: method.to_string(),
            route_path: route_path.to_owned(),
            template_name,
            http_status: status.as_u16(),
            upstream_status: None,
            success: false,
            error_code: Some(error_code.to_owned()),
            failure_reason: Some(failure_reason.to_owned()),
            latency_ms: i32::try_from(call_started.elapsed().as_millis()).unwrap_or(i32::MAX),
            documents: vec![],
            exchange: None,
            wati_tracking: None,
        },
    );
}

#[allow(clippy::too_many_arguments)]
async fn pump_upstream_body(
    mut upstream_response: reqwest::Response,
    tx: mpsc::Sender<Result<Bytes, std::io::Error>>,
    _global_permit: OwnedSemaphorePermit,
    _org_permit: OwnedSemaphorePermit,
    stream_idle_timeout: Duration,
    max_stream_duration: Duration,
    pool: sqlx::PgPool,
    reservations: Vec<BudgetReservationHandle>,
    analytics_ctx: StreamAnalyticsContext,
) {
    const MAX_WATI_INSPECT_BYTES: usize = 32 * 1024;
    let is_sse = analytics_ctx
        .content_type
        .as_deref()
        .is_some_and(|ct| ct.to_ascii_lowercase().contains("text/event-stream"));
    let inspect_body = analytics_ctx.provider_slug == "wati" && !is_sse;
    let mut preview: Vec<u8> = if inspect_body {
        Vec::with_capacity(1024)
    } else {
        Vec::new()
    };
    let mut stream_err: Option<(&'static str, &'static str)> = None;

    let deadline = tokio::time::Instant::now() + max_stream_duration;
    loop {
        let now = tokio::time::Instant::now();
        if now >= deadline {
            stream_err = Some(("UPSTREAM_TIMEOUT", "Max stream duration exceeded"));
            let _ = tx.try_send(Err(std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                "max stream duration exceeded",
            )));
            break;
        }
        let step_timeout = stream_idle_timeout.min(deadline - now);
        match timeout(step_timeout, upstream_response.chunk()).await {
            Ok(Ok(Some(chunk))) => {
                if chunk.is_empty() {
                    continue;
                }
                if (inspect_body || analytics_ctx.exchange.is_some())
                    && preview.len() <= MAX_WATI_INSPECT_BYTES
                {
                    let take = (MAX_WATI_INSPECT_BYTES + 1 - preview.len()).min(chunk.len());
                    preview.extend_from_slice(&chunk[..take]);
                }
                if tx.send(Ok(chunk)).await.is_err() {
                    stream_err = Some(("CLIENT_DISCONNECTED", "Client closed connection"));
                    break;
                }
            }
            Ok(Ok(None)) => break,
            Ok(Err(_)) => {
                stream_err = Some(("UPSTREAM_UNAVAILABLE", "Upstream stream error"));
                let _ = tx.try_send(Err(std::io::Error::other("upstream stream error")));
                break;
            }
            Err(_) => {
                stream_err = Some(("UPSTREAM_TIMEOUT", "Upstream stream timeout"));
                let _ = tx.try_send(Err(std::io::Error::new(
                    std::io::ErrorKind::TimedOut,
                    "upstream stream timeout",
                )));
                break;
            }
        }
    }
    reconcile_budgets(&pool, &reservations, BudgetOutcome::SettledEstimated).await;

    let (success, error_code, failure_reason) = if let Some((code, reason)) = stream_err {
        (false, Some(code.to_owned()), Some(reason.to_owned()))
    } else if inspect_body {
        inspect_wati_response(
            analytics_ctx.upstream_status,
            analytics_ctx.content_type.as_deref(),
            &preview,
        )
    } else if (200..300).contains(&analytics_ctx.upstream_status) {
        (true, None, None)
    } else {
        (
            false,
            Some(format!("UPSTREAM_HTTP_{}", analytics_ctx.upstream_status)),
            Some(format!("HTTP {}", analytics_ctx.upstream_status)),
        )
    };

    let wati_tracking = if inspect_body && success {
        extract_wati_send_tracking(
            &analytics_ctx.route_path,
            analytics_ctx.upstream_status,
            &preview,
        )
    } else {
        None
    };

    spawn_record_request_log(
        pool,
        GatewayRequestLogEntry {
            organization_id: analytics_ctx.organization_id,
            application_id: analytics_ctx.application_id,
            environment_id: Some(analytics_ctx.environment_id),
            api_key_id: Some(analytics_ctx.api_key_id),
            provider_connection_id: Some(analytics_ctx.provider_connection_id),
            request_id: analytics_ctx.request_id,
            correlation_id: analytics_ctx.correlation_id,
            provider_slug: analytics_ctx.provider_slug,
            application_slug: analytics_ctx.application_slug,
            mode: "transparent",
            method: analytics_ctx.method,
            route_path: analytics_ctx.route_path,
            template_name: analytics_ctx.template_name,
            http_status: analytics_ctx.http_status,
            upstream_status: Some(analytics_ctx.upstream_status),
            success,
            error_code,
            failure_reason,
            latency_ms: i32::try_from(analytics_ctx.call_started.elapsed().as_millis())
                .unwrap_or(i32::MAX),
            documents: analytics_ctx.documents,
            exchange: if is_sse {
                crate::analytics::stream_reply(
                    analytics_ctx.exchange,
                    &preview,
                    stream_err.is_none(),
                )
            } else {
                crate::analytics::with_reply(analytics_ctx.exchange, &preview)
            },
            wati_tracking,
        },
    );
}

pub(crate) async fn authenticate_api_key(
    state: &GatewayState,
    ids: RequestIds,
    headers: &HeaderMap,
) -> Result<ApiKeyContextRow, Response> {
    let raw_api_key = match extract_bearer_or_api_key(headers, true) {
        Ok(key) => key,
        Err(err) => return Err(err.response(ids)),
    };
    let key_hash = hash_api_key(raw_api_key.as_str(), &state.config.api_key_pepper);
    drop(raw_api_key);
    lookup_key_context_by_hashes(state, ids, &[key_hash]).await
}

async fn authenticate_app_scoped_credential(
    state: &GatewayState,
    ids: RequestIds,
    headers: &HeaderMap,
    app_slug: &str,
) -> Result<ApiKeyContextRow, Response> {
    let raw_token = match extract_bearer_or_api_key(headers, false) {
        Ok(tok) => tok,
        Err(err) => return Err(err.response(ids)),
    };
    if raw_token.starts_with("apm_") {
        let key_hash = hash_api_key(raw_token.as_str(), &state.config.api_key_pepper);
        drop(raw_token);
        let ctx = lookup_key_context_by_hashes(state, ids, &[key_hash]).await?;
        if ctx.application_slug != app_slug {
            return Err(ApiError::Forbidden.response(ids));
        }
        return Ok(ctx);
    }

    if raw_token.len() < 8 {
        return Err(ApiError::InvalidApiKey.response(ids));
    }

    let app_ids: Vec<Uuid> = match timeout(
        DB_QUERY_TIMEOUT,
        sqlx::query_scalar(
            "SELECT id FROM applications WHERE slug = $1 AND status = 'active' AND deleted_at IS NULL",
        )
            .bind(app_slug)
            .fetch_all(state.db.pool()),
    )
    .await
    {
        Ok(Ok(rows)) => rows,
        Ok(Err(_)) | Err(_) => return Err(ApiError::ServiceUnavailable.response(ids)),
    };
    if app_ids.is_empty() {
        return Err(ApiError::InvalidApiKey.response(ids));
    }

    let candidate_hashes: Vec<String> = app_ids
        .iter()
        .map(|app_id| hash_app_password(*app_id, raw_token.as_str(), &state.config.api_key_pepper))
        .collect();
    drop(raw_token);

    let ctx = lookup_key_context_by_hashes(state, ids, &candidate_hashes).await?;
    if ctx.application_slug != app_slug {
        return Err(ApiError::Forbidden.response(ids));
    }
    Ok(ctx)
}

async fn lookup_key_context_by_hashes(
    state: &GatewayState,
    ids: RequestIds,
    hashes: &[String],
) -> Result<ApiKeyContextRow, Response> {
    let mut key_rows: Vec<ApiKeyContextRow> = match timeout(
        DB_QUERY_TIMEOUT,
        sqlx::query_as::<_, ApiKeyContextRow>(
            "SELECT
                k.id AS key_id,
                k.application_id,
                a.slug AS application_slug,
                k.environment_id,
                k.status AS key_status,
                k.expires_at,
                k.scopes,
                a.organization_id,
                a.status AS app_status,
                e.status AS env_status,
                o.status AS org_status
             FROM api_keys AS k
             JOIN application_environments AS e
               ON e.id = k.environment_id AND e.application_id = k.application_id
             JOIN applications AS a
               ON a.id = k.application_id
             JOIN organizations AS o
               ON o.id = a.organization_id
             WHERE k.key_hash = ANY($1)
               AND a.deleted_at IS NULL
             LIMIT 2",
        )
        .bind(hashes)
        .fetch_all(state.db.pool()),
    )
    .await
    {
        Ok(Ok(row)) => row,
        Ok(Err(_)) | Err(_) => return Err(ApiError::ServiceUnavailable.response(ids)),
    };

    // App slugs are tenant-local. Never pick an arbitrary tenant on a password collision.
    if key_rows.len() != 1 {
        return Err(ApiError::InvalidApiKey.response(ids));
    }
    let Some(key_ctx) = key_rows.pop() else {
        return Err(ApiError::InvalidApiKey.response(ids));
    };
    if key_ctx.key_status != "active"
        || key_ctx
            .expires_at
            .is_some_and(|expires| expires <= OffsetDateTime::now_utc())
    {
        return Err(ApiError::KeyRevoked.response(ids));
    }
    if key_ctx.org_status != "active"
        || key_ctx.app_status != "active"
        || key_ctx.env_status != "active"
    {
        return Err(ApiError::Forbidden.response(ids));
    }
    Ok(key_ctx)
}

pub(crate) async fn resolve_provider_connection(
    state: &GatewayState,
    ids: RequestIds,
    key_ctx: &ApiKeyContextRow,
    provider: &str,
    requested_connection_id: Option<Uuid>,
) -> Result<AssignedConnectionRow, Response> {
    let assigned_rows: Vec<AssignedConnectionRow> = match timeout(
        DB_QUERY_TIMEOUT,
        sqlx::query_as::<_, AssignedConnectionRow>(
            "SELECT
                apc.status AS assignment_status,
                c.id AS connection_id,
                c.provider_id,
                c.status AS connection_status,
                c.base_url,
                c.credential_ciphertext,
                c.encryption_key_version,
                p.status AS provider_status,
                p.adapter_key,
                p.auth_scheme,
                p.default_base_url,
                p.capabilities
             FROM application_provider_connections AS apc
             JOIN provider_connections AS c
               ON c.organization_id = apc.organization_id
              AND c.id = apc.provider_connection_id
             JOIN providers AS p
               ON p.id = c.provider_id
             WHERE apc.organization_id = $1
               AND apc.application_id = $2
               AND p.slug = $3",
        )
        .bind(key_ctx.organization_id)
        .bind(key_ctx.application_id)
        .bind(provider)
        .fetch_all(state.db.pool()),
    )
    .await
    {
        Ok(Ok(rows)) => rows,
        Ok(Err(_)) | Err(_) => return Err(ApiError::ServiceUnavailable.response(ids)),
    };

    if assigned_rows.is_empty() && requested_connection_id.is_none() {
        let provider_exists: bool = match timeout(
            DB_QUERY_TIMEOUT,
            sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM providers WHERE slug = $1)")
                .bind(provider)
                .fetch_one(state.db.pool()),
        )
        .await
        {
            Ok(Ok(exists)) => exists,
            Ok(Err(_)) | Err(_) => return Err(ApiError::ServiceUnavailable.response(ids)),
        };
        if !provider_exists {
            return Err(ApiError::NotFound.response(ids));
        }
        return Err(ApiError::ProviderDisabled.response(ids));
    }

    select_assigned_connection(assigned_rows, requested_connection_id)
        .map_err(|err| err.response(ids))
}

pub(crate) async fn check_gateway_routes(
    state: &GatewayState,
    ids: RequestIds,
    organization_id: Uuid,
    connection_id: Uuid,
    route_mode: &str,
    method: &Method,
) -> Result<(), Response> {
    let routes: Vec<TransparentRouteRow> = match timeout(
        DB_QUERY_TIMEOUT,
        sqlx::query_as::<_, TransparentRouteRow>(
            "SELECT status, allowed_methods
             FROM gateway_routes
             WHERE organization_id = $1
               AND provider_connection_id = $2
               AND route_mode = $3",
        )
        .bind(organization_id)
        .bind(connection_id)
        .bind(route_mode)
        .fetch_all(state.db.pool()),
    )
    .await
    {
        Ok(Ok(rows)) => rows,
        Ok(Err(_)) | Err(_) => return Err(ApiError::ServiceUnavailable.response(ids)),
    };

    if !routes.is_empty() {
        let active_routes: Vec<&TransparentRouteRow> =
            routes.iter().filter(|r| r.status == "active").collect();
        if active_routes.is_empty() {
            return Err(ApiError::ProviderDisabled.response(ids));
        }
        let method_ok = active_routes.iter().any(|route| {
            route
                .allowed_methods
                .iter()
                .any(|allowed| allowed.eq_ignore_ascii_case(method.as_str()))
        });
        if !method_ok {
            return Err(ApiError::MethodNotAllowed.response(ids));
        }
    }
    Ok(())
}

pub(crate) async fn decrypt_connection_secret(
    state: &GatewayState,
    ids: RequestIds,
    key_ctx: &ApiKeyContextRow,
    conn: &AssignedConnectionRow,
) -> Result<Zeroizing<String>, Response> {
    let aad = CredentialAad {
        organization_id: key_ctx.organization_id,
        connection_id: conn.connection_id,
        provider_id: conn.provider_id,
        key_version: conn.encryption_key_version.clone(),
    };
    match state
        .config
        .vault
        .decrypt(&conn.credential_ciphertext, &aad)
    {
        Ok(bytes) => match String::from_utf8(bytes.to_vec()) {
            Ok(text) => Ok(Zeroizing::new(text)),
            Err(_) => {
                mark_connection_invalid(
                    state.db.pool(),
                    key_ctx.organization_id,
                    conn.connection_id,
                )
                .await;
                Err(ApiError::ServiceUnavailable.response(ids))
            }
        },
        Err(_) => {
            mark_connection_invalid(state.db.pool(), key_ctx.organization_id, conn.connection_id)
                .await;
            Err(ApiError::ServiceUnavailable.response(ids))
        }
    }
}

pub(crate) async fn build_pinned_client(
    state: &GatewayState,
    ids: RequestIds,
    upstream_url: &url::Url,
    allow_loopback: bool,
) -> Result<reqwest::Client, Response> {
    let Some(host) = upstream_url.host_str() else {
        return Err(ApiError::ProviderDisabled.response(ids));
    };
    let Some(port) = upstream_url.port_or_known_default() else {
        return Err(ApiError::ProviderDisabled.response(ids));
    };
    let normalized_host = host
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .unwrap_or(host)
        .to_ascii_lowercase();
    let cache_key = UpstreamClientKey {
        scheme: upstream_url.scheme().to_ascii_lowercase(),
        host: normalized_host.clone(),
        port,
        allow_loopback,
    };
    if let Some(cached) = state.upstream_clients.get_fresh(&cache_key, Instant::now()) {
        return Ok(cached);
    }

    let Ok(addrs) = resolve_and_check_ssrf(upstream_url, allow_loopback).await else {
        return Err(ApiError::ProviderDisabled.response(ids));
    };

    let mut client_builder = reqwest::Client::builder()
        .no_proxy()
        .redirect(Policy::none())
        .connect_timeout(state.config.connect_timeout)
        .pool_max_idle_per_host(UPSTREAM_POOL_MAX_IDLE_PER_HOST)
        .pool_idle_timeout(UPSTREAM_POOL_IDLE_TIMEOUT)
        .tcp_keepalive(UPSTREAM_TCP_KEEPALIVE)
        .tcp_nodelay(true);
    if normalized_host.parse::<IpAddr>().is_err() {
        client_builder = client_builder.resolve_to_addrs(&normalized_host, &addrs);
    }
    let client = client_builder
        .build()
        .map_err(|_| ApiError::UpstreamUnavailable.response(ids))?;
    state
        .upstream_clients
        .insert(cache_key, client.clone(), Instant::now());
    Ok(client)
}

pub(crate) fn apply_provider_auth(
    req_builder: reqwest::RequestBuilder,
    auth_scheme: &str,
    secret: &str,
) -> Result<reqwest::RequestBuilder, ApiError> {
    match auth_scheme {
        "bearer_header" => Ok(req_builder.bearer_auth(secret)),
        "gemini_api_key_header" => Ok(req_builder.header("x-goog-api-key", secret)),
        "sarvam_subscription_header" => Ok(req_builder.header("api-subscription-key", secret)),
        _ => Err(ApiError::UnsupportedCapability),
    }
}

pub(crate) fn spawn_touch_api_key_last_used(pool: sqlx::PgPool, key_id: Uuid) {
    tokio::spawn(async move {
        let _ = timeout(
            DB_QUERY_TIMEOUT,
            sqlx::query(
                "UPDATE api_keys
                 SET last_used_at = now()
                 WHERE id = $1
                   AND (last_used_at IS NULL OR last_used_at < now() - interval '60 seconds')",
            )
            .bind(key_id)
            .execute(&pool),
        )
        .await;
    });
}

async fn mark_connection_invalid(pool: &sqlx::PgPool, organization_id: Uuid, connection_id: Uuid) {
    let _ = timeout(
        DB_QUERY_TIMEOUT,
        sqlx::query(
            "UPDATE provider_connections
             SET status = 'invalid', updated_at = now()
             WHERE organization_id = $1 AND id = $2",
        )
        .bind(organization_id)
        .bind(connection_id)
        .execute(pool),
    )
    .await;
}

fn select_assigned_connection(
    rows: Vec<AssignedConnectionRow>,
    requested_connection_id: Option<Uuid>,
) -> Result<AssignedConnectionRow, ApiError> {
    if let Some(target_id) = requested_connection_id {
        let Some(row) = rows.into_iter().find(|r| r.connection_id == target_id) else {
            return Err(ApiError::ProviderDisabled);
        };
        if row.provider_status != "active"
            || row.assignment_status != "active"
            || row.connection_status != "active"
        {
            return Err(ApiError::ProviderDisabled);
        }
        return Ok(row);
    }

    let mut active: Vec<AssignedConnectionRow> = rows
        .into_iter()
        .filter(|r| {
            r.provider_status == "active"
                && r.assignment_status == "active"
                && r.connection_status == "active"
        })
        .collect();
    match active.len() {
        0 => Err(ApiError::ProviderDisabled),
        1 => Ok(active.pop().expect("len == 1")),
        _ => Err(ApiError::Conflict),
    }
}

fn method_not_allowed_with_allow(ids: RequestIds, allow: &'static str) -> Response {
    let mut response = ApiError::MethodNotAllowed.response(ids);
    response
        .headers_mut()
        .insert(header::ALLOW, HeaderValue::from_static(allow));
    response
}

fn is_supported_proxy_method(method: &Method) -> bool {
    matches!(
        *method,
        Method::GET
            | Method::HEAD
            | Method::POST
            | Method::PUT
            | Method::PATCH
            | Method::DELETE
            | Method::OPTIONS
    )
}

pub(crate) fn is_valid_provider_slug(slug: &str) -> bool {
    !slug.is_empty()
        && slug.len() <= 64
        && slug
            .bytes()
            .next()
            .is_some_and(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        && slug
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

#[cfg(test)]
pub(crate) fn extract_api_key(headers: &HeaderMap) -> Result<Zeroizing<String>, ApiError> {
    extract_bearer_or_api_key(headers, true)
}

fn extract_bearer_or_api_key(
    headers: &HeaderMap,
    require_apm_prefix: bool,
) -> Result<Zeroizing<String>, ApiError> {
    let auth_values: Vec<&HeaderValue> = headers.get_all(header::AUTHORIZATION).iter().collect();
    let api_key_values: Vec<&HeaderValue> = headers.get_all("x-api-key").iter().collect();

    if !auth_values.is_empty() && !api_key_values.is_empty() {
        return Err(ApiError::InvalidApiKey);
    }
    if auth_values.len() > 1 || api_key_values.len() > 1 {
        return Err(ApiError::InvalidApiKey);
    }

    let token = if let Some(auth) = auth_values.first() {
        let Ok(raw) = auth.to_str() else {
            return Err(ApiError::InvalidApiKey);
        };
        let Some((scheme, rest)) = raw.split_once(' ') else {
            return Err(ApiError::InvalidApiKey);
        };
        if !scheme.eq_ignore_ascii_case("bearer") {
            return Err(ApiError::InvalidApiKey);
        }
        rest.trim()
    } else if let Some(key_header) = api_key_values.first() {
        let Ok(raw) = key_header.to_str() else {
            return Err(ApiError::InvalidApiKey);
        };
        raw.trim()
    } else {
        return Err(ApiError::InvalidApiKey);
    };

    if token.is_empty()
        || token.len() > 256
        || (require_apm_prefix && !token.starts_with("apm_"))
        || token.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return Err(ApiError::InvalidApiKey);
    }

    Ok(Zeroizing::new(token.to_owned()))
}

pub(crate) fn extract_connection_id(headers: &HeaderMap) -> Result<Option<Uuid>, ApiError> {
    let values: Vec<&HeaderValue> = headers.get_all("x-apiman-connection-id").iter().collect();
    if values.is_empty() {
        return Ok(None);
    }
    if values.len() > 1 {
        return Err(ApiError::BadRequest);
    }
    let Some(raw) = values.first().and_then(|v| v.to_str().ok()) else {
        return Err(ApiError::BadRequest);
    };
    Uuid::parse_str(raw.trim())
        .map(Some)
        .map_err(|_| ApiError::BadRequest)
}

pub(crate) fn check_content_length(headers: &HeaderMap, max_bytes: usize) -> Result<(), ApiError> {
    let values: Vec<&HeaderValue> = headers.get_all(header::CONTENT_LENGTH).iter().collect();
    if values.is_empty() {
        return Ok(());
    }
    if values.len() > 1 {
        return Err(ApiError::BadRequest);
    }
    let Some(raw) = values.first().and_then(|v| v.to_str().ok()) else {
        return Err(ApiError::BadRequest);
    };
    let Ok(len) = raw.trim().parse::<usize>() else {
        return Err(ApiError::BadRequest);
    };
    if len > max_bytes {
        return Err(ApiError::PayloadTooLarge);
    }
    Ok(())
}

pub(crate) fn has_proxy_scope(scopes: &Value, provider_slug: &str) -> bool {
    let Some(items) = scopes.as_array() else {
        return false;
    };
    let expected = format!("proxy:{provider_slug}");
    items.iter().any(|item| {
        item.as_str()
            .is_some_and(|scope| scope == "proxy:all" || scope == expected)
    })
}

pub(crate) fn capability_enabled(capabilities: &Value, key: &str) -> bool {
    capabilities
        .get(key)
        .and_then(Value::as_bool)
        .unwrap_or(false)
}

fn requests_sse(headers: &HeaderMap) -> bool {
    headers.get_all(header::ACCEPT).iter().any(|val| {
        val.to_str()
            .is_ok_and(|s| s.to_ascii_lowercase().contains("text/event-stream"))
    })
}

pub(crate) fn is_safe_request_header(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "accept"
            | "accept-language"
            | "cache-control"
            | "content-type"
            | "idempotency-key"
            | "if-match"
            | "if-none-match"
            | "if-modified-since"
            | "openai-beta"
            | "http-referer"
            | "x-title"
            | "user-agent"
    )
}

fn is_valid_header_bytes(bytes: &[u8]) -> bool {
    !bytes.is_empty()
        && bytes.len() <= MAX_FORWARDED_HEADER_BYTES
        && bytes.iter().all(|&b| !matches!(b, b'\r' | b'\n' | 0x00))
}

pub(crate) fn copy_safe_response_headers(
    upstream: &reqwest::header::HeaderMap,
    out: &mut HeaderMap,
) {
    for (name, value) in upstream {
        let lower = name.as_str().to_ascii_lowercase();
        if lower == "x-request-id" {
            if let Ok(text) = value.to_str() {
                if !text.is_empty()
                    && text.len() <= 128
                    && text.bytes().all(|b| (0x20..=0x7e).contains(&b))
                {
                    if let Ok(hv) = HeaderValue::from_str(text) {
                        out.insert(HeaderName::from_static("x-upstream-request-id"), hv);
                    }
                }
            }
            continue;
        }
        let allowed = matches!(
            lower.as_str(),
            "content-type"
                | "content-encoding"
                | "content-disposition"
                | "cache-control"
                | "etag"
                | "last-modified"
                | "retry-after"
                | "openai-processing-ms"
                | "openai-version"
        ) || lower.starts_with("x-ratelimit-");
        if !allowed || !is_valid_header_bytes(value.as_bytes()) {
            continue;
        }
        if let (Ok(hname), Ok(hval)) = (
            HeaderName::from_bytes(lower.as_bytes()),
            HeaderValue::from_bytes(value.as_bytes()),
        ) {
            out.append(hname, hval);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn extracts_api_key_from_bearer_or_x_api_key_and_rejects_ambiguous() {
        let mut h1 = HeaderMap::new();
        h1.insert(
            header::AUTHORIZATION,
            HeaderValue::from_static("Bearer apm_prd_abc123_secretvalue"),
        );
        assert_eq!(
            extract_api_key(&h1).unwrap().as_str(),
            "apm_prd_abc123_secretvalue"
        );

        let mut h2 = HeaderMap::new();
        h2.insert(
            "x-api-key",
            HeaderValue::from_static("apm_dev_xyz789_secretvalue"),
        );
        assert_eq!(
            extract_api_key(&h2).unwrap().as_str(),
            "apm_dev_xyz789_secretvalue"
        );

        let mut both = HeaderMap::new();
        both.insert(
            header::AUTHORIZATION,
            HeaderValue::from_static("Bearer apm_dev_a_1"),
        );
        both.insert("x-api-key", HeaderValue::from_static("apm_dev_a_1"));
        assert!(extract_api_key(&both).is_err());

        let mut wrong_prefix = HeaderMap::new();
        wrong_prefix.insert(
            header::AUTHORIZATION,
            HeaderValue::from_static("Bearer sk-not-apiman"),
        );
        assert!(extract_api_key(&wrong_prefix).is_err());
        assert_eq!(
            extract_bearer_or_api_key(&wrong_prefix, false)
                .unwrap()
                .as_str(),
            "sk-not-apiman"
        );
        assert!(extract_api_key(&wrong_prefix).is_err());
    }

    #[test]
    fn checks_proxy_scopes_and_header_allowlists() {
        let scopes = json!(["proxy:openrouter", "chat:completions"]);
        assert!(has_proxy_scope(&scopes, "openrouter"));
        assert!(!has_proxy_scope(&scopes, "gemini"));
        assert!(has_proxy_scope(&json!(["proxy:all"]), "gemini"));

        assert!(is_safe_request_header("Content-Type"));
        assert!(!is_safe_request_header("Authorization"));
        assert!(!is_safe_request_header("Cookie"));
        assert!(!is_safe_request_header("X-API-Key"));
        assert!(!is_safe_request_header("X-APIMAN-Connection-ID"));

        let mut upstream = reqwest::header::HeaderMap::new();
        upstream.insert(
            reqwest::header::CONTENT_TYPE,
            reqwest::header::HeaderValue::from_static("application/json"),
        );
        upstream.insert(
            reqwest::header::SET_COOKIE,
            reqwest::header::HeaderValue::from_static("session=bad"),
        );
        upstream.insert(
            reqwest::header::LOCATION,
            reqwest::header::HeaderValue::from_static("https://evil.example"),
        );
        upstream.insert(
            reqwest::header::HeaderName::from_static("x-request-id"),
            reqwest::header::HeaderValue::from_static("up-123"),
        );
        let mut out = HeaderMap::new();
        copy_safe_response_headers(&upstream, &mut out);
        assert_eq!(out["content-type"], "application/json");
        assert_eq!(out["x-upstream-request-id"], "up-123");
        assert!(!out.contains_key(header::SET_COOKIE));
        assert!(!out.contains_key(header::LOCATION));
    }

    #[test]
    fn concurrency_limiter_enforces_per_org_and_global_limits_and_releases() {
        let limiter = ConcurrencyLimiter::new(3, 2);
        let org_a = Uuid::new_v4();
        let org_b = Uuid::new_v4();

        let p1 = limiter.try_acquire(org_a).unwrap();
        let p2 = limiter.try_acquire(org_a).unwrap();
        assert!(limiter.try_acquire(org_a).is_none());

        let p3 = limiter.try_acquire(org_b).unwrap();
        assert!(limiter.try_acquire(org_b).is_none());

        drop(p1);
        let p4 = limiter.try_acquire(org_a).unwrap();
        drop((p2, p3, p4));
    }

    #[test]
    fn strips_api_prefix_for_non_wati_app_proxy_routes() {
        assert_eq!(
            strip_app_proxy_prefix("gemini", "api/v1beta/models".to_owned()),
            "v1beta/models"
        );
        assert_eq!(
            strip_app_proxy_prefix("groq", "api/v1/chat/completions".to_owned()),
            "v1/chat/completions"
        );
        assert_eq!(
            strip_app_proxy_prefix("groq", "v1/models".to_owned()),
            "v1/models"
        );
        assert_eq!(
            strip_app_proxy_prefix("wati", "api/v1/sendTemplateMessage".to_owned()),
            "api/v1/sendTemplateMessage"
        );
    }

    #[test]
    fn upstream_client_pool_caches_by_origin_and_expires() {
        let pool = UpstreamClientPool::default();
        let now = Instant::now();
        let key_a = UpstreamClientKey {
            scheme: "https".into(),
            host: "api.groq.com".into(),
            port: 443,
            allow_loopback: false,
        };
        let key_b = UpstreamClientKey {
            scheme: "https".into(),
            host: "live-mt-server.wati.io".into(),
            port: 443,
            allow_loopback: false,
        };
        let client = reqwest::Client::new();
        assert!(pool.get_fresh(&key_a, now).is_none());
        pool.insert(key_a.clone(), client, now);
        assert!(
            pool.get_fresh(&key_a, now + Duration::from_secs(10))
                .is_some()
        );
        assert!(
            pool.get_fresh(&key_b, now + Duration::from_secs(10))
                .is_none()
        );
        assert!(
            pool.get_fresh(
                &key_a,
                now + UPSTREAM_DNS_CACHE_TTL + Duration::from_secs(1)
            )
            .is_none()
        );
    }
}
