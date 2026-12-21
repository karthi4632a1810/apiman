use axum::http::Uri;
use serde_json::Value;
use sqlx::PgPool;
use std::time::Duration;
use tokio::time::timeout;
use uuid::Uuid;

const ANALYTICS_INSERT_TIMEOUT: Duration = Duration::from_secs(3);
const MAX_INSERTS: u32 = 256;
static ANALYTICS_SLOTS: tokio::sync::Semaphore =
    tokio::sync::Semaphore::const_new(MAX_INSERTS as usize);

pub async fn drain() {
    // No new producers after the HTTP server and its streaming tasks have drained.
    let _permits = ANALYTICS_SLOTS.acquire_many(MAX_INSERTS).await;
}

#[derive(Clone, Debug, Default)]
pub struct WatiSendTracking {
    pub delivery_status: Option<&'static str>,
    pub local_message_ids: Vec<String>,
    pub wati_message_ids: Vec<String>,
    pub whatsapp_message_ids: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct GatewayRequestLogEntry {
    pub organization_id: Uuid,
    pub application_id: Uuid,
    pub environment_id: Option<Uuid>,
    pub api_key_id: Option<Uuid>,
    pub provider_connection_id: Option<Uuid>,
    pub request_id: Uuid,
    pub correlation_id: Uuid,
    pub provider_slug: String,
    pub application_slug: String,
    pub mode: &'static str,
    pub method: String,
    pub route_path: String,
    pub template_name: Option<String>,
    pub http_status: u16,
    pub upstream_status: Option<u16>,
    pub success: bool,
    pub error_code: Option<String>,
    pub failure_reason: Option<String>,
    pub latency_ms: i32,
    pub documents: Vec<crate::archive::Input>,
    pub exchange: Option<Value>,
    pub wati_tracking: Option<WatiSendTracking>,
}

pub fn normalize_route_path(suffix_path: &str) -> String {
    let trimmed = suffix_path.trim();
    if trimmed.is_empty() {
        "/".to_owned()
    } else if trimmed.starts_with('/') {
        trimmed.to_owned()
    } else {
        format!("/{trimmed}")
    }
}

pub fn extract_wati_template_name(uri: &Uri, body: &[u8]) -> Option<String> {
    if let Some(query) = uri.query() {
        for (key, value) in url::form_urlencoded::parse(query.as_bytes()) {
            if key == "template_name" || key == "templateName" {
                if let Some(clean) = sanitize_identifier(&value, 128) {
                    return Some(clean);
                }
            }
        }
    }

    if body.is_empty() {
        return None;
    }
    let Ok(val) = serde_json::from_slice::<Value>(body) else {
        return None;
    };
    let candidate = val
        .get("template_name")
        .or_else(|| val.get("templateName"))
        .and_then(Value::as_str)?;
    sanitize_identifier(candidate, 128)
}

pub fn inspect_wati_response(
    upstream_status: u16,
    content_type: Option<&str>,
    body: &[u8],
) -> (bool, Option<String>, Option<String>) {
    let parsed_json = if content_type
        .map(|ct| ct.to_ascii_lowercase().contains("json"))
        .unwrap_or(false)
        || body.iter().copied().find(|b| !b.is_ascii_whitespace()) == Some(b'{')
    {
        serde_json::from_slice::<Value>(body).ok()
    } else {
        None
    };

    if !(200..300).contains(&upstream_status) {
        let reason = parsed_json
            .as_ref()
            .and_then(extract_json_message)
            .unwrap_or_else(|| format!("HTTP {upstream_status}"));
        return (
            false,
            Some(format!("UPSTREAM_HTTP_{upstream_status}")),
            Some(reason),
        );
    }

    if let Some(json) = parsed_json.as_ref() {
        if json
            .get("recipients")
            .and_then(Value::as_array)
            .is_some_and(|recipients| {
                recipients.iter().any(|r| {
                    r.get("errors")
                        .and_then(Value::as_array)
                        .is_some_and(|e| !e.is_empty())
                })
            })
        {
            return (
                false,
                Some("WATI_RECIPIENT_ERROR".to_owned()),
                Some("One or more recipients failed".to_owned()),
            );
        }
        let is_false = json.get("success").and_then(Value::as_bool) == Some(false)
            || json.get("result").and_then(Value::as_bool) == Some(false)
            || json.get("ok").and_then(Value::as_bool) == Some(false);
        if is_false {
            let reason = extract_json_message(json)
                .unwrap_or_else(|| "Provider reported result=false".to_owned());
            return (false, Some("WATI_RESULT_FALSE".to_owned()), Some(reason));
        }
    }

    (true, None, None)
}

pub fn is_wati_send_route(route_path: &str) -> bool {
    matches!(
        route_path,
        "/api/v1/sendTemplateMessage"
            | "/api/v1/sendTemplateMessages"
            | "/api/v2/sendTemplateMessage"
            | "/api/v2/sendTemplateMessages"
            | "/api/ext/v3/messageTemplates/send"
            | "/api/ext/v3/messageTemplates/schedule"
            | "/api/v1/sendSessionMessage/{target}"
            | "/api/v1/sendSessionFile/{target}"
            | "/api/v1/sendSessionFileViaUrl/{target}"
            | "/api/ext/v3/conversations/messages/text"
            | "/api/ext/v3/conversations/messages/file"
            | "/api/ext/v3/conversations/messages/fileViaUrl"
            | "/api/ext/v3/conversations/messages/interactive"
            | "/api/v1/sendDirectSendMessage/{whatsappNumber}"
            | "/api/v1/sendDirectSendMessages"
            | "/api/v1/sendInteractiveCtaUrlMessage"
            | "/api/v1/sendInteractiveButtonsMessage"
            | "/api/v1/sendInteractiveListMessage"
            | "/api/v1/order_details"
            | "/api/v1/order_details_template"
            | "/api/v1/checkout_button_template"
            | "/api/v1/broadcast/scheduleBroadcast"
            | "/api/v1/scheduleBroadcastFromSegment"
            | "/api/v1/sendTemplateMessageCSV"
    )
}

pub fn extract_wati_send_tracking(
    route_path: &str,
    upstream_status: u16,
    body: &[u8],
) -> Option<WatiSendTracking> {
    if !is_wati_send_route(route_path) || !(200..300).contains(&upstream_status) {
        return None;
    }
    let mut tracking = WatiSendTracking {
        delivery_status: Some("queued"),
        local_message_ids: Vec::new(),
        wati_message_ids: Vec::new(),
        whatsapp_message_ids: Vec::new(),
    };
    if let Ok(json) = serde_json::from_slice::<Value>(body) {
        collect_tracking_ids(&json, &mut tracking, 0);
    }
    Some(tracking)
}

fn push_unique_id(list: &mut Vec<String>, raw: &str, max_len: usize) {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.len() > max_len
        || !trimmed.bytes().all(|b| {
            b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'=' | b'+' | b'/')
        })
    {
        return;
    }
    if list.len() < 100 && !list.iter().any(|existing| existing == trimmed) {
        list.push(trimmed.to_owned());
    }
}

