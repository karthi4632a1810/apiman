use crate::proxy::GatewayState;
use apiman_shared::http::ApiError;
use apiman_shared::http::RequestIds;
use axum::{
    Extension, Json,
    body::{Body, to_bytes},
    extract::State,
    http::StatusCode,
    response::{IntoResponse, Response},
};
use serde::Serialize;
use serde_json::Value;
use sqlx::FromRow;
use std::time::Duration;
use tokio::time::timeout;
use uuid::Uuid;

const MAX_WEBHOOK_BODY_BYTES: usize = 256 * 1024;
const DB_TIMEOUT: Duration = Duration::from_secs(3);

#[derive(Serialize)]
struct WebhookAck {
    ok: bool,
    service: &'static str,
    processed: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ParsedWatiWebhook {
    pub(crate) event_type: String,
    pub(crate) status_string: Option<String>,
    pub(crate) normalized_status: Option<&'static str>,
    pub(crate) local_message_id: Option<String>,
    pub(crate) wati_message_id: Option<String>,
    pub(crate) whatsapp_message_id: Option<String>,
    pub(crate) conversation_id: Option<String>,
    pub(crate) ticket_id: Option<String>,
    pub(crate) template_name: Option<String>,
    pub(crate) failed_code: Option<String>,
    pub(crate) failed_detail: Option<String>,
}

#[derive(FromRow)]
struct MatchedMessageRow {
    id: Uuid,
    organization_id: Uuid,
    application_id: Uuid,
    request_id: Uuid,
    provider_connection_id: Option<Uuid>,
    delivery_status: String,
}

#[derive(FromRow)]
struct FallbackLogRow {
    organization_id: Uuid,
    application_id: Uuid,
    request_id: Uuid,
    provider_connection_id: Option<Uuid>,
}

#[derive(FromRow)]
struct ActiveWatiConnectionRow {
    organization_id: Uuid,
    connection_id: Uuid,
}

pub(crate) async fn webhook_ping() -> Response {
    (
        StatusCode::OK,
        Json(WebhookAck {
            ok: true,
            service: "apiman-wati-webhook",
            processed: 0,
        }),
    )
        .into_response()
}

pub(crate) async fn receive_wati_webhook(
    State(state): State<GatewayState>,
    Extension(ids): Extension<RequestIds>,
    body: Body,
) -> Response {
    let bytes = match to_bytes(body, MAX_WEBHOOK_BODY_BYTES).await {
        Ok(b) => b,
        Err(_) => return ApiError::PayloadTooLarge.response(ids),
    };
    let Ok(payload) = serde_json::from_slice::<Value>(&bytes) else {
        return ApiError::BadRequest.response(ids);
    };

    let events = parse_wati_webhook_payload(&payload);
    if events.is_empty() {
        return ApiError::BadRequest.response(ids);
    }

    let pool = state.db.pool();
    if !pool.is_closed() {
        for ev in &events {
            if let Err(err) = persist_webhook_event(pool, ev).await {
                tracing::warn!(
                    service = "gateway",
                    request_id = %ids.request_id,
                    event_type = %ev.event_type,
                    error = %err,
                    "failed to persist WATI webhook event"
                );
            }
        }
    }

    Json(WebhookAck {
        ok: true,
        service: "apiman-wati-webhook",
        processed: events.len(),
    })
    .into_response()
}

pub(crate) fn parse_wati_webhook_payload(payload: &Value) -> Vec<ParsedWatiWebhook> {
    match payload {
        Value::Object(_) => parse_single_webhook_event(payload).into_iter().collect(),
        Value::Array(items) => items
            .iter()
            .take(50)
            .filter_map(parse_single_webhook_event)
            .collect(),
        _ => Vec::new(),
    }
}

fn parse_single_webhook_event(obj: &Value) -> Option<ParsedWatiWebhook> {
    let map = obj.as_object()?;
    let event_type = clean_token(
        map.get("eventType")
            .or_else(|| map.get("event_type"))
            .and_then(Value::as_str),
        80,
    )?;

    let status_string = clean_text(
        map.get("statusString")
            .or_else(|| map.get("status_string"))
            .and_then(Value::as_str),
        40,
    );
    let normalized_status = normalize_webhook_status(&event_type, status_string.as_deref());

    let local_message_id = clean_token(
        map.get("localMessageId")
            .or_else(|| map.get("local_message_id"))
            .and_then(Value::as_str),
        128,
    );
    let wati_message_id = clean_token(
        map.get("id")
            .or_else(|| map.get("messageId"))
            .and_then(Value::as_str),
        128,
    );
    let whatsapp_message_id = clean_token(
        map.get("whatsappMessageId")
            .or_else(|| map.get("whatsapp_message_id"))
            .and_then(Value::as_str),
        256,
    );
    let conversation_id = clean_token(
        map.get("conversationId")
            .or_else(|| map.get("conversation_id"))
            .and_then(Value::as_str),
        128,
    );
    let ticket_id = clean_token(
        map.get("ticketId")
            .or_else(|| map.get("ticket_id"))
            .and_then(Value::as_str),
        128,
    );
    let template_name = clean_text(
        map.get("templateName")
            .or_else(|| map.get("template_name"))
            .and_then(Value::as_str),
        128,
    );
    let failed_code = match map.get("failedCode").or_else(|| map.get("failed_code")) {
        Some(Value::String(s)) => clean_text(Some(s), 64),
        Some(Value::Number(n)) => Some(n.to_string()),
        _ => None,
    };
    let failed_detail = clean_failure_detail(
        map.get("failedDetail")
            .or_else(|| map.get("failed_detail"))
            .and_then(Value::as_str),
    );

    Some(ParsedWatiWebhook {
        event_type,
        status_string,
        normalized_status,
        local_message_id,
        wati_message_id,
        whatsapp_message_id,
        conversation_id,
        ticket_id,
        template_name,
        failed_code,
        failed_detail,
    })
}

pub(crate) fn normalize_webhook_status(
    event_type: &str,
    status_string: Option<&str>,
) -> Option<&'static str> {
    let ev = event_type.trim().to_ascii_lowercase();
    if ev.contains("failed") {
        return Some("failed");
    }
    if ev.starts_with("sentmessagereplied") {
        return Some("replied");
    }
    if ev.starts_with("sentmessageread") {
        return Some("read");
    }
    if ev.starts_with("sentmessagedelivered") {
        return Some("delivered");
    }
    if ev.starts_with("templatemessagesent") || ev.starts_with("sessionmessagesent") {
        return Some("sent");
    }
    match status_string
        .map(|s| s.trim().to_ascii_lowercase())
        .as_deref()
    {
        Some("failed") => Some("failed"),
        Some("replied") => Some("replied"),
        Some("read") => Some("read"),
        Some("delivered") => Some("delivered"),
        Some("sent") => Some("sent"),
        _ => None,
    }
}

