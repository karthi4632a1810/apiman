use super::{
    applications::sync_app_password_scopes_tx,
    organizations::{clamp_limit, require_org_permission},
};
use crate::auth::{
    audit::{AuditEntry, write_audit_tx},
    bootstrap::clean_name,
    http::{
        ApiJson, AuthState, DB_QUERY_TIMEOUT, attach_refreshed_cookie, authenticate_session,
        has_valid_csrf,
    },
    rbac::OrganizationPermission,
};
use apiman_shared::{
    crypto::CredentialAad,
    http::{ApiError, RequestIds},
    ssrf::{resolve_and_check_ssrf, validate_base_url},
};
use axum::{
    Extension, Json, Router,
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{delete, get, post},
};
use reqwest::redirect::Policy;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use sqlx::FromRow;
use std::{
    net::IpAddr,
    time::{Duration, Instant},
};
use time::OffsetDateTime;
use tokio::time::timeout;
use url::Url;
use uuid::Uuid;
use zeroize::Zeroizing;

const MAX_CREDENTIAL_BYTES: usize = 4096;
const PROBE_CONNECT_TIMEOUT: Duration = Duration::from_secs(3);
const PROBE_TOTAL_TIMEOUT: Duration = Duration::from_secs(5);

pub fn router(state: AuthState) -> Router {
    Router::new()
        .route("/providers", get(list_providers))
        .route(
            "/organizations/{organization_id}/provider-connections",
            get(list_connections).post(create_connection),
        )
        .route(
            "/organizations/{organization_id}/provider-connections/{connection_id}",
            get(get_connection).patch(update_connection),
        )
        .route(
            "/organizations/{organization_id}/provider-connections/{connection_id}/rotate",
            post(rotate_connection_credential),
        )
        .route(
            "/organizations/{organization_id}/provider-connections/{connection_id}/test",
            post(test_connection),
        )
        .route(
            "/organizations/{organization_id}/applications/{application_id}/provider-connections",
            get(list_application_connections).post(assign_application_connection),
        )
        .route(
            "/organizations/{organization_id}/applications/{application_id}/provider-connections/{connection_id}",
            delete(unassign_application_connection),
        )
        .with_state(state)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ListConnectionsQuery {
    provider_slug: Option<String>,
    limit: Option<i64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CreateConnectionRequest {
    provider_slug: String,
    name: String,
    base_url: Option<String>,
    credential: String,
    config: Option<Value>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct UpdateConnectionRequest {
    name: Option<String>,
    base_url: Option<String>,
    config: Option<Value>,
    status: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RotateCredentialRequest {
    credential: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AssignConnectionRequest {
    provider_connection_id: Uuid,
}

#[derive(Serialize)]
struct ProviderCatalogItem {
    id: Uuid,
    slug: String,
    display_name: String,
    adapter_key: String,
    category: String,
    auth_scheme: String,
    default_base_url: Option<String>,
    capabilities: Value,
    status: String,
}

#[derive(Serialize)]
struct ProviderCatalogResponse {
    items: Vec<ProviderCatalogItem>,
}

#[derive(Serialize)]
struct ProviderConnectionSummary {
    id: Uuid,
    organization_id: Uuid,
    provider_id: Uuid,
    provider_slug: String,
    provider_name: String,
    adapter_key: String,
    auth_scheme: String,
    name: String,
    base_url: Option<String>,
    encryption_key_version: String,
    credential_version: i32,
    #[serde(with = "time::serde::rfc3339::option")]
    credential_rotated_at: Option<OffsetDateTime>,
    config: Value,
    status: String,
    #[serde(with = "time::serde::rfc3339::option")]
    last_tested_at: Option<OffsetDateTime>,
    last_test_status: Option<String>,
    last_test_http_status: Option<i32>,
    #[serde(with = "time::serde::rfc3339")]
    created_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339")]
    updated_at: OffsetDateTime,
}

#[derive(Serialize)]
struct ConnectionListResponse {
    items: Vec<ProviderConnectionSummary>,
}

#[derive(Serialize)]
struct ConnectionTestResponse {
    ok: bool,
    outcome: &'static str,
    upstream_status: Option<u16>,
    latency_ms: u64,
    #[serde(with = "time::serde::rfc3339")]
    tested_at: OffsetDateTime,
}

#[derive(Serialize)]
struct AppConnectionAssignment {
    id: Uuid,
    application_id: Uuid,
    provider_connection_id: Uuid,
    provider_slug: String,
    provider_name: String,
    connection_name: String,
    connection_status: String,
    status: String,
    #[serde(with = "time::serde::rfc3339")]
    created_at: OffsetDateTime,
}

#[derive(Serialize)]
struct AppConnectionListResponse {
    items: Vec<AppConnectionAssignment>,
}

#[derive(FromRow)]
struct ProviderRow {
    id: Uuid,
    slug: String,
    display_name: String,
    adapter_key: String,
    category: String,
    auth_scheme: String,
    default_base_url: Option<String>,
    capabilities: Value,
    status: String,
}

#[derive(FromRow)]
struct ConnectionRow {
    id: Uuid,
    organization_id: Uuid,
    provider_id: Uuid,
    provider_slug: String,
    provider_name: String,
    adapter_key: String,
    auth_scheme: String,
    name: String,
    base_url: Option<String>,
    encryption_key_version: String,
    credential_version: i32,
    credential_rotated_at: Option<OffsetDateTime>,
    config: Value,
    status: String,
    last_tested_at: Option<OffsetDateTime>,
    last_test_status: Option<String>,
    last_test_http_status: Option<i32>,
    created_at: OffsetDateTime,
    updated_at: OffsetDateTime,
}

#[derive(FromRow)]
struct ConnectionSecretRow {
    id: Uuid,
    organization_id: Uuid,
    provider_id: Uuid,
    adapter_key: String,
    auth_scheme: String,
    default_base_url: Option<String>,
    base_url: Option<String>,
    credential_ciphertext: Vec<u8>,
    encryption_key_version: String,
    config: Value,
    status: String,
}

#[derive(FromRow)]
struct AssignmentRow {
    id: Uuid,
    application_id: Uuid,
    provider_connection_id: Uuid,
    provider_slug: String,
    provider_name: String,
    connection_name: String,
    connection_status: String,
    status: String,
    created_at: OffsetDateTime,
}

fn map_connection_row(row: ConnectionRow) -> ProviderConnectionSummary {
    ProviderConnectionSummary {
        id: row.id,
        organization_id: row.organization_id,
        provider_id: row.provider_id,
        provider_slug: row.provider_slug,
        provider_name: row.provider_name,
        adapter_key: row.adapter_key,
        auth_scheme: row.auth_scheme,
        name: row.name,
        base_url: row.base_url,
        encryption_key_version: row.encryption_key_version,
        credential_version: row.credential_version,
        credential_rotated_at: row.credential_rotated_at,
        config: row.config,
        status: row.status,
        last_tested_at: row.last_tested_at,
        last_test_status: row.last_test_status,
        last_test_http_status: row.last_test_http_status,
        created_at: row.created_at,
        updated_at: row.updated_at,
    }
}

fn validate_credential(raw: &str) -> Result<Zeroizing<String>, ()> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.len() > MAX_CREDENTIAL_BYTES
        || trimmed.chars().any(char::is_control)
    {
        return Err(());
    }
    Ok(Zeroizing::new(trimmed.to_owned()))
}

fn validate_config_json(raw: Option<Value>) -> Result<Value, ()> {
    let value = raw.unwrap_or_else(|| Value::Object(Map::new()));
    let Some(obj) = value.as_object() else {
        return Err(());
    };
    if obj.len() > 32 {
        return Err(());
    }
    if let Some(probe) = obj.get("probe_path") {
        let Some(path) = probe.as_str() else {
            return Err(());
        };
        validate_probe_path(path)?;
    }
    Ok(value)
}

fn validate_probe_path(path: &str) -> Result<&str, ()> {
    if !path.starts_with('/')
        || path.len() > 128
        || path.contains("..")
        || path.contains("//")
        || path.contains('?')
        || path.contains('#')
        || path.contains('@')
        || path.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return Err(());
    }
    Ok(path)
}

fn default_probe_path(adapter_key: &str) -> &'static str {
    match adapter_key {
        "openrouter" | "openai" | "openai_compatible" => "/v1/models",
        "gemini" => "/v1beta/models",
        "wati" => "/api/v1/getMessageTemplates",
        "sarvam" => "/v2/models",
        _ => "/",
    }
}

fn build_probe_url(base_url: &Url, probe_path: &str) -> Result<Url, ()> {
    let mut joined = base_url.clone();
    let base_path = base_url.path().trim_end_matches('/');
    let suffix = probe_path.trim_start_matches('/');
    let combined = if suffix.is_empty() {
        if base_path.is_empty() {
            "/".to_owned()
        } else {
            base_path.to_owned()
        }
    } else if base_path.is_empty() {
        format!("/{suffix}")
    } else {
        format!("{base_path}/{suffix}")
    };
    joined.set_path(&combined);
    Ok(joined)
}

async fn list_providers(
    State(state): State<AuthState>,
    Extension(ids): Extension<RequestIds>,
    headers: HeaderMap,
) -> Response {
    let session = match authenticate_session(&state, ids, &headers).await {
        Ok(session) => session,
        Err(response) => return response,
    };

    let rows = match timeout(
        DB_QUERY_TIMEOUT,
        sqlx::query_as::<_, ProviderRow>(
            "SELECT id, slug, display_name, adapter_key, category, auth_scheme, default_base_url, capabilities, status
             FROM providers
             ORDER BY slug ASC",
        )
        .fetch_all(state.db.pool()),
    )
    .await
    {
        Ok(Ok(rows)) => rows,
        Ok(Err(_)) | Err(_) => return ApiError::ServiceUnavailable.response(ids),
    };

    let items = rows
        .into_iter()
        .map(|row| ProviderCatalogItem {
            id: row.id,
            slug: row.slug,
            display_name: row.display_name,
            adapter_key: row.adapter_key,
            category: row.category,
            auth_scheme: row.auth_scheme,
            default_base_url: row.default_base_url,
            capabilities: row.capabilities,
            status: row.status,
        })
        .collect();

    let mut response = (StatusCode::OK, Json(ProviderCatalogResponse { items })).into_response();
    attach_refreshed_cookie(&mut response, &session);
    response
}

async fn list_connections(
    State(state): State<AuthState>,
    Extension(ids): Extension<RequestIds>,
    Path(organization_id): Path<Uuid>,
    headers: HeaderMap,
    Query(query): Query<ListConnectionsQuery>,
) -> Response {
    let session = match authenticate_session(&state, ids, &headers).await {
        Ok(session) => session,
        Err(response) => return response,
    };
    let Ok(limit) = clamp_limit(query.limit) else {
        return ApiError::BadRequest.response(ids);
    };
    if let Err(response) = require_org_permission(
        &state,
        ids,
        &session,
        organization_id,
        OrganizationPermission::ProvidersRead,
    )
    .await
    {
        return response;
    }

    let provider_slug = query
        .provider_slug
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let rows = match timeout(
        DB_QUERY_TIMEOUT,
        sqlx::query_as::<_, ConnectionRow>(
            "SELECT
                c.id, c.organization_id, c.provider_id,
                p.slug AS provider_slug, p.display_name AS provider_name,
                p.adapter_key, p.auth_scheme,
                c.name, c.base_url, c.encryption_key_version, c.credential_version,
                c.credential_rotated_at, c.config, c.status,
                c.last_tested_at, c.last_test_status, c.last_test_http_status,
                c.created_at, c.updated_at
             FROM provider_connections AS c
             JOIN providers AS p ON p.id = c.provider_id
             WHERE c.organization_id = $1
               AND ($2::text IS NULL OR p.slug = $2)
             ORDER BY c.created_at DESC, c.id ASC
             LIMIT $3",
        )
        .bind(organization_id)
        .bind(provider_slug)
        .bind(limit)
        .fetch_all(state.db.pool()),
    )
    .await
    {
        Ok(Ok(rows)) => rows,
        Ok(Err(_)) | Err(_) => return ApiError::ServiceUnavailable.response(ids),
    };

    let items = rows.into_iter().map(map_connection_row).collect();
    let mut response = (StatusCode::OK, Json(ConnectionListResponse { items })).into_response();
    attach_refreshed_cookie(&mut response, &session);
    response
}

async fn create_connection(
    State(state): State<AuthState>,
    Extension(ids): Extension<RequestIds>,
    Path(organization_id): Path<Uuid>,
    headers: HeaderMap,
    ApiJson(mut payload): ApiJson<CreateConnectionRequest>,
) -> Response {
    let credential = match validate_credential(&payload.credential) {
        Ok(c) => c,
        Err(()) => return ApiError::BadRequest.response(ids),
    };
    payload.credential.clear();

    let session = match authenticate_session(&state, ids, &headers).await {
        Ok(session) => session,
        Err(response) => return response,
    };
    if !has_valid_csrf(&headers, &session) {
        return ApiError::CsrfRejected.response(ids);
    }
    if let Err(response) = require_org_permission(
        &state,
        ids,
        &session,
        organization_id,
        OrganizationPermission::ProvidersManage,
    )
    .await
    {
        return response;
    }

    let Ok(name) = clean_name(&payload.name, "connection name") else {
        return ApiError::BadRequest.response(ids);
    };
    let Ok(config) = validate_config_json(payload.config) else {
        return ApiError::BadRequest.response(ids);
    };
    let slug = payload.provider_slug.trim().to_ascii_lowercase();

    let provider: Option<ProviderRow> = match timeout(
        DB_QUERY_TIMEOUT,
        sqlx::query_as::<_, ProviderRow>(
            "SELECT id, slug, display_name, adapter_key, category, auth_scheme, default_base_url, capabilities, status
             FROM providers
             WHERE slug = $1",
        )
        .bind(&slug)
        .fetch_optional(state.db.pool()),
    )
    .await
    {
        Ok(Ok(row)) => row,
        Ok(Err(_)) | Err(_) => return ApiError::ServiceUnavailable.response(ids),
    };
    let Some(provider) = provider else {
        return ApiError::NotFound.response(ids);
    };
    if provider.status != "active" {
        return ApiError::Conflict.response(ids);
    }

    let effective_base_url = match payload
        .base_url
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(raw) => match validate_base_url(raw, state.config.allow_loopback_upstreams) {
            Ok(url) => Some(url.to_string().trim_end_matches('/').to_owned()),
            Err(_) => return ApiError::BadRequest.response(ids),
        },
        None => match provider.default_base_url.as_deref() {
            Some(default_url) => Some(default_url.to_owned()),
            None => return ApiError::BadRequest.response(ids),
        },
    };

    let connection_id = Uuid::new_v4();
    let key_version = state.config.vault.key_version().to_owned();
    let aad = CredentialAad {
        organization_id,
        connection_id,
        provider_id: provider.id,
        key_version: key_version.clone(),
    };
    let Ok(ciphertext) = state.config.vault.encrypt(credential.as_bytes(), &aad) else {
        return ApiError::Internal.response(ids);
    };
    drop(credential);

    let mut tx = match timeout(DB_QUERY_TIMEOUT, state.db.pool().begin()).await {
        Ok(Ok(tx)) => tx,
        Ok(Err(_)) | Err(_) => return ApiError::ServiceUnavailable.response(ids),
    };

    let inserted: ConnectionRow = match timeout(
        DB_QUERY_TIMEOUT,
        sqlx::query_as::<_, ConnectionRow>(
            "INSERT INTO provider_connections
                (id, organization_id, provider_id, name, base_url, credential_ciphertext, encryption_key_version, config, status, created_by_user_id, updated_by_user_id)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, 'active', $9, $9)
             RETURNING
                id, organization_id, provider_id,
                $10::text AS provider_slug, $11::text AS provider_name,
                $12::text AS adapter_key, $13::text AS auth_scheme,
                name, base_url, encryption_key_version, credential_version,
                credential_rotated_at, config, status,
                last_tested_at, last_test_status, last_test_http_status,
                created_at, updated_at",
        )
        .bind(connection_id)
        .bind(organization_id)
        .bind(provider.id)
        .bind(&name)
        .bind(effective_base_url.as_deref())
        .bind(&ciphertext)
        .bind(&key_version)
        .bind(&config)
        .bind(session.user_id)
        .bind(&provider.slug)
        .bind(&provider.display_name)
        .bind(&provider.adapter_key)
        .bind(&provider.auth_scheme)
        .fetch_one(&mut *tx),
    )
    .await
    {
        Ok(Ok(row)) => row,
        Ok(Err(err))
            if err.as_database_error().and_then(|e| e.code()).as_deref() == Some("23505") =>
        {
            return ApiError::Conflict.response(ids);
        }
        Ok(Err(_)) | Err(_) => return ApiError::ServiceUnavailable.response(ids),
    };

    let linked_apps: Vec<Uuid> = match timeout(
        DB_QUERY_TIMEOUT,
        sqlx::query_scalar(
            "UPDATE application_services
             SET provider_connection_id = $1,
                 updated_at = now()
             WHERE organization_id = $2
               AND provider_id = $3
               AND status = 'active'
               AND provider_connection_id IS NULL
             RETURNING application_id",
        )
        .bind(inserted.id)
        .bind(organization_id)
        .bind(provider.id)
        .fetch_all(&mut *tx),
    )
    .await
    {
        Ok(Ok(rows)) => rows,
        Ok(Err(_)) | Err(_) => return ApiError::ServiceUnavailable.response(ids),
    };
    if !linked_apps.is_empty() {
        if !matches!(
            timeout(
                DB_QUERY_TIMEOUT,
                sqlx::query(
                    "INSERT INTO application_provider_connections
                        (organization_id, application_id, provider_connection_id, status, created_by_user_id)
                     SELECT $1, app_id, $2, 'active', $3
                     FROM UNNEST($4::uuid[]) AS app_id
                     ON CONFLICT (application_id, provider_connection_id) DO UPDATE
                     SET status = 'active'",
                )
                .bind(organization_id)
                .bind(inserted.id)
                .bind(session.user_id)
                .bind(&linked_apps)
                .execute(&mut *tx),
            )
            .await,
            Ok(Ok(_))
        ) {
            return ApiError::ServiceUnavailable.response(ids);
        }
        for app_id in &linked_apps {
            if sync_app_password_scopes_tx(&mut tx, organization_id, *app_id)
                .await
                .is_err()
            {
                return ApiError::ServiceUnavailable.response(ids);
            }
        }
    }

    let audit = AuditEntry::with_ids(
        ids,
        Some(organization_id),
        Some(session.user_id),
        "provider_connection.created",
        "provider_connection",
        Some(inserted.id.to_string()),
        json!({
            "provider_slug": provider.slug,
            "encryption_key_version": key_version,
            "credential_version": 1,
        }),
    );
    if !matches!(
        timeout(DB_QUERY_TIMEOUT, write_audit_tx(&mut tx, &audit)).await,
        Ok(Ok(()))
    ) {
        return ApiError::ServiceUnavailable.response(ids);
    }

    if !matches!(timeout(DB_QUERY_TIMEOUT, tx.commit()).await, Ok(Ok(()))) {
        return ApiError::ServiceUnavailable.response(ids);
    }

    let mut response = (StatusCode::CREATED, Json(map_connection_row(inserted))).into_response();
    attach_refreshed_cookie(&mut response, &session);
    response
}

