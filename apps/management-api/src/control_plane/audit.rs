use super::organizations::{clamp_limit, require_org_permission};
use crate::auth::{
    http::{AuthState, DB_QUERY_TIMEOUT, attach_refreshed_cookie, authenticate_session},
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
use serde_json::Value;
use sqlx::FromRow;
use time::OffsetDateTime;
use tokio::time::timeout;
use uuid::Uuid;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ListAuditLogsQuery {
    action: Option<String>,
    resource_type: Option<String>,
    before_id: Option<i64>,
    limit: Option<i64>,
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
    metadata: Value,
    created_at: OffsetDateTime,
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
            "SELECT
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
                a.metadata,
                a.created_at
             FROM audit_logs AS a
             LEFT JOIN users AS u ON u.id = a.actor_user_id
             WHERE a.organization_id = $1
               AND ($2::text IS NULL OR a.action = $2)
               AND ($3::text IS NULL OR a.resource_type = $3)
               AND ($4::bigint IS NULL OR a.id < $4)
             ORDER BY a.id DESC
             LIMIT $5",
        )
        .bind(organization_id)
        .bind(action.as_deref())
        .bind(resource_type.as_deref())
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
