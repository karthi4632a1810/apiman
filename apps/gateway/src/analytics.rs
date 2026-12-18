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

pub fn spawn_record_request_log(pool: PgPool, entry: GatewayRequestLogEntry) {
    let Ok(slot) = ANALYTICS_SLOTS.try_acquire() else {
        tracing::error!(service = "gateway", request_id = %entry.request_id, "request analytics capacity exceeded");
        return;
    };
    tokio::spawn(async move {
        let _slot = slot;
        let result = timeout(
            ANALYTICS_INSERT_TIMEOUT,
            sqlx::query(
                "INSERT INTO gateway_request_logs (
                    organization_id, application_id, environment_id, api_key_id,
                    provider_connection_id, request_id, correlation_id,
                    provider_slug, application_slug, mode, method, route_path,
                    template_name, http_status, upstream_status, success,
                    error_code, failure_reason, latency_ms
                 )
                 VALUES (
                    $1, $2, $3, $4,
                    $5, $6, $7,
                    $8, $9, $10, $11, $12,
                    $13, $14, $15, $16,
                    $17, $18, $19
                 )",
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
            .execute(&pool),
        )
        .await;

        if !matches!(result, Ok(Ok(_))) {
            tracing::warn!(
                service = "gateway",
                request_id = %entry.request_id,
                "failed to persist gateway request analytics log"
            );
        }
    });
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
}