pub(crate) fn should_advance_status(current: &str, incoming: &str) -> bool {
    let rank = |s: &str| -> u8 {
        match s {
            "queued" => 1,
            "sent" => 2,
            "delivered" => 3,
            "read" => 4,
            "replied" => 5,
            _ => 0,
        }
    };
    if incoming == "failed" {
        return !matches!(current, "read" | "replied");
    }
    if current == "failed" {
        return matches!(incoming, "delivered" | "read" | "replied");
    }
    rank(incoming) >= rank(current)
}

async fn persist_webhook_event(
    pool: &sqlx::PgPool,
    ev: &ParsedWatiWebhook,
) -> Result<(), sqlx::Error> {
    let matched_msgs = find_matching_messages(pool, ev).await?;

    let mut org_id: Option<Uuid> = matched_msgs.first().map(|m| m.organization_id);
    let mut app_id: Option<Uuid> = matched_msgs.first().map(|m| m.application_id);
    let mut req_id: Option<Uuid> = matched_msgs.first().map(|m| m.request_id);
    let mut conn_id: Option<Uuid> = matched_msgs.first().and_then(|m| m.provider_connection_id);

    if req_id.is_none() {
        if let Some(fb) = find_matching_request_log(pool, ev).await? {
            org_id = Some(fb.organization_id);
            app_id = Some(fb.application_id);
            req_id = Some(fb.request_id);
            conn_id = fb.provider_connection_id;
        }
    }

    if org_id.is_none() {
        if let Some(active) = find_unique_active_wati_org(pool).await? {
            org_id = Some(active.organization_id);
            conn_id = Some(active.connection_id);
        }
    }

    timeout(
        DB_TIMEOUT,
        sqlx::query(
            "INSERT INTO wati_webhook_events (
                organization_id, application_id, request_id, provider_connection_id,
                event_type, status_string, normalized_status,
                local_message_id, wati_message_id, whatsapp_message_id,
                conversation_id, ticket_id, template_name, failed_code, failed_detail
             )
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15)",
        )
        .bind(org_id)
        .bind(app_id)
        .bind(req_id)
        .bind(conn_id)
        .bind(&ev.event_type)
        .bind(&ev.status_string)
        .bind(ev.normalized_status)
        .bind(&ev.local_message_id)
        .bind(&ev.wati_message_id)
        .bind(&ev.whatsapp_message_id)
        .bind(&ev.conversation_id)
        .bind(&ev.ticket_id)
        .bind(&ev.template_name)
        .bind(&ev.failed_code)
        .bind(&ev.failed_detail)
        .execute(pool),
    )
    .await
    .map_err(|_| sqlx::Error::PoolTimedOut)??;

    for row in &matched_msgs {
        let next_status = ev
            .normalized_status
            .filter(|next| should_advance_status(&row.delivery_status, next))
            .unwrap_or(&row.delivery_status);
        timeout(
            DB_TIMEOUT,
            sqlx::query(
                "UPDATE gateway_wati_messages
                 SET wati_message_id = COALESCE(wati_message_id, $2),
                     whatsapp_message_id = COALESCE(whatsapp_message_id, $3),
                     template_name = COALESCE(template_name, $4),
                     delivery_status = $5,
                     failed_code = COALESCE($6, failed_code),
                     failed_detail = COALESCE($7, failed_detail),
                     last_event_type = $8,
                     last_event_at = now()
                 WHERE id = $1",
            )
            .bind(row.id)
            .bind(&ev.wati_message_id)
            .bind(&ev.whatsapp_message_id)
            .bind(&ev.template_name)
            .bind(next_status)
            .bind(&ev.failed_code)
            .bind(&ev.failed_detail)
            .bind(&ev.event_type)
            .execute(pool),
        )
        .await
        .map_err(|_| sqlx::Error::PoolTimedOut)??;
    }

    if let Some(target_req_id) = req_id {
        if let Some(next_req_status) = ev.normalized_status {
            let current_log_status: Option<String> = timeout(
                DB_TIMEOUT,
                sqlx::query_scalar(
                    "SELECT delivery_status FROM gateway_request_logs WHERE request_id = $1 LIMIT 1",
                )
                .bind(target_req_id)
                .fetch_optional(pool),
            )
            .await
            .map_err(|_| sqlx::Error::PoolTimedOut)??
            .flatten();

            let final_status = match current_log_status.as_deref() {
                Some(curr) if !should_advance_status(curr, next_req_status) => curr.to_owned(),
                _ => next_req_status.to_owned(),
            };

            timeout(
                DB_TIMEOUT,
                sqlx::query(
                    "UPDATE gateway_request_logs
                     SET delivery_status = $2,
                         wati_local_message_id = COALESCE(wati_local_message_id, $3),
                         wati_message_id = COALESCE(wati_message_id, $4),
                         whatsapp_message_id = COALESCE(whatsapp_message_id, $5),
                         delivery_failed_code = COALESCE($6, delivery_failed_code),
                         delivery_failed_detail = COALESCE($7, delivery_failed_detail),
                         last_webhook_event = $8,
                         webhook_received_at = now()
                     WHERE request_id = $1",
                )
                .bind(target_req_id)
                .bind(&final_status)
                .bind(&ev.local_message_id)
                .bind(&ev.wati_message_id)
                .bind(&ev.whatsapp_message_id)
                .bind(&ev.failed_code)
                .bind(&ev.failed_detail)
                .bind(&ev.event_type)
                .execute(pool),
            )
            .await
            .map_err(|_| sqlx::Error::PoolTimedOut)??;
        }
    }

    Ok(())
}

