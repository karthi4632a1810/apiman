use super::organizations::require_org_permission;
use crate::auth::{
    audit::{AuditDimensions, AuditEntry, write_audit_tx},
    http::{
        ApiJson, AuthState, DB_QUERY_TIMEOUT, attach_refreshed_cookie, authenticate_session,
        has_valid_csrf,
    },
    rbac::OrganizationPermission,
};
use apiman_shared::http::{ApiError, RequestIds};
use axum::{
    Extension, Json, Router,
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, put},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::FromRow;
use time::OffsetDateTime;
use tokio::time::timeout;
use uuid::Uuid;

const MAX_ROUTE_PATTERNS: usize = 64;
const MAX_MODEL_PATTERNS: usize = 128;
const MAX_PATTERN_LEN: usize = 128;

pub fn router(state: AuthState) -> Router {
    Router::new()
        .route(
            "/organizations/{organization_id}/access-policies",
            get(list_access_policies),
        )
        .route(
            "/organizations/{organization_id}/applications/{application_id}/provider-connections/{connection_id}/access-policy",
            put(upsert_access_policy).delete(delete_access_policy),
        )
        .route(
            "/organizations/{organization_id}/usage-policies",
            get(list_usage_policies),
        )
        .route(
            "/organizations/{organization_id}/usage-policies/{scope_type}/{scope_id}",
            put(upsert_usage_policy).delete(delete_usage_policy),
        )
        .route(
            "/organizations/{organization_id}/usage-policies/{policy_id}/budget",
            get(get_budget_status),
        )
        .with_state(state)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct UpsertAccessPolicyRequest {
    allowed_modes: Option<Vec<String>>,
    allowed_methods: Option<Vec<String>>,
    allowed_routes: Option<Vec<String>>,
    denied_routes: Option<Vec<String>>,
    allowed_models: Option<Vec<String>>,
    denied_models: Option<Vec<String>>,
    status: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ListUsagePoliciesQuery {
    scope_type: Option<String>,
    scope_id: Option<Uuid>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct UpsertUsagePolicyRequest {
    requests_per_second: Option<i32>,
    requests_per_minute: Option<i32>,
    requests_per_hour: Option<i32>,
    daily_request_limit: Option<i64>,
    monthly_request_limit: Option<i64>,
    monthly_budget_microusd: Option<i64>,
    estimated_request_cost_microusd: Option<i64>,
    input_token_cost_microusd_per_1k: Option<i64>,
    output_token_cost_microusd_per_1k: Option<i64>,
    status: Option<String>,
}

#[derive(Serialize)]
struct AccessPolicyItem {
    id: Uuid,
    organization_id: Uuid,
    application_id: Uuid,
    provider_connection_id: Uuid,
    allowed_modes: Vec<String>,
    allowed_methods: Vec<String>,
    allowed_routes: Value,
    denied_routes: Value,
    allowed_models: Value,
    denied_models: Value,
    status: String,
    #[serde(with = "time::serde::rfc3339")]
    created_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339")]
    updated_at: OffsetDateTime,
}

#[derive(Serialize)]
struct AccessPolicyListResponse {
    items: Vec<AccessPolicyItem>,
}

#[derive(Serialize)]
struct UsagePolicyItem {
    id: Uuid,
    organization_id: Uuid,
    scope_type: String,
    scope_id: Uuid,
    requests_per_second: Option<i32>,
    requests_per_minute: Option<i32>,
    requests_per_hour: Option<i32>,
    daily_request_limit: Option<i64>,
    monthly_request_limit: Option<i64>,
    monthly_budget_microusd: Option<i64>,
    estimated_request_cost_microusd: i64,
    input_token_cost_microusd_per_1k: i64,
    output_token_cost_microusd_per_1k: i64,
    status: String,
    #[serde(with = "time::serde::rfc3339")]
    created_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339")]
    updated_at: OffsetDateTime,
}

#[derive(Serialize)]
struct UsagePolicyListResponse {
    items: Vec<UsagePolicyItem>,
}

#[derive(Serialize)]
struct BudgetStatusResponse {
    usage_policy_id: Uuid,
    period_month: String,
    monthly_budget_microusd: Option<i64>,
    reserved_microusd: i64,
    settled_microusd: i64,
    remaining_microusd: Option<i64>,
}

#[derive(FromRow)]
struct AccessPolicyRow {
    id: Uuid,
    organization_id: Uuid,
    application_id: Uuid,
    provider_connection_id: Uuid,
    allowed_modes: Vec<String>,
    allowed_methods: Vec<String>,
    allowed_routes: Value,
    denied_routes: Value,
    allowed_models: Value,
    denied_models: Value,
    status: String,
    created_at: OffsetDateTime,
    updated_at: OffsetDateTime,
}

#[derive(FromRow)]
struct UsagePolicyRow {
    id: Uuid,
    organization_id: Uuid,
    scope_type: String,
    scope_id: Uuid,
    requests_per_second: Option<i32>,
    requests_per_minute: Option<i32>,
    requests_per_hour: Option<i32>,
    daily_request_limit: Option<i64>,
    monthly_request_limit: Option<i64>,
    monthly_budget_microusd: Option<i64>,
    estimated_request_cost_microusd: i64,
    input_token_cost_microusd_per_1k: i64,
    output_token_cost_microusd_per_1k: i64,
    status: String,
    created_at: OffsetDateTime,
    updated_at: OffsetDateTime,
}

fn map_access_policy(row: AccessPolicyRow) -> AccessPolicyItem {
    AccessPolicyItem {
        id: row.id,
        organization_id: row.organization_id,
        application_id: row.application_id,
        provider_connection_id: row.provider_connection_id,
        allowed_modes: row.allowed_modes,
        allowed_methods: row.allowed_methods,
        allowed_routes: row.allowed_routes,
        denied_routes: row.denied_routes,
        allowed_models: row.allowed_models,
        denied_models: row.denied_models,
        status: row.status,
        created_at: row.created_at,
        updated_at: row.updated_at,
    }
}

fn map_usage_policy(row: UsagePolicyRow) -> UsagePolicyItem {
    UsagePolicyItem {
        id: row.id,
        organization_id: row.organization_id,
        scope_type: row.scope_type,
        scope_id: row.scope_id,
        requests_per_second: row.requests_per_second,
        requests_per_minute: row.requests_per_minute,
        requests_per_hour: row.requests_per_hour,
        daily_request_limit: row.daily_request_limit,
        monthly_request_limit: row.monthly_request_limit,
        monthly_budget_microusd: row.monthly_budget_microusd,
        estimated_request_cost_microusd: row.estimated_request_cost_microusd,
        input_token_cost_microusd_per_1k: row.input_token_cost_microusd_per_1k,
        output_token_cost_microusd_per_1k: row.output_token_cost_microusd_per_1k,
        status: row.status,
        created_at: row.created_at,
        updated_at: row.updated_at,
    }
}

async fn list_access_policies(
    State(state): State<AuthState>,
    Extension(ids): Extension<RequestIds>,
    Path(organization_id): Path<Uuid>,
    headers: HeaderMap,
) -> Response {
    let session = match authenticate_session(&state, ids, &headers).await {
        Ok(s) => s,
        Err(r) => return r,
    };
    if let Err(r) = require_org_permission(
        &state,
        ids,
        &session,
        organization_id,
        OrganizationPermission::PoliciesRead,
    )
    .await
    {
        return r;
    }

    let rows: Vec<AccessPolicyRow> = match timeout(
        DB_QUERY_TIMEOUT,
        sqlx::query_as::<_, AccessPolicyRow>(
            "SELECT
                id, organization_id, application_id, provider_connection_id,
                allowed_modes, allowed_methods,
                allowed_routes, denied_routes, allowed_models, denied_models,
                status, created_at, updated_at
             FROM access_policies
             WHERE organization_id = $1
             ORDER BY created_at DESC",
        )
        .bind(organization_id)
        .fetch_all(state.db.pool()),
    )
    .await
    {
        Ok(Ok(rows)) => rows,
        Ok(Err(_)) | Err(_) => return ApiError::ServiceUnavailable.response(ids),
    };

    let items = rows.into_iter().map(map_access_policy).collect();
    let mut response = (StatusCode::OK, Json(AccessPolicyListResponse { items })).into_response();
    attach_refreshed_cookie(&mut response, &session);
    response
}

async fn upsert_access_policy(
    State(state): State<AuthState>,
    Extension(ids): Extension<RequestIds>,
    Path((organization_id, application_id, connection_id)): Path<(Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
    ApiJson(payload): ApiJson<UpsertAccessPolicyRequest>,
) -> Response {
    let session = match authenticate_session(&state, ids, &headers).await {
        Ok(s) => s,
        Err(r) => return r,
    };
    if !has_valid_csrf(&headers, &session) {
        return ApiError::CsrfRejected.response(ids);
    }
    if let Err(r) = require_org_permission(
        &state,
        ids,
        &session,
        organization_id,
        OrganizationPermission::PoliciesManage,
    )
    .await
    {
        return r;
    }

    let allowed_modes = match normalize_modes(payload.allowed_modes) {
        Ok(m) => m,
        Err(()) => return ApiError::BadRequest.response(ids),
    };
    let allowed_methods = match normalize_methods(payload.allowed_methods) {
        Ok(m) => m,
        Err(()) => return ApiError::BadRequest.response(ids),
    };
    let allowed_routes = match normalize_route_patterns(payload.allowed_routes) {
        Ok(v) => v,
        Err(()) => return ApiError::BadRequest.response(ids),
    };
    let denied_routes = match normalize_route_patterns(payload.denied_routes) {
        Ok(v) => v,
        Err(()) => return ApiError::BadRequest.response(ids),
    };
    let allowed_models = match normalize_model_patterns(payload.allowed_models) {
        Ok(v) => v,
        Err(()) => return ApiError::BadRequest.response(ids),
    };
    let denied_models = match normalize_model_patterns(payload.denied_models) {
        Ok(v) => v,
        Err(()) => return ApiError::BadRequest.response(ids),
    };
    let status = match payload.status.as_deref() {
        None | Some("active") => "active",
        Some("disabled") => "disabled",
        Some(_) => return ApiError::BadRequest.response(ids),
    };

    let mut tx = match timeout(DB_QUERY_TIMEOUT, state.db.pool().begin()).await {
        Ok(Ok(tx)) => tx,
        Ok(Err(_)) | Err(_) => return ApiError::ServiceUnavailable.response(ids),
    };

    let targets_exist: bool = match timeout(
        DB_QUERY_TIMEOUT,
        sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM applications WHERE id = $1 AND organization_id = $2)
                AND EXISTS (SELECT 1 FROM provider_connections WHERE id = $3 AND organization_id = $2)",
        )
        .bind(application_id)
        .bind(organization_id)
        .bind(connection_id)
        .fetch_one(&mut *tx),
    )
    .await
    {
        Ok(Ok(exists)) => exists,
        Ok(Err(_)) | Err(_) => return ApiError::ServiceUnavailable.response(ids),
    };
    if !targets_exist {
        return ApiError::NotFound.response(ids);
    }

    let row: AccessPolicyRow = match timeout(
        DB_QUERY_TIMEOUT,
        sqlx::query_as::<_, AccessPolicyRow>(
            "INSERT INTO access_policies (
                organization_id, application_id, provider_connection_id,
                allowed_modes, allowed_methods,
                allowed_routes, denied_routes, allowed_models, denied_models,
                status, created_by_user_id, updated_by_user_id
             )
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $11)
             ON CONFLICT (organization_id, application_id, provider_connection_id) DO UPDATE
             SET allowed_modes = EXCLUDED.allowed_modes,
                 allowed_methods = EXCLUDED.allowed_methods,
                 allowed_routes = EXCLUDED.allowed_routes,
                 denied_routes = EXCLUDED.denied_routes,
                 allowed_models = EXCLUDED.allowed_models,
                 denied_models = EXCLUDED.denied_models,
                 status = EXCLUDED.status,
                 updated_by_user_id = EXCLUDED.updated_by_user_id,
                 updated_at = now()
             RETURNING
                id, organization_id, application_id, provider_connection_id,
                allowed_modes, allowed_methods,
                allowed_routes, denied_routes, allowed_models, denied_models,
                status, created_at, updated_at",
        )
        .bind(organization_id)
        .bind(application_id)
        .bind(connection_id)
        .bind(&allowed_modes)
        .bind(&allowed_methods)
        .bind(json!(allowed_routes))
        .bind(json!(denied_routes))
        .bind(json!(allowed_models))
        .bind(json!(denied_models))
        .bind(status)
        .bind(session.user_id)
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
        "access_policy.upserted",
        "access_policy",
        Some(row.id.to_string()),
        json!({
            "application_id": application_id,
            "provider_connection_id": connection_id,
            "status": row.status,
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

    let mut response = (StatusCode::OK, Json(map_access_policy(row))).into_response();
    attach_refreshed_cookie(&mut response, &session);
    response
}

async fn delete_access_policy(
    State(state): State<AuthState>,
    Extension(ids): Extension<RequestIds>,
    Path((organization_id, application_id, connection_id)): Path<(Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
) -> Response {
    let session = match authenticate_session(&state, ids, &headers).await {
        Ok(s) => s,
        Err(r) => return r,
    };
    if !has_valid_csrf(&headers, &session) {
        return ApiError::CsrfRejected.response(ids);
    }
    if let Err(r) = require_org_permission(
        &state,
        ids,
        &session,
        organization_id,
        OrganizationPermission::PoliciesManage,
    )
    .await
    {
        return r;
    }

    let mut tx = match timeout(DB_QUERY_TIMEOUT, state.db.pool().begin()).await {
        Ok(Ok(tx)) => tx,
        Ok(Err(_)) | Err(_) => return ApiError::ServiceUnavailable.response(ids),
    };

    let deleted_id: Option<Uuid> = match timeout(
        DB_QUERY_TIMEOUT,
        sqlx::query_scalar(
            "DELETE FROM access_policies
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

    let audit = AuditEntry::with_ids(
        ids,
        Some(organization_id),
        Some(session.user_id),
        "access_policy.deleted",
        "access_policy",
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

async fn list_usage_policies(
    State(state): State<AuthState>,
    Extension(ids): Extension<RequestIds>,
    Path(organization_id): Path<Uuid>,
    Query(query): Query<ListUsagePoliciesQuery>,
    headers: HeaderMap,
) -> Response {
    let session = match authenticate_session(&state, ids, &headers).await {
        Ok(s) => s,
        Err(r) => return r,
    };
    if let Err(r) = require_org_permission(
        &state,
        ids,
        &session,
        organization_id,
        OrganizationPermission::PoliciesRead,
    )
    .await
    {
        return r;
    }

    if let Some(scope_type) = query.scope_type.as_deref() {
        if !is_valid_scope_type(scope_type) {
            return ApiError::BadRequest.response(ids);
        }
    }

    let rows: Vec<UsagePolicyRow> = match timeout(
        DB_QUERY_TIMEOUT,
        sqlx::query_as::<_, UsagePolicyRow>(
            "SELECT
                id, organization_id, scope_type, scope_id,
                requests_per_second, requests_per_minute, requests_per_hour,
                daily_request_limit, monthly_request_limit,
                monthly_budget_microusd, estimated_request_cost_microusd,
                input_token_cost_microusd_per_1k, output_token_cost_microusd_per_1k,
                status, created_at, updated_at
             FROM usage_policies
             WHERE organization_id = $1
               AND ($2::text IS NULL OR scope_type = $2)
               AND ($3::uuid IS NULL OR scope_id = $3)
             ORDER BY created_at DESC",
        )
        .bind(organization_id)
        .bind(query.scope_type)
        .bind(query.scope_id)
        .fetch_all(state.db.pool()),
    )
    .await
    {
        Ok(Ok(rows)) => rows,
        Ok(Err(_)) | Err(_) => return ApiError::ServiceUnavailable.response(ids),
    };

    let items = rows.into_iter().map(map_usage_policy).collect();
    let mut response = (StatusCode::OK, Json(UsagePolicyListResponse { items })).into_response();
    attach_refreshed_cookie(&mut response, &session);
    response
}

async fn upsert_usage_policy(
    State(state): State<AuthState>,
    Extension(ids): Extension<RequestIds>,
    Path((organization_id, scope_type, scope_id)): Path<(Uuid, String, Uuid)>,
    headers: HeaderMap,
    ApiJson(payload): ApiJson<UpsertUsagePolicyRequest>,
) -> Response {
    let session = match authenticate_session(&state, ids, &headers).await {
        Ok(s) => s,
        Err(r) => return r,
    };
    if !has_valid_csrf(&headers, &session) {
        return ApiError::CsrfRejected.response(ids);
    }
    if let Err(r) = require_org_permission(
        &state,
        ids,
        &session,
        organization_id,
        OrganizationPermission::PoliciesManage,
    )
    .await
    {
        return r;
    }

    if !is_valid_scope_type(&scope_type) {
        return ApiError::BadRequest.response(ids);
    }
    if validate_usage_policy_bounds(&payload).is_err() {
        return ApiError::BadRequest.response(ids);
    }
    let status = match payload.status.as_deref() {
        None | Some("active") => "active",
        Some("disabled") => "disabled",
        Some(_) => return ApiError::BadRequest.response(ids),
    };
    let estimated_cost = payload.estimated_request_cost_microusd.unwrap_or(10_000);
    let input_cost = payload.input_token_cost_microusd_per_1k.unwrap_or(1_000);
    let output_cost = payload.output_token_cost_microusd_per_1k.unwrap_or(3_000);

    let mut tx = match timeout(DB_QUERY_TIMEOUT, state.db.pool().begin()).await {
        Ok(Ok(tx)) => tx,
        Ok(Err(_)) | Err(_) => return ApiError::ServiceUnavailable.response(ids),
    };

    let target_exists: bool = match timeout(
        DB_QUERY_TIMEOUT,
        match scope_type.as_str() {
            "api_key" => sqlx::query_scalar(
                "SELECT EXISTS (
                     SELECT 1 FROM api_keys AS k
                     JOIN applications AS a ON a.id = k.application_id
                     WHERE k.id = $1 AND a.organization_id = $2
                 )",
            ),
            "application" => sqlx::query_scalar(
                "SELECT EXISTS (SELECT 1 FROM applications WHERE id = $1 AND organization_id = $2)",
            ),
            "application_service" => sqlx::query_scalar(
                "SELECT EXISTS (SELECT 1 FROM application_services WHERE id = $1 AND organization_id = $2)",
            ),
            "application_provider_connection" => sqlx::query_scalar(
                "SELECT EXISTS (SELECT 1 FROM application_provider_connections WHERE id = $1 AND organization_id = $2)",
            ),
            _ => sqlx::query_scalar(
                "SELECT EXISTS (SELECT 1 FROM provider_connections WHERE id = $1 AND organization_id = $2)",
            ),
        }
        .bind(scope_id)
        .bind(organization_id)
        .fetch_one(&mut *tx),
    )
    .await
    {
        Ok(Ok(exists)) => exists,
        Ok(Err(_)) | Err(_) => return ApiError::ServiceUnavailable.response(ids),
    };
    if !target_exists {
        return ApiError::NotFound.response(ids);
    }

    let row: UsagePolicyRow = match timeout(
        DB_QUERY_TIMEOUT,
        sqlx::query_as::<_, UsagePolicyRow>(
            "INSERT INTO usage_policies (
                organization_id, scope_type, scope_id,
                requests_per_second, requests_per_minute, requests_per_hour,
                daily_request_limit, monthly_request_limit,
                monthly_budget_microusd, estimated_request_cost_microusd,
                input_token_cost_microusd_per_1k, output_token_cost_microusd_per_1k,
                status, created_by_user_id, updated_by_user_id
             )
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $14)
             ON CONFLICT (organization_id, scope_type, scope_id) DO UPDATE
             SET requests_per_second = EXCLUDED.requests_per_second,
                 requests_per_minute = EXCLUDED.requests_per_minute,
                 requests_per_hour = EXCLUDED.requests_per_hour,
                 daily_request_limit = EXCLUDED.daily_request_limit,
                 monthly_request_limit = EXCLUDED.monthly_request_limit,
                 monthly_budget_microusd = EXCLUDED.monthly_budget_microusd,
                 estimated_request_cost_microusd = EXCLUDED.estimated_request_cost_microusd,
                 input_token_cost_microusd_per_1k = EXCLUDED.input_token_cost_microusd_per_1k,
                 output_token_cost_microusd_per_1k = EXCLUDED.output_token_cost_microusd_per_1k,
                 status = EXCLUDED.status,
                 updated_by_user_id = EXCLUDED.updated_by_user_id,
                 updated_at = now()
             RETURNING
                id, organization_id, scope_type, scope_id,
                requests_per_second, requests_per_minute, requests_per_hour,
                daily_request_limit, monthly_request_limit,
                monthly_budget_microusd, estimated_request_cost_microusd,
                input_token_cost_microusd_per_1k, output_token_cost_microusd_per_1k,
                status, created_at, updated_at",
        )
        .bind(organization_id)
        .bind(&scope_type)
        .bind(scope_id)
        .bind(payload.requests_per_second)
        .bind(payload.requests_per_minute)
        .bind(payload.requests_per_hour)
        .bind(payload.daily_request_limit)
        .bind(payload.monthly_request_limit)
        .bind(payload.monthly_budget_microusd)
        .bind(estimated_cost)
        .bind(input_cost)
        .bind(output_cost)
        .bind(status)
        .bind(session.user_id)
        .fetch_one(&mut *tx),
    )
    .await
    {
        Ok(Ok(row)) => row,
        Ok(Err(_)) | Err(_) => return ApiError::ServiceUnavailable.response(ids),
    };

    let app_service_meta: Option<(Uuid, String, String)> = if scope_type == "application_service" {
        match timeout(
            DB_QUERY_TIMEOUT,
            sqlx::query_as(
                "SELECT aps.application_id, a.name, p.slug
                 FROM application_services AS aps
                 JOIN applications AS a ON a.id = aps.application_id AND a.organization_id = aps.organization_id
                 JOIN providers AS p ON p.id = aps.provider_id
                 WHERE aps.organization_id = $1 AND aps.id = $2",
            )
            .bind(organization_id)
            .bind(scope_id)
            .fetch_optional(&mut *tx),
        )
        .await
        {
            Ok(row) => row.unwrap_or(None),
            Err(_) => None,
        }
    } else {
        None
    };

    let audit = AuditEntry::with_ids(
        ids,
        Some(organization_id),
        Some(session.user_id),
        "usage_policy.upserted",
        "usage_policy",
        Some(row.id.to_string()),
        json!({
            "scope_type": scope_type,
            "scope_id": scope_id,
            "status": row.status,
            "application_id": app_service_meta.as_ref().map(|(id, _, _)| id),
            "application_name": app_service_meta.as_ref().map(|(_, name, _)| name),
            "provider_slug": app_service_meta.as_ref().map(|(_, _, slug)| slug),
        }),
    )
    .with_dimensions(AuditDimensions {
        category: Some("policy"),
        menu: Some("applications"),
        service_slug: app_service_meta.as_ref().map(|(_, _, slug)| slug.as_str()),
        application_id: app_service_meta.as_ref().map(|(id, _, _)| *id),
        application_name: app_service_meta.as_ref().map(|(_, name, _)| name.as_str()),
        ..Default::default()
    });
    if !matches!(
        timeout(DB_QUERY_TIMEOUT, write_audit_tx(&mut tx, &audit)).await,
        Ok(Ok(()))
    ) {
        return ApiError::ServiceUnavailable.response(ids);
    }

    if !matches!(timeout(DB_QUERY_TIMEOUT, tx.commit()).await, Ok(Ok(()))) {
        return ApiError::ServiceUnavailable.response(ids);
    }

    let mut response = (StatusCode::OK, Json(map_usage_policy(row))).into_response();
    attach_refreshed_cookie(&mut response, &session);
    response
}

async fn delete_usage_policy(
    State(state): State<AuthState>,
    Extension(ids): Extension<RequestIds>,
    Path((organization_id, scope_type, scope_id)): Path<(Uuid, String, Uuid)>,
    headers: HeaderMap,
) -> Response {
    let session = match authenticate_session(&state, ids, &headers).await {
        Ok(s) => s,
        Err(r) => return r,
    };
    if !has_valid_csrf(&headers, &session) {
        return ApiError::CsrfRejected.response(ids);
    }
    if let Err(r) = require_org_permission(
        &state,
        ids,
        &session,
        organization_id,
        OrganizationPermission::PoliciesManage,
    )
    .await
    {
        return r;
    }

    if !is_valid_scope_type(&scope_type) {
        return ApiError::BadRequest.response(ids);
    }

    let mut tx = match timeout(DB_QUERY_TIMEOUT, state.db.pool().begin()).await {
        Ok(Ok(tx)) => tx,
        Ok(Err(_)) | Err(_) => return ApiError::ServiceUnavailable.response(ids),
    };

    let deleted_id: Option<Uuid> = match timeout(
        DB_QUERY_TIMEOUT,
        sqlx::query_scalar(
            "DELETE FROM usage_policies
             WHERE organization_id = $1 AND scope_type = $2 AND scope_id = $3
             RETURNING id",
        )
        .bind(organization_id)
        .bind(&scope_type)
        .bind(scope_id)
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

    let app_service_meta: Option<(Uuid, String, String)> = if scope_type == "application_service" {
        match timeout(
            DB_QUERY_TIMEOUT,
            sqlx::query_as(
                "SELECT aps.application_id, a.name, p.slug
                 FROM application_services AS aps
                 JOIN applications AS a ON a.id = aps.application_id AND a.organization_id = aps.organization_id
                 JOIN providers AS p ON p.id = aps.provider_id
                 WHERE aps.organization_id = $1 AND aps.id = $2",
            )
            .bind(organization_id)
            .bind(scope_id)
            .fetch_optional(&mut *tx),
        )
        .await
        {
            Ok(row) => row.unwrap_or(None),
            Err(_) => None,
        }
    } else {
        None
    };

    let audit = AuditEntry::with_ids(
        ids,
        Some(organization_id),
        Some(session.user_id),
        "usage_policy.deleted",
        "usage_policy",
        Some(deleted_id.to_string()),
        json!({
            "scope_type": scope_type,
            "scope_id": scope_id,
            "application_id": app_service_meta.as_ref().map(|(id, _, _)| id),
            "application_name": app_service_meta.as_ref().map(|(_, name, _)| name),
            "provider_slug": app_service_meta.as_ref().map(|(_, _, slug)| slug),
        }),
    )
    .with_dimensions(AuditDimensions {
        category: Some("policy"),
        menu: Some("applications"),
        service_slug: app_service_meta.as_ref().map(|(_, _, slug)| slug.as_str()),
        application_id: app_service_meta.as_ref().map(|(id, _, _)| *id),
        application_name: app_service_meta.as_ref().map(|(_, name, _)| name.as_str()),
        ..Default::default()
    });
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

async fn get_budget_status(
    State(state): State<AuthState>,
    Extension(ids): Extension<RequestIds>,
    Path((organization_id, policy_id)): Path<(Uuid, Uuid)>,
    headers: HeaderMap,
) -> Response {
    let session = match authenticate_session(&state, ids, &headers).await {
        Ok(s) => s,
        Err(r) => return r,
    };
    if let Err(r) = require_org_permission(
        &state,
        ids,
        &session,
        organization_id,
        OrganizationPermission::PoliciesRead,
    )
    .await
    {
        return r;
    }

    let now = OffsetDateTime::now_utc();
    let period_month = format!("{:04}-{:02}", now.year(), u8::from(now.month()));

    let monthly_budget: Option<Option<i64>> = match timeout(
        DB_QUERY_TIMEOUT,
        sqlx::query_scalar(
            "SELECT monthly_budget_microusd
             FROM usage_policies
             WHERE organization_id = $1 AND id = $2",
        )
        .bind(organization_id)
        .bind(policy_id)
        .fetch_optional(state.db.pool()),
    )
    .await
    {
        Ok(Ok(row)) => row,
        Ok(Err(_)) | Err(_) => return ApiError::ServiceUnavailable.response(ids),
    };
    let Some(monthly_budget_microusd) = monthly_budget else {
        return ApiError::NotFound.response(ids);
    };

    let ledger: Option<(i64, i64)> = match timeout(
        DB_QUERY_TIMEOUT,
        sqlx::query_as::<_, (i64, i64)>(
            "SELECT
                COALESCE(bp.settled_microusd, 0),
                COALESCE((
                    SELECT SUM(br.reserved_microusd)::bigint
                    FROM budget_reservations AS br
                    WHERE br.usage_policy_id = $1
                      AND br.period_month = $2
                      AND br.status = 'reserved'
                      AND br.expires_at > now()
                ), 0)
             FROM budget_periods AS bp
             WHERE bp.usage_policy_id = $1 AND bp.period_month = $2",
        )
        .bind(policy_id)
        .bind(&period_month)
        .fetch_optional(state.db.pool()),
    )
    .await
    {
        Ok(Ok(row)) => row,
        Ok(Err(_)) | Err(_) => return ApiError::ServiceUnavailable.response(ids),
    };

    let (settled_microusd, reserved_microusd) = ledger.unwrap_or((0, 0));
    let remaining_microusd = monthly_budget_microusd.map(|limit| {
        limit
            .saturating_sub(settled_microusd)
            .saturating_sub(reserved_microusd)
            .max(0)
    });

    let mut response = (
        StatusCode::OK,
        Json(BudgetStatusResponse {
            usage_policy_id: policy_id,
            period_month,
            monthly_budget_microusd,
            reserved_microusd,
            settled_microusd,
            remaining_microusd,
        }),
    )
        .into_response();
    attach_refreshed_cookie(&mut response, &session);
    response
}

fn is_valid_scope_type(raw: &str) -> bool {
    matches!(
        raw,
        "api_key"
            | "application"
            | "provider_connection"
            | "application_service"
            | "application_provider_connection"
    )
}

fn normalize_modes(raw: Option<Vec<String>>) -> Result<Vec<String>, ()> {
    let items = raw.unwrap_or_else(|| vec!["transparent".to_owned(), "unified".to_owned()]);
    if items.is_empty() || items.len() > 2 {
        return Err(());
    }
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        let mode = item.trim().to_ascii_lowercase();
        if !matches!(mode.as_str(), "transparent" | "unified") {
            return Err(());
        }
        if !out.contains(&mode) {
            out.push(mode);
        }
    }
    Ok(out)
}

fn normalize_methods(raw: Option<Vec<String>>) -> Result<Vec<String>, ()> {
    let items = raw.unwrap_or_else(|| {
        vec![
            "GET".to_owned(),
            "HEAD".to_owned(),
            "POST".to_owned(),
            "PUT".to_owned(),
            "PATCH".to_owned(),
            "DELETE".to_owned(),
            "OPTIONS".to_owned(),
        ]
    });
    if items.is_empty() || items.len() > 7 {
        return Err(());
    }
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        let m = item.trim().to_ascii_uppercase();
        if !matches!(
            m.as_str(),
            "GET" | "HEAD" | "POST" | "PUT" | "PATCH" | "DELETE" | "OPTIONS"
        ) {
            return Err(());
        }
        if !out.contains(&m) {
            out.push(m);
        }
    }
    Ok(out)
}

fn normalize_route_patterns(raw: Option<Vec<String>>) -> Result<Vec<String>, ()> {
    let items = raw.unwrap_or_default();
    if items.len() > MAX_ROUTE_PATTERNS {
        return Err(());
    }
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        let p = item.trim();
        if !p.starts_with('/')
            || p.len() > MAX_PATTERN_LEN
            || p.contains("..")
            || p.contains("//")
            || p.contains('?')
            || p.contains('#')
            || p.strip_suffix('*').unwrap_or(p).contains('*')
            || p.chars().any(|c| c.is_control() || c.is_whitespace())
        {
            return Err(());
        }
        if !out.iter().any(|existing| existing == p) {
            out.push(p.to_owned());
        }
    }
    Ok(out)
}

fn normalize_model_patterns(raw: Option<Vec<String>>) -> Result<Vec<String>, ()> {
    let items = raw.unwrap_or_default();
    if items.len() > MAX_MODEL_PATTERNS {
        return Err(());
    }
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        let m = item.trim();
        if m.is_empty()
            || m.len() > MAX_PATTERN_LEN
            || m.contains("..")
            || m.contains('?')
            || m.contains('#')
            || m.contains('@')
            || m.contains('\\')
            || m.strip_suffix('*').unwrap_or(m).contains('*')
            || !m.bytes().all(|b| (0x21..=0x7e).contains(&b))
        {
            return Err(());
        }
        if !out.iter().any(|existing| existing == m) {
            out.push(m.to_owned());
        }
    }
    Ok(out)
}

fn validate_usage_policy_bounds(req: &UpsertUsagePolicyRequest) -> Result<(), ()> {
    let has_any_limit = req.requests_per_second.is_some()
        || req.requests_per_minute.is_some()
        || req.requests_per_hour.is_some()
        || req.daily_request_limit.is_some()
        || req.monthly_request_limit.is_some()
        || req.monthly_budget_microusd.is_some();
    if !has_any_limit {
        return Err(());
    }
    if let Some(rps) = req.requests_per_second {
        if !(1..=100_000).contains(&rps) {
            return Err(());
        }
    }
    if let Some(rpm) = req.requests_per_minute {
        if !(1..=6_000_000).contains(&rpm) {
            return Err(());
        }
    }
    if let Some(rph) = req.requests_per_hour {
        if !(1..=360_000_000).contains(&rph) {
            return Err(());
        }
    }
    if let Some(daily) = req.daily_request_limit {
        if !(1..=1_000_000_000).contains(&daily) {
            return Err(());
        }
    }
    if let Some(monthly) = req.monthly_request_limit {
        if !(1..=10_000_000_000).contains(&monthly) {
            return Err(());
        }
    }
    if let Some(budget) = req.monthly_budget_microusd {
        if !(1..=1_000_000_000_000).contains(&budget) {
            return Err(());
        }
    }
    if let Some(est) = req.estimated_request_cost_microusd {
        if !(0..=1_000_000_000_000).contains(&est) {
            return Err(());
        }
    }
    if let Some(in_rate) = req.input_token_cost_microusd_per_1k {
        if !(0..=100_000_000).contains(&in_rate) {
            return Err(());
        }
    }
    if let Some(out_rate) = req.output_token_cost_microusd_per_1k {
        if !(0..=100_000_000).contains(&out_rate) {
            return Err(());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_access_and_usage_policy_inputs() {
        assert_eq!(
            normalize_modes(Some(vec![" unified ".to_owned(), "unified".to_owned()])).unwrap(),
            vec!["unified"]
        );
        assert!(normalize_modes(Some(vec!["invalid".to_owned()])).is_err());

        assert_eq!(
            normalize_methods(Some(vec!["post".to_owned(), "POST".to_owned()])).unwrap(),
            vec!["POST"]
        );
        assert!(normalize_methods(Some(vec!["TRACE".to_owned()])).is_err());

        assert_eq!(
            normalize_route_patterns(Some(vec!["/v1/*".to_owned()])).unwrap(),
            vec!["/v1/*"]
        );
        assert!(normalize_route_patterns(Some(vec!["v1/models".to_owned()])).is_err());
        assert!(normalize_route_patterns(Some(vec!["/../secret".to_owned()])).is_err());
        assert!(normalize_route_patterns(Some(vec!["/v1/*/bad".to_owned()])).is_err());

        assert!(normalize_model_patterns(Some(vec!["openai/gpt-4o-*".to_owned()])).is_ok());
        assert!(normalize_model_patterns(Some(vec!["bad model".to_owned()])).is_err());
        assert!(normalize_model_patterns(Some(vec!["gpt-*-mini".to_owned()])).is_err());

        let valid_usage = UpsertUsagePolicyRequest {
            requests_per_second: Some(10),
            requests_per_minute: None,
            requests_per_hour: Some(1200),
            daily_request_limit: Some(100),
            monthly_request_limit: None,
            monthly_budget_microusd: Some(50_000),
            estimated_request_cost_microusd: Some(10_000),
            input_token_cost_microusd_per_1k: Some(1_000),
            output_token_cost_microusd_per_1k: Some(3_000),
            status: None,
        };
        assert!(validate_usage_policy_bounds(&valid_usage).is_ok());

        let empty_usage = UpsertUsagePolicyRequest {
            requests_per_second: None,
            requests_per_minute: None,
            requests_per_hour: None,
            daily_request_limit: None,
            monthly_request_limit: None,
            monthly_budget_microusd: None,
            estimated_request_cost_microusd: None,
            input_token_cost_microusd_per_1k: None,
            output_token_cost_microusd_per_1k: None,
            status: None,
        };
        assert!(validate_usage_policy_bounds(&empty_usage).is_err());
    }
}
