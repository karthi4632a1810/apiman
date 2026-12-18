use super::organizations::{clamp_limit, require_org_permission};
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
    Extension, Json,
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use sqlx::FromRow;
use time::OffsetDateTime;
use tokio::time::timeout;
use uuid::Uuid;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ListAuditLogsQuery {
    action: Option<String>,
    resource_type: Option<String>,
    category: Option<String>,
    menu: Option<String>,
    service_slug: Option<String>,
    application_id: Option<Uuid>,
    tab_state: Option<String>,
    search: Option<String>,
    before_id: Option<i64>,
    limit: Option<i64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RecordAuditActivityRequest {
    event_type: String,
    menu: String,
    tab_state: Option<String>,
    service_slug: Option<String>,
    application_id: Option<Uuid>,
    action_label: Option<String>,
    detail: Option<Value>,
}

#[derive(Serialize)]
struct AuditLogItem {
    id: i64,
    organization_id: Option<Uuid>,
    actor_user_id: Option<Uuid>,
    actor_email: Option<String>,
    actor_display_name: Option<String>,
    action: String,
    resource_type: String,
    resource_id: Option<String>,
    request_id: Option<String>,
    correlation_id: Option<String>,
    category: String,
    menu: Option<String>,
    service_slug: Option<String>,
    application_id: Option<Uuid>,
    application_name: Option<String>,
    tab_state: Option<String>,
    duration_seconds: Option<i64>,
    metadata: Value,
    #[serde(with = "time::serde::rfc3339")]
    created_at: OffsetDateTime,
}

#[derive(Serialize)]
struct AuditLogListResponse {
    items: Vec<AuditLogItem>,
    next_before_id: Option<i64>,
}

#[derive(FromRow)]
struct AuditLogRow {
    id: i64,
    organization_id: Option<Uuid>,
    actor_user_id: Option<Uuid>,
    actor_email: Option<String>,
    actor_display_name: Option<String>,
    action: String,
    resource_type: String,
    resource_id: Option<String>,
    request_id: Option<String>,
    correlation_id: Option<String>,
    category: String,
    menu: Option<String>,
    service_slug: Option<String>,
    application_id: Option<Uuid>,
    application_name: Option<String>,
    tab_state: Option<String>,
    duration_seconds: Option<i64>,
    metadata: Value,
    created_at: OffsetDateTime,
}

#[derive(FromRow)]
struct PresenceSessionRow {
    current_menu: String,
    menu_entered_at: OffsetDateTime,
    tab_state: String,
    state_changed_at: OffsetDateTime,
    live_seconds_total: i64,
    inactive_seconds_total: i64,
    current_service_slug: Option<String>,
    current_application_id: Option<Uuid>,
    current_application_name: Option<String>,
    last_heartbeat_at: OffsetDateTime,
}

#[derive(Serialize)]
struct ActivePresenceItem {
    session_id: Uuid,
    user_id: Uuid,
    actor_email: Option<String>,
    actor_display_name: Option<String>,
    current_menu: String,
    #[serde(with = "time::serde::rfc3339")]
    menu_entered_at: OffsetDateTime,
    menu_elapsed_seconds: i64,
    tab_state: String,
    effective_tab_state: String,
    #[serde(with = "time::serde::rfc3339")]
    state_changed_at: OffsetDateTime,
    state_elapsed_seconds: i64,
    live_seconds_total: i64,
    inactive_seconds_total: i64,
    current_service_slug: Option<String>,
    current_application_id: Option<Uuid>,
    current_application_name: Option<String>,
    #[serde(with = "time::serde::rfc3339")]
    last_heartbeat_at: OffsetDateTime,
}

#[derive(FromRow)]
struct ActivePresenceDbRow {
    session_id: Uuid,
    user_id: Uuid,
    actor_email: Option<String>,
    actor_display_name: Option<String>,
    current_menu: String,
    menu_entered_at: OffsetDateTime,
    tab_state: String,
    state_changed_at: OffsetDateTime,
    live_seconds_total: i64,
    inactive_seconds_total: i64,
    current_service_slug: Option<String>,
    current_application_id: Option<Uuid>,
    current_application_name: Option<String>,
    last_heartbeat_at: OffsetDateTime,
}

#[derive(Serialize, FromRow)]
struct MenuTimeSummary {
    menu: String,
    total_seconds: i64,
    visits: i64,
}

#[derive(Serialize, FromRow)]
struct CategoryCountItem {
    category: String,
    count: i64,
}

#[derive(Serialize)]
struct AuditActivitySummaryResponse {
    presence: Vec<ActivePresenceItem>,
    menu_totals: Vec<MenuTimeSummary>,
    category_counts: Vec<CategoryCountItem>,
}

fn clean_filter(raw: Option<&str>) -> Result<Option<String>, ()> {
    let Some(raw) = raw else {
        return Ok(None);
    };
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    let valid = trimmed.len() <= 64
        && trimmed
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'));
    if valid {
        Ok(Some(trimmed.to_owned()))
    } else {
        Err(())
    }
}

fn normalize_category(raw: Option<&str>) -> Result<Option<&'static str>, ()> {
    let Some(raw) = raw else {
        return Ok(None);
    };
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    match trimmed {
        "menu" => Ok(Some("menu")),
        "service" => Ok(Some("service")),
        "application" => Ok(Some("application")),
        "action" => Ok(Some("action")),
        "presence" => Ok(Some("presence")),
        "policy" => Ok(Some("policy")),
        "auth" => Ok(Some("auth")),
        _ => Err(()),
    }
}