fn collect_tracking_ids(val: &Value, out: &mut WatiSendTracking, depth: usize) {
    if depth > 4 {
        return;
    }
    match val {
        Value::Object(map) => {
            for (k, v) in map {
                match k.as_str() {
                    "localMessageId" | "local_message_id" => {
                        if let Some(s) = v.as_str() {
                            push_unique_id(&mut out.local_message_ids, s, 128);
                        }
                    }
                    "ids" => {
                        if let Some(arr) = v.as_array() {
                            for item in arr {
                                if let Some(s) = item.as_str() {
                                    push_unique_id(&mut out.local_message_ids, s, 128);
                                }
                            }
                        }
                    }
                    "messageId" | "message_id" => {
                        if let Some(s) = v.as_str() {
                            push_unique_id(&mut out.wati_message_ids, s, 128);
                        }
                    }
                    "id" if depth > 0 => {
                        // Top-level object id may belong to contact; prefer nested message/result ids
                        if let Some(s) = v.as_str() {
                            push_unique_id(&mut out.wati_message_ids, s, 128);
                        }
                    }
                    "whatsappMessageId" | "whatsapp_message_id" => {
                        if let Some(s) = v.as_str() {
                            push_unique_id(&mut out.whatsapp_message_ids, s, 256);
                        }
                    }
                    "model" | "message" | "data" | "result" | "receivers" | "recipients"
                    | "items" => {
                        collect_tracking_ids(v, out, depth + 1);
                    }
                    _ => {}
                }
            }
        }
        Value::Array(arr) => {
            for item in arr.iter().take(100) {
                collect_tracking_ids(item, out, depth + 1);
            }
        }
        _ => {}
    }
}

