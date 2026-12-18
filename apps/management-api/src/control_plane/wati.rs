//! WATI control plane. Template management belongs to the provider connection.
//! Application limits cover every key and connection for the selected operation.
use super::organizations::require_org_permission;
use crate::auth::{
    audit::{AuditEntry, write_audit_pool, write_audit_tx},
    http::{
        ApiJson, AuthState, AuthenticatedSession, DB_QUERY_TIMEOUT, attach_refreshed_cookie,
        authenticate_session, has_valid_csrf,
    },
    rbac::OrganizationPermission as Permission,
};
use apiman_shared::{
    crypto::CredentialAad,
    http::{ApiError, RequestIds},
    ssrf::{join_upstream_url, resolve_and_check_ssrf, validate_base_url},
    wati::{OPERATIONS, base_for},
};
use axum::{
    Extension, Json, Router,
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::get,
};
use serde::Deserialize;
use serde_json::{Value, json};
use sqlx::{FromRow, PgPool};
use std::{collections::BTreeMap, time::Duration};
use tokio::time::timeout;
use uuid::Uuid;

pub fn router(state: AuthState) -> Router {
    Router::new()
        .route(
            "/organizations/{org}/applications/{app}/wati/endpoints",
            get(endpoints).put(set_limit),
        )
        .route(
            "/organizations/{org}/provider-connections/{connection}/wati/templates",
            get(templates).post(create_template),
        )
        .with_state(state)
}

async fn authorize(
    state: &AuthState,
    ids: RequestIds,
    headers: &HeaderMap,
    org: Uuid,
    permission: Permission,
    write: bool,
) -> Result<AuthenticatedSession, Response> {
    let session = authenticate_session(state, ids, headers).await?;
    if write && !has_valid_csrf(headers, &session) {
        return Err(ApiError::CsrfRejected.response(ids));
    }
    require_org_permission(state, ids, &session, org, permission).await?;
    Ok(session)
}

fn reply(session: &AuthenticatedSession, status: StatusCode, value: Value) -> Response {
    let mut response = (status, Json(value)).into_response();
    attach_refreshed_cookie(&mut response, session);
    response
}

async fn check_app(pool: &PgPool, org: Uuid, app: Uuid) -> Result<(), ApiError> {
    let exists = sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS (
        SELECT 1 FROM application_provider_connections ac
        JOIN provider_connections c ON c.id=ac.provider_connection_id AND c.organization_id=ac.organization_id
        JOIN providers p ON p.id=c.provider_id
        WHERE ac.organization_id=$1 AND ac.application_id=$2 AND p.slug='wati')")
        .bind(org).bind(app).fetch_one(pool).await.map_err(|_|ApiError::ServiceUnavailable)?;
    exists.then_some(()).ok_or(ApiError::NotFound)
}