fn normalize_menu(raw: &str) -> Option<&'static str> {
    match raw.trim() {
        "overview" => Some("overview"),
        "applications" => Some("applications"),
        "services" => Some("services"),
        "analytics" => Some("analytics"),
        "docs" => Some("docs"),
        "audit" => Some("audit"),
        _ => None,
    }
}

fn normalize_optional_menu(raw: Option<&str>) -> Result<Option<&'static str>, ()> {
    match raw {
        None => Ok(None),
        Some(s) if s.trim().is_empty() => Ok(None),
        Some(s) => normalize_menu(s).map(Some).ok_or(()),
    }
}

fn normalize_tab_state(raw: &str) -> Option<&'static str> {
    match raw.trim() {
        "live" => Some("live"),
        "inactive" => Some("inactive"),
        _ => None,
    }
}

fn normalize_optional_tab_state(raw: Option<&str>) -> Result<Option<&'static str>, ()> {
    match raw {
        None => Ok(None),
        Some(s) if s.trim().is_empty() => Ok(None),
        Some(s) => normalize_tab_state(s).map(Some).ok_or(()),
    }
}

fn normalize_service_slug(raw: Option<&str>) -> Result<Option<&'static str>, ()> {
    match raw {
        None => Ok(None),
        Some(s) if s.trim().is_empty() => Ok(None),
        Some(s) => match s.trim() {
            "wati" => Ok(Some("wati")),
            "gemini" => Ok(Some("gemini")),
            "groq" => Ok(Some("groq")),
            "openai" => Ok(Some("openai")),
            "openai_compatible" => Ok(Some("openai_compatible")),
            "openrouter" => Ok(Some("openrouter")),
            "sarvam" => Ok(Some("sarvam")),
            _ => Err(()),
        },
    }
}

fn normalize_event_type(raw: &str) -> Option<&'static str> {
    match raw.trim() {
        "menu_enter" => Some("menu_enter"),
        "service_open" => Some("service_open"),
        "app_open" => Some("app_open"),
        "action_click" => Some("action_click"),
        "tab_state" => Some("tab_state"),
        "heartbeat" => Some("heartbeat"),
        "session_end" => Some("session_end"),
        _ => None,
    }
}

fn clean_search(raw: Option<&str>) -> Result<Option<String>, ()> {
    let Some(raw) = raw else {
        return Ok(None);
    };
    if raw.chars().any(char::is_control) {
        return Err(());
    }
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    if trimmed.len() <= 64 {
        Ok(Some(trimmed.to_owned()))
    } else {
        Err(())
    }
}

fn clean_label(raw: Option<&str>) -> Result<Option<String>, ()> {
    let Some(raw) = raw else {
        return Ok(None);
    };
    if raw.chars().any(char::is_control) {
        return Err(());
    }
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    if trimmed.chars().count() <= 120 {
        Ok(Some(trimmed.to_owned()))
    } else {
        Err(())
    }
}

fn sanitize_detail(raw: Option<Value>) -> Result<Map<String, Value>, ()> {
    let Some(val) = raw else {
        return Ok(Map::new());
    };
    let Value::Object(map) = val else {
        return Err(());
    };
    if map.len() > 16 {
        return Err(());
    }
    let serialized = serde_json::to_string(&map).map_err(|_| ())?;
    if serialized.len() > 2048 {
        return Err(());
    }
    for (k, v) in &map {
        if k.is_empty() || k.len() > 48 || k.chars().any(char::is_control) {
            return Err(());
        }
        match v {
            Value::Null | Value::Bool(_) | Value::Number(_) => {}
            Value::String(s) if s.len() <= 256 && !s.chars().any(char::is_control) => {}
            _ => return Err(()),
        }
    }
    Ok(map)
}

fn format_duration_minutes_label(seconds: i64) -> String {
    let secs = seconds.max(0);
    let mins = secs / 60;
    let rem = secs % 60;
    if mins > 0 {
        format!("{mins}m {rem:02}s")
    } else {
        format!("{rem}s")
    }
}

fn menu_display_name(menu: &str) -> &'static str {
    match menu {
        "overview" => "Overview",
        "applications" => "Applications",
        "services" => "Services",
        "analytics" => "Analytics",
        "docs" => "Docs",
        "audit" => "Audit",
        _ => "Overview",
    }
}

