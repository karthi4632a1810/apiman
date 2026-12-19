use super::{
    applications::{
        active_service_slugs_tx, derive_app_slug, scopes_for_service_slugs, validate_app_password,
    },
    organizations::require_org_permission,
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
    crypto::hash_app_password,
    http::{ApiError, RequestIds},
    wati::{OPERATIONS, Operation},
};
use axum::{
    Extension, Json, Router,
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::{FromRow, PgPool, Row, postgres::PgRow};
use time::{Duration, OffsetDateTime, format_description::well_known::Rfc3339};
use tokio::time::timeout;
use uuid::Uuid;

pub fn router(state: AuthState) -> Router {
    Router::new()
        .route(
            "/organizations/{organization_id}/assistant",
            post(assistant),
        )
        .route(
            "/organizations/{organization_id}/provider-apps",
            get(list_provider_apps).post(create_provider_app),
        )
        .route(
            "/organizations/{organization_id}/applications/{application_id}/password",
            post(update_application_password),
        )
        .route(
            "/organizations/{organization_id}/analytics/summary",
            get(get_analytics_summary),
        )
        .route(
            "/organizations/{organization_id}/analytics/applications",
            get(get_application_activity),
        )
        .route(
            "/organizations/{organization_id}/analytics/requests",
            get(list_analytics_requests),
        )
        .route(
            "/organizations/{organization_id}/analytics/wati-webhooks",
            get(list_wati_webhook_events),
        )
        .with_state(state)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ListProviderAppsQuery {
    provider_slug: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CreateProviderAppRequest {
    provider_slug: String,
    name: String,
    password: String,
    provider_connection_id: Option<Uuid>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct UpdateAppPasswordRequest {
    password: String,
    provider_slug: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AnalyticsSummaryQuery {
    provider_slug: Option<String>,
    application_id: Option<Uuid>,
    operation: Option<String>,
    wati_channel: Option<String>,
    days: Option<i64>,
    from: Option<String>,
    to: Option<String>,
    interval: Option<String>,
    timezone: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ApplicationActivityQuery {
    interval: Option<String>,
    from: String,
    to: String,
    timezone: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AnalyticsRequestsQuery {
    provider_slug: Option<String>,
    application_id: Option<Uuid>,
    template_name: Option<String>,
    outcome: Option<String>,
    operation: Option<String>,
    wati_channel: Option<String>,
    from: Option<String>,
    to: Option<String>,
    before_id: Option<Uuid>,
    limit: Option<i64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WatiWebhookEventsQuery {
    application_id: Option<Uuid>,
    include_unmatched: Option<bool>,
    event_type: Option<String>,
    status: Option<String>,
    from: Option<String>,
    to: Option<String>,
    before_id: Option<Uuid>,
    limit: Option<i64>,
}

#[derive(Serialize)]
struct ProviderAppItem {
    application_id: Uuid,
    organization_id: Uuid,
    name: String,
    slug: String,
    status: String,
    provider_slug: String,
    provider_connection_id: Uuid,
    connection_name: String,
    connection_status: String,
    gateway_path_prefix: String,
    has_password_key: bool,
    #[serde(with = "time::serde::rfc3339::option")]
    last_used_at: Option<OffsetDateTime>,
    total_calls: i64,
    success_calls: i64,
    failed_calls: i64,
    #[serde(with = "time::serde::rfc3339")]
    created_at: OffsetDateTime,
}

#[derive(Serialize)]
struct ProviderAppListResponse {
    items: Vec<ProviderAppItem>,
}

#[derive(Serialize)]
struct UpdatePasswordResponse {
    application_id: Uuid,
    updated: bool,
}

#[derive(Serialize, Deserialize, FromRow)]
struct SeriesPoint {
    bucket: String,
    total_calls: i64,
    success_calls: i64,
    failed_calls: i64,
}

#[derive(Serialize, Deserialize, FromRow)]
struct ServiceSeriesPoint {
    bucket: String,
    series_key: String,
    total_calls: i64,
    success_calls: i64,
    failed_calls: i64,
}

#[derive(Serialize, FromRow)]
struct ApplicationActivity {
    application_id: Uuid,
    name: String,
    slug: String,
    #[sqlx(json)]
    series: Vec<SeriesPoint>,
    #[sqlx(json)]
    service_series: Vec<ServiceSeriesPoint>,
}

#[derive(Serialize)]
struct ApplicationActivityResponse {
    items: Vec<ApplicationActivity>,
}

#[derive(Serialize, FromRow)]
struct AnalyticsTotals {
    total_calls: i64,
    success_calls: i64,
    failed_calls: i64,
    #[sqlx(skip)]
    success_rate_pct: f64,
    avg_latency_ms: f64,
}

#[derive(Serialize, FromRow)]
struct ProviderBreakdownItem {
    provider_slug: String,
    total_calls: i64,
    success_calls: i64,
    failed_calls: i64,
    avg_latency_ms: f64,
}

#[derive(Serialize, FromRow)]
struct AppBreakdownItem {
    application_id: Uuid,
    application_slug: String,
    provider_slug: String,
    total_calls: i64,
    success_calls: i64,
    failed_calls: i64,
    avg_latency_ms: f64,
}

#[derive(Serialize, FromRow)]
struct TemplateBreakdownItem {
    template_name: String,
    provider_slug: String,
    total_calls: i64,
    success_calls: i64,
    failed_calls: i64,
    avg_latency_ms: f64,
    #[serde(with = "time::serde::rfc3339")]
    last_called_at: OffsetDateTime,
}

#[derive(Serialize, FromRow)]
struct EndpointBreakdownItem {
    method: String,
    route_path: String,
    provider_slug: String,
    #[sqlx(skip)]
    operation_id: Option<&'static str>,
    #[sqlx(skip)]
    operation_name: Option<&'static str>,
    total_calls: i64,
    success_calls: i64,
    failed_calls: i64,
    avg_latency_ms: f64,
}

#[derive(Serialize, FromRow)]
struct FailureBreakdownItem {
    error_code: String,
    failure_reason: String,
    #[sqlx(rename = "total_calls")]
    count: i64,
    #[sqlx(rename = "last_called_at")]
    #[serde(with = "time::serde::rfc3339")]
    last_seen_at: OffsetDateTime,
}

#[derive(Serialize, Default, FromRow)]
struct WatiDeliverySummary {
    queued: i64,
    sent: i64,
    delivered: i64,
    read: i64,
    replied: i64,
    failed: i64,
    webhook_events: i64,
    event_statuses: serde_json::Value,
}

#[derive(Serialize)]
struct AnalyticsSummaryResponse {
    window_days: i64,
    totals: AnalyticsTotals,
    series: Vec<SeriesPoint>,
    service_series: Vec<ServiceSeriesPoint>,
    wati_delivery: WatiDeliverySummary,
    by_provider: Vec<ProviderBreakdownItem>,
    by_application: Vec<AppBreakdownItem>,
    by_template: Vec<TemplateBreakdownItem>,
    by_endpoint: Vec<EndpointBreakdownItem>,
    by_failure: Vec<FailureBreakdownItem>,
}

#[derive(Serialize, FromRow)]
struct RequestLogItem {
    can_view_exchange: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    exchange: Option<serde_json::Value>,
    provider_connection_id: Option<Uuid>,
    environment_id: Option<Uuid>,
    id: Uuid,
    request_id: Uuid,
    correlation_id: Uuid,
    application_id: Uuid,
    application_slug: String,
    provider_slug: String,
    mode: String,
    method: String,
    route_path: String,
    template_name: Option<String>,
    http_status: i32,
    upstream_status: Option<i32>,
    success: bool,
    error_code: Option<String>,
    failure_reason: Option<String>,
    latency_ms: i32,
    delivery_status: Option<String>,
    wati_local_message_id: Option<String>,
    wati_message_id: Option<String>,
    whatsapp_message_id: Option<String>,
    delivery_failed_code: Option<String>,
    delivery_failed_detail: Option<String>,
    last_webhook_event: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    webhook_received_at: Option<OffsetDateTime>,
    #[serde(with = "time::serde::rfc3339")]
    created_at: OffsetDateTime,
}

#[derive(Serialize)]
struct AnalyticsRequestsResponse {
    items: Vec<RequestLogItem>,
}

#[derive(Serialize, FromRow)]
struct WatiWebhookEventItem {
    sender_slug: Option<String>,
    id: Uuid,
    application_id: Option<Uuid>,
    application_slug: Option<String>,
    request_id: Option<Uuid>,
    event_type: String,
    status_string: Option<String>,
    normalized_status: Option<String>,
    local_message_id: Option<String>,
    wati_message_id: Option<String>,
    whatsapp_message_id: Option<String>,
    template_name: Option<String>,
    failed_code: Option<String>,
    failed_detail: Option<String>,
    #[serde(with = "time::serde::rfc3339")]
    received_at: OffsetDateTime,
}

#[derive(Serialize)]
struct WatiWebhookEventsResponse {
    items: Vec<WatiWebhookEventItem>,
}

#[derive(FromRow)]
struct ProviderAppRow {
    application_id: Uuid,
    organization_id: Uuid,
    name: String,
    slug: String,
    status: String,
    provider_slug: String,
    provider_connection_id: Uuid,
    connection_name: String,
    connection_status: String,
    has_password_key: bool,
    last_used_at: Option<OffsetDateTime>,
    total_calls: i64,
    success_calls: i64,
    failed_calls: i64,
    created_at: OffsetDateTime,
}

#[derive(FromRow)]
struct ConnectionChoiceRow {
    id: Uuid,
    name: String,
    status: String,
    provider_status: String,
}

async fn list_provider_apps(
    State(state): State<AuthState>,
    Extension(ids): Extension<RequestIds>,
    Path(organization_id): Path<Uuid>,
    Query(query): Query<ListProviderAppsQuery>,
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
        OrganizationPermission::ApplicationsRead,
    )
    .await
    {
        return r;
    }
    if let Err(r) = require_org_permission(
        &state,
        ids,
        &session,
        organization_id,
        OrganizationPermission::ProvidersRead,
    )
    .await
    {
        return r;
    }

    let provider_slug = match query.provider_slug.as_deref() {
        Some(raw) => match normalize_provider_slug(raw) {
            Some(slug) => Some(slug),
            None => return ApiError::BadRequest.response(ids),
        },
        None => None,
    };

    let rows: Vec<ProviderAppRow> = match timeout(
        DB_QUERY_TIMEOUT,
        sqlx::query_as::<_, ProviderAppRow>(
            "SELECT
                a.id AS application_id,
                a.organization_id,
                a.name,
                a.slug,
                a.status,
                p.slug AS provider_slug,
                c.id AS provider_connection_id,
                c.name AS connection_name,
                CASE WHEN apc.status='active' AND p.status='active' THEN c.status ELSE 'disabled' END AS connection_status,
                EXISTS (
                    SELECT 1 FROM api_keys AS k
                    WHERE k.application_id = a.id
                      AND k.key_prefix = 'app_pwd'
                      AND k.status = 'active'
                ) AS has_password_key,
                (
                    SELECT max(k.last_used_at) FROM api_keys AS k
                    WHERE k.application_id = a.id AND k.status = 'active'
                ) AS last_used_at,
                coalesce((
                    SELECT count(*) FROM gateway_request_logs AS g
                    WHERE g.organization_id = a.organization_id
                      AND g.application_id = a.id
                      AND g.provider_slug = p.slug
                ), 0)::bigint AS total_calls,
                coalesce((
                    SELECT count(*) FROM gateway_request_logs AS g
                    WHERE g.organization_id = a.organization_id
                      AND g.application_id = a.id
                      AND g.provider_slug = p.slug
                      AND g.success = true
                ), 0)::bigint AS success_calls,
                coalesce((
                    SELECT count(*) FROM gateway_request_logs AS g
                    WHERE g.organization_id = a.organization_id
                      AND g.application_id = a.id
                      AND g.provider_slug = p.slug
                      AND g.success = false
                ), 0)::bigint AS failed_calls,
                a.created_at
             FROM applications AS a
             JOIN application_provider_connections AS apc
               ON apc.organization_id = a.organization_id AND apc.application_id = a.id
             JOIN provider_connections AS c
               ON c.organization_id = apc.organization_id AND c.id = apc.provider_connection_id
             JOIN providers AS p
               ON p.id = c.provider_id
             WHERE a.organization_id = $1
               AND a.deleted_at IS NULL
               AND ($2::text IS NULL OR p.slug = $2)
             ORDER BY a.created_at DESC",
        )
        .bind(organization_id)
        .bind(provider_slug)
        .fetch_all(state.db.pool()),
    )
    .await
    {
        Ok(Ok(rows)) => rows,
        Ok(Err(_)) | Err(_) => return ApiError::ServiceUnavailable.response(ids),
    };

    let items = rows
        .into_iter()
        .map(|row| {
            let gateway_path_prefix = format!("/{}/{}/api/", row.provider_slug, row.slug);
            ProviderAppItem {
                application_id: row.application_id,
                organization_id: row.organization_id,
                name: row.name,
                slug: row.slug,
                status: row.status,
                provider_slug: row.provider_slug,
                provider_connection_id: row.provider_connection_id,
                connection_name: row.connection_name,
                connection_status: row.connection_status,
                gateway_path_prefix,
                has_password_key: row.has_password_key,
                last_used_at: row.last_used_at,
                total_calls: row.total_calls,
                success_calls: row.success_calls,
                failed_calls: row.failed_calls,
                created_at: row.created_at,
            }
        })
        .collect();

    let mut response = (StatusCode::OK, Json(ProviderAppListResponse { items })).into_response();
    attach_refreshed_cookie(&mut response, &session);
    response
}

async fn create_provider_app(
    State(state): State<AuthState>,
    Extension(ids): Extension<RequestIds>,
    Path(organization_id): Path<Uuid>,
    headers: HeaderMap,
    ApiJson(payload): ApiJson<CreateProviderAppRequest>,
) -> Response {
    let session = match authenticate_session(&state, ids, &headers).await {
        Ok(s) => s,
        Err(r) => return r,
    };
    if !has_valid_csrf(&headers, &session) {
        return ApiError::CsrfRejected.response(ids);
    }
    for perm in [
        OrganizationPermission::ApplicationsManage,
        OrganizationPermission::ApiKeysManage,
        OrganizationPermission::ProvidersRead,
    ] {
        if let Err(r) = require_org_permission(&state, ids, &session, organization_id, perm).await {
            return r;
        }
    }

    let Some(provider_slug) = normalize_provider_slug(&payload.provider_slug) else {
        return ApiError::BadRequest.response(ids);
    };
    let Ok(app_name) = clean_name(&payload.name, "name") else {
        return ApiError::BadRequest.response(ids);
    };
    let Some(app_slug) = derive_app_slug(&app_name) else {
        return ApiError::BadRequest.response(ids);
    };
    let Some(password) = validate_app_password(&payload.password) else {
        return ApiError::BadRequest.response(ids);
    };

    let mut tx = match timeout(DB_QUERY_TIMEOUT, state.db.pool().begin()).await {
        Ok(Ok(tx)) => tx,
        Ok(Err(_)) | Err(_) => return ApiError::ServiceUnavailable.response(ids),
    };

    let connection = match payload.provider_connection_id {
        Some(conn_id) => {
            let row: Option<ConnectionChoiceRow> = match timeout(
                DB_QUERY_TIMEOUT,
                sqlx::query_as::<_, ConnectionChoiceRow>(
                    "SELECT c.id, c.name, c.status, p.status AS provider_status
                     FROM provider_connections AS c
                     JOIN providers AS p ON p.id = c.provider_id
                     WHERE c.organization_id = $1 AND c.id = $2 AND p.slug = $3",
                )
                .bind(organization_id)
                .bind(conn_id)
                .bind(&provider_slug)
                .fetch_optional(&mut *tx),
            )
            .await
            {
                Ok(Ok(row)) => row,
                Ok(Err(_)) | Err(_) => return ApiError::ServiceUnavailable.response(ids),
            };
            let Some(conn) = row else {
                return ApiError::NotFound.response(ids);
            };
            if conn.status != "active" || conn.provider_status != "active" {
                return ApiError::ProviderDisabled.response(ids);
            }
            conn
        }
        None => {
            let mut rows: Vec<ConnectionChoiceRow> = match timeout(
                DB_QUERY_TIMEOUT,
                sqlx::query_as::<_, ConnectionChoiceRow>(
                    "SELECT c.id, c.name, c.status, p.status AS provider_status
                     FROM provider_connections AS c
                     JOIN providers AS p ON p.id = c.provider_id
                     WHERE c.organization_id = $1
                       AND p.slug = $2
                       AND c.status = 'active'
                       AND p.status = 'active'
                     ORDER BY c.created_at ASC",
                )
                .bind(organization_id)
                .bind(&provider_slug)
                .fetch_all(&mut *tx),
            )
            .await
            {
                Ok(Ok(rows)) => rows,
                Ok(Err(_)) | Err(_) => return ApiError::ServiceUnavailable.response(ids),
            };
            match rows.len() {
                0 => return ApiError::NotFound.response(ids),
                1 => rows.pop().expect("len == 1"),
                _ => return ApiError::Conflict.response(ids),
            }
        }
    };

    #[derive(FromRow)]
    struct InsertedApp {
        id: Uuid,
        name: String,
        slug: String,
        status: String,
        created_at: OffsetDateTime,
    }

    let app_row: InsertedApp = match timeout(
        DB_QUERY_TIMEOUT,
        sqlx::query_as::<_, InsertedApp>(
            "INSERT INTO applications (organization_id, name, slug, description, status)
             VALUES ($1, $2, $3, $4, 'active')
             RETURNING id, name, slug, status, created_at",
        )
        .bind(organization_id)
        .bind(&app_name)
        .bind(&app_slug)
        .bind(format!("{provider_slug} gateway application"))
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

    let env_id: Uuid = match timeout(
        DB_QUERY_TIMEOUT,
        sqlx::query_scalar(
            "INSERT INTO application_environments (application_id, name, status)
             VALUES ($1, 'production', 'active')
             RETURNING id",
        )
        .bind(app_row.id)
        .fetch_one(&mut *tx),
    )
    .await
    {
        Ok(Ok(id)) => id,
        Ok(Err(_)) | Err(_) => return ApiError::ServiceUnavailable.response(ids),
    };

    if !matches!(
        timeout(
            DB_QUERY_TIMEOUT,
            sqlx::query(
                "INSERT INTO application_provider_connections (
                    organization_id, application_id, provider_connection_id, status, created_by_user_id
                 )
                 VALUES ($1, $2, $3, 'active', $4)",
            )
            .bind(organization_id)
            .bind(app_row.id)
            .bind(connection.id)
            .bind(session.user_id)
            .execute(&mut *tx),
        )
        .await,
        Ok(Ok(_))
    ) {
        return ApiError::ServiceUnavailable.response(ids);
    }

    if !matches!(
        timeout(
            DB_QUERY_TIMEOUT,
            sqlx::query(
                "INSERT INTO application_services (
                    organization_id, application_id, provider_id, provider_connection_id, status, created_by_user_id
                 )
                 SELECT $1, $2, pc.provider_id, pc.id, 'active', $3
                 FROM provider_connections AS pc
                 WHERE pc.organization_id = $1 AND pc.id = $4
                 ON CONFLICT (application_id, provider_id) DO UPDATE
                 SET status = 'active',
                     provider_connection_id = COALESCE(
                         application_services.provider_connection_id,
                         EXCLUDED.provider_connection_id
                     ),
                     updated_at = now()",
            )
            .bind(organization_id)
            .bind(app_row.id)
            .bind(session.user_id)
            .bind(connection.id)
            .execute(&mut *tx),
        )
        .await,
        Ok(Ok(_))
    ) {
        return ApiError::ServiceUnavailable.response(ids);
    }

    let key_hash = hash_app_password(app_row.id, password, &state.config.api_key_pepper);
    let scopes = json!(scopes_for_service_slugs(&[provider_slug.clone()]));

    if !matches!(
        timeout(
            DB_QUERY_TIMEOUT,
            sqlx::query(
                "INSERT INTO api_keys (
                    application_id, environment_id, name, key_prefix, key_hash, scopes, status, created_by_user_id
                 )
                 VALUES ($1, $2, 'App Bearer Password', 'app_pwd', $3, $4, 'active', $5)",
            )
            .bind(app_row.id)
            .bind(env_id)
            .bind(&key_hash)
            .bind(&scopes)
            .bind(session.user_id)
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
        "provider_app.created",
        "application",
        Some(app_row.id.to_string()),
        json!({
            "slug": app_row.slug,
            "provider_slug": provider_slug,
            "provider_connection_id": connection.id,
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

    let gateway_path_prefix = format!("/{provider_slug}/{}/api/", app_row.slug);
    let item = ProviderAppItem {
        application_id: app_row.id,
        organization_id,
        name: app_row.name,
        slug: app_row.slug,
        status: app_row.status,
        provider_slug,
        provider_connection_id: connection.id,
        connection_name: connection.name,
        connection_status: connection.status,
        gateway_path_prefix,
        has_password_key: true,
        last_used_at: None,
        total_calls: 0,
        success_calls: 0,
        failed_calls: 0,
        created_at: app_row.created_at,
    };

    let mut response = (StatusCode::CREATED, Json(item)).into_response();
    attach_refreshed_cookie(&mut response, &session);
    response
}

async fn update_application_password(
    State(state): State<AuthState>,
    Extension(ids): Extension<RequestIds>,
    Path((organization_id, application_id)): Path<(Uuid, Uuid)>,
    headers: HeaderMap,
    ApiJson(payload): ApiJson<UpdateAppPasswordRequest>,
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
        OrganizationPermission::ApplicationsManage,
    )
    .await
    {
        return r;
    }
    if let Err(r) = require_org_permission(
        &state,
        ids,
        &session,
        organization_id,
        OrganizationPermission::ApiKeysManage,
    )
    .await
    {
        return r;
    }

    let Some(password) = validate_app_password(&payload.password) else {
        return ApiError::BadRequest.response(ids);
    };
    let explicit_provider = match payload.provider_slug.as_deref() {
        Some(raw) => match normalize_provider_slug(raw) {
            Some(slug) => Some(slug),
            None => return ApiError::BadRequest.response(ids),
        },
        None => None,
    };

    let mut tx = match timeout(DB_QUERY_TIMEOUT, state.db.pool().begin()).await {
        Ok(Ok(tx)) => tx,
        Ok(Err(_)) | Err(_) => return ApiError::ServiceUnavailable.response(ids),
    };

    // Serialize rotations so two concurrent submissions cannot leave two active passwords.
    match timeout(
        DB_QUERY_TIMEOUT,
        sqlx::query_scalar::<_, Uuid>(
            "SELECT id FROM applications WHERE id = $1 AND organization_id = $2 FOR UPDATE",
        )
        .bind(application_id)
        .bind(organization_id)
        .fetch_optional(&mut *tx),
    )
    .await
    {
        Ok(Ok(Some(_))) => {}
        Ok(Ok(None)) => return ApiError::NotFound.response(ids),
        _ => return ApiError::ServiceUnavailable.response(ids),
    }

    let env_id: Uuid = match timeout(
        DB_QUERY_TIMEOUT,
        sqlx::query_scalar(
            "SELECT id FROM application_environments
             WHERE application_id = $1
             ORDER BY CASE WHEN name = 'production' THEN 0 ELSE 1 END, created_at ASC
             LIMIT 1",
        )
        .bind(application_id)
        .fetch_optional(&mut *tx),
    )
    .await
    {
        Ok(Ok(Some(id))) => id,
        Ok(Ok(None)) => match timeout(
            DB_QUERY_TIMEOUT,
            sqlx::query_scalar(
                "INSERT INTO application_environments (application_id, name, status)
                 VALUES ($1, 'production', 'active')
                 RETURNING id",
            )
            .bind(application_id)
            .fetch_one(&mut *tx),
        )
        .await
        {
            Ok(Ok(id)) => id,
            Ok(Err(_)) | Err(_) => return ApiError::ServiceUnavailable.response(ids),
        },
        Ok(Err(_)) | Err(_) => return ApiError::ServiceUnavailable.response(ids),
    };

    let scopes = if let Some(slug) = explicit_provider {
        scopes_for_service_slugs(&[slug])
    } else {
        let assigned_slugs =
            match active_service_slugs_tx(&mut tx, organization_id, application_id).await {
                Ok(rows) => rows,
                Err(()) => return ApiError::ServiceUnavailable.response(ids),
            };
        scopes_for_service_slugs(&assigned_slugs)
    };

    let key_hash = hash_app_password(application_id, password, &state.config.api_key_pepper);
    let same_active: bool = match timeout(
        DB_QUERY_TIMEOUT,
        sqlx::query_scalar(
            "SELECT EXISTS (
                 SELECT 1
                 FROM api_keys
                 WHERE application_id = $1
                   AND key_prefix = 'app_pwd'
                   AND status = 'active'
                   AND key_hash = $2
             )",
        )
        .bind(application_id)
        .bind(&key_hash)
        .fetch_one(&mut *tx),
    )
    .await
    {
        Ok(Ok(exists)) => exists,
        Ok(Err(_)) | Err(_) => return ApiError::ServiceUnavailable.response(ids),
    };
    if same_active {
        return ApiError::Conflict.response(ids);
    }

    if !matches!(
        timeout(
            DB_QUERY_TIMEOUT,
            sqlx::query(
                "DELETE FROM api_keys
                 WHERE application_id = $1
                   AND key_prefix = 'app_pwd'
                   AND status != 'active'",
            )
            .bind(application_id)
            .execute(&mut *tx),
        )
        .await,
        Ok(Ok(_))
    ) {
        return ApiError::ServiceUnavailable.response(ids);
    }

    if !matches!(
        timeout(
            DB_QUERY_TIMEOUT,
            sqlx::query(
                "UPDATE api_keys
                 SET status = 'revoked',
                     revoked_at = now(),
                     revoked_by_user_id = $1,
                     revocation_reason = 'password_rotated'
                 WHERE application_id = $2
                   AND key_prefix = 'app_pwd'
                   AND status = 'active'",
            )
            .bind(session.user_id)
            .bind(application_id)
            .execute(&mut *tx),
        )
        .await,
        Ok(Ok(_))
    ) {
        return ApiError::ServiceUnavailable.response(ids);
    }

    match timeout(
        DB_QUERY_TIMEOUT,
        sqlx::query(
            "INSERT INTO api_keys (
                application_id, environment_id, name, key_prefix, key_hash, scopes, status, created_by_user_id
             )
             VALUES ($1, $2, 'App Bearer Password', 'app_pwd', $3, $4, 'active', $5) ON CONFLICT (key_hash) DO NOTHING",
        )
        .bind(application_id)
        .bind(env_id)
        .bind(&key_hash)
        .bind(json!(&scopes))
        .bind(session.user_id)
        .execute(&mut *tx),
    )
    .await
    {
        Ok(Ok(row)) if row.rows_affected() == 1 => {}
        Ok(Ok(_)) => return ApiError::Conflict.response(ids),
        _ => return ApiError::ServiceUnavailable.response(ids),
    }

    let audit = AuditEntry::with_ids(
        ids,
        Some(organization_id),
        Some(session.user_id),
        "application.password_updated",
        "application",
        Some(application_id.to_string()),
        json!({ "scopes": scopes }),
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
        Json(UpdatePasswordResponse {
            application_id,
            updated: true,
        }),
    )
        .into_response();
    attach_refreshed_cookie(&mut response, &session);
    response
}

const MAX_RANGE_DAYS: i64 = 3660;
const MAX_DETAIL_DAYS: i64 = 32;

#[derive(Clone, Copy)]
struct CallWindow {
    from: OffsetDateTime,
    to: OffsetDateTime,
}

impl CallWindow {
    fn parse(from: Option<&str>, to: Option<&str>) -> Result<Option<Self>, ApiError> {
        match (from, to) {
            (None, None) => Ok(None),
            (Some(start), Some(end)) => {
                let from =
                    OffsetDateTime::parse(start, &Rfc3339).map_err(|_| ApiError::BadRequest)?;
                let to = OffsetDateTime::parse(end, &Rfc3339).map_err(|_| ApiError::BadRequest)?;
                if to <= from || to - from > Duration::days(MAX_RANGE_DAYS) {
                    return Err(ApiError::BadRequest);
                }
                Ok(Some(Self { from, to }))
            }
            _ => Err(ApiError::BadRequest),
        }
    }

    fn summary(query: &AnalyticsSummaryQuery) -> Result<Self, ApiError> {
        let window = match Self::parse(query.from.as_deref(), query.to.as_deref())? {
            Some(_) if query.days.is_some() => return Err(ApiError::BadRequest),
            Some(window) => window,
            None => {
                let to = OffsetDateTime::now_utc();
                let days = query.days.unwrap_or(30).clamp(1, 90);
                Self {
                    from: to - Duration::days(days),
                    to,
                }
            }
        };
        match query.interval.as_deref().unwrap_or("day") {
            "hour" if window.days() <= MAX_DETAIL_DAYS => Ok(window),
            "day" | "month" | "year" => Ok(window),
            _ => Err(ApiError::BadRequest),
        }
    }

    fn days(self) -> i64 {
        let length = self.to - self.from;
        let days = length.whole_days();
        days + i64::from(length > Duration::days(days))
    }
}

fn normalize_wati_channel(
    provider: Option<&str>,
    raw: Option<&str>,
) -> Result<Option<&'static str>, ApiError> {
    match raw.map(str::trim).filter(|s| !s.is_empty()) {
        None | Some("all") => Ok(None),
        Some("sent") if provider == Some("wati") => Ok(Some("sent")),
        Some("webhook") if provider == Some("wati") => Ok(Some("webhook")),
        Some("sent_webhook") if provider == Some("wati") => Ok(Some("sent_webhook")),
        _ => Err(ApiError::BadRequest),
    }
}

fn operation_filter(
    provider: Option<&str>,
    operation: Option<&str>,
) -> Result<Option<&'static Operation>, ApiError> {
    match operation {
        None => Ok(None),
        Some(id) if provider == Some("wati") => OPERATIONS
            .iter()
            .find(|op| op.id == id)
            .map(Some)
            .ok_or(ApiError::BadRequest),
        _ => Err(ApiError::BadRequest),
    }
}

// Use the database's time zone rules for the whole date range, including DST
// changes. Reject unknown names even when no requests match the filters.
async fn calendar_zone<'a>(pool: &PgPool, zone: Option<&'a str>) -> Result<&'a str, ApiError> {
    let name = match zone.unwrap_or("UTC") {
        "UTC" => return Ok("UTC"),
        // Intl implementations can return this alias even with modern tzdata.
        "Asia/Calcutta" => "Asia/Kolkata",
        name if !name.is_empty() && name.len() <= 100 => name,
        _ => return Err(ApiError::BadRequest),
    };
    match timeout(
        DB_QUERY_TIMEOUT,
        sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS(SELECT 1 FROM pg_timezone_names WHERE name = $1)",
        )
        .bind(name)
        .fetch_one(pool),
    )
    .await
    {
        Ok(Ok(true)) => Ok(name),
        Ok(Ok(false)) => Err(ApiError::BadRequest),
        _ => Err(ApiError::ServiceUnavailable),
    }
}

async fn get_application_activity(
    State(state): State<AuthState>,
    Extension(ids): Extension<RequestIds>,
    Path(organization_id): Path<Uuid>,
    Query(query): Query<ApplicationActivityQuery>,
    headers: HeaderMap,
) -> Result<Response, Response> {
    let session = authenticate_session(&state, ids, &headers).await?;
    let role = require_org_permission(
        &state,
        ids,
        &session,
        organization_id,
        OrganizationPermission::UsageRead,
    )
    .await?;
    if !role.has_permission(OrganizationPermission::ApplicationsRead) {
        return Err(ApiError::Forbidden.response(ids));
    }
    let window = match CallWindow::parse(Some(&query.from), Some(&query.to)) {
        Ok(Some(window)) if window.days() <= MAX_DETAIL_DAYS => window,
        _ => return Err(ApiError::BadRequest.response(ids)),
    };
    let pool = state.db.pool();
    let zone = calendar_zone(pool, query.timezone.as_deref())
        .await
        .map_err(|e| e.response(ids))?;
    // Aggregate before joining so apps without calls are present, and multiple
    // provider connections or service buckets can never duplicate an application's traffic.
    let items = timeout(
        DB_QUERY_TIMEOUT,
        sqlx::query_as::<_, ApplicationActivity>(
            r#"WITH base_logs AS (
                   SELECT application_id,
                          date_trunc($5, created_at AT TIME ZONE $4) AS bucket,
                          CASE
                            WHEN provider_slug = 'wati' AND route_path IN (
                                '/api/ext/v3/webhooks',
                                '/api/ext/v3/webhooks/{id}',
                                '/api/ext/v3/webhooks/logs',
                                '/api/ext/v3/webhooks/test',
                                '/api/v2/webhookEndpoints'
                            ) THEN 'wati_webhook'
                            WHEN provider_slug = 'wati' THEN 'wati_sent'
                            ELSE provider_slug
                          END AS series_key,
                          success
                   FROM gateway_request_logs
                   WHERE organization_id = $1 AND created_at >= $2 AND created_at < $3
               ),
               daily AS (
                   SELECT application_id, bucket,
                          count(*) AS total_calls,
                          count(*) FILTER (WHERE success) AS success_calls,
                          count(*) FILTER (WHERE NOT success) AS failed_calls
                   FROM base_logs
                   GROUP BY application_id, bucket
               ),
               daily_agg AS (
                   SELECT application_id,
                          sum(total_calls)::bigint AS app_total,
                          json_agg(json_build_object(
                              'bucket', to_char(bucket, 'YYYY-MM-DD"T"HH24:MI:SS'),
                              'total_calls', total_calls,
                              'success_calls', success_calls,
                              'failed_calls', failed_calls
                          ) ORDER BY bucket) AS series
                   FROM daily
                   GROUP BY application_id
               ),
               svc_events AS (
                   SELECT application_id, bucket, series_key, success FROM base_logs
                   UNION ALL
                   SELECT receiver.id AS application_id,
                          date_trunc($5, received_at AT TIME ZONE $4) AS bucket,
                          'wati_events' AS series_key,
                          (normalized_status IS DISTINCT FROM 'failed') AS success
                   FROM wati_webhook_events w
                   JOIN applications receiver ON receiver.organization_id=w.organization_id AND receiver.is_builtin
                   WHERE w.organization_id = $1
                     AND received_at >= $2 AND received_at < $3
               ),
               svc_bucket AS (
                   SELECT application_id, bucket, series_key,
                          count(*) AS total_calls,
                          count(*) FILTER (WHERE success) AS success_calls,
                          count(*) FILTER (WHERE NOT success) AS failed_calls
                   FROM svc_events
                   GROUP BY application_id, bucket, series_key
               ),
               svc_agg AS (
                   SELECT application_id,
                          json_agg(json_build_object(
                              'bucket', to_char(bucket, 'YYYY-MM-DD"T"HH24:MI:SS'),
                              'series_key', series_key,
                              'total_calls', total_calls,
                              'success_calls', success_calls,
                              'failed_calls', failed_calls
                          ) ORDER BY bucket, series_key) AS service_series
                   FROM svc_bucket
                   GROUP BY application_id
               )
               SELECT a.id AS application_id, a.name, a.slug,
                      coalesce(d.series, '[]'::json) AS series,
                      coalesce(s.service_series, '[]'::json) AS service_series
               FROM applications a
               LEFT JOIN daily_agg d ON d.application_id = a.id
               LEFT JOIN svc_agg s ON s.application_id = a.id
               WHERE a.organization_id = $1
                 AND a.deleted_at IS NULL
               ORDER BY coalesce(d.app_total, 0) DESC, a.name, a.id"#,
        )
        .bind(organization_id)
        .bind(window.from)
        .bind(window.to)
        .bind(zone)
        .bind(match query.interval.as_deref() {
            Some("hour") => "hour",
            None | Some("day") => "day",
            _ => return Err(ApiError::BadRequest.response(ids)),
        })
        .fetch_all(pool),
    )
    .await
    .ok()
    .and_then(Result::ok)
    .ok_or_else(|| ApiError::ServiceUnavailable.response(ids))?;

    let mut response = Json(ApplicationActivityResponse { items }).into_response();
    attach_refreshed_cookie(&mut response, &session);
    Ok(response)
}

