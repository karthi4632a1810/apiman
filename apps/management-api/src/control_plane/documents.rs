use super::organizations::require_org_permission;
use crate::auth::{
    audit::{AuditEntry, write_audit_pool},
    http::{
        ApiJson, AuthState, DB_QUERY_TIMEOUT, attach_refreshed_cookie, authenticate_session,
        has_valid_csrf,
    },
    rbac::{OrganizationPermission, OrganizationRole},
};
use apiman_shared::http::{ApiError, RequestIds};
use axum::{
    Extension, Json,
    extract::{Path, State},
    http::{HeaderMap, header},
    response::{IntoResponse, Response},
};
use serde::Deserialize;
use serde_json::{Value, json};
use sqlx::FromRow;
use tokio::time::timeout;
use uuid::Uuid;

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "lowercase", deny_unknown_fields)]
pub(super) enum Action {
    Search {
        term: String,
        op: String,
        value: Option<f64>,
        since: Option<i64>,
        until: i64,
        before: Option<Uuid>,
    },
    Download {
        id: Uuid,
    },
}
#[derive(FromRow)]
struct Document {
    id: Uuid,
    log_id: Uuid,
    request_id: Uuid,
    application_slug: String,
    template_name: Option<String>,
    sent: i64,
    delivery_status: Option<String>,
    status: String,
    imported: bool,
    metadata: Vec<u8>,
    pages: Option<Vec<u8>>,
}
fn compact(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}
fn patient_name(text: &str) -> String {
    let mut lines = text
        .lines()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .peekable();
    while let Some(line) = lines.next() {
        let upper = line.to_ascii_uppercase();
        for label in ["PATIENT NAME", "PATIENT"] {
            if upper == label
                || upper.starts_with(&format!("{label}:"))
                || upper.starts_with(&format!("{label} :"))
            {
                let rest = line[label.len()..].trim_start_matches([' ', ':']);
                let name = if rest.is_empty() {
                    lines.peek().copied().unwrap_or("")
                } else {
                    rest
                };
                return name
                    .split("  ")
                    .next()
                    .unwrap_or("")
                    .chars()
                    .take(80)
                    .collect();
            }
        }
    }
    String::new()
}
fn ip_number(text: &str) -> String {
    let mut tokens = text
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|s| !s.is_empty())
        .peekable();
    while let Some(t) = tokens.next() {
        let Some(mut digits) = t.strip_prefix("IP") else {
            continue;
        };
        if digits.is_empty() {
            digits = tokens.peek().copied().unwrap_or("");
        }
        if digits.len() >= 4 && digits.chars().all(|c| c.is_ascii_digit()) {
            return format!("IP{digits}");
        }
    }
    String::new()
}
// Only compare the first result beside a test label, never scan the reference column for numbers.
fn matching_line(line: &str, term: &str, op: &str, target: Option<f64>) -> Option<String> {
    let lower = line.to_lowercase();
    if op == "text" {
        return lower.contains(term).then(String::new);
    }
    if op == "ip" {
        return (ip_number(&line.to_ascii_uppercase()).eq_ignore_ascii_case(term))
            .then(String::new);
    }
    if op == "all" {
        return None;
    }
    let labels: &[&str] = match term {
        "packed cell volume" => &[
            "packed cell volume (pcv)",
            "packed cell volume",
            "pcv",
            "haematocrit",
            "hematocrit",
        ],
        "urine glucose" => &[
            "urine glucose",
            "glucose (urine)",
            "glucose - urine",
            "glucose urine",
            "urine sugar",
            "sugar (urine)",
        ],
        _ => &[term],
    };
    for label in labels {
        let Some(after) = lower
            .trim_start_matches(|c: char| c.is_ascii_digit() || matches!(c, ' ' | '.' | ')'))
            .strip_prefix(label)
        else {
            continue;
        };
        if after.starts_with(char::is_alphanumeric) {
            continue;
        }
        let rest = after.trim_start_matches([' ', ':', '|', '=', '%']);
        let raw = rest
            .split_whitespace()
            .next()?
            .trim_end_matches([',', ';', '%']);
        if matches!(op, "negative" | "positive") {
            return (raw == op || raw == &op[..3]).then(|| op.to_string());
        }
        let token = raw.trim_end_matches(['l', 'h', '%', '*']);
        let value = token.parse::<f64>().ok()?;
        if !value.is_finite()
            || rest[token.len()..]
                .trim_start()
                .starts_with(['-', '–', '—'])
        {
            return None;
        }
        let matched = match op {
            "gt" => value > target?,
            "lt" => value < target?,
            "eq" => value == target?,
            "gte" => value >= target?,
            "lte" => value <= target?,
            "group" => true,
            _ => false,
        };
        return matched.then(|| value.to_string());
    }
    None
}
pub(super) async fn documents(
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
    let role = require_org_permission(
        &state,
        ids,
        &session,
        org,
        OrganizationPermission::UsageRead,
    )
    .await?;
    if !matches!(role, OrganizationRole::Owner | OrganizationRole::Admin) {
        return Err(ApiError::Forbidden.response(ids));
    }
    let db = state.db.pool();
    let vault = &state.config.vault;
    let unavailable = || ApiError::ServiceUnavailable.response(ids);
    let (event, resource) = match &action {
        Action::Download { id } => ("wati.document.download", Some(id.to_string())),
        _ => ("wati.document.search", None),
    };
    let audit = AuditEntry::with_ids(
        ids,
        Some(org),
        Some(session.user_id),
        event,
        "wati_document",
        resource,
        json!({}),
    );
    timeout(DB_QUERY_TIMEOUT, write_audit_pool(db, &audit))
        .await
        .map_err(|_| unavailable())?
        .map_err(|_| unavailable())?;
    let mut response = match action {
        Action::Download { id } => {
            let (log,bytes)=timeout(DB_QUERY_TIMEOUT,sqlx::query_as::<_,(Uuid,Vec<u8>)>("SELECT l.id,d.original FROM wati_documents d JOIN gateway_request_logs l ON l.id=d.log_id WHERE l.organization_id=$1 AND d.id=$2 AND d.original IS NOT NULL").bind(org).bind(id).fetch_optional(db)).await.map_err(|_|unavailable())?.map_err(|_|unavailable())?.ok_or_else(||ApiError::NotFound.response(ids))?;
            let clear = vault
                .open_document(&bytes, org, log, id, "file")
                .map_err(|_| unavailable())?;
            (
                [
                    (header::CONTENT_TYPE, "application/octet-stream"),
                    (header::CONTENT_DISPOSITION, "attachment"),
                ],
                clear.to_vec(),
            )
                .into_response()
        }
        Action::Search {
            term,
            op,
            value,
            since,
            until,
            before,
        } => {
            let term = compact(&term).to_lowercase();
            if term.len() > 180
                || term.is_empty()
                || (matches!(op.as_str(), "gt" | "lt" | "eq" | "gte" | "lte") && value.is_none())
                || since.is_some_and(|v| v >= until)
                || !matches!(
                    op.as_str(),
                    "text"
                        | "ip"
                        | "gt"
                        | "gte"
                        | "lt"
                        | "lte"
                        | "eq"
                        | "negative"
                        | "positive"
                        | "group"
                        | "all"
                )
            {
                return Err(ApiError::BadRequest.response(ids));
            }
            let mut docs=timeout(DB_QUERY_TIMEOUT,sqlx::query_as::<_,Document>("SELECT d.id,d.log_id,l.request_id,l.application_slug,l.template_name,l.delivery_status,
    floor(extract(epoch FROM l.created_at)*1000)::bigint AS sent,d.status,d.imported,d.metadata,d.pages
    FROM wati_documents d JOIN gateway_request_logs l ON d.log_id=l.id
    WHERE l.organization_id=$1 AND l.provider_slug='wati' AND l.success
    AND ($2::bigint IS NULL OR l.created_at>=to_timestamp($2/1000.0)) AND l.created_at<to_timestamp($3/1000.0)
    AND ($4::uuid IS NULL OR (l.created_at,d.id)<(SELECT b.created_at,a.id FROM wati_documents a JOIN gateway_request_logs b ON b.id=a.log_id WHERE a.id=$4 AND b.organization_id=$1))
    ORDER BY l.created_at DESC,d.id DESC LIMIT 33").bind(org).bind(since).bind(until).bind(before).fetch_all(db)).await.map_err(|_|unavailable())?.map_err(|_|unavailable())?;
            let more = docs.len() > 32;
            docs.truncate(32);
            let next = if more {
                docs.last().map(|d| d.id)
            } else {
                None
            };
            let mut items = vec![];
            let mut incomplete = 0;
            for d in &docs {
                if d.status != "indexed" {
                    incomplete += 1;
                }
                let decode = |bytes: &[u8], part| -> anyhow::Result<Value> {
                    Ok(serde_json::from_slice(
                        &vault.open_document(bytes, org, d.log_id, d.id, part)?,
                    )?)
                };
                let pages = match d.pages.as_deref().map(|b| decode(b, "pages")).transpose() {
                    Ok(v) => v.unwrap_or_default(),
                    Err(_) => return Err(unavailable()),
                };
                let mut name = String::new();
                let mut ip = String::new();
                let mut matched = None;
                for page in pages.as_array().into_iter().flatten() {
                    let text = page["text"].as_str().unwrap_or("");
                    if name.is_empty() {
                        name = patient_name(text);
                    }
                    if ip.is_empty() {
                        ip = ip_number(&text.to_ascii_uppercase());
                    }
                    if op == "all" {
                        continue;
                    }
                    for line in text.lines() {
                        let line = compact(line);
                        if let Some(result) = matching_line(&line, &term, &op, value) {
                            matched = Some((
                                result,
                                line.chars().take(400).collect::<String>(),
                                page["label"].clone(),
                                page["method"].clone(),
                            ));
                            break;
                        }
                    }
                    if matched.is_some() {
                        break;
                    }
                }
                if matched.is_none() && op != "all" {
                    continue;
                }
                // Do not pair an identified patient with a different encounter's result.
                let mut encounters = pages
                    .as_array()
                    .into_iter()
                    .flatten()
                    .flat_map(|page| page["text"].as_str().unwrap_or("").lines())
                    .map(|line| ip_number(&line.to_ascii_uppercase()))
                    .filter(|v| !v.is_empty());
                if encounters.any(|v| v != ip) {
                    name.clear();
                    ip = if op == "ip" {
                        term.to_ascii_uppercase()
                    } else {
                        String::new()
                    };
                }
                let (result, evidence, page, method) = matched.unwrap_or_default();
                let meta = decode(&d.metadata, "meta").map_err(|_| unavailable())?;
                items.push(json!({"id":d.id,"request":d.request_id,"application":d.application_slug,"template":d.template_name,
      "sent":d.sent,"delivery":d.delivery_status,"imported":d.imported,"status":d.status,
      "file":meta["file"],"phone":meta["phone"],"patient":name,"ip":ip,"value":result,"line":evidence,"page":page,"method":method}));
            }
            Json(json!({"items":items,"next":next,"checked":docs.len(),"incomplete":incomplete}))
                .into_response()
        }
    };
    attach_refreshed_cookie(&mut response, &session);
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, "private, no-store".parse().unwrap());
    Ok(response)
}

#[test]
fn lab_results_are_compared_by_value_not_reference_range() {
    assert_eq!(
        matching_line(
            "Packed Cell Volume 31.5 L % 34.5 - 45.0",
            "packed cell volume",
            "gt",
            Some(30.)
        ),
        Some("31.5".into())
    );
    assert!(
        matching_line(
            "Packed Cell Volume 29 L % 34.5 - 45.0",
            "packed cell volume",
            "gt",
            Some(30.)
        )
        .is_none()
    );
    assert!(matching_line("PCV 34.5 - 45.0", "packed cell volume", "gt", Some(30.)).is_none());
    assert!(matching_line("Urine Glucose Negative", "urine glucose", "negative", None).is_some());
    assert!(
        matching_line(
            "Urine Glucose Positive Negative",
            "urine glucose",
            "negative",
            None
        )
        .is_none()
    );
    assert!(matching_line("IP123450", "ip12345", "ip", None).is_none());
    assert_eq!(
        patient_name("PATIENT\nExample Person    OTHER"),
        "Example Person"
    );
}
