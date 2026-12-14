use super::{
    keys::{generate_api_key, validate_scopes},
    organizations::{clamp_limit, require_org_permission},
};
use crate::auth::{
    audit::{AuditEntry, write_audit_tx},
    bootstrap::{clean_name, normalize_slug},
    http::{
        ApiJson, AuthState, DB_QUERY_TIMEOUT, OptionalApiJson, attach_refreshed_cookie,
        authenticate_session, has_valid_csrf,
    },
    rbac::OrganizationPermission,
};
use apiman_shared::http::{ApiError, RequestIds};
use axum::{
    Extension, Json,
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::FromRow;
use time::{Duration as TimeDuration, OffsetDateTime};
use tokio::time::timeout;
use uuid::Uuid;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ListApplicationsQuery {
    limit: Option<i64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CreateApplicationRequest {
    name: String,
    slug: String,
    description: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct UpdateApplicationRequest {
    name: Option<String>,
    description: Option<String>,
    status: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CreateEnvironmentRequest {
    name: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct UpdateEnvironmentRequest {
    status: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ListKeysQuery {
    environment_id: Option<Uuid>,
    limit: Option<i64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct IssueKeyRequest {
    environment_id: Uuid,
    name: String,
    scopes: Vec<String>,
    expires_in_days: Option<u32>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RotateKeyRequest {
    name: Option<String>,
    scopes: Option<Vec<String>>,
    expires_in_days: Option<u32>,
    revoke_previous: Option<bool>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RevokeKeyRequest {
    reason: Option<String>,
}

#[derive(Serialize)]
struct EnvironmentSummary {
    id: Uuid,
    application_id: Uuid,
    name: String,
    status: String,
    #[serde(with = "time::serde::rfc3339")]
    created_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339")]
    updated_at: OffsetDateTime,
}

#[derive(Serialize)]
struct ApplicationSummary {
    id: Uuid,
    organization_id: Uuid,
    name: String,
    slug: String,
    description: Option<String>,
    status: String,
    active_key_count: i64,
    environments: Vec<EnvironmentSummary>,
    #[serde(with = "time::serde::rfc3339")]
    created_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339")]
    updated_at: OffsetDateTime,
}

#[derive(Serialize)]
struct ApplicationListResponse {
    items: Vec<ApplicationSummary>,
}

#[derive(Serialize)]
struct EnvironmentListResponse {
    items: Vec<EnvironmentSummary>,
}

#[derive(Serialize)]
struct ApiKeySummary {
    id: Uuid,
    application_id: Uuid,
    environment_id: Uuid,
    environment_name: String,
    name: String,
    key_prefix: String,
    scopes: Vec<String>,
    status: String,
    rotated_from_key_id: Option<Uuid>,
    revocation_reason: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    expires_at: Option<OffsetDateTime>,
    #[serde(with = "time::serde::rfc3339::option")]
    last_used_at: Option<OffsetDateTime>,
    #[serde(with = "time::serde::rfc3339")]
    created_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339::option")]
    revoked_at: Option<OffsetDateTime>,
}

#[derive(Serialize)]
struct ApiKeyListResponse {
    items: Vec<ApiKeySummary>,
}

#[derive(Serialize)]
struct IssueKeyResponse {
    key: ApiKeySummary,
    secret: String,
}

#[derive(Serialize)]
struct RotateKeyResponse {
    key: ApiKeySummary,
    previous_key: ApiKeySummary,
    secret: String,
}

#[derive(FromRow)]
struct ApplicationRow {
    id: Uuid,
    organization_id: Uuid,
    name: String,
    slug: String,
    description: Option<String>,
    status: String,
    active_key_count: i64,
    created_at: OffsetDateTime,
    updated_at: OffsetDateTime,
}

#[derive(FromRow)]
struct EnvironmentRow {
    id: Uuid,
    application_id: Uuid,
    name: String,
    status: String,
    created_at: OffsetDateTime,
    updated_at: OffsetDateTime,
}

#[derive(FromRow)]
struct ApiKeyRow {
    id: Uuid,
    application_id: Uuid,
    environment_id: Uuid,
    environment_name: String,
    name: String,
    key_prefix: String,
    scopes: Value,
    status: String,
    rotated_from_key_id: Option<Uuid>,
    revocation_reason: Option<String>,
    expires_at: Option<OffsetDateTime>,
    last_used_at: Option<OffsetDateTime>,
    created_at: OffsetDateTime,
    revoked_at: Option<OffsetDateTime>,
}

#[derive(FromRow)]
struct RotateLockRow {
    id: Uuid,
    application_id: Uuid,
    environment_id: Uuid,
    environment_name: String,
    environment_status: String,
    application_status: String,
    name: String,
    scopes: Value,
    status: String,
    expires_at: Option<OffsetDateTime>,
}

fn clean_optional_description(raw: Option<&str>, max_len: usize) -> Result<Option<String>, ()> {
    let Some(raw) = raw else {
        return Ok(None);
    };
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    if trimmed.chars().count() > max_len || trimmed.chars().any(char::is_control) {
        return Err(());
    }
    Ok(Some(trimmed.to_owned()))
}

fn compute_key_status(db_status: &str, expires_at: Option<OffsetDateTime>) -> String {
    if db_status == "active" {
        if let Some(exp) = expires_at {
            if exp <= OffsetDateTime::now_utc() {
                return "expired".to_owned();
            }
        }
    }
    db_status.to_owned()
}

fn map_key_row(row: ApiKeyRow) -> ApiKeySummary {
    let scopes: Vec<String> = serde_json::from_value(row.scopes).unwrap_or_default();
    let status = compute_key_status(&row.status, row.expires_at);
    ApiKeySummary {
        id: row.id,
        application_id: row.application_id,
        environment_id: row.environment_id,
        environment_name: row.environment_name,
        name: row.name,
        key_prefix: row.key_prefix,
        scopes,
        status,
        rotated_from_key_id: row.rotated_from_key_id,
        revocation_reason: row.revocation_reason,
        expires_at: row.expires_at,
        last_used_at: row.last_used_at,
        created_at: row.created_at,
        revoked_at: row.revoked_at,
    }
}

fn map_env_row(row: EnvironmentRow) -> EnvironmentSummary {
    EnvironmentSummary {
        id: row.id,
        application_id: row.application_id,
        name: row.name,
        status: row.status,
        created_at: row.created_at,
        updated_at: row.updated_at,
    }
}

pub(crate) async fn list_applications(
    State(state): State<AuthState>,
    Extension(ids): Extension<RequestIds>,
    Path(organization_id): Path<Uuid>,
    headers: HeaderMap,
    Query(query): Query<ListApplicationsQuery>,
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
        OrganizationPermission::ApplicationsRead,
    )
    .await
    {
        return response;
    }

    let app_rows = match timeout(
        DB_QUERY_TIMEOUT,
        sqlx::query_as::<_, ApplicationRow>(
            "SELECT
                a.id,
                a.organization_id,
                a.name,
                a.slug,
                a.description,
                a.status,
                (
                    SELECT count(*)
                    FROM api_keys AS k
                    WHERE k.application_id = a.id
                      AND k.status = 'active'
                      AND (k.expires_at IS NULL OR k.expires_at > now())
                ) AS active_key_count,
                a.created_at,
                a.updated_at
             FROM applications AS a
             WHERE a.organization_id = $1
             ORDER BY a.created_at DESC, a.id ASC
             LIMIT $2",
        )
        .bind(organization_id)
        .bind(limit)
        .fetch_all(state.db.pool()),
    )
    .await
    {
        Ok(Ok(rows)) => rows,
        Ok(Err(_)) | Err(_) => return ApiError::ServiceUnavailable.response(ids),
    };

    let app_ids: Vec<Uuid> = app_rows.iter().map(|a| a.id).collect();
    let env_rows = if app_ids.is_empty() {
        Vec::new()
    } else {
        match timeout(
            DB_QUERY_TIMEOUT,
            sqlx::query_as::<_, EnvironmentRow>(
                "SELECT id, application_id, name, status, created_at, updated_at
                 FROM application_environments
                 WHERE application_id = ANY($1)
                 ORDER BY created_at ASC, id ASC",
            )
            .bind(&app_ids)
            .fetch_all(state.db.pool()),
        )
        .await
        {
            Ok(Ok(rows)) => rows,
            Ok(Err(_)) | Err(_) => return ApiError::ServiceUnavailable.response(ids),
        }
    };

    let mut env_by_app: std::collections::HashMap<Uuid, Vec<EnvironmentSummary>> =
        std::collections::HashMap::new();
    for env in env_rows {
        env_by_app
            .entry(env.application_id)
            .or_default()
            .push(map_env_row(env));
    }

    let items = app_rows
        .into_iter()
        .map(|app| {
            let environments = env_by_app.remove(&app.id).unwrap_or_default();
            ApplicationSummary {
                id: app.id,
                organization_id: app.organization_id,
                name: app.name,
                slug: app.slug,
                description: app.description,
                status: app.status,
                active_key_count: app.active_key_count,
                environments,
                created_at: app.created_at,
                updated_at: app.updated_at,
            }
        })
        .collect();

    let mut response = (StatusCode::OK, Json(ApplicationListResponse { items })).into_response();
    attach_refreshed_cookie(&mut response, &session);
    response
}

pub(crate) async fn create_application(
    State(state): State<AuthState>,
    Extension(ids): Extension<RequestIds>,
    Path(organization_id): Path<Uuid>,
    headers: HeaderMap,
    ApiJson(payload): ApiJson<CreateApplicationRequest>,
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
        OrganizationPermission::ApplicationsManage,
    )
    .await
    {
        return response;
    }

    let Ok(name) = clean_name(&payload.name, "application name") else {
        return ApiError::BadRequest.response(ids);
    };
    let Ok(slug) = normalize_slug(&payload.slug) else {
        return ApiError::BadRequest.response(ids);
    };
    let Ok(description) = clean_optional_description(payload.description.as_deref(), 500) else {
        return ApiError::BadRequest.response(ids);
    };

    let mut tx = match timeout(DB_QUERY_TIMEOUT, state.db.pool().begin()).await {
        Ok(Ok(tx)) => tx,
        Ok(Err(_)) | Err(_) => return ApiError::ServiceUnavailable.response(ids),
    };

    let app: ApplicationRow = match timeout(
        DB_QUERY_TIMEOUT,
        sqlx::query_as::<_, ApplicationRow>(
            "INSERT INTO applications (organization_id, name, slug, description, status)
             VALUES ($1, $2, $3, $4, 'active')
             RETURNING id, organization_id, name, slug, description, status, 0::bigint AS active_key_count, created_at, updated_at",
        )
        .bind(organization_id)
        .bind(&name)
        .bind(&slug)
        .bind(description.as_deref())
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
        "application.created",
        "application",
        Some(app.id.to_string()),
        json!({ "slug": app.slug }),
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

    let summary = ApplicationSummary {
        id: app.id,
        organization_id: app.organization_id,
        name: app.name,
        slug: app.slug,
        description: app.description,
        status: app.status,
        active_key_count: 0,
        environments: Vec::new(),
        created_at: app.created_at,
        updated_at: app.updated_at,
    };
    let mut response = (StatusCode::CREATED, Json(summary)).into_response();
    attach_refreshed_cookie(&mut response, &session);
    response
}

pub(crate) async fn get_application(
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

    let app: Option<ApplicationRow> = match timeout(
        DB_QUERY_TIMEOUT,
        sqlx::query_as::<_, ApplicationRow>(
            "SELECT
                a.id,
                a.organization_id,
                a.name,
                a.slug,
                a.description,
                a.status,
                (
                    SELECT count(*)
                    FROM api_keys AS k
                    WHERE k.application_id = a.id
                      AND k.status = 'active'
                      AND (k.expires_at IS NULL OR k.expires_at > now())
                ) AS active_key_count,
                a.created_at,
                a.updated_at
             FROM applications AS a
             WHERE a.organization_id = $1 AND a.id = $2",
        )
        .bind(organization_id)
        .bind(application_id)
        .fetch_optional(state.db.pool()),
    )
    .await
    {
        Ok(Ok(row)) => row,
        Ok(Err(_)) | Err(_) => return ApiError::ServiceUnavailable.response(ids),
    };
    let Some(app) = app else {
        return ApiError::NotFound.response(ids);
    };

    let envs = match timeout(
        DB_QUERY_TIMEOUT,
        sqlx::query_as::<_, EnvironmentRow>(
            "SELECT id, application_id, name, status, created_at, updated_at
             FROM application_environments
             WHERE application_id = $1
             ORDER BY created_at ASC, id ASC",
        )
        .bind(application_id)
        .fetch_all(state.db.pool()),
    )
    .await
    {
        Ok(Ok(rows)) => rows.into_iter().map(map_env_row).collect(),
        Ok(Err(_)) | Err(_) => return ApiError::ServiceUnavailable.response(ids),
    };

    let summary = ApplicationSummary {
        id: app.id,
        organization_id: app.organization_id,
        name: app.name,
        slug: app.slug,
        description: app.description,
        status: app.status,
        active_key_count: app.active_key_count,
        environments: envs,
        created_at: app.created_at,
        updated_at: app.updated_at,
    };
    let mut response = (StatusCode::OK, Json(summary)).into_response();
    attach_refreshed_cookie(&mut response, &session);
    response
}

pub(crate) async fn update_application(
    State(state): State<AuthState>,
    Extension(ids): Extension<RequestIds>,
    Path((organization_id, application_id)): Path<(Uuid, Uuid)>,
    headers: HeaderMap,
    ApiJson(payload): ApiJson<UpdateApplicationRequest>,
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
        OrganizationPermission::ApplicationsManage,
    )
    .await
    {
        return response;
    }

    if payload.name.is_none() && payload.description.is_none() && payload.status.is_none() {
        return ApiError::BadRequest.response(ids);
    }

    let name = match payload.name.as_deref() {
        Some(raw) => match clean_name(raw, "application name") {
            Ok(v) => Some(v),
            Err(_) => return ApiError::BadRequest.response(ids),
        },
        None => None,
    };
    if let Some(status) = payload.status.as_deref() {
        if !matches!(status, "active" | "suspended" | "archived") {
            return ApiError::BadRequest.response(ids);
        }
    }
    let description_update = match payload.description.as_deref() {
        Some(raw) => match clean_optional_description(Some(raw), 500) {
            Ok(val) => Some(val),
            Err(()) => return ApiError::BadRequest.response(ids),
        },
        None => None,
    };

    let mut tx = match timeout(DB_QUERY_TIMEOUT, state.db.pool().begin()).await {
        Ok(Ok(tx)) => tx,
        Ok(Err(_)) | Err(_) => return ApiError::ServiceUnavailable.response(ids),
    };

    let current: Option<(String, Option<String>, String)> = match timeout(
        DB_QUERY_TIMEOUT,
        sqlx::query_as(
            "SELECT name, description, status
             FROM applications
             WHERE organization_id = $1 AND id = $2
             FOR UPDATE",
        )
        .bind(organization_id)
        .bind(application_id)
        .fetch_optional(&mut *tx),
    )
    .await
    {
        Ok(Ok(row)) => row,
        Ok(Err(_)) | Err(_) => return ApiError::ServiceUnavailable.response(ids),
    };
    let Some((cur_name, cur_desc, cur_status)) = current else {
        return ApiError::NotFound.response(ids);
    };

    let next_name = name.unwrap_or(cur_name);
    let next_desc = match description_update {
        Some(v) => v,
        None => cur_desc,
    };
    let next_status = payload.status.unwrap_or(cur_status);

    let app: ApplicationRow = match timeout(
        DB_QUERY_TIMEOUT,
        sqlx::query_as::<_, ApplicationRow>(
            "UPDATE applications
             SET name = $1, description = $2, status = $3, updated_at = now()
             WHERE organization_id = $4 AND id = $5
             RETURNING id, organization_id, name, slug, description, status,
               (
                   SELECT count(*)
                   FROM api_keys AS k
                   WHERE k.application_id = applications.id
                     AND k.status = 'active'
                     AND (k.expires_at IS NULL OR k.expires_at > now())
               ) AS active_key_count,
               created_at, updated_at",
        )
        .bind(&next_name)
        .bind(next_desc.as_deref())
        .bind(&next_status)
        .bind(organization_id)
        .bind(application_id)
        .fetch_one(&mut *tx),
    )
    .await
    {
        Ok(Ok(row)) => row,
        Ok(Err(_)) | Err(_) => return ApiError::ServiceUnavailable.response(ids),
    };

    let envs = match timeout(
        DB_QUERY_TIMEOUT,
        sqlx::query_as::<_, EnvironmentRow>(
            "SELECT id, application_id, name, status, created_at, updated_at
             FROM application_environments
             WHERE application_id = $1
             ORDER BY created_at ASC, id ASC",
        )
        .bind(application_id)
        .fetch_all(&mut *tx),
    )
    .await
    {
        Ok(Ok(rows)) => rows.into_iter().map(map_env_row).collect(),
        Ok(Err(_)) | Err(_) => return ApiError::ServiceUnavailable.response(ids),
    };

    let audit = AuditEntry::with_ids(
        ids,
        Some(organization_id),
        Some(session.user_id),
        "application.updated",
        "application",
        Some(application_id.to_string()),
        json!({ "status": next_status }),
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

    let summary = ApplicationSummary {
        id: app.id,
        organization_id: app.organization_id,
        name: app.name,
        slug: app.slug,
        description: app.description,
        status: app.status,
        active_key_count: app.active_key_count,
        environments: envs,
        created_at: app.created_at,
        updated_at: app.updated_at,
    };
    let mut response = (StatusCode::OK, Json(summary)).into_response();
    attach_refreshed_cookie(&mut response, &session);
    response
}

pub(crate) async fn list_environments(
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

    let items = match timeout(
        DB_QUERY_TIMEOUT,
        sqlx::query_as::<_, EnvironmentRow>(
            "SELECT id, application_id, name, status, created_at, updated_at
             FROM application_environments
             WHERE application_id = $1
             ORDER BY created_at ASC, id ASC",
        )
        .bind(application_id)
        .fetch_all(state.db.pool()),
    )
    .await
    {
        Ok(Ok(rows)) => rows.into_iter().map(map_env_row).collect(),
        Ok(Err(_)) | Err(_) => return ApiError::ServiceUnavailable.response(ids),
    };

    let mut response = (StatusCode::OK, Json(EnvironmentListResponse { items })).into_response();
    attach_refreshed_cookie(&mut response, &session);
    response
}

pub(crate) async fn create_environment(
    State(state): State<AuthState>,
    Extension(ids): Extension<RequestIds>,
    Path((organization_id, application_id)): Path<(Uuid, Uuid)>,
    headers: HeaderMap,
    ApiJson(payload): ApiJson<CreateEnvironmentRequest>,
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
        OrganizationPermission::ApplicationsManage,
    )
    .await
    {
        return response;
    }

    if !matches!(
        payload.name.as_str(),
        "development" | "staging" | "production"
    ) {
        return ApiError::BadRequest.response(ids);
    }

    let mut tx = match timeout(DB_QUERY_TIMEOUT, state.db.pool().begin()).await {
        Ok(Ok(tx)) => tx,
        Ok(Err(_)) | Err(_) => return ApiError::ServiceUnavailable.response(ids),
    };

    let app_status: Option<String> = match timeout(
        DB_QUERY_TIMEOUT,
        sqlx::query_scalar(
            "SELECT status FROM applications WHERE organization_id = $1 AND id = $2 FOR UPDATE",
        )
        .bind(organization_id)
        .bind(application_id)
        .fetch_optional(&mut *tx),
    )
    .await
    {
        Ok(Ok(row)) => row,
        Ok(Err(_)) | Err(_) => return ApiError::ServiceUnavailable.response(ids),
    };
    let Some(app_status) = app_status else {
        return ApiError::NotFound.response(ids);
    };
    if app_status == "archived" {
        return ApiError::Conflict.response(ids);
    }

    let env_row: EnvironmentRow = match timeout(
        DB_QUERY_TIMEOUT,
        sqlx::query_as::<_, EnvironmentRow>(
            "INSERT INTO application_environments (application_id, name, status)
             VALUES ($1, $2, 'active')
             RETURNING id, application_id, name, status, created_at, updated_at",
        )
        .bind(application_id)
        .bind(&payload.name)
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
        "environment.created",
        "application_environment",
        Some(env_row.id.to_string()),
        json!({ "application_id": application_id, "name": env_row.name }),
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

    let mut response = (StatusCode::CREATED, Json(map_env_row(env_row))).into_response();
    attach_refreshed_cookie(&mut response, &session);
    response
}

pub(crate) async fn update_environment(
    State(state): State<AuthState>,
    Extension(ids): Extension<RequestIds>,
    Path((organization_id, application_id, environment_id)): Path<(Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
    ApiJson(payload): ApiJson<UpdateEnvironmentRequest>,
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
        OrganizationPermission::ApplicationsManage,
    )
    .await
    {
        return response;
    }

    if !matches!(payload.status.as_str(), "active" | "disabled") {
        return ApiError::BadRequest.response(ids);
    }

    let mut tx = match timeout(DB_QUERY_TIMEOUT, state.db.pool().begin()).await {
        Ok(Ok(tx)) => tx,
        Ok(Err(_)) | Err(_) => return ApiError::ServiceUnavailable.response(ids),
    };

    let env_row: Option<EnvironmentRow> = match timeout(
        DB_QUERY_TIMEOUT,
        sqlx::query_as::<_, EnvironmentRow>(
            "UPDATE application_environments AS e
             SET status = $1, updated_at = now()
             FROM applications AS a
             WHERE e.id = $2
               AND e.application_id = $3
               AND a.id = e.application_id
               AND a.organization_id = $4
             RETURNING e.id, e.application_id, e.name, e.status, e.created_at, e.updated_at",
        )
        .bind(&payload.status)
        .bind(environment_id)
        .bind(application_id)
        .bind(organization_id)
        .fetch_optional(&mut *tx),
    )
    .await
    {
        Ok(Ok(row)) => row,
        Ok(Err(_)) | Err(_) => return ApiError::ServiceUnavailable.response(ids),
    };
    let Some(env_row) = env_row else {
        return ApiError::NotFound.response(ids);
    };

    let audit = AuditEntry::with_ids(
        ids,
        Some(organization_id),
        Some(session.user_id),
        "environment.updated",
        "application_environment",
        Some(env_row.id.to_string()),
        json!({ "application_id": application_id, "status": env_row.status }),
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

    let mut response = (StatusCode::OK, Json(map_env_row(env_row))).into_response();
    attach_refreshed_cookie(&mut response, &session);
    response
}

pub(crate) async fn list_keys(
    State(state): State<AuthState>,
    Extension(ids): Extension<RequestIds>,
    Path((organization_id, application_id)): Path<(Uuid, Uuid)>,
    headers: HeaderMap,
    Query(query): Query<ListKeysQuery>,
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
        OrganizationPermission::ApiKeysRead,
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
        sqlx::query_as::<_, ApiKeyRow>(
            "SELECT
                k.id,
                k.application_id,
                k.environment_id,
                e.name AS environment_name,
                k.name,
                k.key_prefix,
                k.scopes,
                k.status,
                k.rotated_from_key_id,
                k.revocation_reason,
                k.expires_at,
                k.last_used_at,
                k.created_at,
                k.revoked_at
             FROM api_keys AS k
             JOIN applications AS a ON a.id = k.application_id
             JOIN application_environments AS e ON e.id = k.environment_id AND e.application_id = k.application_id
             WHERE a.organization_id = $1
               AND k.application_id = $2
               AND ($3::uuid IS NULL OR k.environment_id = $3)
             ORDER BY k.created_at DESC, k.id ASC
             LIMIT $4",
        )
        .bind(organization_id)
        .bind(application_id)
        .bind(query.environment_id)
        .bind(limit)
        .fetch_all(state.db.pool()),
    )
    .await
    {
        Ok(Ok(rows)) => rows,
        Ok(Err(_)) | Err(_) => return ApiError::ServiceUnavailable.response(ids),
    };

    let items = rows.into_iter().map(map_key_row).collect();
    let mut response = (StatusCode::OK, Json(ApiKeyListResponse { items })).into_response();
    attach_refreshed_cookie(&mut response, &session);
    response
}

pub(crate) async fn issue_key(
    State(state): State<AuthState>,
    Extension(ids): Extension<RequestIds>,
    Path((organization_id, application_id)): Path<(Uuid, Uuid)>,
    headers: HeaderMap,
    ApiJson(payload): ApiJson<IssueKeyRequest>,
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
        OrganizationPermission::ApiKeysManage,
    )
    .await
    {
        return response;
    }

    let Ok(name) = clean_name(&payload.name, "API key name") else {
        return ApiError::BadRequest.response(ids);
    };
    let Ok(scopes) = validate_scopes(&payload.scopes) else {
        return ApiError::BadRequest.response(ids);
    };
    let expires_at = match payload.expires_in_days {
        None => None,
        Some(days) if (1..=365).contains(&days) => {
            Some(OffsetDateTime::now_utc() + TimeDuration::days(i64::from(days)))
        }
        Some(_) => return ApiError::BadRequest.response(ids),
    };

    let mut tx = match timeout(DB_QUERY_TIMEOUT, state.db.pool().begin()).await {
        Ok(Ok(tx)) => tx,
        Ok(Err(_)) | Err(_) => return ApiError::ServiceUnavailable.response(ids),
    };

    let target: Option<(String, String, String)> = match timeout(
        DB_QUERY_TIMEOUT,
        sqlx::query_as(
            "SELECT a.status, e.name, e.status
             FROM applications AS a
             JOIN application_environments AS e ON e.application_id = a.id
             WHERE a.organization_id = $1 AND a.id = $2 AND e.id = $3
             FOR UPDATE",
        )
        .bind(organization_id)
        .bind(application_id)
        .bind(payload.environment_id)
        .fetch_optional(&mut *tx),
    )
    .await
    {
        Ok(Ok(row)) => row,
        Ok(Err(_)) | Err(_) => return ApiError::ServiceUnavailable.response(ids),
    };
    let Some((app_status, env_name, env_status)) = target else {
        return ApiError::NotFound.response(ids);
    };
    if app_status != "active" || env_status != "active" {
        return ApiError::Conflict.response(ids);
    }

    let Ok(generated) = generate_api_key(&env_name, &state.config.api_key_pepper) else {
        return ApiError::Internal.response(ids);
    };
    let scopes_json = json!(scopes);

    let key_row: ApiKeyRow = match timeout(
        DB_QUERY_TIMEOUT,
        sqlx::query_as::<_, ApiKeyRow>(
            "INSERT INTO api_keys
                (application_id, environment_id, name, key_prefix, key_hash, scopes, status, expires_at, created_by_user_id)
             VALUES ($1, $2, $3, $4, $5, $6, 'active', $7, $8)
             RETURNING
                id, application_id, environment_id, $9::text AS environment_name, name, key_prefix,
                scopes, status, rotated_from_key_id, revocation_reason, expires_at, last_used_at, created_at, revoked_at",
        )
        .bind(application_id)
        .bind(payload.environment_id)
        .bind(&name)
        .bind(&generated.prefix)
        .bind(&generated.key_hash)
        .bind(&scopes_json)
        .bind(expires_at)
        .bind(session.user_id)
        .bind(&env_name)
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
        "api_key.issued",
        "api_key",
        Some(key_row.id.to_string()),
        json!({
            "application_id": application_id,
            "environment_id": payload.environment_id,
            "key_prefix": generated.prefix,
            "scopes": scopes_json,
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

    let body = IssueKeyResponse {
        key: map_key_row(key_row),
        secret: generated.secret.to_string(),
    };
    let mut response = (StatusCode::CREATED, Json(body)).into_response();
    attach_refreshed_cookie(&mut response, &session);
    response
}

pub(crate) async fn rotate_key(
    State(state): State<AuthState>,
    Extension(ids): Extension<RequestIds>,
    Path((organization_id, key_id)): Path<(Uuid, Uuid)>,
    headers: HeaderMap,
    OptionalApiJson(payload): OptionalApiJson<RotateKeyRequest>,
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
        OrganizationPermission::ApiKeysManage,
    )
    .await
    {
        return response;
    }

    let req = payload.unwrap_or(RotateKeyRequest {
        name: None,
        scopes: None,
        expires_in_days: None,
        revoke_previous: None,
    });
    let next_name_override = match req.name.as_deref() {
        Some(raw) => match clean_name(raw, "API key name") {
            Ok(v) => Some(v),
            Err(_) => return ApiError::BadRequest.response(ids),
        },
        None => None,
    };
    let next_scopes_override = match req.scopes.as_deref() {
        Some(list) => match validate_scopes(list) {
            Ok(v) => Some(v),
            Err(_) => return ApiError::BadRequest.response(ids),
        },
        None => None,
    };
    let expires_override = match req.expires_in_days {
        None => None,
        Some(days) if (1..=365).contains(&days) => {
            Some(OffsetDateTime::now_utc() + TimeDuration::days(i64::from(days)))
        }
        Some(_) => return ApiError::BadRequest.response(ids),
    };
    let revoke_previous = req.revoke_previous.unwrap_or(true);

    let mut tx = match timeout(DB_QUERY_TIMEOUT, state.db.pool().begin()).await {
        Ok(Ok(tx)) => tx,
        Ok(Err(_)) | Err(_) => return ApiError::ServiceUnavailable.response(ids),
    };

    let locked: Option<RotateLockRow> = match timeout(
        DB_QUERY_TIMEOUT,
        sqlx::query_as::<_, RotateLockRow>(
            "SELECT
                k.id,
                k.application_id,
                k.environment_id,
                e.name AS environment_name,
                e.status AS environment_status,
                a.status AS application_status,
                k.name,
                k.scopes,
                k.status,
                k.expires_at
             FROM api_keys AS k
             JOIN applications AS a ON a.id = k.application_id
             JOIN application_environments AS e ON e.id = k.environment_id AND e.application_id = k.application_id
             WHERE k.id = $1 AND a.organization_id = $2
             FOR UPDATE OF k",
        )
        .bind(key_id)
        .bind(organization_id)
        .fetch_optional(&mut *tx),
    )
    .await
    {
        Ok(Ok(row)) => row,
        Ok(Err(_)) | Err(_) => return ApiError::ServiceUnavailable.response(ids),
    };
    let Some(old) = locked else {
        return ApiError::NotFound.response(ids);
    };

    if compute_key_status(&old.status, old.expires_at) != "active"
        || old.application_status != "active"
        || old.environment_status != "active"
    {
        return ApiError::Conflict.response(ids);
    }

    let now = OffsetDateTime::now_utc();
    let previous_row: ApiKeyRow = if revoke_previous {
        match timeout(
            DB_QUERY_TIMEOUT,
            sqlx::query_as::<_, ApiKeyRow>(
                "UPDATE api_keys
                 SET status = 'revoked', revoked_at = $1, revoked_by_user_id = $2, revocation_reason = 'rotated'
                 WHERE id = $3
                 RETURNING
                    id, application_id, environment_id, $4::text AS environment_name, name, key_prefix,
                    scopes, status, rotated_from_key_id, revocation_reason, expires_at, last_used_at, created_at, revoked_at",
            )
            .bind(now)
            .bind(session.user_id)
            .bind(old.id)
            .bind(&old.environment_name)
            .fetch_one(&mut *tx),
        )
        .await
        {
            Ok(Ok(row)) => row,
            Ok(Err(_)) | Err(_) => return ApiError::ServiceUnavailable.response(ids),
        }
    } else {
        match timeout(
            DB_QUERY_TIMEOUT,
            sqlx::query_as::<_, ApiKeyRow>(
                "SELECT
                    id, application_id, environment_id, $1::text AS environment_name, name, key_prefix,
                    scopes, status, rotated_from_key_id, revocation_reason, expires_at, last_used_at, created_at, revoked_at
                 FROM api_keys
                 WHERE id = $2",
            )
            .bind(&old.environment_name)
            .bind(old.id)
            .fetch_one(&mut *tx),
        )
        .await
        {
            Ok(Ok(row)) => row,
            Ok(Err(_)) | Err(_) => return ApiError::ServiceUnavailable.response(ids),
        }
    };

    let Ok(generated) = generate_api_key(&old.environment_name, &state.config.api_key_pepper)
    else {
        return ApiError::Internal.response(ids);
    };

    let new_name = next_name_override.unwrap_or(old.name);
    let new_scopes = match next_scopes_override {
        Some(list) => json!(list),
        None => old.scopes,
    };
    let new_expires_at = expires_override.or(old.expires_at);

    let new_row: ApiKeyRow = match timeout(
        DB_QUERY_TIMEOUT,
        sqlx::query_as::<_, ApiKeyRow>(
            "INSERT INTO api_keys
                (application_id, environment_id, name, key_prefix, key_hash, scopes, status, expires_at, created_by_user_id, rotated_from_key_id)
             VALUES ($1, $2, $3, $4, $5, $6, 'active', $7, $8, $9)
             RETURNING
                id, application_id, environment_id, $10::text AS environment_name, name, key_prefix,
                scopes, status, rotated_from_key_id, revocation_reason, expires_at, last_used_at, created_at, revoked_at",
        )
        .bind(old.application_id)
        .bind(old.environment_id)
        .bind(&new_name)
        .bind(&generated.prefix)
        .bind(&generated.key_hash)
        .bind(&new_scopes)
        .bind(new_expires_at)
        .bind(session.user_id)
        .bind(old.id)
        .bind(&old.environment_name)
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
        "api_key.rotated",
        "api_key",
        Some(new_row.id.to_string()),
        json!({
            "application_id": old.application_id,
            "previous_key_id": old.id,
            "previous_prefix": previous_row.key_prefix,
            "new_prefix": generated.prefix,
            "revoked_previous": revoke_previous,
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

    let body = RotateKeyResponse {
        key: map_key_row(new_row),
        previous_key: map_key_row(previous_row),
        secret: generated.secret.to_string(),
    };
    let mut response = (StatusCode::CREATED, Json(body)).into_response();
    attach_refreshed_cookie(&mut response, &session);
    response
}

pub(crate) async fn revoke_key(
    State(state): State<AuthState>,
    Extension(ids): Extension<RequestIds>,
    Path((organization_id, key_id)): Path<(Uuid, Uuid)>,
    headers: HeaderMap,
    OptionalApiJson(payload): OptionalApiJson<RevokeKeyRequest>,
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
        OrganizationPermission::ApiKeysManage,
    )
    .await
    {
        return response;
    }

    let reason =
        match clean_optional_description(payload.as_ref().and_then(|p| p.reason.as_deref()), 200) {
            Ok(Some(r)) => r,
            Ok(None) => "manual_revocation".to_owned(),
            Err(()) => return ApiError::BadRequest.response(ids),
        };

    let mut tx = match timeout(DB_QUERY_TIMEOUT, state.db.pool().begin()).await {
        Ok(Ok(tx)) => tx,
        Ok(Err(_)) | Err(_) => return ApiError::ServiceUnavailable.response(ids),
    };

    let existing_status: Option<(String, String)> = match timeout(
        DB_QUERY_TIMEOUT,
        sqlx::query_as(
            "SELECT k.status, e.name
             FROM api_keys AS k
             JOIN applications AS a ON a.id = k.application_id
             JOIN application_environments AS e ON e.id = k.environment_id AND e.application_id = k.application_id
             WHERE k.id = $1 AND a.organization_id = $2
             FOR UPDATE OF k",
        )
        .bind(key_id)
        .bind(organization_id)
        .fetch_optional(&mut *tx),
    )
    .await
    {
        Ok(Ok(row)) => row,
        Ok(Err(_)) | Err(_) => return ApiError::ServiceUnavailable.response(ids),
    };
    let Some((cur_status, env_name)) = existing_status else {
        return ApiError::NotFound.response(ids);
    };
    if cur_status == "revoked" {
        return ApiError::Conflict.response(ids);
    }

    let now = OffsetDateTime::now_utc();
    let updated: ApiKeyRow = match timeout(
        DB_QUERY_TIMEOUT,
        sqlx::query_as::<_, ApiKeyRow>(
            "UPDATE api_keys
             SET status = 'revoked', revoked_at = $1, revoked_by_user_id = $2, revocation_reason = $3
             WHERE id = $4
             RETURNING
                id, application_id, environment_id, $5::text AS environment_name, name, key_prefix,
                scopes, status, rotated_from_key_id, revocation_reason, expires_at, last_used_at, created_at, revoked_at",
        )
        .bind(now)
        .bind(session.user_id)
        .bind(&reason)
        .bind(key_id)
        .bind(&env_name)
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
        "api_key.revoked",
        "api_key",
        Some(updated.id.to_string()),
        json!({
            "application_id": updated.application_id,
            "key_prefix": updated.key_prefix,
            "reason": reason,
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

    let mut response = (StatusCode::OK, Json(map_key_row(updated))).into_response();
    attach_refreshed_cookie(&mut response, &session);
    response
}