async fn find_matching_messages(
    pool: &sqlx::PgPool,
    ev: &ParsedWatiWebhook,
) -> Result<Vec<MatchedMessageRow>, sqlx::Error> {
    if ev.local_message_id.is_none()
        && ev.wati_message_id.is_none()
        && ev.whatsapp_message_id.is_none()
    {
        return Ok(Vec::new());
    }
    timeout(
        DB_TIMEOUT,
        sqlx::query_as::<_, MatchedMessageRow>(
            "SELECT id, organization_id, application_id, request_id, provider_connection_id, delivery_status
             FROM gateway_wati_messages
             WHERE ($1::text IS NOT NULL AND local_message_id = $1)
                OR ($2::text IS NOT NULL AND wati_message_id = $2)
                OR ($3::text IS NOT NULL AND whatsapp_message_id = $3)
             ORDER BY created_at DESC
             LIMIT 10",
        )
        .bind(&ev.local_message_id)
        .bind(&ev.wati_message_id)
        .bind(&ev.whatsapp_message_id)
        .fetch_all(pool),
    )
    .await
    .map_err(|_| sqlx::Error::PoolTimedOut)?
}

async fn find_matching_request_log(
    pool: &sqlx::PgPool,
    ev: &ParsedWatiWebhook,
) -> Result<Option<FallbackLogRow>, sqlx::Error> {
    if ev.local_message_id.is_none()
        && ev.wati_message_id.is_none()
        && ev.whatsapp_message_id.is_none()
    {
        return Ok(None);
    }
    timeout(
        DB_TIMEOUT,
        sqlx::query_as::<_, FallbackLogRow>(
            "SELECT organization_id, application_id, request_id, provider_connection_id
             FROM gateway_request_logs
             WHERE provider_slug = 'wati'
               AND (
                    ($1::text IS NOT NULL AND wati_local_message_id = $1)
                 OR ($2::text IS NOT NULL AND wati_message_id = $2)
                 OR ($3::text IS NOT NULL AND whatsapp_message_id = $3)
               )
             ORDER BY created_at DESC
             LIMIT 1",
        )
        .bind(&ev.local_message_id)
        .bind(&ev.wati_message_id)
        .bind(&ev.whatsapp_message_id)
        .fetch_optional(pool),
    )
    .await
    .map_err(|_| sqlx::Error::PoolTimedOut)?
}