async fn get_connection(
    State(state): State<AuthState>,
    Extension(ids): Extension<RequestIds>,
    Path((organization_id, connection_id)): Path<(Uuid, Uuid)>,
    headers: HeaderMap,
) -> Response {
    let session = match authenticate_session(&state, ids, &headers).await {
        Ok(session) => session,
        Err(response) => return response,
    };
    if let Err(response) = require_org_permission(
        &state,
        ids,
        &session,
        organization_id,
        OrganizationPermission::ProvidersRead,
    )
    .await
    {
        return response;
    }

    let row: Option<ConnectionRow> = match timeout(
        DB_QUERY_TIMEOUT,
        sqlx::query_as::<_, ConnectionRow>(
            "SELECT
                c.id, c.organization_id, c.provider_id,
                p.slug AS provider_slug, p.display_name AS provider_name,
                p.adapter_key, p.auth_scheme,
                c.name, c.base_url, c.encryption_key_version, c.credential_version,
                c.credential_rotated_at, c.config, c.status,
                c.last_tested_at, c.last_test_status, c.last_test_http_status,
                c.created_at, c.updated_at
             FROM provider_connections AS c
             JOIN providers AS p ON p.id = c.provider_id
             WHERE c.organization_id = $1 AND c.id = $2",
        )
        .bind(organization_id)
        .bind(connection_id)
        .fetch_optional(state.db.pool()),
    )
    .await
    {
        Ok(Ok(row)) => row,
        Ok(Err(_)) | Err(_) => return ApiError::ServiceUnavailable.response(ids),
    };
    let Some(row) = row else {
        return ApiError::NotFound.response(ids);
    };

    let mut response = (StatusCode::OK, Json(map_connection_row(row))).into_response();
    attach_refreshed_cookie(&mut response, &session);
    response
}