async fn get_analytics_summary(
    State(state): State<AuthState>,
    Extension(ids): Extension<RequestIds>,
    Path(organization_id): Path<Uuid>,
    Query(query): Query<AnalyticsSummaryQuery>,
    headers: HeaderMap,
) -> Result<Response, Response> {
    let session = authenticate_session(&state, ids, &headers).await?;
    require_org_permission(
        &state,
        ids,
        &session,
        organization_id,
        OrganizationPermission::UsageRead,
    )
    .await?;
    let window = CallWindow::summary(&query).map_err(|e| e.response(ids))?;
    let provider = query
        .provider_slug
        .as_deref()
        .map(|raw| normalize_provider_slug(raw).ok_or_else(|| ApiError::BadRequest.response(ids)))
        .transpose()?;
    let operation = operation_filter(provider.as_deref(), query.operation.as_deref())
        .map_err(|e| e.response(ids))?;
    let wati_channel = normalize_wati_channel(provider.as_deref(), query.wati_channel.as_deref())
        .map_err(|e| e.response(ids))?;
    let effective_wati_channel = if operation.is_some() {
        None
    } else {
        wati_channel
    };
    let pool = state.db.pool();
    let zone = calendar_zone(pool, query.timezone.as_deref())
        .await
        .map_err(|e| e.response(ids))?;
    let interval = query.interval.as_deref().unwrap_or("day");
    let include_webhook_events = (provider.is_none() || provider.as_deref() == Some("wati"))
        && operation.is_none()
        && !matches!(effective_wati_channel, Some("sent"));

    // Run the filtered grouping-sets scan, per-service line series, and WATI delivery status
    // summary concurrently under the DB query timeout.
    let summary_fut = timeout(
        DB_QUERY_TIMEOUT,
        sqlx::query(
            r#"WITH calls AS (
                   SELECT application_id, application_slug, provider_slug, method, route_path,
                          template_name, success, created_at, latency_ms,
                          date_trunc($8, created_at AT TIME ZONE $9) AS local_bucket,
                          CASE WHEN NOT success THEN coalesce(error_code, 'UNKNOWN') END AS error_code,
                          CASE WHEN NOT success THEN coalesce(failure_reason, 'Request failed') END AS failure_reason
                   FROM gateway_request_logs
                   WHERE organization_id = $1 AND created_at >= $2 AND created_at < $3
                     AND ($4::text IS NULL OR provider_slug = $4)
                     AND ($5::uuid IS NULL OR application_id = $5)
                     AND ($6::text IS NULL OR (method = $6 AND route_path = $7))
                     AND (
                          $10::text IS NULL
                       OR ($10 = 'sent' AND provider_slug = 'wati' AND route_path IN (
                              '/api/v1/sendTemplateMessage', '/api/v1/sendTemplateMessages',
                              '/api/v2/sendTemplateMessage', '/api/v2/sendTemplateMessages',
                              '/api/ext/v3/messageTemplates/send', '/api/ext/v3/messageTemplates/schedule',
                              '/api/v1/sendSessionMessage/{target}', '/api/v1/sendSessionFile/{target}',
                              '/api/v1/sendSessionFileViaUrl/{target}', '/api/ext/v3/conversations/messages/text',
                              '/api/ext/v3/conversations/messages/file', '/api/ext/v3/conversations/messages/fileViaUrl',
                              '/api/ext/v3/conversations/messages/interactive', '/api/v1/sendDirectSendMessage/{whatsappNumber}',
                              '/api/v1/sendDirectSendMessages', '/api/v1/sendInteractiveCtaUrlMessage',
                              '/api/v1/sendInteractiveButtonsMessage', '/api/v1/sendInteractiveListMessage',
                              '/api/v1/order_details', '/api/v1/order_details_template',
                              '/api/v1/checkout_button_template', '/api/v1/broadcast/scheduleBroadcast',
                              '/api/v1/scheduleBroadcastFromSegment', '/api/v1/sendTemplateMessageCSV'
                          ))
                       OR ($10 = 'webhook' AND provider_slug = 'wati' AND route_path IN (
                              '/api/ext/v3/webhooks', '/api/ext/v3/webhooks/{id}',
                              '/api/ext/v3/webhooks/logs', '/api/ext/v3/webhooks/test',
                              '/api/v2/webhookEndpoints'
                          ))
                       OR ($10 = 'sent_webhook' AND provider_slug = 'wati' AND route_path IN (
                              '/api/v1/sendTemplateMessage', '/api/v1/sendTemplateMessages',
                              '/api/v2/sendTemplateMessage', '/api/v2/sendTemplateMessages',
                              '/api/ext/v3/messageTemplates/send', '/api/ext/v3/messageTemplates/schedule',
                              '/api/v1/sendSessionMessage/{target}', '/api/v1/sendSessionFile/{target}',
                              '/api/v1/sendSessionFileViaUrl/{target}', '/api/ext/v3/conversations/messages/text',
                              '/api/ext/v3/conversations/messages/file', '/api/ext/v3/conversations/messages/fileViaUrl',
                              '/api/ext/v3/conversations/messages/interactive', '/api/v1/sendDirectSendMessage/{whatsappNumber}',
                              '/api/v1/sendDirectSendMessages', '/api/v1/sendInteractiveCtaUrlMessage',
                              '/api/v1/sendInteractiveButtonsMessage', '/api/v1/sendInteractiveListMessage',
                              '/api/v1/order_details', '/api/v1/order_details_template',
                              '/api/v1/checkout_button_template', '/api/v1/broadcast/scheduleBroadcast',
                              '/api/v1/scheduleBroadcastFromSegment', '/api/v1/sendTemplateMessageCSV',
                              '/api/ext/v3/webhooks', '/api/ext/v3/webhooks/{id}',
                              '/api/ext/v3/webhooks/logs', '/api/ext/v3/webhooks/test',
                              '/api/v2/webhookEndpoints'
                          ))
                     )
               )
               SELECT CASE
                        WHEN grouping(local_bucket) = 0 THEN 'series'
                        WHEN grouping(application_id) = 0 THEN 'application'
                        WHEN grouping(template_name) = 0 THEN 'template'
                        WHEN grouping(method) = 0 THEN 'endpoint'
                        WHEN grouping(error_code) = 0 THEN 'failure'
                        WHEN grouping(provider_slug) = 0 THEN 'provider'
                        ELSE 'totals'
                      END AS dimension,
                      to_char(local_bucket, 'YYYY-MM-DD"T"HH24:MI:SS') AS bucket,
                      provider_slug, application_id, application_slug, template_name, method,
                      route_path, error_code, failure_reason,
                      count(*) AS total_calls,
                      count(*) FILTER (WHERE success) AS success_calls,
                      count(*) FILTER (WHERE NOT success) AS failed_calls,
                      coalesce(avg(latency_ms)::double precision, 0.0) AS avg_latency_ms,
                      max(created_at) AS last_called_at
               FROM calls
               GROUP BY GROUPING SETS (
                   (), (local_bucket), (provider_slug), (application_id, application_slug, provider_slug),
                   (template_name, provider_slug), (method, route_path, provider_slug), (error_code, failure_reason)
               )
               HAVING (grouping(template_name) = 1 OR template_name IS NOT NULL)
                  AND (grouping(error_code) = 1 OR error_code IS NOT NULL)
               ORDER BY local_bucket, total_calls DESC, application_slug, template_name, route_path,
                        method, provider_slug, last_called_at DESC, error_code, failure_reason"#,
        )
        .bind(organization_id)
        .bind(window.from)
        .bind(window.to)
        .bind(&provider)
        .bind(query.application_id)
        .bind(operation.map(|op| op.method))
        .bind(operation.map(|op| op.path))
        .bind(interval)
        .bind(zone)
        .bind(effective_wati_channel)
        .fetch_all(pool),
    );

    let service_series_fut = timeout(
        DB_QUERY_TIMEOUT,
        sqlx::query_as::<_, ServiceSeriesPoint>(
            r#"WITH combined AS (
                   SELECT date_trunc($8, created_at AT TIME ZONE $9) AS local_bucket,
                          CASE
                            WHEN provider_slug = 'wati' AND route_path IN (
                                '/api/ext/v3/webhooks', '/api/ext/v3/webhooks/{id}',
                                '/api/ext/v3/webhooks/logs', '/api/ext/v3/webhooks/test',
                                '/api/v2/webhookEndpoints'
                            ) THEN 'wati_webhook'
                            WHEN provider_slug = 'wati' THEN 'wati_sent'
                            ELSE provider_slug
                          END AS series_key,
                          success
                   FROM gateway_request_logs
                   WHERE organization_id = $1 AND created_at >= $2 AND created_at < $3
                     AND ($4::text IS NULL OR provider_slug = $4)
                     AND ($5::uuid IS NULL OR application_id = $5)
                     AND ($6::text IS NULL OR (method = $6 AND route_path = $7))
                     AND (
                          $10::text IS NULL
                       OR ($10 = 'sent' AND provider_slug = 'wati' AND route_path IN (
                              '/api/v1/sendTemplateMessage', '/api/v1/sendTemplateMessages',
                              '/api/v2/sendTemplateMessage', '/api/v2/sendTemplateMessages',
                              '/api/ext/v3/messageTemplates/send', '/api/ext/v3/messageTemplates/schedule',
                              '/api/v1/sendSessionMessage/{target}', '/api/v1/sendSessionFile/{target}',
                              '/api/v1/sendSessionFileViaUrl/{target}', '/api/ext/v3/conversations/messages/text',
                              '/api/ext/v3/conversations/messages/file', '/api/ext/v3/conversations/messages/fileViaUrl',
                              '/api/ext/v3/conversations/messages/interactive', '/api/v1/sendDirectSendMessage/{whatsappNumber}',
                              '/api/v1/sendDirectSendMessages', '/api/v1/sendInteractiveCtaUrlMessage',
                              '/api/v1/sendInteractiveButtonsMessage', '/api/v1/sendInteractiveListMessage',
                              '/api/v1/order_details', '/api/v1/order_details_template',
                              '/api/v1/checkout_button_template', '/api/v1/broadcast/scheduleBroadcast',
                              '/api/v1/scheduleBroadcastFromSegment', '/api/v1/sendTemplateMessageCSV'
                          ))
                       OR ($10 = 'webhook' AND provider_slug = 'wati' AND route_path IN (
                              '/api/ext/v3/webhooks', '/api/ext/v3/webhooks/{id}',
                              '/api/ext/v3/webhooks/logs', '/api/ext/v3/webhooks/test',
                              '/api/v2/webhookEndpoints'
                          ))
                       OR ($10 = 'sent_webhook' AND provider_slug = 'wati' AND route_path IN (
                              '/api/v1/sendTemplateMessage', '/api/v1/sendTemplateMessages',
                              '/api/v2/sendTemplateMessage', '/api/v2/sendTemplateMessages',
                              '/api/ext/v3/messageTemplates/send', '/api/ext/v3/messageTemplates/schedule',
                              '/api/v1/sendSessionMessage/{target}', '/api/v1/sendSessionFile/{target}',
                              '/api/v1/sendSessionFileViaUrl/{target}', '/api/ext/v3/conversations/messages/text',
                              '/api/ext/v3/conversations/messages/file', '/api/ext/v3/conversations/messages/fileViaUrl',
                              '/api/ext/v3/conversations/messages/interactive', '/api/v1/sendDirectSendMessage/{whatsappNumber}',
                              '/api/v1/sendDirectSendMessages', '/api/v1/sendInteractiveCtaUrlMessage',
                              '/api/v1/sendInteractiveButtonsMessage', '/api/v1/sendInteractiveListMessage',
                              '/api/v1/order_details', '/api/v1/order_details_template',
                              '/api/v1/checkout_button_template', '/api/v1/broadcast/scheduleBroadcast',
                              '/api/v1/scheduleBroadcastFromSegment', '/api/v1/sendTemplateMessageCSV',
                              '/api/ext/v3/webhooks', '/api/ext/v3/webhooks/{id}',
                              '/api/ext/v3/webhooks/logs', '/api/ext/v3/webhooks/test',
                              '/api/v2/webhookEndpoints'
                          ))
                     )
                   UNION ALL
                   SELECT date_trunc($8, received_at AT TIME ZONE $9) AS local_bucket,
                          'wati_events' AS series_key,
                          (normalized_status IS DISTINCT FROM 'failed') AS success
                   FROM wati_webhook_events w
                   JOIN applications receiver ON receiver.organization_id=w.organization_id AND receiver.is_builtin
                   WHERE $11::boolean
                     AND w.organization_id = $1
                     AND received_at >= $2 AND received_at < $3
                     AND ($5::uuid IS NULL OR receiver.id = $5)
               )
               SELECT to_char(local_bucket, 'YYYY-MM-DD"T"HH24:MI:SS') AS bucket,
                      series_key,
                      count(*) AS total_calls,
                      count(*) FILTER (WHERE success) AS success_calls,
                      count(*) FILTER (WHERE NOT success) AS failed_calls
               FROM combined
               GROUP BY local_bucket, series_key
               ORDER BY local_bucket, series_key"#,
        )
        .bind(organization_id)
        .bind(window.from)
        .bind(window.to)
        .bind(&provider)
        .bind(query.application_id)
        .bind(operation.map(|op| op.method))
        .bind(operation.map(|op| op.path))
        .bind(interval)
        .bind(zone)
        .bind(effective_wati_channel)
        .bind(include_webhook_events)
        .fetch_all(pool),
    );

    // The shared endpoint receives callbacks for the organization. The event's
    // application_id still identifies the sender for delivery reconciliation.
    let wati_delivery_fut = timeout(
        DB_QUERY_TIMEOUT,
        sqlx::query_as::<_, WatiDeliverySummary>(
            r#"WITH incoming AS (
                   SELECT coalesce(w.normalized_status,'unknown') AS status, count(*) AS n
                   FROM wati_webhook_events w
                   JOIN applications receiver ON receiver.organization_id=w.organization_id AND receiver.is_builtin
                   WHERE $7 AND w.organization_id=$1 AND w.received_at >= $2 AND w.received_at < $3
                     AND ($4::uuid IS NULL OR receiver.id=$4)
                   GROUP BY 1
                )
                SELECT
                   count(*) FILTER (WHERE delivery_status = 'queued') AS queued,
                   count(*) FILTER (WHERE delivery_status = 'sent') AS sent,
                   count(*) FILTER (WHERE delivery_status = 'delivered') AS delivered,
                   count(*) FILTER (WHERE delivery_status = 'read') AS read,
                   count(*) FILTER (WHERE delivery_status = 'replied') AS replied,
                   count(*) FILTER (WHERE delivery_status = 'failed') AS failed,
                   (SELECT coalesce(sum(n),0)::bigint FROM incoming) AS webhook_events,
                   (SELECT coalesce(jsonb_object_agg(status,n),'{}'::jsonb) FROM incoming) AS event_statuses
                FROM gateway_request_logs
                WHERE organization_id=$1 AND created_at >= $2 AND created_at < $3
                  AND provider_slug='wati' AND ($4::uuid IS NULL OR application_id=$4)
                  AND ($5::text IS NULL OR (method=$5 AND route_path=$6))
                  AND $8"#,
        )
        .bind(organization_id)
        .bind(window.from)
        .bind(window.to)
        .bind(query.application_id)
        .bind(operation.map(|op| op.method))
        .bind(operation.map(|op| op.path))
        .bind(include_webhook_events)
        .bind(
            (provider.is_none() || provider.as_deref() == Some("wati"))
                && effective_wati_channel != Some("webhook"),
        )
        .fetch_one(pool),
    );

    let (summary_res, service_series_res, wati_delivery_res) =
        tokio::join!(summary_fut, service_series_fut, wati_delivery_fut);

    let rows = summary_res
        .map_err(|_| ApiError::ServiceUnavailable.response(ids))?
        .map_err(|_| ApiError::ServiceUnavailable.response(ids))?;
    let service_series = service_series_res
        .map_err(|_| ApiError::ServiceUnavailable.response(ids))?
        .map_err(|_| ApiError::ServiceUnavailable.response(ids))?;
    let wati_delivery = wati_delivery_res
        .map_err(|_| ApiError::ServiceUnavailable.response(ids))?
        .map_err(|_| ApiError::ServiceUnavailable.response(ids))?;

    let summary = summarize(rows, window.days(), service_series, wati_delivery)
        .map_err(|_| ApiError::ServiceUnavailable.response(ids))?;

    let mut response = Json(summary).into_response();
    attach_refreshed_cookie(&mut response, &session);
    Ok(response)
}