async fn find_unique_active_wati_org(
    pool: &sqlx::PgPool,
) -> Result<Option<ActiveWatiConnectionRow>, sqlx::Error> {
    let rows = timeout(
        DB_TIMEOUT,
        sqlx::query_as::<_, ActiveWatiConnectionRow>(
            "SELECT pc.organization_id, pc.id AS connection_id
             FROM provider_connections pc
             JOIN providers p ON p.id = pc.provider_id
             WHERE p.slug = 'wati' AND pc.status = 'active'
             LIMIT 2",
        )
        .fetch_all(pool),
    )
    .await
    .map_err(|_| sqlx::Error::PoolTimedOut)??;
    if rows.len() == 1 {
        Ok(rows.into_iter().next())
    } else {
        Ok(None)
    }
}

fn clean_token(raw: Option<&str>, max_len: usize) -> Option<String> {
    let trimmed = raw?.trim();
    if trimmed.is_empty() || trimmed.len() > max_len {
        return None;
    }
    if trimmed
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'=' | b'+' | b'/'))
    {
        Some(trimmed.to_owned())
    } else {
        None
    }
}

fn clean_text(raw: Option<&str>, max_len: usize) -> Option<String> {
    let trimmed = raw?.trim();
    if trimmed.is_empty() {
        return None;
    }
    let clean: String = trimmed
        .chars()
        .filter(|c| !c.is_control())
        .take(max_len)
        .collect();
    if clean.is_empty() { None } else { Some(clean) }
}

fn clean_failure_detail(raw: Option<&str>) -> Option<String> {
    let clean = clean_text(raw, 512)?;
    // Strip URL query parameters if any error text included a signed URL.
    if let Some(idx) = clean.find("://") {
        if let Some(q) = clean[idx..].find('?') {
            let cut = idx + q;
            return Some(format!("{}?[redacted]", &clean[..cut]));
        }
    }
    Some(clean)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_wati_v2_and_failure_webhooks_without_storing_phone_numbers() {
        let failed = json!({
            "eventType": "templateMessageFailed",
            "statusString": "Failed",
            "localMessageId": "387f852c-2dc2-4caf-9495-3333b92781f9",
            "failedCode": "",
            "failedDetail": "Response status code does not indicate success: 403 (Forbidden).",
            "id": "6b24e625f00972c28d9deb07",
            "whatsappMessageId": null,
            "conversationId": "6a3f45025a5429ba2f51a6f9",
            "ticketId": "6a3f4502240c1ae83e0f9d55",
            "waId": "919999999999",
            "text": "Private report text"
        });
        let events = parse_wati_webhook_payload(&failed);
        assert_eq!(events.len(), 1);
        let ev = &events[0];
        assert_eq!(ev.event_type, "templateMessageFailed");
        assert_eq!(ev.normalized_status, Some("failed"));
        assert_eq!(
            ev.local_message_id.as_deref(),
            Some("387f852c-2dc2-4caf-9495-3333b92781f9")
        );
        assert_eq!(
            ev.failed_detail.as_deref(),
            Some("Response status code does not indicate success: 403 (Forbidden).")
        );

        let sent_v2 = json!({
            "eventType": "templateMessageSent_v2",
            "id": "6b24e64e83566a9f442a4bdc",
            "localMessageId": "75580a29-c295-4b7e-903c-d4684f9d7832",
            "whatsappMessageId": "wamid.HBgMOTE5MzQyNDk5NjA1FQIAERgSQTM0N0VFODc1MEM3RjMzQzQ3AA==",
            "templateName": "mapims_lab_rpt",
            "statusString": "SENT"
        });
        let sent_events = parse_wati_webhook_payload(&sent_v2);
        assert_eq!(sent_events[0].normalized_status, Some("sent"));
        assert_eq!(
            sent_events[0].template_name.as_deref(),
            Some("mapims_lab_rpt")
        );
    }

    #[test]
    fn webhook_status_progression_does_not_regress() {
        assert!(should_advance_status("queued", "sent"));
        assert!(should_advance_status("sent", "delivered"));
        assert!(should_advance_status("delivered", "read"));
        assert!(should_advance_status("sent", "failed"));
        assert!(!should_advance_status("delivered", "sent"));
        assert!(!should_advance_status("read", "failed"));
    }
}