async fn update_connection(
    State(state): State<AuthState>,
    Extension(ids): Extension<RequestIds>,
    Path((organization_id, connection_id)): Path<(Uuid, Uuid)>,
    headers: HeaderMap,
    ApiJson(payload): ApiJson<UpdateConnectionRequest>,
) -> Response {
    let session = match authenticate_session(&state, ids, &headers).await {
        Ok(session) => session,
        Err(response) => return response,
    };
    if !has_valid_csrf(&headers, &session) {
        return ApiError::CsrfRejected.response(ids);
    }
    if let Err(response) = require_org_permission(
        &state,
        ids,
        &session,
        organization_id,
        OrganizationPermission::ProvidersManage,
    )
    .await
    {
        return response;
    }

    if payload.name.is_none()
        && payload.base_url.is_none()
        && payload.config.is_none()
        && payload.status.is_none()
    {
        return ApiError::BadRequest.response(ids);
    }

    let next_name = match payload.name.as_deref() {
        Some(raw) => match clean_name(raw, "connection name") {
            Ok(v) => Some(v),
            Err(_) => return ApiError::BadRequest.response(ids),
        },
        None => None,
    };
    let next_base_url = match payload.base_url.as_deref() {
        Some(raw) => match validate_base_url(raw, state.config.allow_loopback_upstreams) {
            Ok(u) => Some(u.to_string().trim_end_matches('/').to_owned()),
            Err(_) => return ApiError::BadRequest.response(ids),
        },
        None => None,
    };
    let next_config = match payload.config {
        Some(raw) => match validate_config_json(Some(raw)) {
            Ok(v) => Some(v),
            Err(()) => return ApiError::BadRequest.response(ids),
        },
        None => None,
    };
    if let Some(status) = payload.status.as_deref() {
        if !matches!(status, "active" | "disabled") {
            return ApiError::BadRequest.response(ids);
        }
    }

    let mut tx = match timeout(DB_QUERY_TIMEOUT, state.db.pool().begin()).await {
        Ok(Ok(tx)) => tx,
        Ok(Err(_)) | Err(_) => return ApiError::ServiceUnavailable.response(ids),
    };

    let current: Option<ConnectionRow> = match timeout(
        DB_QUERY_TIMEOUT,
        sqlx::query_as::<_, ConnectionRow>(
            "SELECT
                c.id, c.organization_id, c.provider_id,
                p.slug AS provider_slug, p.display_name AS provider_name,
                p.adapter_key, p.auth_scheme,
                c.name, c.base_url, c.encryption_key_version, c.credential_version,
                c.credential_rotated_at, c.config, c.status,
                c.last_tested_at, c.last_test_status, c.last_test_http_status,
                c.created_at, c.updated_at
             FROM provider_connections AS c
             JOIN providers AS p ON p.id = c.provider_id
             WHERE c.organization_id = $1 AND c.id = $2
             FOR UPDATE OF c",
        )
        .bind(organization_id)
        .bind(connection_id)
        .fetch_optional(&mut *tx),
    )
    .await
    {
        Ok(Ok(row)) => row,
        Ok(Err(_)) | Err(_) => return ApiError::ServiceUnavailable.response(ids),
    };
    let Some(cur) = current else {
        return ApiError::NotFound.response(ids);
    };

    let updated: ConnectionRow = match timeout(
        DB_QUERY_TIMEOUT,
        sqlx::query_as::<_, ConnectionRow>(
            "UPDATE provider_connections
             SET name = $1, base_url = $2, config = $3, status = $4, updated_by_user_id = $5, updated_at = now()
             WHERE organization_id = $6 AND id = $7
             RETURNING
                id, organization_id, provider_id,
                $8::text AS provider_slug, $9::text AS provider_name,
                $10::text AS adapter_key, $11::text AS auth_scheme,
                name, base_url, encryption_key_version, credential_version,
                credential_rotated_at, config, status,
                last_tested_at, last_test_status, last_test_http_status,
                created_at, updated_at",
        )
        .bind(next_name.unwrap_or(cur.name))
        .bind(next_base_url.or(cur.base_url))
        .bind(next_config.unwrap_or(cur.config))
        .bind(payload.status.unwrap_or(cur.status))
        .bind(session.user_id)
        .bind(organization_id)
        .bind(connection_id)
        .bind(&cur.provider_slug)
        .bind(&cur.provider_name)
        .bind(&cur.adapter_key)
        .bind(&cur.auth_scheme)
        .fetch_one(&mut *tx),
    )
    .await
    {
        Ok(Ok(row)) => row,
        Ok(Err(err))
            if err.as_database_error().and_then(|e| e.code()).as_deref() == Some("23505") =>
        {
            return ApiError::Conflict.response(ids);
        }
        Ok(Err(_)) | Err(_) => return ApiError::ServiceUnavailable.response(ids),
    };

    let audit = AuditEntry::with_ids(
        ids,
        Some(organization_id),
        Some(session.user_id),
        "provider_connection.updated",
        "provider_connection",
        Some(connection_id.to_string()),
        json!({ "status": updated.status }),
    );
    if !matches!(
        timeout(DB_QUERY_TIMEOUT, write_audit_tx(&mut tx, &audit)).await,
        Ok(Ok(()))
    ) {
        return ApiError::ServiceUnavailable.response(ids);
    }

    if !matches!(timeout(DB_QUERY_TIMEOUT, tx.commit()).await, Ok(Ok(()))) {
        return ApiError::ServiceUnavailable.response(ids);
    }

    let mut response = (StatusCode::OK, Json(map_connection_row(updated))).into_response();
    attach_refreshed_cookie(&mut response, &session);
    response
}