pub(crate) async fn list_audit_logs(
    State(state): State<AuthState>,
    Extension(ids): Extension<RequestIds>,
    Path(organization_id): Path<Uuid>,
    headers: HeaderMap,
    Query(query): Query<ListAuditLogsQuery>,
) -> Response {
    let session = match authenticate_session(&state, ids, &headers).await {
        Ok(session) => session,
        Err(response) => return response,
    };
    let Ok(limit) = clamp_limit(query.limit) else {
        return ApiError::BadRequest.response(ids);
    };
    if query.before_id.is_some_and(|v| v <= 0) {
        return ApiError::BadRequest.response(ids);
    }
    let Ok(action) = clean_filter(query.action.as_deref()) else {
        return ApiError::BadRequest.response(ids);
    };
    let Ok(resource_type) = clean_filter(query.resource_type.as_deref()) else {
        return ApiError::BadRequest.response(ids);
    };
    let Ok(category) = normalize_category(query.category.as_deref()) else {
        return ApiError::BadRequest.response(ids);
    };
    let Ok(menu) = normalize_optional_menu(query.menu.as_deref()) else {
        return ApiError::BadRequest.response(ids);
    };
    let Ok(service_slug) = normalize_service_slug(query.service_slug.as_deref()) else {
        return ApiError::BadRequest.response(ids);
    };
    let Ok(tab_state) = normalize_optional_tab_state(query.tab_state.as_deref()) else {
        return ApiError::BadRequest.response(ids);
    };
    let Ok(search) = clean_search(query.search.as_deref()) else {
        return ApiError::BadRequest.response(ids);
    };
    if let Err(response) = require_org_permission(
        &state,
        ids,
        &session,
        organization_id,
        OrganizationPermission::AuditRead,
    )
    .await
    {
        return response;
    }

    let rows = match timeout(
        DB_QUERY_TIMEOUT,
        sqlx::query_as::<_, AuditLogRow>(
            "WITH base AS (
                SELECT
                    a.id,
                    a.organization_id,
                    a.actor_user_id,
                    u.email AS actor_email,
                    u.display_name AS actor_display_name,
                    a.action,
                    a.resource_type,
                    a.resource_id,
                    a.request_id,
                    a.correlation_id,
                    COALESCE(
                        a.category,
                        CASE
                            WHEN a.action LIKE 'auth.%' THEN 'auth'
                            WHEN a.action LIKE 'ui.tab_%' THEN 'presence'
                            WHEN a.action LIKE 'ui.menu_%' THEN 'menu'
                            WHEN a.action LIKE 'wati.%'
                                 OR a.resource_type IN ('provider_connection', 'provider') THEN 'service'
                            WHEN a.resource_type IN ('usage_policy', 'access_policy') THEN 'policy'
                            WHEN a.resource_type IN ('application', 'api_key', 'application_environment') THEN 'application'
                            ELSE 'action'
                        END
                    ) AS category,
                    COALESCE(
                        a.menu,
                        CASE
                            WHEN a.action LIKE 'wati.%'
                                 OR a.resource_type IN ('provider_connection', 'provider') THEN 'services'
                            WHEN a.resource_type IN ('application', 'api_key', 'application_environment', 'usage_policy', 'access_policy') THEN 'applications'
                            ELSE NULL
                        END
                    ) AS menu,
                    COALESCE(
                        a.service_slug,
                        NULLIF(a.metadata->>'provider_slug', ''),
                        NULLIF(a.metadata->>'service_slug', ''),
                        CASE WHEN a.action LIKE 'wati.%' THEN 'wati' ELSE NULL END
                    ) AS service_slug,
                    COALESCE(
                        a.application_id,
                        CASE
                            WHEN a.resource_type = 'application'
                             AND a.resource_id ~* '^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$'
                            THEN a.resource_id::uuid
                            ELSE NULL
                        END,
                        CASE
                            WHEN (a.metadata->>'application_id') ~* '^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$'
                            THEN (a.metadata->>'application_id')::uuid
                            ELSE NULL
                        END
                    ) AS application_id,
                    a.application_name AS raw_application_name,
                    COALESCE(a.tab_state, NULLIF(a.metadata->>'tab_state', '')) AS tab_state,
                    COALESCE(
                        a.duration_seconds,
                        CASE
                            WHEN (a.metadata->>'duration_seconds') ~ '^[0-9]+$'
                            THEN (a.metadata->>'duration_seconds')::bigint
                            ELSE NULL
                        END
                    ) AS duration_seconds,
                    a.metadata,
                    a.created_at
                FROM audit_logs AS a
                LEFT JOIN users AS u ON u.id = a.actor_user_id
                WHERE a.organization_id = $1
            ),
            enriched AS (
                SELECT
                    b.id,
                    b.organization_id,
                    b.actor_user_id,
                    b.actor_email,
                    b.actor_display_name,
                    b.action,
                    b.resource_type,
                    b.resource_id,
                    b.request_id,
                    b.correlation_id,
                    b.category,
                    b.menu,
                    b.service_slug,
                    b.application_id,
                    COALESCE(
                        b.raw_application_name,
                        app.name,
                        NULLIF(b.metadata->>'application_name', ''),
                        CASE WHEN b.resource_type = 'application' THEN NULLIF(b.metadata->>'name', '') ELSE NULL END
                    ) AS application_name,
                    b.tab_state,
                    b.duration_seconds,
                    b.metadata,
                    b.created_at
                FROM base AS b
                LEFT JOIN applications AS app
                  ON app.id = b.application_id
                 AND app.organization_id = b.organization_id
            )
            SELECT
                id,
                organization_id,
                actor_user_id,
                actor_email,
                actor_display_name,
                action,
                resource_type,
                resource_id,
                request_id,
                correlation_id,
                category,
                menu,
                service_slug,
                application_id,
                application_name,
                tab_state,
                duration_seconds,
                metadata,
                created_at
            FROM enriched
            WHERE ($2::text IS NULL OR action = $2)
              AND ($3::text IS NULL OR resource_type = $3)
              AND ($4::text IS NULL OR category = $4)
              AND ($5::text IS NULL OR menu = $5)
              AND ($6::text IS NULL OR service_slug = $6)
              AND ($7::uuid IS NULL OR application_id = $7)
              AND ($8::text IS NULL OR tab_state = $8)
              AND ($9::text IS NULL OR STRPOS(LOWER(
                    COALESCE(action, '') || ' ' ||
                    COALESCE(menu, '') || ' ' ||
                    COALESCE(service_slug, '') || ' ' ||
                    COALESCE(application_name, '') || ' ' ||
                    COALESCE(metadata->>'label', '') || ' ' ||
                    COALESCE(actor_email, '')
                  ), LOWER($9)) > 0)
              AND ($10::bigint IS NULL OR id < $10)
            ORDER BY id DESC
            LIMIT $11",
        )
        .bind(organization_id)
        .bind(action.as_deref())
        .bind(resource_type.as_deref())
        .bind(category)
        .bind(menu)
        .bind(service_slug)
        .bind(query.application_id)
        .bind(tab_state)
        .bind(search.as_deref())
        .bind(query.before_id)
        .bind(limit)
        .fetch_all(state.db.pool()),
    )
    .await
    {
        Ok(Ok(rows)) => rows,
        Ok(Err(_)) | Err(_) => return ApiError::ServiceUnavailable.response(ids),
    };

    let next_before_id = if rows.len() as i64 == limit {
        rows.last().map(|row| row.id)
    } else {
        None
    };

    let items = rows
        .into_iter()
        .map(|row| AuditLogItem {
            id: row.id,
            organization_id: row.organization_id,
            actor_user_id: row.actor_user_id,
            actor_email: row.actor_email,
            actor_display_name: row.actor_display_name,
            action: row.action,
            resource_type: row.resource_type,
            resource_id: row.resource_id,
            request_id: row.request_id,
            correlation_id: row.correlation_id,
            category: row.category,
            menu: row.menu,
            service_slug: row.service_slug,
            application_id: row.application_id,
            application_name: row.application_name,
            tab_state: row.tab_state,
            duration_seconds: row.duration_seconds,
            metadata: row.metadata,
            created_at: row.created_at,
        })
        .collect();

    let mut response = (
        StatusCode::OK,
        Json(AuditLogListResponse {
            items,
            next_before_id,
        }),
    )
        .into_response();
    attach_refreshed_cookie(&mut response, &session);
    response
}

