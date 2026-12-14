use crate::{
    config::GatewayConfig,
    database::Database,
    dragonfly::DragonflyClient,
    policy::{
        BudgetOutcome, BudgetReservationHandle, enforce_dragonfly_limits, evaluate_access_policy,
        extract_transparent_model, load_applicable_usage_policies, reconcile_budgets,
        reserve_budgets,
    },
};
use apiman_shared::{
    crypto::{CredentialAad, hash_api_key},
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

#[derive(Clone)]
pub struct GatewayState {
    pub environment: String,
    pub db: Database,
    pub config: Arc<GatewayConfig>,
    pub limiter: Arc<ConcurrencyLimiter>,
    pub dragonfly: Option<Arc<DragonflyClient>>,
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
    handle_transparent_proxy(state, ids, provider, path, method, uri, headers, body).await
}

#[allow(clippy::too_many_arguments)]
async fn handle_transparent_proxy(
    state: GatewayState,
    ids: RequestIds,
    provider: String,
    suffix_path: String,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: Body,
) -> Response {
    if !is_supported_proxy_method(&method) {
        return method_not_allowed_with_allow(ids, PROXY_ALLOWED_METHODS_HEADER);
    }
    if !is_valid_provider_slug(&provider) {
        return ApiError::NotFound.response(ids);
    }

    let key_ctx = match authenticate_api_key(&state, ids, &headers).await {
        Ok(ctx) => ctx,
        Err(response) => return response,
    };
    if !has_proxy_scope(&key_ctx.scopes, &provider) {
        return ApiError::ScopeDenied.response(ids);
    }

    match check_content_length(&headers, state.config.max_request_body_bytes) {
        Ok(()) => {}
        Err(err) => return err.response(ids),
    }

    let Some((global_permit, org_permit)) = state.limiter.try_acquire(key_ctx.organization_id)
    else {
        return ApiError::ConcurrencyLimited {
            retry_after_secs: 1,
        }
        .response(ids);
    };

    let requested_connection_id = match extract_connection_id(&headers) {
        Ok(id) => id,
        Err(err) => return err.response(ids),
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
        Err(response) => return response,
    };

    if !capability_enabled(&selected.capabilities, "transparent_proxy") {
        return ApiError::UnsupportedCapability.response(ids);
    }
    if requests_sse(&headers) && !capability_enabled(&selected.capabilities, "streaming") {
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
        return response;
    }

    let Some(raw_base) = selected
        .base_url
        .as_deref()
        .or(selected.default_base_url.as_deref())
    else {
        return ApiError::ProviderDisabled.response(ids);
    };
    let allow_loopback = state.config.allow_loopback_upstreams;
    let Ok(base_url) = validate_base_url(raw_base, allow_loopback) else {
        return ApiError::ProviderDisabled.response(ids);
    };
    let Ok(upstream_url) = join_upstream_url(&base_url, &suffix_path, uri.query()) else {
        return ApiError::BadRequest.response(ids);
    };

    let body_bytes = match to_bytes(body, state.config.max_request_body_bytes).await {
        Ok(bytes) => bytes,
        Err(_) => return ApiError::PayloadTooLarge.response(ids),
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
        return err.response(ids);
    }

    let usage_policies = match load_applicable_usage_policies(
        state.db.pool(),
        key_ctx.organization_id,
        key_ctx.key_id,
        key_ctx.application_id,
        selected.connection_id,
    )
    .await
    {
        Ok(list) => list,
        Err(err) => return err.response(ids),
    };

    if let Err(err) = enforce_dragonfly_limits(
        state.dragonfly.as_deref(),
        &usage_policies,
        OffsetDateTime::now_utc(),
    )
    .await
    {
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
        Err(err) => return err.response(ids),
    };

    let client = match build_pinned_client(&state, ids, &upstream_url, allow_loopback).await {
        Ok(client) => client,
        Err(response) => {
            reconcile_budgets(state.db.pool(), &reservations, BudgetOutcome::Released).await;
            return response;
        }
    };

    let secret = match decrypt_connection_secret(&state, ids, &key_ctx, &selected).await {
        Ok(secret) => secret,
        Err(response) => {
            reconcile_budgets(state.db.pool(), &reservations, BudgetOutcome::Released).await;
            return response;
        }
    };

    let Ok(req_method) = reqwest::Method::from_bytes(method.as_str().as_bytes()) else {
        drop(secret);
        reconcile_budgets(state.db.pool(), &reservations, BudgetOutcome::Released).await;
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
            return err.response(ids);
        }
    };
    drop(secret);

    if !body_bytes.is_empty() {
        req_builder = req_builder.body(body_bytes);
    }

    let started = Instant::now();
    let upstream_response =
        match timeout(state.config.upstream_header_timeout, req_builder.send()).await {
            Ok(Ok(resp)) => resp,
            Ok(Err(_)) => {
                reconcile_budgets(state.db.pool(), &reservations, BudgetOutcome::Released).await;
                return ApiError::UpstreamUnavailable.response(ids);
            }
            Err(_) => {
                reconcile_budgets(
                    state.db.pool(),
                    &reservations,
                    BudgetOutcome::SettledEstimated,
                )
                .await;
                return ApiError::UpstreamTimeout.response(ids);
            }
        };
    let header_latency_ms = started.elapsed().as_secs_f64() * 1000.0;

    spawn_touch_api_key_last_used(state.db.pool().clone(), key_ctx.key_id);

    let upstream_status = upstream_response.status().as_u16();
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
        )
        .await;
    });

    let body = Body::from_stream(ReceiverBodyStream { rx });
    let mut response = (status, body).into_response();
    *response.headers_mut() = response_headers;
    response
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
) {
    let deadline = tokio::time::Instant::now() + max_stream_duration;
    loop {
        let now = tokio::time::Instant::now();
        if now >= deadline {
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
                if tx.send(Ok(chunk)).await.is_err() {
                    break;
                }
            }
            Ok(Ok(None)) => break,
            Ok(Err(_)) => {
                let _ = tx.try_send(Err(std::io::Error::other("upstream stream error")));
                break;
            }
            Err(_) => {
                let _ = tx.try_send(Err(std::io::Error::new(
                    std::io::ErrorKind::TimedOut,
                    "upstream stream timeout",
                )));
                break;
            }
        }
    }
    reconcile_budgets(&pool, &reservations, BudgetOutcome::SettledEstimated).await;
}