async fn rotate_connection_credential(
    State(state): State<AuthState>,
    Extension(ids): Extension<RequestIds>,
    Path((organization_id, connection_id)): Path<(Uuid, Uuid)>,
    headers: HeaderMap,
    ApiJson(mut payload): ApiJson<RotateCredentialRequest>,
) -> Response {
    let credential = match validate_credential(&payload.credential) {
        Ok(c) => c,
        Err(()) => return ApiError::BadRequest.response(ids),
    };
    payload.credential.clear();

    let session = match authenticate_session(&state, ids, &headers).await {
        Ok(session) => session,
        Err(response) => return response,
    };
    if !has_valid_csrf(&headers, &session) {
        return ApiError::CsrfRejected.response(ids);
    }
    if let Err(response) = require_org_permission(
        &state,
        ids,
        &session,
        organization_id,
        OrganizationPermission::ProvidersManage,
    )
    .await
    {
        return response;
    }

    let mut tx = match timeout(DB_QUERY_TIMEOUT, state.db.pool().begin()).await {
        Ok(Ok(tx)) => tx,
        Ok(Err(_)) | Err(_) => return ApiError::ServiceUnavailable.response(ids),
    };

    let current: Option<ConnectionRow> = match timeout(
        DB_QUERY_TIMEOUT,
        sqlx::query_as::<_, ConnectionRow>(
            "SELECT
                c.id, c.organization_id, c.provider_id,
                p.slug AS provider_slug, p.display_name AS provider_name,
                p.adapter_key, p.auth_scheme,
                c.name, c.base_url, c.encryption_key_version, c.credential_version,
                c.credential_rotated_at, c.config, c.status,
                c.last_tested_at, c.last_test_status, c.last_test_http_status,
                c.created_at, c.updated_at
             FROM provider_connections AS c
             JOIN providers AS p ON p.id = c.provider_id
             WHERE c.organization_id = $1 AND c.id = $2
             FOR UPDATE OF c",
        )
        .bind(organization_id)
        .bind(connection_id)
        .fetch_optional(&mut *tx),
    )
    .await
    {
        Ok(Ok(row)) => row,
        Ok(Err(_)) | Err(_) => return ApiError::ServiceUnavailable.response(ids),
    };
    let Some(cur) = current else {
        return ApiError::NotFound.response(ids);
    };

    let key_version = state.config.vault.key_version().to_owned();
    let aad = CredentialAad {
        organization_id,
        connection_id,
        provider_id: cur.provider_id,
        key_version: key_version.clone(),
    };
    let Ok(ciphertext) = state.config.vault.encrypt(credential.as_bytes(), &aad) else {
        return ApiError::Internal.response(ids);
    };
    drop(credential);

    let next_status = if cur.status == "invalid" {
        "active"
    } else {
        cur.status.as_str()
    };

    let updated: ConnectionRow = match timeout(
        DB_QUERY_TIMEOUT,
        sqlx::query_as::<_, ConnectionRow>(
            "UPDATE provider_connections
             SET credential_ciphertext = $1,
                 encryption_key_version = $2,
                 credential_version = credential_version + 1,
                 credential_rotated_at = now(),
                 status = $3,
                 updated_by_user_id = $4,
                 updated_at = now()
             WHERE organization_id = $5 AND id = $6
             RETURNING
                id, organization_id, provider_id,
                $7::text AS provider_slug, $8::text AS provider_name,
                $9::text AS adapter_key, $10::text AS auth_scheme,
                name, base_url, encryption_key_version, credential_version,
                credential_rotated_at, config, status,
                last_tested_at, last_test_status, last_test_http_status,
                created_at, updated_at",
        )
        .bind(&ciphertext)
        .bind(&key_version)
        .bind(next_status)
        .bind(session.user_id)
        .bind(organization_id)
        .bind(connection_id)
        .bind(&cur.provider_slug)
        .bind(&cur.provider_name)
        .bind(&cur.adapter_key)
        .bind(&cur.auth_scheme)
        .fetch_one(&mut *tx),
    )
    .await
    {
        Ok(Ok(row)) => row,
        Ok(Err(_)) | Err(_) => return ApiError::ServiceUnavailable.response(ids),
    };

    let audit = AuditEntry::with_ids(
        ids,
        Some(organization_id),
        Some(session.user_id),
        "provider_connection.rotated",
        "provider_connection",
        Some(connection_id.to_string()),
        json!({
            "encryption_key_version": key_version,
            "credential_version": updated.credential_version,
        }),
    );
    if !matches!(
        timeout(DB_QUERY_TIMEOUT, write_audit_tx(&mut tx, &audit)).await,
        Ok(Ok(()))
    ) {
        return ApiError::ServiceUnavailable.response(ids);
    }

    if !matches!(timeout(DB_QUERY_TIMEOUT, tx.commit()).await, Ok(Ok(()))) {
        return ApiError::ServiceUnavailable.response(ids);
    }

    let mut response = (StatusCode::OK, Json(map_connection_row(updated))).into_response();
    attach_refreshed_cookie(&mut response, &session);
    response
}