pub(crate) async fn record_audit_activity(
    State(state): State<AuthState>,
    Extension(ids): Extension<RequestIds>,
    Path(organization_id): Path<Uuid>,
    headers: HeaderMap,
    ApiJson(payload): ApiJson<RecordAuditActivityRequest>,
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
        OrganizationPermission::OrganizationRead,
    )
    .await
    {
        return response;
    }

    let Some(event_type) = normalize_event_type(&payload.event_type) else {
        return ApiError::BadRequest.response(ids);
    };
    let Some(menu) = normalize_menu(&payload.menu) else {
        return ApiError::BadRequest.response(ids);
    };
    let tab_state = match payload.tab_state.as_deref() {
        Some(raw) => match normalize_tab_state(raw) {
            Some(v) => v,
            None => return ApiError::BadRequest.response(ids),
        },
        None => "live",
    };
    let Ok(service_slug) = normalize_service_slug(payload.service_slug.as_deref()) else {
        return ApiError::BadRequest.response(ids);
    };
    let Ok(action_label) = clean_label(payload.action_label.as_deref()) else {
        return ApiError::BadRequest.response(ids);
    };
    let Ok(detail_map) = sanitize_detail(payload.detail) else {
        return ApiError::BadRequest.response(ids);
    };

    let mut tx = match timeout(DB_QUERY_TIMEOUT, state.db.pool().begin()).await {
        Ok(Ok(tx)) => tx,
        Ok(Err(_)) | Err(_) => return ApiError::ServiceUnavailable.response(ids),
    };

    let application_name: Option<String> = if let Some(app_id) = payload.application_id {
        match timeout(
            DB_QUERY_TIMEOUT,
            sqlx::query_scalar(
                "SELECT name FROM applications WHERE organization_id = $1 AND id = $2",
            )
            .bind(organization_id)
            .bind(app_id)
            .fetch_optional(&mut *tx),
        )
        .await
        {
            Ok(Ok(Some(name))) => Some(name),
            Ok(Ok(None)) => return ApiError::NotFound.response(ids),
            Ok(Err(_)) | Err(_) => return ApiError::ServiceUnavailable.response(ids),
        }
    } else {
        None
    };

    let existing: Option<PresenceSessionRow> = match timeout(
        DB_QUERY_TIMEOUT,
        sqlx::query_as::<_, PresenceSessionRow>(
            "SELECT
                current_menu,
                menu_entered_at,
                tab_state,
                state_changed_at,
                live_seconds_total,
                inactive_seconds_total,
                current_service_slug,
                current_application_id,
                current_application_name,
                last_heartbeat_at
             FROM admin_presence_sessions
             WHERE session_id = $1
             FOR UPDATE",
        )
        .bind(session.session_id)
        .fetch_optional(&mut *tx),
    )
    .await
    {
        Ok(Ok(row)) => row,
        Ok(Err(_)) | Err(_) => return ApiError::ServiceUnavailable.response(ids),
    };

    let now = OffsetDateTime::now_utc();
    let (next_live_total, next_inactive_total, next_menu_entered_at, next_state_changed_at) =
        if let Some(ref prev) = existing {
            let hb_delta = (now - prev.last_heartbeat_at).whole_seconds().clamp(0, 120);
            let live_total = if prev.tab_state == "live" {
                prev.live_seconds_total.saturating_add(hb_delta)
            } else {
                prev.live_seconds_total
            };
            let inactive_total = if prev.tab_state == "inactive" {
                let inactive_delta = if event_type == "tab_state" && tab_state == "live" {
                    (now - prev.last_heartbeat_at)
                        .whole_seconds()
                        .clamp(0, 604_800)
                } else {
                    hb_delta
                };
                prev.inactive_seconds_total.saturating_add(inactive_delta)
            } else {
                prev.inactive_seconds_total
            };
            let menu_entered_at = if prev.current_menu != menu || event_type == "session_end" {
                now
            } else {
                prev.menu_entered_at
            };
            let state_changed_at = if prev.tab_state != tab_state {
                now
            } else {
                prev.state_changed_at
            };
            (
                live_total,
                inactive_total,
                menu_entered_at,
                state_changed_at,
            )
        } else {
            (0, 0, now, now)
        };

    let resolved_service_slug = service_slug.or_else(|| {
        existing
            .as_ref()
            .and_then(|prev| prev.current_service_slug.as_deref())
            .filter(|_| menu == "services" && event_type != "menu_enter")
    });
    let resolved_app_id = payload.application_id.or_else(|| {
        existing
            .as_ref()
            .and_then(|prev| prev.current_application_id)
            .filter(|_| {
                (menu == "services" || menu == "applications") && event_type != "menu_enter"
            })
    });
    let resolved_app_name = application_name.clone().or_else(|| {
        existing
            .as_ref()
            .and_then(|prev| prev.current_application_name.clone())
            .filter(|_| {
                (menu == "services" || menu == "applications") && event_type != "menu_enter"
            })
    });

    if !matches!(
        timeout(
            DB_QUERY_TIMEOUT,
            sqlx::query(
                "INSERT INTO admin_presence_sessions (
                    session_id, organization_id, user_id, current_menu, menu_entered_at,
                    tab_state, state_changed_at, live_seconds_total, inactive_seconds_total,
                    current_service_slug, current_application_id, current_application_name,
                    last_heartbeat_at, updated_at
                 )
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $13)
                 ON CONFLICT (session_id) DO UPDATE SET
                    organization_id = EXCLUDED.organization_id,
                    user_id = EXCLUDED.user_id,
                    current_menu = EXCLUDED.current_menu,
                    menu_entered_at = EXCLUDED.menu_entered_at,
                    tab_state = EXCLUDED.tab_state,
                    state_changed_at = EXCLUDED.state_changed_at,
                    live_seconds_total = EXCLUDED.live_seconds_total,
                    inactive_seconds_total = EXCLUDED.inactive_seconds_total,
                    current_service_slug = EXCLUDED.current_service_slug,
                    current_application_id = EXCLUDED.current_application_id,
                    current_application_name = EXCLUDED.current_application_name,
                    last_heartbeat_at = EXCLUDED.last_heartbeat_at,
                    updated_at = EXCLUDED.updated_at",
            )
            .bind(session.session_id)
            .bind(organization_id)
            .bind(session.user_id)
            .bind(menu)
            .bind(next_menu_entered_at)
            .bind(tab_state)
            .bind(next_state_changed_at)
            .bind(next_live_total)
            .bind(next_inactive_total)
            .bind(resolved_service_slug)
            .bind(resolved_app_id)
            .bind(resolved_app_name.as_deref())
            .bind(now)
            .execute(&mut *tx),
        )
        .await,
        Ok(Ok(_))
    ) {
        return ApiError::ServiceUnavailable.response(ids);
    }

    let mut pending_audits: Vec<AuditEntry> = Vec::new();
    match event_type {
        "menu_enter" => {
            if let Some(ref prev) = existing {
                if prev.current_menu != menu {
                    let secs = (now - prev.menu_entered_at)
                        .whole_seconds()
                        .clamp(0, 604_800);
                    let mins = ((secs as f64) / 60.0 * 100.0).round() / 100.0;
                    pending_audits.push(
                        AuditEntry::with_ids(
                            ids,
                            Some(organization_id),
                            Some(session.user_id),
                            "ui.menu_time_spent",
                            "ui_menu",
                            Some(prev.current_menu.clone()),
                            json!({
                                "from_menu": prev.current_menu,
                                "to_menu": menu,
                                "duration_seconds": secs,
                                "duration_minutes": mins,
                                "label": format!(
                                    "Spent {} in {} menu",
                                    format_duration_minutes_label(secs),
                                    menu_display_name(&prev.current_menu)
                                ),
                            }),
                        )
                        .with_dimensions(AuditDimensions {
                            category: Some("menu"),
                            menu: Some(&prev.current_menu),
                            tab_state: Some(&prev.tab_state),
                            duration_seconds: Some(secs),
                            ..Default::default()
                        }),
                    );
                }
            }
            if existing
                .as_ref()
                .is_none_or(|prev| prev.current_menu != menu)
            {
                pending_audits.push(
                    AuditEntry::with_ids(
                        ids,
                        Some(organization_id),
                        Some(session.user_id),
                        "ui.menu_entered",
                        "ui_menu",
                        Some(menu.to_owned()),
                        json!({
                            "menu": menu,
                            "tab_state": tab_state,
                            "label": format!("Opened {} menu", menu_display_name(menu)),
                        }),
                    )
                    .with_dimensions(AuditDimensions {
                        category: Some("menu"),
                        menu: Some(menu),
                        tab_state: Some(tab_state),
                        ..Default::default()
                    }),
                );
            }
        }
        "session_end" => {
            if let Some(ref prev) = existing {
                let secs = (now - prev.menu_entered_at)
                    .whole_seconds()
                    .clamp(0, 604_800);
                let mins = ((secs as f64) / 60.0 * 100.0).round() / 100.0;
                pending_audits.push(
                    AuditEntry::with_ids(
                        ids,
                        Some(organization_id),
                        Some(session.user_id),
                        "ui.menu_time_spent",
                        "ui_menu",
                        Some(prev.current_menu.clone()),
                        json!({
                            "from_menu": prev.current_menu,
                            "session_ended": true,
                            "duration_seconds": secs,
                            "duration_minutes": mins,
                            "label": format!(
                                "Spent {} in {} before leaving",
                                format_duration_minutes_label(secs),
                                menu_display_name(&prev.current_menu)
                            ),
                        }),
                    )
                    .with_dimensions(AuditDimensions {
                        category: Some("menu"),
                        menu: Some(&prev.current_menu),
                        service_slug: resolved_service_slug,
                        application_id: resolved_app_id,
                        application_name: resolved_app_name.as_deref(),
                        tab_state: Some(tab_state),
                        duration_seconds: Some(secs),
                    }),
                );
            }
        }
        "tab_state" => {
            if let Some(ref prev) = existing {
                if prev.tab_state != tab_state {
                    let secs = (now - prev.state_changed_at)
                        .whole_seconds()
                        .clamp(0, 604_800);
                    let mins = ((secs as f64) / 60.0 * 100.0).round() / 100.0;
                    let action = if tab_state == "inactive" {
                        "ui.tab_inactive"
                    } else {
                        "ui.tab_live"
                    };
                    let label = if tab_state == "inactive" {
                        format!(
                            "Tab became inactive (was live for {})",
                            format_duration_minutes_label(secs)
                        )
                    } else {
                        format!(
                            "Returned live after {} inactive",
                            format_duration_minutes_label(secs)
                        )
                    };
                    pending_audits.push(
                        AuditEntry::with_ids(
                            ids,
                            Some(organization_id),
                            Some(session.user_id),
                            action,
                            "ui_presence",
                            Some(session.session_id.to_string()),
                            json!({
                                "previous_state": prev.tab_state,
                                "next_state": tab_state,
                                "duration_seconds": secs,
                                "duration_minutes": mins,
                                "label": label,
                            }),
                        )
                        .with_dimensions(AuditDimensions {
                            category: Some("presence"),
                            menu: Some(menu),
                            service_slug: resolved_service_slug,
                            application_id: resolved_app_id,
                            application_name: resolved_app_name.as_deref(),
                            tab_state: Some(tab_state),
                            duration_seconds: Some(secs),
                        }),
                    );
                }
            }
        }
        "service_open" => {
            let label = action_label
                .clone()
                .unwrap_or_else(|| format!("Viewed {} service", service_slug.unwrap_or("service")));
            pending_audits.push(
                AuditEntry::with_ids(
                    ids,
                    Some(organization_id),
                    Some(session.user_id),
                    "ui.service_opened",
                    "provider",
                    service_slug.map(str::to_owned),
                    json!({
                        "menu": menu,
                        "service_slug": service_slug,
                        "label": label,
                    }),
                )
                .with_dimensions(AuditDimensions {
                    category: Some("service"),
                    menu: Some(menu),
                    service_slug,
                    tab_state: Some(tab_state),
                    ..Default::default()
                }),
            );
        }
        "app_open" => {
            let mut meta = detail_map;
            meta.insert("menu".to_owned(), json!(menu));
            if let Some(slug) = service_slug {
                meta.insert("service_slug".to_owned(), json!(slug));
            }
            if let Some(app_id) = payload.application_id {
                meta.insert("application_id".to_owned(), json!(app_id));
            }
            if let Some(ref app_name) = application_name {
                meta.insert("application_name".to_owned(), json!(app_name));
            }
            let label = action_label.unwrap_or_else(|| match (&application_name, service_slug) {
                (Some(app), Some(svc)) => format!("Opened {app} on {svc} service screen"),
                (Some(app), None) => format!("Opened application {app}"),
                _ => "Opened application".to_owned(),
            });
            meta.insert("label".to_owned(), json!(label));
            pending_audits.push(
                AuditEntry::with_ids(
                    ids,
                    Some(organization_id),
                    Some(session.user_id),
                    "ui.application_opened",
                    "application",
                    payload.application_id.map(|id| id.to_string()),
                    Value::Object(meta),
                )
                .with_dimensions(AuditDimensions {
                    category: Some("application"),
                    menu: Some(menu),
                    service_slug,
                    application_id: payload.application_id,
                    application_name: application_name.as_deref(),
                    tab_state: Some(tab_state),
                    duration_seconds: None,
                }),
            );
        }
        "action_click" => {
            let mut meta = detail_map;
            meta.insert("menu".to_owned(), json!(menu));
            if let Some(slug) = service_slug {
                meta.insert("service_slug".to_owned(), json!(slug));
            }
            if let Some(app_id) = payload.application_id {
                meta.insert("application_id".to_owned(), json!(app_id));
            }
            if let Some(ref app_name) = application_name {
                meta.insert("application_name".to_owned(), json!(app_name));
            }
            let label = action_label.unwrap_or_else(|| "Clicked UI control".to_owned());
            meta.insert("label".to_owned(), json!(label));
            let cat = if payload.application_id.is_some() {
                "application"
            } else if service_slug.is_some() {
                "service"
            } else {
                "action"
            };
            pending_audits.push(
                AuditEntry::with_ids(
                    ids,
                    Some(organization_id),
                    Some(session.user_id),
                    "ui.action_clicked",
                    "ui_action",
                    payload
                        .application_id
                        .map(|id| id.to_string())
                        .or_else(|| service_slug.map(str::to_owned)),
                    Value::Object(meta),
                )
                .with_dimensions(AuditDimensions {
                    category: Some(cat),
                    menu: Some(menu),
                    service_slug,
                    application_id: payload.application_id,
                    application_name: application_name.as_deref(),
                    tab_state: Some(tab_state),
                    duration_seconds: None,
                }),
            );
        }
        "heartbeat" => {}
        _ => unreachable!(),
    }

    for entry in &pending_audits {
        if !matches!(
            timeout(DB_QUERY_TIMEOUT, write_audit_tx(&mut tx, entry)).await,
            Ok(Ok(()))
        ) {
            return ApiError::ServiceUnavailable.response(ids);
        }
    }

    if !matches!(timeout(DB_QUERY_TIMEOUT, tx.commit()).await, Ok(Ok(()))) {
        return ApiError::ServiceUnavailable.response(ids);
    }

    let mut response = (
        StatusCode::OK,
        Json(json!({
            "recorded": true,
            "events_written": pending_audits.len(),
            "live_seconds_total": next_live_total,
            "inactive_seconds_total": next_inactive_total,
        })),
    )
        .into_response();
    attach_refreshed_cookie(&mut response, &session);
    response
}