pub fn spawn_record_request_log(pool: PgPool, entry: GatewayRequestLogEntry) {
    let Ok(slot) = ANALYTICS_SLOTS.try_acquire() else {
        tracing::error!(service = "gateway", request_id = %entry.request_id, "request analytics capacity exceeded");
        return;
    };
    tokio::spawn(async move {
        let _slot = slot;
        let tracking = entry.wati_tracking.as_ref();
        let initial_delivery_status = tracking.and_then(|t| t.delivery_status);
        let first_local_id = tracking.and_then(|t| t.local_message_ids.first()).cloned();
        let first_wati_id = tracking.and_then(|t| t.wati_message_ids.first()).cloned();
        let first_wa_id = tracking
            .and_then(|t| t.whatsapp_message_ids.first())
            .cloned();

        let result = timeout(
            ANALYTICS_INSERT_TIMEOUT,
            sqlx::query_scalar::<_, Uuid>(
                "INSERT INTO gateway_request_logs (
                    organization_id, application_id, environment_id, api_key_id,
                    provider_connection_id, request_id, correlation_id,
                    provider_slug, application_slug, mode, method, route_path,
                    template_name, http_status, upstream_status, success,
                    error_code, failure_reason, latency_ms,
                    delivery_status, wati_local_message_id, wati_message_id, whatsapp_message_id, exchange
                 )
                 VALUES (
                    $1, $2, $3, $4,
                    $5, $6, $7,
                    $8, $9, $10, $11, $12,
                    $13, $14, $15, $16,
                    $17, $18, $19,
                    $20, $21, $22, $23, $24
                 ) RETURNING id",
            )
            .bind(entry.organization_id)
            .bind(entry.application_id)
            .bind(entry.environment_id)
            .bind(entry.api_key_id)
            .bind(entry.provider_connection_id)
            .bind(entry.request_id)
            .bind(entry.correlation_id)
            .bind(&entry.provider_slug)
            .bind(&entry.application_slug)
            .bind(entry.mode)
            .bind(&entry.method)
            .bind(&entry.route_path)
            .bind(&entry.template_name)
            .bind(i32::from(entry.http_status))
            .bind(entry.upstream_status.map(i32::from))
            .bind(entry.success)
            .bind(&entry.error_code)
            .bind(&entry.failure_reason)
            .bind(entry.latency_ms.max(0))
            .bind(initial_delivery_status)
            .bind(&first_local_id)
            .bind(&first_wati_id)
            .bind(&first_wa_id).bind(&entry.exchange)
            .fetch_one(&pool),
        )
        .await;

        if !matches!(result, Ok(Ok(_))) {
            tracing::warn!(
                service = "gateway",
                request_id = %entry.request_id,
                "failed to persist gateway request analytics log"
            );
            return;
        }

        if let Some(ref tracking) = entry.wati_tracking {
            persist_wati_send_messages(&pool, &entry.request_id, &entry, tracking).await;
        }
        if let Ok(Ok(log)) = result {
            if entry.success && !entry.documents.is_empty() {
                crate::archive::enqueue(&pool, entry.organization_id, log, entry.documents, false)
                    .await;
            }
        }
    });
}

