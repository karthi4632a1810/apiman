use super::organizations::require_org_permission;
use crate::auth::{
    http::{
        ApiJson, AuthState, DB_QUERY_TIMEOUT, attach_refreshed_cookie, authenticate_session,
        has_valid_csrf,
    },
    rbac::OrganizationPermission,
};
use apiman_shared::http::{ApiError, RequestIds};
use axum::{
    Extension, Json,
    extract::{Path, State},
    http::HeaderMap,
    response::{IntoResponse, Response},
};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::time::timeout;
use uuid::Uuid;

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "lowercase", deny_unknown_fields)]
pub(super) enum Action {
    Save {
        question: String,
        answer: String,
    },
    Read {
        since: Option<i64>,
        until: Option<i64>,
        before: Option<Uuid>,
    },
    Clear,
}

pub(super) async fn memory(
    State(state): State<AuthState>,
    Extension(ids): Extension<RequestIds>,
    Path(org): Path<Uuid>,
    headers: HeaderMap,
    ApiJson(action): ApiJson<Action>,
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
        OrganizationPermission::UsageRead,
    )
    .await?;
    let user = session.user_id;
    let db = state.db.pool();
    let vault = &state.config.vault;
    let unavailable = || ApiError::ServiceUnavailable.response(ids);
    let operation = async {
        match action {
            Action::Clear => {
                sqlx::query("DELETE FROM assistant_turns WHERE organization_id=$1 AND user_id=$2")
                    .bind(org)
                    .bind(user)
                    .execute(db)
                    .await
                    .map_err(|_| unavailable())?;
                Ok(json!({"cleared":true}))
            }
            Action::Save { question, answer } => {
                if question.trim().is_empty() || question.len() > 4000 || answer.len() > 9000 {
                    return Err(ApiError::BadRequest.response(ids));
                }
                let id = Uuid::new_v4();
                let content = json!({"question":question,"answer":answer}).to_string();
                let encrypted = vault
                    .encrypt_turn(content.as_bytes(), org, user, id)
                    .map_err(|_| unavailable())?;
                sqlx::query("INSERT INTO assistant_turns (organization_id,user_id,id,ciphertext) VALUES ($1,$2,$3,$4)")
                    .bind(org).bind(user).bind(id).bind(encrypted).execute(db).await.map_err(|_|unavailable())?;
                Ok(json!({"saved":true}))
            }
            Action::Read {
                since,
                until,
                before,
            } => {
                let mut rows=sqlx::query_as::<_,(Uuid,i64,Vec<u8>)>(
                    "SELECT id, floor(extract(epoch FROM created_at)*1000)::bigint, ciphertext
                     FROM assistant_turns WHERE organization_id=$1 AND user_id=$2
                     AND ($3::bigint IS NULL OR created_at>=to_timestamp($3/1000.0))
                     AND ($4::bigint IS NULL OR created_at<to_timestamp($4/1000.0))
                     AND ($5::uuid IS NULL OR (created_at,id)<(
                          SELECT created_at,id FROM assistant_turns WHERE id=$5 AND organization_id=$1 AND user_id=$2))
                     ORDER BY created_at DESC,id DESC LIMIT 31")
                    .bind(org).bind(user).bind(since).bind(until).bind(before)
                    .fetch_all(db).await.map_err(|_|unavailable())?;
                let more = rows.len() > 30;
                rows.truncate(30);
                let mut items = Vec::new();
                for (id, at, encrypted) in rows {
                    let plaintext = vault
                        .decrypt_turn(&encrypted, org, user, id)
                        .map_err(|_| unavailable())?;
                    let mut turn: Value =
                        serde_json::from_slice(&plaintext).map_err(|_| unavailable())?;
                    turn["id"] = json!(id);
                    turn["at"] = json!(at);
                    items.push(turn);
                }
                Ok(json!({"items":items,"more":more}))
            }
        }
    };
    let result = timeout(DB_QUERY_TIMEOUT, operation)
        .await
        .map_err(|_| unavailable())??;
    let mut response = ([("cache-control", "private, no-store")], Json(result)).into_response();
    attach_refreshed_cookie(&mut response, &session);
    Ok(response)
}