async fn test_connection(
    State(state): State<AuthState>,
    Extension(ids): Extension<RequestIds>,
    Path((organization_id, connection_id)): Path<(Uuid, Uuid)>,
    headers: HeaderMap,
) -> Response {
    let session = match authenticate_session(&state, ids, &headers).await {
        Ok(session) => session,
        Err(response) => return response,
    };
    if !has_valid_csrf(&headers, &session) {
        return ApiError::CsrfRejected.response(ids);
    }
    if let Err(response) = require_org_permission(
        &state,
        ids,
        &session,
        organization_id,
        OrganizationPermission::ProvidersManage,
    )
    .await
    {
        return response;
    }

    let conn: Option<ConnectionSecretRow> = match timeout(
        DB_QUERY_TIMEOUT,
        sqlx::query_as::<_, ConnectionSecretRow>(
            "SELECT
                c.id, c.organization_id, c.provider_id,
                p.adapter_key, p.auth_scheme, p.default_base_url,
                c.base_url, c.credential_ciphertext, c.encryption_key_version,
                c.config, c.status
             FROM provider_connections AS c
             JOIN providers AS p ON p.id = c.provider_id
             WHERE c.organization_id = $1 AND c.id = $2",
        )
        .bind(organization_id)
        .bind(connection_id)
        .fetch_optional(state.db.pool()),
    )
    .await
    {
        Ok(Ok(row)) => row,
        Ok(Err(_)) | Err(_) => return ApiError::ServiceUnavailable.response(ids),
    };
    let Some(conn) = conn else {
        return ApiError::NotFound.response(ids);
    };
    if conn.status == "disabled" {
        return ApiError::Conflict.response(ids);
    }

    let started = Instant::now();
    let aad = CredentialAad {
        organization_id: conn.organization_id,
        connection_id: conn.id,
        provider_id: conn.provider_id,
        key_version: conn.encryption_key_version.clone(),
    };
    let decrypted = match state
        .config
        .vault
        .decrypt(&conn.credential_ciphertext, &aad)
    {
        Ok(bytes) => match String::from_utf8(bytes.to_vec()) {
            Ok(s) => Some(Zeroizing::new(s)),
            Err(_) => None,
        },
        Err(_) => None,
    };

    let mut mark_invalid = false;
    let (ok, outcome, upstream_status) = match decrypted {
        None => {
            mark_invalid = true;
            (false, "decryption_failed", None)
        }
        Some(secret) => {
            run_upstream_probe(&conn, secret, state.config.allow_loopback_upstreams).await
        }
    };

    let latency_ms = started.elapsed().as_millis() as u64;
    let tested_at = OffsetDateTime::now_utc();
    let test_status = if ok { "ok" } else { "failed" };
    let next_conn_status = if mark_invalid {
        "invalid"
    } else {
        conn.status.as_str()
    };

    let mut tx = match timeout(DB_QUERY_TIMEOUT, state.db.pool().begin()).await {
        Ok(Ok(tx)) => tx,
        Ok(Err(_)) | Err(_) => return ApiError::ServiceUnavailable.response(ids),
    };

    if !matches!(
        timeout(
            DB_QUERY_TIMEOUT,
            sqlx::query(
                "UPDATE provider_connections
                 SET status = $1,
                     last_tested_at = $2,
                     last_test_status = $3,
                     last_test_http_status = $4,
                     updated_by_user_id = $5,
                     updated_at = now()
                 WHERE organization_id = $6 AND id = $7",
            )
            .bind(next_conn_status)
            .bind(tested_at)
            .bind(test_status)
            .bind(upstream_status.map(i32::from))
            .bind(session.user_id)
            .bind(organization_id)
            .bind(connection_id)
            .execute(&mut *tx),
        )
        .await,
        Ok(Ok(_))
    ) {
        return ApiError::ServiceUnavailable.response(ids);
    }

    let audit = AuditEntry::with_ids(
        ids,
        Some(organization_id),
        Some(session.user_id),
        "provider_connection.tested",
        "provider_connection",
        Some(connection_id.to_string()),
        json!({
            "ok": ok,
            "outcome": outcome,
            "upstream_status": upstream_status,
            "latency_ms": latency_ms,
        }),
    );
    if !matches!(
        timeout(DB_QUERY_TIMEOUT, write_audit_tx(&mut tx, &audit)).await,
        Ok(Ok(()))
    ) {
        return ApiError::ServiceUnavailable.response(ids);
    }

    if !matches!(timeout(DB_QUERY_TIMEOUT, tx.commit()).await, Ok(Ok(()))) {
        return ApiError::ServiceUnavailable.response(ids);
    }

    let mut response = (
        StatusCode::OK,
        Json(ConnectionTestResponse {
            ok,
            outcome,
            upstream_status,
            latency_ms,
            tested_at,
        }),
    )
        .into_response();
    attach_refreshed_cookie(&mut response, &session);
    response
}