async fn persist_wati_send_messages(
    pool: &PgPool,
    request_id: &Uuid,
    entry: &GatewayRequestLogEntry,
    tracking: &WatiSendTracking,
) {
    let count = tracking
        .local_message_ids
        .len()
        .max(tracking.wati_message_ids.len())
        .max(tracking.whatsapp_message_ids.len());
    if count == 0 {
        return;
    }

    for i in 0..count {
        let local_id = tracking.local_message_ids.get(i).cloned();
        let wati_id = tracking.wati_message_ids.get(i).cloned();
        let wa_id = tracking.whatsapp_message_ids.get(i).cloned();

        let _ = timeout(
            ANALYTICS_INSERT_TIMEOUT,
            sqlx::query(
                "INSERT INTO gateway_wati_messages (
                    organization_id, application_id, request_id, provider_connection_id,
                    template_name, local_message_id, wati_message_id, whatsapp_message_id,
                    delivery_status
                 )
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8, 'queued')",
            )
            .bind(entry.organization_id)
            .bind(entry.application_id)
            .bind(*request_id)
            .bind(entry.provider_connection_id)
            .bind(&entry.template_name)
            .bind(&local_id)
            .bind(&wati_id)
            .bind(&wa_id)
            .execute(pool),
        )
        .await;

        // Reconcile if a webhook event arrived slightly faster than our async insert.
        if let Ok(Ok(Some((event_type, Some(status), failed_code, failed_detail)))) = timeout(
            ANALYTICS_INSERT_TIMEOUT,
            sqlx::query_as::<_, (String, Option<String>, Option<String>, Option<String>)>(
                "SELECT event_type, normalized_status, failed_code, failed_detail
                 FROM wati_webhook_events
                 WHERE received_at >= now() - interval '2 minutes'
                   AND (
                        ($1::text IS NOT NULL AND local_message_id = $1)
                     OR ($2::text IS NOT NULL AND wati_message_id = $2)
                     OR ($3::text IS NOT NULL AND whatsapp_message_id = $3)
                   )
                 ORDER BY received_at DESC
                 LIMIT 1",
            )
            .bind(&local_id)
            .bind(&wati_id)
            .bind(&wa_id)
            .fetch_optional(pool),
        )
        .await
        {
            let _ = timeout(
                ANALYTICS_INSERT_TIMEOUT,
                sqlx::query(
                    "UPDATE gateway_wati_messages
                     SET delivery_status = $2,
                         failed_code = COALESCE($3, failed_code),
                         failed_detail = COALESCE($4, failed_detail),
                         last_event_type = $5,
                         last_event_at = now()
                     WHERE request_id = $1",
                )
                .bind(*request_id)
                .bind(&status)
                .bind(&failed_code)
                .bind(&failed_detail)
                .bind(&event_type)
                .execute(pool),
            )
            .await;

            let _ = timeout(
                ANALYTICS_INSERT_TIMEOUT,
                sqlx::query(
                    "UPDATE gateway_request_logs
                     SET delivery_status = $2,
                         delivery_failed_code = COALESCE($3, delivery_failed_code),
                         delivery_failed_detail = COALESCE($4, delivery_failed_detail),
                         last_webhook_event = $5,
                         webhook_received_at = now()
                     WHERE request_id = $1",
                )
                .bind(*request_id)
                .bind(&status)
                .bind(&failed_code)
                .bind(&failed_detail)
                .bind(&event_type)
                .execute(pool),
            )
            .await;
        }
    }
}

fn sanitize_identifier(raw: &str, max_len: usize) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > max_len {
        return None;
    }
    if !trimmed
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'_')
    {
        return None;
    }
    Some(trimmed.to_owned())
}