fn summarize(
    rows: Vec<PgRow>,
    window_days: i64,
    service_series: Vec<ServiceSeriesPoint>,
    wati_delivery: WatiDeliverySummary,
) -> Result<AnalyticsSummaryResponse, sqlx::Error> {
    let mut totals = None;
    let mut series = Vec::new();
    let mut by_provider = Vec::new();
    let mut by_application = Vec::new();
    let mut by_template = Vec::new();
    let mut by_endpoint = Vec::new();
    let mut by_failure = Vec::new();
    for row in rows {
        match row.try_get::<&str, _>("dimension")? {
            "series" => series.push(SeriesPoint::from_row(&row)?),
            "provider" => by_provider.push(ProviderBreakdownItem::from_row(&row)?),
            "application" => by_application.push(AppBreakdownItem::from_row(&row)?),
            "template" => by_template.push(TemplateBreakdownItem::from_row(&row)?),
            "failure" => by_failure.push(FailureBreakdownItem::from_row(&row)?),
            "endpoint" => {
                let mut endpoint = EndpointBreakdownItem::from_row(&row)?;
                if endpoint.provider_slug == "wati" {
                    let operation = OPERATIONS
                        .iter()
                        .find(|op| op.method == endpoint.method && op.path == endpoint.route_path);
                    endpoint.operation_id = operation.map(|op| op.id);
                    endpoint.operation_name = operation.map(|op| op.name);
                }
                by_endpoint.push(endpoint);
            }
            "totals" => totals = Some(AnalyticsTotals::from_row(&row)?),
            _ => return Err(sqlx::Error::Protocol("Unknown analytics dimension".into())),
        }
    }
    let mut totals = totals.ok_or(sqlx::Error::RowNotFound)?;
    totals.success_rate_pct = if totals.total_calls > 0 {
        (totals.success_calls as f64 * 1000.0 / totals.total_calls as f64).round() / 10.0
    } else {
        100.0
    };
    totals.avg_latency_ms = (totals.avg_latency_ms * 10.0).round() / 10.0;
    Ok(AnalyticsSummaryResponse {
        window_days,
        totals,
        series,
        service_series,
        wati_delivery,
        by_provider,
        by_application,
        by_template,
        by_endpoint,
        by_failure,
    })
}