async fn run_upstream_probe(
    conn: &ConnectionSecretRow,
    secret: Zeroizing<String>,
    allow_loopback: bool,
) -> (bool, &'static str, Option<u16>) {
    let Some(raw_base) = conn
        .base_url
        .as_deref()
        .or(conn.default_base_url.as_deref())
    else {
        return (false, "blocked_destination", None);
    };
    let Ok(base_url) = validate_base_url(raw_base, allow_loopback) else {
        return (false, "blocked_destination", None);
    };
    let Ok(addrs) = resolve_and_check_ssrf(&base_url, allow_loopback).await else {
        return (false, "blocked_destination", None);
    };

    let probe_path = conn
        .config
        .get("probe_path")
        .and_then(|v| v.as_str())
        .and_then(|p| validate_probe_path(p).ok())
        .unwrap_or_else(|| default_probe_path(&conn.adapter_key));

    let Ok(probe_url) = build_probe_url(&base_url, probe_path) else {
        return (false, "blocked_destination", None);
    };

    let Some(host) = probe_url.host_str() else {
        return (false, "blocked_destination", None);
    };
    let normalized_host = host
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .unwrap_or(host);

    let mut builder = reqwest::Client::builder()
        .redirect(Policy::none())
        .connect_timeout(PROBE_CONNECT_TIMEOUT)
        .timeout(PROBE_TOTAL_TIMEOUT);
    if normalized_host.parse::<IpAddr>().is_err() {
        builder = builder.resolve_to_addrs(normalized_host, &addrs);
    }
    let Ok(client) = builder.build() else {
        return (false, "upstream_unreachable", None);
    };

    let mut req = client.get(probe_url);
    req = match conn.auth_scheme.as_str() {
        "gemini_api_key_header" => req.header("x-goog-api-key", secret.as_str()),
        "sarvam_subscription_header" => req.header("api-subscription-key", secret.as_str()),
        _ => req.bearer_auth(secret.as_str()),
    };

    let outcome = req.send().await;
    drop(secret);

    match outcome {
        Ok(res) => {
            let code = res.status().as_u16();
            if res.status().is_success() {
                (true, "reachable_authenticated", Some(code))
            } else if code == 401 || code == 403 {
                (false, "upstream_auth_rejected", Some(code))
            } else {
                (false, "upstream_http_error", Some(code))
            }
        }
        Err(_) => (false, "upstream_unreachable", None),
    }
}