pub(crate) async fn authenticate_api_key(
    state: &GatewayState,
    ids: RequestIds,
    headers: &HeaderMap,
) -> Result<ApiKeyContextRow, Response> {
    let raw_api_key = match extract_api_key(headers) {
        Ok(key) => key,
        Err(err) => return Err(err.response(ids)),
    };
    let key_hash = hash_api_key(raw_api_key.as_str(), &state.config.api_key_pepper);
    drop(raw_api_key);

    let key_row: Option<ApiKeyContextRow> = match timeout(
        DB_QUERY_TIMEOUT,
        sqlx::query_as::<_, ApiKeyContextRow>(
            "SELECT
                k.id AS key_id,
                k.application_id,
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
             WHERE k.key_hash = $1",
        )
        .bind(&key_hash)
        .fetch_optional(state.db.pool()),
    )
    .await
    {
        Ok(Ok(row)) => row,
        Ok(Err(_)) | Err(_) => return Err(ApiError::ServiceUnavailable.response(ids)),
    };

    let Some(key_ctx) = key_row else {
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
    let Ok(addrs) = resolve_and_check_ssrf(upstream_url, allow_loopback).await else {
        return Err(ApiError::ProviderDisabled.response(ids));
    };
    let Some(host) = upstream_url.host_str() else {
        return Err(ApiError::ProviderDisabled.response(ids));
    };
    let normalized_host = host
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .unwrap_or(host);

    let mut client_builder = reqwest::Client::builder()
        .redirect(Policy::none())
        .connect_timeout(state.config.connect_timeout);
    if normalized_host.parse::<IpAddr>().is_err() {
        client_builder = client_builder.resolve_to_addrs(normalized_host, &addrs);
    }
    client_builder
        .build()
        .map_err(|_| ApiError::UpstreamUnavailable.response(ids))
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

pub(crate) fn extract_api_key(headers: &HeaderMap) -> Result<Zeroizing<String>, ApiError> {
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
        || !token.starts_with("apm_")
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
}