async fn list_analytics_requests(
    State(state): State<AuthState>,
    Extension(ids): Extension<RequestIds>,
    Path(organization_id): Path<Uuid>,
    Query(query): Query<AnalyticsRequestsQuery>,
    headers: HeaderMap,
) -> Response {
    let session = match authenticate_session(&state, ids, &headers).await {
        Ok(s) => s,
        Err(r) => return r,
    };
    let role = match require_org_permission(
        &state,
        ids,
        &session,
        organization_id,
        OrganizationPermission::UsageRead,
    )
    .await
    {
        Ok(role) => role,
        Err(r) => return r,
    };
    let privileged = matches!(
        role,
        crate::auth::rbac::OrganizationRole::Owner | crate::auth::rbac::OrganizationRole::Admin
    );

    let limit = query.limit.unwrap_or(50).clamp(1, 200);
    let provider_slug = match query.provider_slug.as_deref() {
        Some(raw) => match normalize_provider_slug(raw) {
            Some(slug) => Some(slug),
            None => return ApiError::BadRequest.response(ids),
        },
        None => None,
    };
    let success_filter = match query.outcome.as_deref() {
        None | Some("") | Some("all") => None,
        Some("success") => Some(true),
        Some("failed") => Some(false),
        Some(_) => return ApiError::BadRequest.response(ids),
    };
    let template_name = query
        .template_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);

    let operation = match operation_filter(provider_slug.as_deref(), query.operation.as_deref()) {
        Ok(op) => op,
        Err(e) => return e.response(ids),
    };
    let wati_channel =
        match normalize_wati_channel(provider_slug.as_deref(), query.wati_channel.as_deref()) {
            Ok(c) => {
                if operation.is_some() {
                    None
                } else {
                    c
                }
            }
            Err(e) => return e.response(ids),
        };
    let window = match CallWindow::parse(query.from.as_deref(), query.to.as_deref()) {
        Ok(window) => window,
        Err(e) => return e.response(ids),
    };
    let items: Vec<RequestLogItem> = match timeout(
        DB_QUERY_TIMEOUT,
        sqlx::query_as::<_, RequestLogItem>(
            "SELECT
                id, request_id, correlation_id, application_id, application_slug, provider_connection_id, environment_id,
                provider_slug, mode, method, route_path, template_name,
                http_status, upstream_status, success, error_code, failure_reason,
                $13::boolean AS can_view_exchange,
                CASE WHEN $13 THEN exchange END AS exchange, latency_ms,
                delivery_status, wati_local_message_id, wati_message_id, whatsapp_message_id,
                delivery_failed_code, delivery_failed_detail, last_webhook_event, webhook_received_at,
                created_at
             FROM gateway_request_logs
             WHERE organization_id = $1
               AND ($2::text IS NULL OR provider_slug = $2)
               AND ($3::uuid IS NULL OR application_id = $3)
               AND ($4::text IS NULL OR template_name = $4)
               AND ($5::boolean IS NULL OR success = $5)
               AND ($7::text IS NULL OR (method = $7 AND route_path = $8))
               AND ($10::timestamptz IS NULL OR created_at >= $10)
               AND ($11::timestamptz IS NULL OR created_at < $11)
               AND ($9::uuid IS NULL OR (created_at, id) < (
                   SELECT created_at, id FROM gateway_request_logs WHERE organization_id=$1 AND id=$9))
               AND (
                    $12::text IS NULL
                 OR ($12 = 'sent' AND provider_slug = 'wati' AND route_path IN (
                        '/api/v1/sendTemplateMessage', '/api/v1/sendTemplateMessages',
                        '/api/v2/sendTemplateMessage', '/api/v2/sendTemplateMessages',
                        '/api/ext/v3/messageTemplates/send', '/api/ext/v3/messageTemplates/schedule',
                        '/api/v1/sendSessionMessage/{target}', '/api/v1/sendSessionFile/{target}',
                        '/api/v1/sendSessionFileViaUrl/{target}', '/api/ext/v3/conversations/messages/text',
                        '/api/ext/v3/conversations/messages/file', '/api/ext/v3/conversations/messages/fileViaUrl',
                        '/api/ext/v3/conversations/messages/interactive', '/api/v1/sendDirectSendMessage/{whatsappNumber}',
                        '/api/v1/sendDirectSendMessages', '/api/v1/sendInteractiveCtaUrlMessage',
                        '/api/v1/sendInteractiveButtonsMessage', '/api/v1/sendInteractiveListMessage',
                        '/api/v1/order_details', '/api/v1/order_details_template',
                        '/api/v1/checkout_button_template', '/api/v1/broadcast/scheduleBroadcast',
                        '/api/v1/scheduleBroadcastFromSegment', '/api/v1/sendTemplateMessageCSV'
                    ))
                 OR ($12 = 'webhook' AND provider_slug = 'wati' AND route_path IN (
                        '/api/ext/v3/webhooks', '/api/ext/v3/webhooks/{id}',
                        '/api/ext/v3/webhooks/logs', '/api/ext/v3/webhooks/test',
                        '/api/v2/webhookEndpoints'
                    ))
                 OR ($12 = 'sent_webhook' AND provider_slug = 'wati' AND route_path IN (
                        '/api/v1/sendTemplateMessage', '/api/v1/sendTemplateMessages',
                        '/api/v2/sendTemplateMessage', '/api/v2/sendTemplateMessages',
                        '/api/ext/v3/messageTemplates/send', '/api/ext/v3/messageTemplates/schedule',
                        '/api/v1/sendSessionMessage/{target}', '/api/v1/sendSessionFile/{target}',
                        '/api/v1/sendSessionFileViaUrl/{target}', '/api/ext/v3/conversations/messages/text',
                        '/api/ext/v3/conversations/messages/file', '/api/ext/v3/conversations/messages/fileViaUrl',
                        '/api/ext/v3/conversations/messages/interactive', '/api/v1/sendDirectSendMessage/{whatsappNumber}',
                        '/api/v1/sendDirectSendMessages', '/api/v1/sendInteractiveCtaUrlMessage',
                        '/api/v1/sendInteractiveButtonsMessage', '/api/v1/sendInteractiveListMessage',
                        '/api/v1/order_details', '/api/v1/order_details_template',
                        '/api/v1/checkout_button_template', '/api/v1/broadcast/scheduleBroadcast',
                        '/api/v1/scheduleBroadcastFromSegment', '/api/v1/sendTemplateMessageCSV',
                        '/api/ext/v3/webhooks', '/api/ext/v3/webhooks/{id}',
                        '/api/ext/v3/webhooks/logs', '/api/ext/v3/webhooks/test',
                        '/api/v2/webhookEndpoints'
                    ))
               )
             ORDER BY created_at DESC, id DESC
             LIMIT $6",
        )
        .bind(organization_id)
        .bind(&provider_slug)
        .bind(query.application_id)
        .bind(&template_name)
        .bind(success_filter)
        .bind(limit)
        .bind(operation.map(|op|op.method))
        .bind(operation.map(|op|op.path))
        .bind(query.before_id)
        .bind(window.map(|w| w.from))
        .bind(window.map(|w| w.to))
        .bind(wati_channel).bind(privileged)
        .fetch_all(state.db.pool()),
    )
    .await
    {
        Ok(Ok(rows)) => rows,
        Ok(Err(_)) | Err(_) => return ApiError::ServiceUnavailable.response(ids),
    };

    let mut response = (StatusCode::OK, Json(AnalyticsRequestsResponse { items })).into_response();
    attach_refreshed_cookie(&mut response, &session);
    response
}