async fn list_application_connections(
    State(state): State<AuthState>,
    Extension(ids): Extension<RequestIds>,
    Path((organization_id, application_id)): Path<(Uuid, Uuid)>,
    headers: HeaderMap,
) -> Response {
    let session = match authenticate_session(&state, ids, &headers).await {
        Ok(session) => session,
        Err(response) => return response,
    };
    if let Err(response) = require_org_permission(
        &state,
        ids,
        &session,
        organization_id,
        OrganizationPermission::ApplicationsRead,
    )
    .await
    {
        return response;
    }

    let app_exists: bool = match timeout(
        DB_QUERY_TIMEOUT,
        sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM applications WHERE organization_id = $1 AND id = $2)",
        )
        .bind(organization_id)
        .bind(application_id)
        .fetch_one(state.db.pool()),
    )
    .await
    {
        Ok(Ok(exists)) => exists,
        Ok(Err(_)) | Err(_) => return ApiError::ServiceUnavailable.response(ids),
    };
    if !app_exists {
        return ApiError::NotFound.response(ids);
    }

    let rows = match timeout(
        DB_QUERY_TIMEOUT,
        sqlx::query_as::<_, AssignmentRow>(
            "SELECT
                apc.id,
                apc.application_id,
                apc.provider_connection_id,
                p.slug AS provider_slug,
                p.display_name AS provider_name,
                c.name AS connection_name,
                c.status AS connection_status,
                apc.status,
                apc.created_at
             FROM application_provider_connections AS apc
             JOIN provider_connections AS c
               ON c.id = apc.provider_connection_id AND c.organization_id = apc.organization_id
             JOIN providers AS p ON p.id = c.provider_id
             WHERE apc.organization_id = $1 AND apc.application_id = $2
             ORDER BY apc.created_at ASC, apc.id ASC",
        )
        .bind(organization_id)
        .bind(application_id)
        .fetch_all(state.db.pool()),
    )
    .await
    {
        Ok(Ok(rows)) => rows,
        Ok(Err(_)) | Err(_) => return ApiError::ServiceUnavailable.response(ids),
    };

    let items = rows
        .into_iter()
        .map(|row| AppConnectionAssignment {
            id: row.id,
            application_id: row.application_id,
            provider_connection_id: row.provider_connection_id,
            provider_slug: row.provider_slug,
            provider_name: row.provider_name,
            connection_name: row.connection_name,
            connection_status: row.connection_status,
            status: row.status,
            created_at: row.created_at,
        })
        .collect();

    let mut response = (StatusCode::OK, Json(AppConnectionListResponse { items })).into_response();
    attach_refreshed_cookie(&mut response, &session);
    response
}

async fn assign_application_connection(
    State(state): State<AuthState>,
    Extension(ids): Extension<RequestIds>,
    Path((organization_id, application_id)): Path<(Uuid, Uuid)>,
    headers: HeaderMap,
    ApiJson(payload): ApiJson<AssignConnectionRequest>,
) -> Response {
    let session = match authenticate_session(&state, ids, &headers).await {
        Ok(session) => session,
        Err(response) => return response,
    };
    if !has_valid_csrf(&headers, &session) {
        return ApiError::CsrfRejected.response(ids);
    }
    if let Err(response) = require_org_permission(
        &state,
        ids,
        &session,
        organization_id,
        OrganizationPermission::ProvidersManage,
    )
    .await
    {
        return response;
    }

    let mut tx = match timeout(DB_QUERY_TIMEOUT, state.db.pool().begin()).await {
        Ok(Ok(tx)) => tx,
        Ok(Err(_)) | Err(_) => return ApiError::ServiceUnavailable.response(ids),
    };

    let statuses: Option<(String, String, String, Uuid, String, String)> = match timeout(
        DB_QUERY_TIMEOUT,
        sqlx::query_as(
            "SELECT a.status, c.status, c.name, p.id, p.slug, p.display_name
             FROM applications AS a
             JOIN provider_connections AS c ON c.organization_id = a.organization_id
             JOIN providers AS p ON p.id = c.provider_id
             WHERE a.organization_id = $1 AND a.id = $2 AND c.id = $3",
        )
        .bind(organization_id)
        .bind(application_id)
        .bind(payload.provider_connection_id)
        .fetch_optional(&mut *tx),
    )
    .await
    {
        Ok(Ok(row)) => row,
        Ok(Err(_)) | Err(_) => return ApiError::ServiceUnavailable.response(ids),
    };
    let Some((app_status, conn_status, conn_name, provider_id, provider_slug, provider_name)) =
        statuses
    else {
        return ApiError::NotFound.response(ids);
    };
    if app_status != "active" || conn_status == "disabled" {
        return ApiError::Conflict.response(ids);
    }

    let inserted: (Uuid, OffsetDateTime) = match timeout(
        DB_QUERY_TIMEOUT,
        sqlx::query_as(
            "INSERT INTO application_provider_connections
                (organization_id, application_id, provider_connection_id, status, created_by_user_id)
             VALUES ($1, $2, $3, 'active', $4)
             RETURNING id, created_at",
        )
        .bind(organization_id)
        .bind(application_id)
        .bind(payload.provider_connection_id)
        .bind(session.user_id)
        .fetch_one(&mut *tx),
    )
    .await
    {
        Ok(Ok(row)) => row,
        Ok(Err(err))
            if err.as_database_error().and_then(|e| e.code()).as_deref() == Some("23505") =>
        {
            return ApiError::Conflict.response(ids);
        }
        Ok(Err(_)) | Err(_) => return ApiError::ServiceUnavailable.response(ids),
    };

    if !matches!(
        timeout(
            DB_QUERY_TIMEOUT,
            sqlx::query(
                "INSERT INTO application_services
                    (organization_id, application_id, provider_id, provider_connection_id, status, created_by_user_id)
                 VALUES ($1, $2, $3, $4, 'active', $5)
                 ON CONFLICT (application_id, provider_id) DO UPDATE
                 SET status = 'active',
                     provider_connection_id = COALESCE(
                         application_services.provider_connection_id,
                         EXCLUDED.provider_connection_id
                     ),
                     updated_at = now()",
            )
            .bind(organization_id)
            .bind(application_id)
            .bind(provider_id)
            .bind(payload.provider_connection_id)
            .bind(session.user_id)
            .execute(&mut *tx),
        )
        .await,
        Ok(Ok(_))
    ) {
        return ApiError::ServiceUnavailable.response(ids);
    }
    if sync_app_password_scopes_tx(&mut tx, organization_id, application_id)
        .await
        .is_err()
    {
        return ApiError::ServiceUnavailable.response(ids);
    }

    let audit = AuditEntry::with_ids(
        ids,
        Some(organization_id),
        Some(session.user_id),
        "application.provider_connection_assigned",
        "application_provider_connection",
        Some(inserted.0.to_string()),
        json!({
            "application_id": application_id,
            "provider_connection_id": payload.provider_connection_id,
            "provider_slug": provider_slug,
        }),
    );
    if !matches!(
        timeout(DB_QUERY_TIMEOUT, write_audit_tx(&mut tx, &audit)).await,
        Ok(Ok(()))
    ) {
        return ApiError::ServiceUnavailable.response(ids);
    }

    if !matches!(timeout(DB_QUERY_TIMEOUT, tx.commit()).await, Ok(Ok(()))) {
        return ApiError::ServiceUnavailable.response(ids);
    }

    let item = AppConnectionAssignment {
        id: inserted.0,
        application_id,
        provider_connection_id: payload.provider_connection_id,
        provider_slug,
        provider_name,
        connection_name: conn_name,
        connection_status: conn_status,
        status: "active".to_owned(),
        created_at: inserted.1,
    };
    let mut response = (StatusCode::CREATED, Json(item)).into_response();
    attach_refreshed_cookie(&mut response, &session);
    response
}