async fn endpoints(
    State(state): State<AuthState>,
    Extension(ids): Extension<RequestIds>,
    Path((org, app)): Path<(Uuid, Uuid)>,
    headers: HeaderMap,
) -> Result<Response, Response> {
    let session = authorize(
        &state,
        ids,
        &headers,
        org,
        Permission::ApplicationsRead,
        false,
    )
    .await?;
    let role =
        require_org_permission(&state, ids, &session, org, Permission::ProvidersRead).await?;
    let pool = state.db.pool();
    let result = timeout(DB_QUERY_TIMEOUT, async {
        check_app(pool, org, app).await?;
        let limits: Vec<(String, i32)> = if role.has_permission(Permission::PoliciesRead) {
            sqlx::query_as(
                "SELECT operation,requests_per_minute FROM wati_endpoint_limits
                WHERE organization_id=$1 AND application_id=$2",
            )
            .bind(org)
            .bind(app)
            .fetch_all(pool)
            .await
            .map_err(|_| ApiError::ServiceUnavailable)?
        } else {
            vec![]
        };
        let usage: Vec<(String, String, i64, i64)> = sqlx::query_as(
            "SELECT method,route_path,count(*),count(*) FILTER (WHERE NOT success)
             FROM gateway_request_logs WHERE organization_id=$1 AND application_id=$2
             AND provider_slug='wati' AND created_at >= now() - interval '24 hours'
             GROUP BY method,route_path ORDER BY count(*) DESC LIMIT 500",
        )
        .bind(org)
        .bind(app)
        .fetch_all(pool)
        .await
        .map_err(|_| ApiError::ServiceUnavailable)?;
        Ok::<_, ApiError>((limits, usage))
    })
    .await
    .unwrap_or(Err(ApiError::ServiceUnavailable))
    .map_err(|e| e.response(ids))?;
    let (limits, usage) = result;
    let items = OPERATIONS
        .iter()
        .map(|op| {
            let stats = usage.iter().find(|r| r.0 == op.method && r.1 == op.path);
            json!({"operation":op,
             "requests_per_minute":limits.iter().find(|r|r.0==op.id).map(|r|r.1),
             "calls":stats.map_or(0,|r|r.2),"failed":stats.map_or(0,|r|r.3)})
        })
        .collect::<Vec<_>>();
    Ok(reply(&session, StatusCode::OK, json!({"items":items})))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Limit {
    operation: String,
    #[serde(deserialize_with = "Option::deserialize")]
    requests_per_minute: Option<i32>,
}

async fn set_limit(
    State(state): State<AuthState>,
    Extension(ids): Extension<RequestIds>,
    Path((org, app)): Path<(Uuid, Uuid)>,
    headers: HeaderMap,
    ApiJson(input): ApiJson<Limit>,
) -> Result<Response, Response> {
    let session = authorize(&state, ids, &headers, org, Permission::PoliciesManage, true).await?;
    if !OPERATIONS.iter().any(|op| op.id == input.operation)
        || input
            .requests_per_minute
            .is_some_and(|n| !(1..=1_000_000).contains(&n))
    {
        return Err(ApiError::BadRequest.response(ids));
    }
    let pool = state.db.pool();
    let metadata =
        json!({"operation":input.operation,"requests_per_minute":input.requests_per_minute});
    let audit = AuditEntry::with_ids(
        ids,
        Some(org),
        Some(session.user_id),
        "wati.endpoint_limit.updated",
        "application",
        Some(app.to_string()),
        metadata.clone(),
    );
    timeout(DB_QUERY_TIMEOUT,async {
        check_app(pool,org,app).await?;
        let mut tx=pool.begin().await.map_err(|_|ApiError::ServiceUnavailable)?;
        let statement=if let Some(rpm)=input.requests_per_minute {
            sqlx::query("INSERT INTO wati_endpoint_limits (organization_id,application_id,operation,requests_per_minute)
                         VALUES ($1,$2,$3,$4) ON CONFLICT (application_id,operation)
                         DO UPDATE SET requests_per_minute=EXCLUDED.requests_per_minute,updated_at=now()")
                .bind(org).bind(app).bind(&input.operation).bind(rpm)
        } else {
            sqlx::query("DELETE FROM wati_endpoint_limits WHERE organization_id=$1 AND application_id=$2 AND operation=$3")
                .bind(org).bind(app).bind(&input.operation)
        };
        statement.execute(&mut *tx).await.map_err(|_|ApiError::ServiceUnavailable)?;
        write_audit_tx(&mut tx,&audit).await.map_err(|_|ApiError::ServiceUnavailable)?;
        tx.commit().await.map_err(|_|ApiError::ServiceUnavailable)
    }).await.unwrap_or(Err(ApiError::ServiceUnavailable)).map_err(|e|e.response(ids))?;
    Ok(reply(&session, StatusCode::OK, metadata))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Page {
    page: Option<u32>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Draft {
    name: String,
    category: String,
    language: String,
    body: String,
    #[serde(default)]
    examples: BTreeMap<String, String>,
}

impl Draft {
    fn payload(self) -> Result<Value, ApiError> {
        let valid_id = |s: &str| {
            !s.is_empty()
                && s.len() <= 64
                && s.bytes()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_')
        };
        if !valid_id(&self.name)
            || !matches!(self.category.as_str(), "UTILITY" | "MARKETING")
            || !(2..=12).contains(&self.language.len())
            || !self
                .language
                .bytes()
                .all(|c| c.is_ascii_alphabetic() || c == b'_')
            || self.body.trim().is_empty()
            || self.body.chars().count() > 1024
            || self.body.chars().any(|c| c.is_control() && c != '\n')
            || self.examples.len() > 20
        {
            return Err(ApiError::BadRequest);
        }
        let mut text = self.body.clone();
        let mut params = vec![];
        for (key, value) in self.examples {
            let marker = format!("{{{{{key}}}}}");
            if !valid_id(&key)
                || !text.contains(&marker)
                || value.trim().is_empty()
                || value.len() > 128
                || value.chars().any(char::is_control)
            {
                return Err(ApiError::BadRequest);
            }
            text = text.replace(&marker, "");
            params.push(json!({"paramName":key,"paramValue":value}));
        }
        if text.contains(['{', '}']) {
            return Err(ApiError::BadRequest);
        }
        Ok(
            json!({"elementName":self.name,"type":"template","category":self.category,
              "language":self.language,"body":self.body,"customParams":params,
              "subCategory":"STANDARD","buttonsType":"NONE","buttons":[],"creationMethod":0}),
        )
    }
}

async fn templates(
    State(state): State<AuthState>,
    Extension(ids): Extension<RequestIds>,
    Path((org, connection)): Path<(Uuid, Uuid)>,
    headers: HeaderMap,
    Query(page): Query<Page>,
) -> Result<Response, Response> {
    let session = authorize(&state, ids, &headers, org, Permission::ProvidersRead, false).await?;
    let number = page.page.unwrap_or(1);
    if !(1..=100000).contains(&number) {
        return Err(ApiError::BadRequest.response(ids));
    }
    template_operation(&state, ids, session, org, connection, number, None).await
}

async fn create_template(
    State(state): State<AuthState>,
    Extension(ids): Extension<RequestIds>,
    Path((org, connection)): Path<(Uuid, Uuid)>,
    headers: HeaderMap,
    ApiJson(draft): ApiJson<Draft>,
) -> Result<Response, Response> {
    let session = authorize(
        &state,
        ids,
        &headers,
        org,
        Permission::ProvidersManage,
        true,
    )
    .await?;
    let payload = draft.payload().map_err(|e| e.response(ids))?;
    template_operation(&state, ids, session, org, connection, 1, Some(payload)).await
}

#[derive(FromRow)]
struct Connection {
    provider_id: Uuid,
    base_url: String,
    credential_ciphertext: Vec<u8>,
    encryption_key_version: String,
}

async fn template_operation(
    state: &AuthState,
    ids: RequestIds,
    session: AuthenticatedSession,
    org: Uuid,
    connection: Uuid,
    page: u32,
    payload: Option<Value>,
) -> Result<Response, Response> {
    let pool = state.db.pool();
    let conn = timeout(
        DB_QUERY_TIMEOUT,
        sqlx::query_as::<_, Connection>(
            "SELECT c.provider_id,COALESCE(c.base_url,p.default_base_url) AS base_url,
             c.credential_ciphertext,c.encryption_key_version
         FROM provider_connections c JOIN providers p ON c.provider_id=p.id
         WHERE c.organization_id=$1 AND c.id=$2 AND p.slug='wati'
           AND c.status='active' AND p.status='active'",
        )
        .bind(org)
        .bind(connection)
        .fetch_optional(pool),
    )
    .await
    .ok()
    .and_then(Result::ok)
    .ok_or_else(|| ApiError::ServiceUnavailable.response(ids))?
    .ok_or_else(|| ApiError::NotFound.response(ids))?;
    let aad = CredentialAad {
        organization_id: org,
        connection_id: connection,
        provider_id: conn.provider_id,
        key_version: conn.encryption_key_version,
    };
    let write = payload.is_some();
    let audit = |action, metadata| {
        AuditEntry::with_ids(
            ids,
            Some(org),
            Some(session.user_id),
            action,
            "provider_connection",
            Some(connection.to_string()),
            metadata,
        )
    };
    // Commit intent before the external write. Never automatically retry a submission.
    if write {
        record(pool, audit("wati.template.submission_started", json!({})))
            .await
            .map_err(|e| e.response(ids))?;
    }
    let result = timeout(Duration::from_secs(7), async {
        let secret = state
            .config
            .vault
            .decrypt(&conn.credential_ciphertext, &aad)
            .map_err(|_| ApiError::ServiceUnavailable)?;
        let token = std::str::from_utf8(&secret).map_err(|_| ApiError::ServiceUnavailable)?;
        call_wati(
            &conn.base_url,
            state.config.allow_loopback_upstreams,
            token,
            page,
            payload,
        )
        .await
    })
    .await
    .unwrap_or(Err(ApiError::UpstreamTimeout));
    let action = if write {
        "wati.template.submission_finished"
    } else {
        "wati.templates.listed"
    };
    record(pool, audit(action, json!({"success":result.is_ok()})))
        .await
        .map_err(|e| e.response(ids))?;
    let value = result.map_err(|e| e.response(ids))?;
    Ok(reply(
        &session,
        if write {
            StatusCode::CREATED
        } else {
            StatusCode::OK
        },
        value,
    ))
}

async fn record(pool: &PgPool, audit: AuditEntry) -> Result<(), ApiError> {
    match timeout(DB_QUERY_TIMEOUT, write_audit_pool(pool, &audit)).await {
        Ok(Ok(())) => Ok(()),
        _ => Err(ApiError::ServiceUnavailable),
    }
}

const PAGE_SIZE: u32 = 20;
const MAX_REPLY: usize = 1024 * 1024;
static SLOTS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(16);

async fn call_wati(
    raw: &str,
    allow_loopback: bool,
    token: &str,
    page: u32,
    payload: Option<Value>,
) -> Result<Value, ApiError> {
    let _slot = SLOTS
        .try_acquire()
        .map_err(|_| ApiError::ServiceUnavailable)?;
    let write = payload.is_some();
    let path = if write {
        "api/v1/whatsApp/templates"
    } else {
        "api/ext/v3/messageTemplates"
    };
    let base = validate_base_url(raw, allow_loopback).map_err(|_| ApiError::ProviderDisabled)?;
    if write && base.path().trim_matches('/').is_empty() {
        return Err(ApiError::BadRequest);
    }
    let url = join_upstream_url(&base_for(base, path), path, None)
        .map_err(|_| ApiError::ProviderDisabled)?;
    let addrs = resolve_and_check_ssrf(&url, allow_loopback)
        .await
        .map_err(|_| ApiError::ProviderDisabled)?;
    let mut client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(2))
        .timeout(Duration::from_secs(6));
    if let Some(host) = url.domain() {
        client = client.resolve_to_addrs(host, &addrs);
    }
    let client = client.build().map_err(|_| ApiError::ServiceUnavailable)?;
    let req = if let Some(body) = payload {
        client.post(url).json(&body)
    } else {
        client
            .get(url)
            .query(&[("page_number", page), ("page_size", PAGE_SIZE)])
    };
    let mut res = req
        .bearer_auth(token)
        .send()
        .await
        .map_err(|_| ApiError::UpstreamUnavailable)?;
    match res.status().as_u16() {
        200..=299 => (),
        400 | 422 => return Err(ApiError::BadRequest),
        409 => return Err(ApiError::Conflict),
        429 => {
            return Err(ApiError::TooManyRequests {
                retry_after_secs: 60,
            });
        }
        _ => return Err(ApiError::UpstreamUnavailable),
    }
    let mut raw = Vec::new();
    while let Some(chunk) = res
        .chunk()
        .await
        .map_err(|_| ApiError::UpstreamUnavailable)?
    {
        if raw.len() + chunk.len() > MAX_REPLY {
            return Err(ApiError::UpstreamUnavailable);
        }
        raw.extend_from_slice(&chunk);
    }
    let json: Value = serde_json::from_slice(&raw).map_err(|_| ApiError::UpstreamUnavailable)?;
    if json["ok"] == false || json["result"] == false || json["success"] == false {
        return Err(ApiError::BadRequest);
    }
    if write {
        if json["ok"] != true && json["result"] != true {
            return Err(ApiError::UpstreamUnavailable);
        }
        return Ok(json!({"submitted":true}));
    }
    let data = normalize_templates(&json, page)?;
    // Only return display fields. Refuse reflected credentials even inside a field.
    if contains_secret(&data, token) {
        return Err(ApiError::UpstreamUnavailable);
    }
    Ok(data)
}

fn contains_secret(value: &Value, token: &str) -> bool {
    match value {
        Value::String(text) => text.contains(token),
        Value::Array(items) => items.iter().any(|item| contains_secret(item, token)),
        Value::Object(fields) => fields.values().any(|field| contains_secret(field, token)),
        _ => false,
    }
}

fn normalize_templates(json: &Value, page: u32) -> Result<Value, ApiError> {
    let rows = json["templates"]
        .as_array()
        .filter(|rows| rows.len() <= PAGE_SIZE as usize)
        .ok_or(ApiError::UpstreamUnavailable)?;
    let mut items = Vec::new();
    for row in rows {
        let name = row["name"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or(ApiError::UpstreamUnavailable)?;
        let params = row["custom_params"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|p| p["name"].as_str())
            .collect::<Vec<_>>();
        items.push(
            json!({"name":name,"category":row["category"].as_str().unwrap_or(""),
            "language":row["language_option"]["value"].as_str().unwrap_or(""),
            "status":row["status"].as_str().unwrap_or("UNKNOWN"),
            "body":row["body"].as_str().or(row["hsm"].as_str()).unwrap_or(""),
            "parameters":params}),
        );
    }
    let more = json["total"]
        .as_u64()
        .map_or(rows.len() == PAGE_SIZE as usize, |n| {
            n > u64::from(page * PAGE_SIZE)
        });
    Ok(json!({"items":items,"has_more":more}))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn removing_a_limit_requires_an_explicit_null() {
        assert!(
            serde_json::from_value::<Limit>(json!({"operation":"sendtemplatemessage"})).is_err()
        );
        assert_eq!(
            serde_json::from_value::<Limit>(
                json!({"operation":"sendtemplatemessage","requests_per_minute":null})
            )
            .unwrap()
            .requests_per_minute,
            None
        );
    }

    #[test]
    fn template_payload_is_an_allowlist_and_requires_variable_examples() {
        let draft = json!({"name":"appointment","language":"en","body":"Hello {{name}}","category":"UTILITY"});
        assert!(
            serde_json::from_value::<Draft>(draft.clone())
                .unwrap()
                .payload()
                .is_err()
        );
        let mut input = draft;
        input["examples"] = json!({"name":"Sam"});
        let body = serde_json::from_value::<Draft>(input.clone())
            .unwrap()
            .payload()
            .unwrap();
        assert_eq!(body["customParams"][0]["paramName"], "name");
        assert_eq!(body["elementName"], "appointment");
        input["url"] = json!("https://example.com");
        assert!(serde_json::from_value::<Draft>(input).is_err());
    }

    #[test]
    fn rejects_malformed_template_lists_and_detects_reflected_tokens() {
        assert!(normalize_templates(&json!({"ok":true}), 1).is_err());
        assert!(normalize_templates(&json!({"templates":[{"no_name":"oops"}]}), 1).is_err());
        let data = normalize_templates(
            &json!({"templates":[{"name":"welcome","body":"some token"}],"total":25}),
            1,
        )
        .unwrap();
        assert_eq!(data["has_more"], true);
        assert!(contains_secret(&data, "some token"));
    }
}