async fn list_wati_webhook_events(
    State(state): State<AuthState>,
    Extension(ids): Extension<RequestIds>,
    Path(organization_id): Path<Uuid>,
    Query(query): Query<WatiWebhookEventsQuery>,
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
        OrganizationPermission::UsageRead,
    )
    .await
    {
        return r;
    }

    let limit = query.limit.unwrap_or(50).clamp(1, 200);
    let include_unmatched = query.include_unmatched.unwrap_or(true);
    let event_type = query
        .event_type
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty() && s.len() <= 80)
        .map(str::to_owned);
    let status = query
        .status
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty() && s.len() <= 40)
        .map(|s| s.to_ascii_lowercase());
    let window = match CallWindow::parse(query.from.as_deref(), query.to.as_deref()) {
        Ok(w) => w,
        Err(e) => return e.response(ids),
    };

    let items: Vec<WatiWebhookEventItem> = match timeout(
        DB_QUERY_TIMEOUT,
        sqlx::query_as::<_, WatiWebhookEventItem>(
            "SELECT
                w.id,
                receiver.id AS application_id,
                receiver.slug AS application_slug,
                a.slug AS sender_slug,
                w.request_id,
                w.event_type,
                w.status_string,
                w.normalized_status,
                w.local_message_id,
                w.wati_message_id,
                w.whatsapp_message_id,
                w.template_name,
                w.failed_code,
                w.failed_detail,
                w.received_at
             FROM wati_webhook_events AS w
             JOIN applications receiver ON receiver.organization_id=w.organization_id AND receiver.is_builtin
             LEFT JOIN applications AS a ON a.id = w.application_id AND a.organization_id=w.organization_id
             WHERE w.organization_id = $1
               AND ($2::uuid IS NULL OR receiver.id=$2)
               AND ($3::boolean OR w.application_id IS NOT NULL)
               AND ($4::text IS NULL OR w.event_type = $4)
               AND ($5::text IS NULL OR w.normalized_status = $5)
               AND ($7::timestamptz IS NULL OR w.received_at >= $7)
               AND ($8::timestamptz IS NULL OR w.received_at < $8)
               AND ($9::uuid IS NULL OR (w.received_at, w.id) < (
                   SELECT received_at, id FROM wati_webhook_events WHERE organization_id = $1 AND id = $9))
             ORDER BY w.received_at DESC, w.id DESC
             LIMIT $6",
        )
        .bind(organization_id)
        .bind(query.application_id)
        .bind(include_unmatched)
        .bind(&event_type)
        .bind(&status)
        .bind(limit)
        .bind(window.map(|w| w.from))
        .bind(window.map(|w| w.to))
        .bind(query.before_id)
        .fetch_all(state.db.pool()),
    )
    .await
    {
        Ok(Ok(rows)) => rows,
        Ok(Err(_)) | Err(_) => return ApiError::ServiceUnavailable.response(ids),
    };

    let mut response = (StatusCode::OK, Json(WatiWebhookEventsResponse { items })).into_response();
    attach_refreshed_cookie(&mut response, &session);
    response
}