async fn unassign_application_connection(
    State(state): State<AuthState>,
    Extension(ids): Extension<RequestIds>,
    Path((organization_id, application_id, connection_id)): Path<(Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
) -> Response {
    let session = match authenticate_session(&state, ids, &headers).await {
        Ok(session) => session,
        Err(response) => return response,
    };
    if !has_valid_csrf(&headers, &session) {
        return ApiError::CsrfRejected.response(ids);
    }
    if let Err(response) = require_org_permission(
        &state,
        ids,
        &session,
        organization_id,
        OrganizationPermission::ProvidersManage,
    )
    .await
    {
        return response;
    }

    let mut tx = match timeout(DB_QUERY_TIMEOUT, state.db.pool().begin()).await {
        Ok(Ok(tx)) => tx,
        Ok(Err(_)) | Err(_) => return ApiError::ServiceUnavailable.response(ids),
    };

    let deleted_id: Option<Uuid> = match timeout(
        DB_QUERY_TIMEOUT,
        sqlx::query_scalar(
            "DELETE FROM application_provider_connections
             WHERE organization_id = $1 AND application_id = $2 AND provider_connection_id = $3
             RETURNING id",
        )
        .bind(organization_id)
        .bind(application_id)
        .bind(connection_id)
        .fetch_optional(&mut *tx),
    )
    .await
    {
        Ok(Ok(id)) => id,
        Ok(Err(_)) | Err(_) => return ApiError::ServiceUnavailable.response(ids),
    };
    let Some(deleted_id) = deleted_id else {
        return ApiError::NotFound.response(ids);
    };

    if !matches!(
        timeout(
            DB_QUERY_TIMEOUT,
            sqlx::query(
                "UPDATE application_services AS aps
                 SET status = CASE
                         WHEN EXISTS (
                             SELECT 1
                             FROM application_provider_connections AS apc
                             JOIN provider_connections AS pc
                               ON pc.organization_id = apc.organization_id
                              AND pc.id = apc.provider_connection_id
                             WHERE apc.organization_id = aps.organization_id
                               AND apc.application_id = aps.application_id
                               AND pc.provider_id = aps.provider_id
                         ) THEN 'active'
                         ELSE 'disabled'
                     END,
                     provider_connection_id = (
                         SELECT apc.provider_connection_id
                         FROM application_provider_connections AS apc
                         JOIN provider_connections AS pc
                           ON pc.organization_id = apc.organization_id
                          AND pc.id = apc.provider_connection_id
                         WHERE apc.organization_id = aps.organization_id
                           AND apc.application_id = aps.application_id
                           AND pc.provider_id = aps.provider_id
                         ORDER BY apc.created_at ASC
                         LIMIT 1
                     ),
                     updated_at = now()
                 FROM provider_connections AS rel
                 WHERE aps.organization_id = $1
                   AND aps.application_id = $2
                   AND rel.organization_id = $1
                   AND rel.id = $3
                   AND aps.provider_id = rel.provider_id",
            )
            .bind(organization_id)
            .bind(application_id)
            .bind(connection_id)
            .execute(&mut *tx),
        )
        .await,
        Ok(Ok(_))
    ) {
        return ApiError::ServiceUnavailable.response(ids);
    }
    if sync_app_password_scopes_tx(&mut tx, organization_id, application_id)
        .await
        .is_err()
    {
        return ApiError::ServiceUnavailable.response(ids);
    }

    let audit = AuditEntry::with_ids(
        ids,
        Some(organization_id),
        Some(session.user_id),
        "application.provider_connection_unassigned",
        "application_provider_connection",
        Some(deleted_id.to_string()),
        json!({
            "application_id": application_id,
            "provider_connection_id": connection_id,
        }),
    );
    if !matches!(
        timeout(DB_QUERY_TIMEOUT, write_audit_tx(&mut tx, &audit)).await,
        Ok(Ok(()))
    ) {
        return ApiError::ServiceUnavailable.response(ids);
    }

    if !matches!(timeout(DB_QUERY_TIMEOUT, tx.commit()).await, Ok(Ok(()))) {
        return ApiError::ServiceUnavailable.response(ids);
    }

    let mut response = StatusCode::NO_CONTENT.into_response();
    attach_refreshed_cookie(&mut response, &session);
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ssrf_validator_blocks_metadata_private_and_loopback_unless_enabled() {
        for blocked in [
            "http://openrouter.ai/api",
            "https://user:pass@openrouter.ai/api",
            "https://169.254.169.254/latest/meta-data",
            "https://10.0.0.1/v1",
            "https://172.16.0.5/v1",
            "https://192.168.1.10/v1",
            "https://[::ffff:169.254.169.254]/",
            "https://127.0.0.1:8080",
            "http://127.0.0.1:8080",
            "https://localhost:8080",
        ] {
            assert!(validate_base_url(blocked, false).is_err(), "{blocked}");
        }

        assert!(validate_base_url("https://openrouter.ai/api", false).is_ok());
        assert!(validate_base_url("http://127.0.0.1:9001", true).is_ok());
        assert!(validate_base_url("http://localhost:9001", true).is_ok());
        assert!(validate_base_url("http://10.0.0.1:9001", true).is_err());
        assert!(validate_base_url("http://openrouter.ai/api", true).is_err());
    }
}