fn extract_json_message(val: &Value) -> Option<String> {
    let raw = val
        .get("info")
        .or_else(|| val.get("message"))
        .or_else(|| val.get("error").and_then(|e| e.get("message")))
        .or_else(|| val.get("error"))
        .and_then(Value::as_str)?;
    // A provider can echo the message, token or recipient in free-form errors.
    match raw.trim() {
        "Template not approved" | "Invalid whatsappNumber" | "Template paused" => {
            Some(raw.trim().to_owned())
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_wati_template_names_from_query_and_json_body() {
        let uri: Uri =
            "/api/v1/sendTemplateMessage?whatsappNumber=919999999999&template_name=ip_alert_daily"
                .parse()
                .unwrap();
        assert_eq!(
            extract_wati_template_name(&uri, b"{}").as_deref(),
            Some("ip_alert_daily")
        );

        let no_query_uri: Uri = "/api/v1/sendTemplateMessage".parse().unwrap();
        let body = br#"{"template_name":"welcome_template","broadcast_name":"b1"}"#;
        assert_eq!(
            extract_wati_template_name(&no_query_uri, body).as_deref(),
            Some("welcome_template")
        );

        let camel_body = br#"{"templateName":"camel_tpl"}"#;
        assert_eq!(
            extract_wati_template_name(&no_query_uri, camel_body).as_deref(),
            Some("camel_tpl")
        );
    }

    #[test]
    fn partial_delivery_and_untrusted_error_text_are_safe() {
        let partial = inspect_wati_response(
            200,
            None,
            br#"{"success":true,"recipients":[{"errors":["private text"]}]}"#,
        );
        assert_eq!(partial.1.as_deref(), Some("WATI_RECIPIENT_ERROR"));
        assert!(!partial.2.unwrap().contains("private text"));
        let err = inspect_wati_response(400, None, br#"{"message":"private customer number"}"#);
        assert_eq!(err.2.as_deref(), Some("HTTP 400"));
    }

    #[test]
    fn inspects_wati_success_soft_failure_and_http_failure() {
        let ok = inspect_wati_response(
            200,
            Some("application/json"),
            br#"{"result":true,"info":"success"}"#,
        );
        assert_eq!(ok, (true, None, None));

        let soft_fail = inspect_wati_response(
            200,
            Some("application/json"),
            br#"{"result":false,"info":"Template not approved"}"#,
        );
        assert_eq!(
            soft_fail,
            (
                false,
                Some("WATI_RESULT_FALSE".to_owned()),
                Some("Template not approved".to_owned())
            )
        );

        let http_fail = inspect_wati_response(
            400,
            Some("application/json"),
            br#"{"message":"Invalid whatsappNumber"}"#,
        );
        assert_eq!(
            http_fail,
            (
                false,
                Some("UPSTREAM_HTTP_400".to_owned()),
                Some("Invalid whatsappNumber".to_owned())
            )
        );
    }

    #[test]
    fn extracts_wati_tracking_ids_from_send_template_response() {
        let resp = br#"{
            "result": true,
            "contact": { "id": "6a3f4502b8fda855a21e50d8" },
            "model": { "ids": ["387f852c-2dc2-4caf-9495-3333b92781f9"] }
        }"#;
        let tr = extract_wati_send_tracking("/api/v1/sendTemplateMessage", 200, resp).unwrap();
        assert_eq!(tr.delivery_status, Some("queued"));
        assert_eq!(
            tr.local_message_ids,
            vec!["387f852c-2dc2-4caf-9495-3333b92781f9"]
        );
        assert!(extract_wati_send_tracking("/api/ext/v3/webhooks", 200, resp).is_none());
    }
}

pub(crate) fn scrub(value: &mut Value) {
    match value {
        Value::Object(map) => {
            let sensitive = |key: &str| {
                let k: String = key
                    .to_ascii_lowercase()
                    .chars()
                    .filter(char::is_ascii_alphanumeric)
                    .collect();
                [
                    "auth",
                    "token",
                    "secret",
                    "password",
                    "key",
                    "cookie",
                    "signature",
                    "credential",
                    "base64",
                    "reasoning",
                ]
                .iter()
                .any(|word| k.contains(word))
            };
            let private_param = ["name", "key"]
                .iter()
                .any(|key| map.get(*key).and_then(Value::as_str).is_some_and(sensitive));
            for (key, child) in map {
                if child.is_u64()
                    && matches!(
                        key.as_str(),
                        "prompt_tokens"
                            | "completion_tokens"
                            | "total_tokens"
                            | "max_tokens"
                            | "maxOutputTokens"
                            | "promptTokenCount"
                            | "candidatesTokenCount"
                            | "totalTokenCount"
                    )
                {
                    continue;
                }
                if sensitive(key)
                    || (private_param && key.eq_ignore_ascii_case("value"))
                    || matches!(
                        key.as_str(),
                        "inlineData" | "inline_data" | "thoughtSignature"
                    )
                {
                    *child = Value::String("[hidden]".into());
                } else {
                    scrub(child);
                }
            }
        }
        Value::Array(items) => items.iter_mut().for_each(scrub),
        Value::String(s) => {
            let lower = s.to_ascii_lowercase();
            if lower.contains("bearer")
                || lower.contains("authorization")
                || s.len() > 8192
                || lower.starts_with("data:")
            {
                *s = "[hidden]".into();
            } else if lower.contains("://") {
                if let Some(i) = s.find(['?', '#']) {
                    s.truncate(i);
                }
                if s.contains('@') {
                    *s = "[hidden]".into();
                }
            }
        }
        _ => {}
    }
}

pub fn capture(body: &[u8], wati: Option<(&Uri, &str)>) -> Option<Value> {
    if std::env::var("APIMAN_CAPTURE_JSON").as_deref() != Ok("1") {
        return None;
    }
    let mut request = serde_json::json!({"body":decode(body)});
    if let Some((uri, path)) = wati {
        let query = url::form_urlencoded::parse(uri.query().unwrap_or_default().as_bytes())
            .filter(|(k, _)| {
                matches!(
                    k.to_ascii_lowercase().as_str(),
                    "whatsappnumber"
                        | "messagetext"
                        | "message"
                        | "filename"
                        | "fileurl"
                        | "phone"
                        | "template_name"
                )
            })
            .collect::<std::collections::BTreeMap<_, _>>();
        request["query"] = serde_json::json!(query);
        if let Some(number) = path
            .split('/')
            .next_back()
            .filter(|n| n.len() >= 7 && n.chars().all(|c| c.is_ascii_digit() || c == '+'))
        {
            request["target"] = Value::String(number.into());
        }
    }
    scrub(&mut request);
    Some(serde_json::json!({"request":request}))
}

fn decode(bytes: &[u8]) -> Value {
    if bytes.len() > 32768 {
        return Value::Null;
    }
    serde_json::from_slice(bytes).unwrap_or_default()
}

pub fn with_reply(mut exchange: Option<Value>, bytes: &[u8]) -> Option<Value> {
    if let Some(v) = exchange.as_mut() {
        v["response"] = decode(bytes);
        scrub(&mut v["response"]);
    }
    exchange
}

#[test]
fn hides_nested_credentials() {
    let mut v = serde_json::json!({"a":[{"api_key":"abc","note":"Bearer abc","file":"https://example.org/test.pdf?sig=abc"}]});
    scrub(&mut v);
    assert!(!v.to_string().contains("abc"));
    assert_eq!(v["a"][0]["file"], "https://example.org/test.pdf");
}

// JSON capture records only metadata, even when the independent archive is enabled.
pub fn upload_metadata(content_type: Option<&str>, body: &[u8]) -> Option<Value> {
    use sha2::{Digest, Sha256};
    let (filename, bytes) = upload_part(content_type, body)?;
    let mut metadata = serde_json::json!({"filename":filename,"bytes":bytes.len(),"sha256":format!("{:x}",Sha256::digest(bytes))});
    scrub(&mut metadata);
    Some(metadata)
}

pub fn upload_part<'a>(content_type: Option<&str>, body: &'a [u8]) -> Option<(&'a str, &'a [u8])> {
    let mut fields = content_type?.split(';');
    if !fields
        .next()?
        .trim()
        .eq_ignore_ascii_case("multipart/form-data")
    {
        return None;
    }
    let boundary = fields
        .find_map(|field| field.trim().strip_prefix("boundary="))?
        .trim_matches('"');
    if boundary.is_empty() || boundary.len() > 70 || boundary.contains(['\r', '\n']) {
        return None;
    }
    let delimiter = format!("\r\n--{boundary}");
    let mut rest = body.strip_prefix(format!("--{boundary}\r\n").as_bytes())?;
    for _ in 0..32 {
        let split = rest.windows(4).take(4096).position(|w| w == b"\r\n\r\n")?;
        let header = std::str::from_utf8(&rest[..split]).ok()?;
        let contents = &rest[split + 4..];
        let end = contents
            .windows(delimiter.len())
            .position(|w| w == delimiter.as_bytes())?;
        let after = &contents[end + delimiter.len()..];
        if !after.starts_with(b"--") && !after.starts_with(b"\r\n") {
            return None;
        }
        if let Some(raw) = header
            .lines()
            .find(|s| s.to_ascii_lowercase().starts_with("content-disposition:"))
            .and_then(|s| {
                s.split(';')
                    .find_map(|v| v.trim().strip_prefix("filename="))
            })
        {
            let filename = raw.trim_matches('"').rsplit(['/', '\\']).next()?;
            if filename.is_empty() || filename.len() > 512 {
                return None;
            }
            return Some((filename, &contents[..end]));
        }
        rest = after.strip_prefix(b"\r\n")?;
    }
    None
}

#[test]
fn upload_digest_excludes_multipart_headers() {
    let body=b"--test\r\nContent-Disposition: form-data; name=\"file\"; filename=\"report.pdf\"\r\n\r\nabc\r\n--test--\r\n";
    let value = upload_metadata(Some("multipart/form-data; boundary=test"), body).unwrap();
    assert_eq!(value["filename"], "report.pdf");
    assert_eq!(value["bytes"], 3);
    assert_eq!(
        value["sha256"],
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    assert!(upload_metadata(None, body).is_none());
}

// Keep only visible text from bounded, single-choice provider streams. Scrub after
// joining fragments so a credential split across two deltas remains hidden.
pub fn stream_reply(mut exchange: Option<Value>, preview: &[u8], complete: bool) -> Option<Value> {
    let record = exchange.as_mut()?;
    record["streamed"] = Value::Bool(true);
    if !complete || preview.len() > 32768 {
        return exchange;
    }
    let mut text = String::new();
    for line in String::from_utf8_lossy(preview)
        .lines()
        .filter_map(|l| l.strip_prefix("data:"))
    {
        if line.trim() == "[DONE]" {
            continue;
        }
        let Ok(event) = serde_json::from_str::<Value>(line) else {
            return exchange;
        };
        if let Some(delta) = event
            .pointer("/choices/0/delta/content")
            .and_then(Value::as_str)
        {
            text.push_str(delta);
        }
        if let Some(parts) = event
            .pointer("/candidates/0/content/parts")
            .and_then(Value::as_array)
        {
            for part in parts {
                if part["thought"] != true {
                    if let Some(t) = part["text"].as_str() {
                        text.push_str(t);
                    }
                }
            }
        }
    }
    if !text.is_empty() {
        record["response"] = serde_json::json!({"text":text});
        scrub(&mut record["response"]);
    }
    exchange
}

#[test]
fn captured_stream_and_parameters_are_scrubbed() {
    let mut value = serde_json::json!({"parameters":[{"name":"api_key","value":"sensitive"}],"usage":{"total_tokens":33}});
    scrub(&mut value);
    assert_eq!(value["parameters"][0]["value"], "[hidden]");
    assert_eq!(value["usage"]["total_tokens"], 33);
    let stream = br#"data: {"choices":[{"delta":{"content":"Bea"}}]}
data: {"choices":[{"delta":{"content":"rer sensitive"}}]}
"#;
    assert_eq!(
        stream_reply(Some(value), stream, true).unwrap()["response"]["text"],
        "[hidden]"
    );
}