fn normalize_provider_slug(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > 64 {
        return None;
    }
    if !trimmed
        .bytes()
        .next()
        .is_some_and(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
    {
        return None;
    }
    if !trimmed
        .bytes()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
    {
        return None;
    }
    Some(trimmed.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn custom_dates_require_two_ordered_instants_including_offsets() {
        let start = Some("2026-11-16T00:00:00+05:30");
        let same = Some("2026-11-15T18:30:00Z");
        assert!(CallWindow::parse(start, same).is_err());
        assert!(CallWindow::parse(start, None).is_err());
        assert!(CallWindow::parse(None, same).is_err());
        assert!(CallWindow::parse(start, Some("2026-11-16T09:00:00")).is_err());
        assert!(CallWindow::parse(start, Some("2037-01-01T00:00:00Z")).is_err());
        assert!(CallWindow::parse(None, None).unwrap().is_none());
        let short = CallWindow::parse(start, Some("2026-11-15T18:30:01Z"))
            .unwrap()
            .unwrap();
        assert_eq!(short.days(), 1);
        assert_eq!(short.to - short.from, Duration::seconds(1));
    }

    #[test]
    fn summary_windows_preserve_legacy_days_and_limit_hourly_buckets() {
        let window = |query| CallWindow::summary(&serde_json::from_value(query).unwrap());
        assert_eq!(window(json!({})).unwrap().days(), 30);
        assert_eq!(window(json!({"days": 200})).unwrap().days(), 90);
        assert_eq!(window(json!({"days": 0})).unwrap().days(), 1);
        assert!(window(json!({"interval":"week"})).is_err());
        assert!(window(json!({"interval":"hour","days":32})).is_ok());
        assert!(window(json!({"interval":"hour","days":33})).is_err());
        let mut custom = json!({
            "from": "2017-01-01T00:00:00Z",
            "to": "2027-01-01T00:00:00Z",
            "interval": "year"
        });
        assert_eq!(window(custom.clone()).unwrap().days(), 3652);
        custom["days"] = json!(30);
        assert!(window(custom).is_err());
    }

    #[test]
    fn wati_filters_only_accept_catalog_ids_with_an_explicit_provider() {
        let id = Some("messagetemplate_getmessagetemplates");
        assert!(operation_filter(None, id).is_err());
        assert!(operation_filter(Some("openai"), id).is_err());
        assert!(operation_filter(Some("wati"), Some("missing")).is_err());
        let list = operation_filter(Some("wati"), id).unwrap().unwrap();
        assert_eq!(list.method, "GET");
        assert_eq!(list.path, "/api/ext/v3/messageTemplates");

        assert_eq!(
            normalize_wati_channel(Some("wati"), Some("sent_webhook")).unwrap(),
            Some("sent_webhook")
        );
        assert_eq!(
            normalize_wati_channel(Some("wati"), Some("sent")).unwrap(),
            Some("sent")
        );
        assert_eq!(
            normalize_wati_channel(Some("wati"), Some("webhook")).unwrap(),
            Some("webhook")
        );
        assert_eq!(
            normalize_wati_channel(Some("wati"), Some("all")).unwrap(),
            None
        );
        assert!(normalize_wati_channel(Some("gemini"), Some("sent")).is_err());
    }

    #[test]
    fn derives_slugs_and_validates_app_passwords() {
        assert_eq!(derive_app_slug("ipreport").as_deref(), Some("ipreport"));
        assert_eq!(
            derive_app_slug("IP Report Alerts").as_deref(),
            Some("ip-report-alerts")
        );
        assert!(derive_app_slug("a").is_none());

        assert_eq!(
            validate_app_password("ipreport-pass-123"),
            Some("ipreport-pass-123")
        );
        assert!(validate_app_password("short").is_none());
        assert!(validate_app_password("bad pass word").is_none());
        assert!(validate_app_password("apm_reserved_prefix").is_none());
    }
}

#[derive(Deserialize)]
struct Question {
    #[serde(default)]
    context: String,
    question: String,
    screen: String,
}

async fn assistant(
    State(state): State<AuthState>,
    Extension(ids): Extension<RequestIds>,
    Path(org): Path<Uuid>,
    headers: HeaderMap,
    ApiJson(q): ApiJson<Question>,
) -> Result<Response, Response> {
    let session = authenticate_session(&state, ids, &headers).await?;
    if !has_valid_csrf(&headers, &session) {
        return Err(ApiError::CsrfRejected.response(ids));
    }
    require_org_permission(
        &state,
        ids,
        &session,
        org,
        OrganizationPermission::OrganizationManage,
    )
    .await?;
    if q.question.len() > 2000 || q.screen.len() > 80 || q.context.len() > 1200 {
        return Err(ApiError::BadRequest.response(ids));
    }
    let unavailable = || ApiError::ServiceUnavailable.response(ids);
    let key = std::env::var(format!("APIMAN_ASSISTANT_KEY_{}", org.simple()))
        .or_else(|_| std::env::var("APIMAN_ASSISTANT_KEY"))
        .map_err(|_| unavailable())?;
    let hash = apiman_shared::crypto::hash_api_key(&key, &state.config.api_key_pepper);
    let valid:bool=sqlx::query_scalar("SELECT EXISTS(SELECT FROM api_keys k JOIN applications a ON a.id=k.application_id WHERE a.organization_id=$1 AND a.is_builtin AND k.key_hash=$2 AND k.status='active')")
 .bind(org).bind(hash).fetch_one(state.db.pool()).await.map_err(|_|unavailable())?;
    if !valid {
        return Err(unavailable());
    }
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(std::time::Duration::from_secs(18))
        .build()
        .map_err(|_| unavailable())?;
    let url = std::env::var("APIMAN_ASSISTANT_GATEWAY")
        .unwrap_or_else(|_| "http://127.0.0.1:2008".into());
    for provider in ["groq", "gemini"] {
        let Ok(model) = std::env::var(format!("APIMAN_{}_MODEL", provider.to_uppercase())) else {
            continue;
        };
        let body = json!({"provider":provider,"model":model,"max_tokens":450,"messages":[
         {"role":"system","content":"You are a warm, sharp teammate helping someone inside the APIMAN dashboard. Talk like a real person in their language — use natural contractions, relaxed clear sentences, and everyday words. Never sound robotic, never read raw UI breadcrumbs, and never say 'As an AI'. Keep replies brief and helpful, and don't change the current screen for a greeting or simple explanation. Overview shows application traffic. Applications manages keys and services. Services manages providers. Analytics shows gateway calls by time, app, provider and outcome. The shared WATI webhook goes to apiman; incoming events are separate from outgoing webhook management calls, and the original sending app keeps delivery status. Docs describes APIs. You cannot see records or perform writes, and you must never invent counts or actions. Return only JSON with answer (natural human reply), screen (analytics, applications, services, overview, docs, audit or null), provider (groq, gemini, wati, sarvam or null), period (today, yesterday, week, day for 30 days, lastMonth or null), outcome (failed, success or all). Use analytics for usage questions."},
         {"role":"user","content":format!("Recent dashboard selections, oldest first: {}. Current screen {}. Question: {}",q.context,q.screen,q.question)}
        ]});
        let Ok(resp) = client
            .post(format!("{url}/api/ai/v1/chat/completions"))
            .bearer_auth(&key)
            .json(&body)
            .send()
            .await
        else {
            continue;
        };
        if !resp.status().is_success() {
            continue;
        }
        let Ok(data) = resp.json::<serde_json::Value>().await else {
            continue;
        };
        if let Some(text) = data
            .pointer("/choices/0/message/content")
            .and_then(|x| x.as_str())
        {
            if let Ok(plan) = serde_json::from_str::<serde_json::Value>(
                text.trim().trim_start_matches("```json").trim_matches('`'),
            ) {
                if plan["answer"].is_string() {
                    let mut response = Json(plan).into_response();
                    attach_refreshed_cookie(&mut response, &session);
                    return Ok(response);
                }
            }
        }
    }
    Err(unavailable())
}