pub(crate) async fn get_audit_activity_summary(
    State(state): State<AuthState>,
    Extension(ids): Extension<RequestIds>,
    Path(organization_id): Path<Uuid>,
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
        OrganizationPermission::AuditRead,
    )
    .await
    {
        return response;
    }

    let pool = state.db.pool();
    let now = OffsetDateTime::now_utc();

    let presence_rows = match timeout(
        DB_QUERY_TIMEOUT,
        sqlx::query_as::<_, ActivePresenceDbRow>(
            "SELECT
                p.session_id,
                p.user_id,
                u.email AS actor_email,
                u.display_name AS actor_display_name,
                p.current_menu,
                p.menu_entered_at,
                p.tab_state,
                p.state_changed_at,
                p.live_seconds_total,
                p.inactive_seconds_total,
                p.current_service_slug,
                p.current_application_id,
                p.current_application_name,
                p.last_heartbeat_at
             FROM admin_presence_sessions AS p
             JOIN management_sessions AS ms ON ms.id = p.session_id
             LEFT JOIN users AS u ON u.id = p.user_id
             WHERE p.organization_id = $1
               AND ms.revoked_at IS NULL
               AND ms.absolute_expires_at > now()
             ORDER BY p.updated_at DESC
             LIMIT 10",
        )
        .bind(organization_id)
        .fetch_all(pool),
    )
    .await
    {
        Ok(Ok(rows)) => rows,
        Ok(Err(_)) | Err(_) => return ApiError::ServiceUnavailable.response(ids),
    };

    let menu_rows = match timeout(
        DB_QUERY_TIMEOUT,
        sqlx::query_as::<_, MenuTimeSummary>(
            "SELECT
                menu,
                COALESCE(SUM(duration_seconds), 0)::bigint AS total_seconds,
                COUNT(*)::bigint AS visits
             FROM audit_logs
             WHERE organization_id = $1
               AND action = 'ui.menu_time_spent'
               AND menu IS NOT NULL
             GROUP BY menu
             ORDER BY total_seconds DESC",
        )
        .bind(organization_id)
        .fetch_all(pool),
    )
    .await
    {
        Ok(Ok(rows)) => rows,
        Ok(Err(_)) | Err(_) => return ApiError::ServiceUnavailable.response(ids),
    };

    let category_counts = match timeout(
        DB_QUERY_TIMEOUT,
        sqlx::query_as::<_, CategoryCountItem>(
            "SELECT
                COALESCE(
                    category,
                    CASE
                        WHEN action LIKE 'auth.%' THEN 'auth'
                        WHEN action LIKE 'ui.tab_%' THEN 'presence'
                        WHEN action LIKE 'ui.menu_%' THEN 'menu'
                        WHEN action LIKE 'wati.%'
                             OR resource_type IN ('provider_connection', 'provider') THEN 'service'
                        WHEN resource_type IN ('usage_policy', 'access_policy') THEN 'policy'
                        WHEN resource_type IN ('application', 'api_key', 'application_environment') THEN 'application'
                        ELSE 'action'
                    END
                ) AS category,
                COUNT(*)::bigint AS count
             FROM audit_logs
             WHERE organization_id = $1
             GROUP BY 1
             ORDER BY count DESC",
        )
        .bind(organization_id)
        .fetch_all(pool),
    )
    .await
    {
        Ok(Ok(rows)) => rows,
        Ok(Err(_)) | Err(_) => return ApiError::ServiceUnavailable.response(ids),
    };

    let presence: Vec<ActivePresenceItem> = presence_rows
        .into_iter()
        .map(|row| {
            let hb_age = (now - row.last_heartbeat_at).whole_seconds().max(0);
            let effective_tab_state = if row.tab_state == "live" && hb_age > 90 {
                "inactive".to_owned()
            } else {
                row.tab_state.clone()
            };
            let menu_elapsed_seconds = (now - row.menu_entered_at).whole_seconds().max(0);
            let state_elapsed_seconds = (now - row.state_changed_at).whole_seconds().max(0);
            ActivePresenceItem {
                session_id: row.session_id,
                user_id: row.user_id,
                actor_email: row.actor_email,
                actor_display_name: row.actor_display_name,
                current_menu: row.current_menu,
                menu_entered_at: row.menu_entered_at,
                menu_elapsed_seconds,
                tab_state: row.tab_state,
                effective_tab_state,
                state_changed_at: row.state_changed_at,
                state_elapsed_seconds,
                live_seconds_total: row.live_seconds_total,
                inactive_seconds_total: row.inactive_seconds_total,
                current_service_slug: row.current_service_slug,
                current_application_id: row.current_application_id,
                current_application_name: row.current_application_name,
                last_heartbeat_at: row.last_heartbeat_at,
            }
        })
        .collect();

    let mut response = (
        StatusCode::OK,
        Json(AuditActivitySummaryResponse {
            presence,
            menu_totals: menu_rows,
            category_counts,
        }),
    )
        .into_response();
    attach_refreshed_cookie(&mut response, &session);
    response
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn activity_validators_reject_unexpected_values_and_controls() {
        assert_eq!(normalize_menu("services"), Some("services"));
        assert_eq!(normalize_menu("docs"), Some("docs"));
        assert_eq!(normalize_menu("members"), None);
        assert_eq!(normalize_event_type("app_open"), Some("app_open"));
        assert_eq!(normalize_event_type("eval"), None);
        assert_eq!(normalize_category(Some("presence")), Ok(Some("presence")));
        assert_eq!(normalize_category(Some("bogus")), Err(()));
        assert!(clean_label(Some("Open Test\n")).is_err());
        assert_eq!(
            clean_label(Some("Saved rate limit")),
            Ok(Some("Saved rate limit".to_owned()))
        );
        assert!(sanitize_detail(Some(json!(["bad"]))).is_err());
        assert!(sanitize_detail(Some(json!({"nested": {"a": 1}}))).is_err());
        assert!(sanitize_detail(Some(json!({"target": "Test", "count": 2}))).is_ok());
        assert_eq!(format_duration_minutes_label(135), "2m 15s");
    }
}
