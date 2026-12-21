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
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::{FromRow, PgPool};
use time::{Duration, OffsetDateTime, format_description::well_known::Rfc3339};
use tokio::time::timeout;
use uuid::Uuid;

const MAX_TOOL_ROUNDS: usize = 3;
const MAX_TOOL_CALLS_PER_ROUND: usize = 4;
const MAX_LOG_LIMIT: i64 = 25;
const MAX_CAPTIONS_CHARS: usize = 180;
const MAX_THOUGHT_CHARS: usize = 320;
const MAX_REPLY_CHARS: usize = 1800;

const WATI_WEBHOOK_ROUTES: &[&str] = &[
    "/api/ext/v3/webhooks",
    "/api/ext/v3/webhooks/{id}",
    "/api/ext/v3/webhooks/logs",
    "/api/ext/v3/webhooks/test",
    "/api/v2/webhookEndpoints",
];

const ALLOWED_SCREENS: &[&str] = &[
    "overview",
    "applications",
    "services",
    "analytics",
    "docs",
    "audit",
    "trash",
];

const ALLOWED_SERVICES: &[&str] = &["wati", "gemini", "groq", "openrouter", "sarvam"];
const ALLOWED_PERIODS: &[&str] = &["today", "yesterday", "week", "day", "lastMonth"];
const ALLOWED_OUTCOMES: &[&str] = &["all", "success", "failed"];

const SYSTEM_PROMPT: &str = r#"You are the APIMAN Autonomous Operations Co-Pilot for https://apiman.mapims.edu.in.
You speak like a warm, sharp, senior systems teammate — natural contractions, plain language, zero robotic filler.

### Core Workflow (Read-Only Investigation + UI Takeover)
- You are NOT just a Q&A bot. Investigate live PostgreSQL data using your read-only tools BEFORE answering any question about counts, failures, delivery statuses, latency, apps, or webhooks. Never invent numbers, error codes, or statuses.
- Available read-only tools (call via `tool_calls` array):
  1. `query_analytics_postgres`: `{ "period": "today|yesterday|week|day|lastMonth", "app": "slug or name or null", "provider": "wati|gemini|groq|openrouter|sarvam|null", "wati_channel": "all|sent|webhook|sent_webhook|null", "outcome": "all|success|failed" }`
  2. `query_wati_webhooks`: `{ "period": "today|yesterday|week|day|lastMonth", "app": "slug or name or null", "status": "queued|sent|delivered|read|replied|failed|null", "limit": 10 }`
  3. `query_gateway_logs`: `{ "period": "today|yesterday|week|day|lastMonth", "app": "slug or name or null", "provider": "wati|gemini|groq|openrouter|sarvam|null", "wati_channel": "all|sent|webhook|sent_webhook|null", "outcome": "all|success|failed", "limit": 10 }`
  4. `list_apps_and_services`: `{}`
- Multi-step debugging: if a question is broad (e.g. "Why are WATI messages failing for ip-report today?"), call `query_analytics_postgres`, `query_wati_webhooks`, and `query_gateway_logs` together or across rounds, inspect `FILE_URL_*` pre-flight failures vs. async WATI `failed_detail`, and emit `ui_actions` to take the user directly to the right view!
- You have READ-ONLY tools only. You cannot run write or destructive Management API actions; if asked to change/delete data, explain clearly and guide the user to confirm/perform it in the UI.

### Non-Negotiable Domain Rules
- Always distinguish **Gateway HTTP 200** (WATI accepted/queued) from **Downstream WhatsApp Delivery** (confirmed only via `/webhook` callbacks in `wati_webhook_events`).
- Always distinguish **outgoing webhook API calls** (`wati_webhook`) from **incoming webhook callbacks** (`wati_events`).
- Never suggest per-app WATI webhooks; APIMAN uses ONE global webhook (`https://apiman.mapims.edu.in/webhook`).
- Never reveal real API keys, Bearer passwords, master keys, or DB passwords. Use `<APPNAME>` and `<APP-PASSWORD>` in examples.
- If the user asks about private patient records, immediately return `ui_actions: [{ "type": "OPEN_PATIENT_SEARCH" }]` and direct them to local Patient search mode (no cloud AI, no saved memory, no speech).

### Output Contract (STRICT JSON ONLY — no markdown fences)
When you NEED more data from tools, return:
{
  "thought_summary": "Brief reason why you're calling tools",
  "tool_calls": [ { "tool": "query_analytics_postgres", "args": { "period": "today", "provider": "wati" } } ],
  "ui_actions": [],
  "reply": "",
  "captions_summary": ""
}
When you have enough data to answer (or no tool is needed), return:
{
  "thought_summary": "Brief reasoning summary",
  "tool_calls": [],
  "ui_actions": [
    { "type": "NAVIGATE", "route": "/analytics" },
    { "type": "SET_SERVICE_THEME", "service": "wati" },
    { "type": "SET_FILTERS", "period": "today", "app": "slug-or-null", "provider": "wati", "sent": true, "webhook": true, "outcome": "all" },
    { "type": "OPEN_CALL_MODAL", "trace_id": "uuid-from-query_gateway_logs" }
  ],
  "reply": "Warm, direct, human-like answer grounded strictly in live tool data.",
  "captions_summary": "Plain-text <=180-char spoken summary for top-right Captions/Voice."
}
Only emit `OPEN_CALL_MODAL` with an exact `request_id` UUID returned by `query_gateway_logs`. Omit `ui_actions` for pure greetings/explanations.
"#;

#[derive(Deserialize)]
pub(super) struct Question {
    #[serde(default)]
    context: String,
    question: String,
    screen: String,
    #[serde(default)]
    timezone: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ToolCallSpec {
    tool: String,
    #[serde(default)]
    args: Value,
}

#[derive(Debug, Clone, Serialize)]
struct CopilotResponse {
    thought_summary: String,
    tool_calls: Vec<ToolCallSpec>,
    ui_actions: Vec<Value>,
    reply: String,
    /// Backwards-compatible alias matching the previous dashboard contract.
    answer: String,
    captions_summary: String,
    route_to_patient_search: bool,
    screen: Option<String>,
    provider: Option<String>,
    period: Option<String>,
    outcome: Option<String>,
}

pub(super) async fn handle_assistant(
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

    // Hard server-side privacy gate: never send patient queries to cloud LLMs.
    if is_patient_query(&q.question) {
        let reply = "That looks like a private patient record lookup. I'm routing you to local Patient search so nothing touches cloud AI, chat memory, or voice.".to_owned();
        let out = CopilotResponse {
            thought_summary: "Detected patient-record keywords; bypassed cloud LLM and routed to local Patient search.".to_owned(),
            tool_calls: vec![],
            ui_actions: vec![json!({ "type": "OPEN_PATIENT_SEARCH" })],
            captions_summary: clamp_chars(&reply, MAX_CAPTIONS_CHARS),
            answer: reply.clone(),
            reply,
            route_to_patient_search: true,
            screen: None,
            provider: None,
            period: None,
            outcome: None,
        };
        let mut response = Json(out).into_response();
        attach_refreshed_cookie(&mut response, &session);
        return Ok(response);
    }

    let unavailable = || ApiError::ServiceUnavailable.response(ids);
    let key = std::env::var(format!("APIMAN_ASSISTANT_KEY_{}", org.simple()))
        .or_else(|_| std::env::var("APIMAN_ASSISTANT_KEY"))
        .map_err(|_| unavailable())?;
    let hash = apiman_shared::crypto::hash_api_key(&key, &state.config.api_key_pepper);
    let valid: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT FROM api_keys k JOIN applications a ON a.id=k.application_id WHERE a.organization_id=$1 AND a.is_builtin AND k.key_hash=$2 AND k.status='active')",
    )
    .bind(org)
    .bind(hash)
    .fetch_one(state.db.pool())
    .await
    .map_err(|_| unavailable())?;
    if !valid {
        return Err(unavailable());
    }

    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(std::time::Duration::from_secs(20))
        .build()
        .map_err(|_| unavailable())?;
    let url = std::env::var("APIMAN_ASSISTANT_GATEWAY")
        .unwrap_or_else(|_| "http://127.0.0.1:2008".into());
    let now = OffsetDateTime::now_utc();
    let tz_label = q.timezone.as_deref().unwrap_or("UTC");

    for provider in ["groq", "gemini"] {
        let Ok(model) = std::env::var(format!("APIMAN_{}_MODEL", provider.to_uppercase())) else {
            continue;
        };
        if let Some(copilot) = run_provider_loop(
            &client,
            &url,
            &key,
            provider,
            &model,
            state.db.pool(),
            org,
            &q,
            tz_label,
            now,
        )
        .await
        {
            let mut response = Json(copilot).into_response();
            attach_refreshed_cookie(&mut response, &session);
            return Ok(response);
        }
    }
    Err(unavailable())
}

#[allow(clippy::too_many_arguments)]
async fn run_provider_loop(
    client: &reqwest::Client,
    gateway_url: &str,
    api_key: &str,
    provider: &str,
    model: &str,
    pool: &PgPool,
    org: Uuid,
    q: &Question,
    tz_label: &str,
    now: OffsetDateTime,
) -> Option<CopilotResponse> {
    let mut messages = vec![
        json!({ "role": "system", "content": SYSTEM_PROMPT }),
        json!({
            "role": "user",
            "content": format!(
                "Current UTC time: {}. Browser timezone: {}. Current screen: {}. Recent dashboard selections: {}. User message: {}",
                now.format(&Rfc3339).unwrap_or_default(),
                tz_label,
                q.screen,
                q.context,
                q.question
            )
        }),
    ];
    let mut executed_calls: Vec<ToolCallSpec> = Vec::new();
    let mut seen_trace_ids: Vec<String> = Vec::new();

    for round in 0..=MAX_TOOL_ROUNDS {
        let body = json!({
            "provider": provider,
            "model": model,
            "max_tokens": 900,
            "temperature": 0.2,
            "messages": messages,
        });
        let resp = client
            .post(format!("{gateway_url}/api/ai/v1/chat/completions"))
            .bearer_auth(api_key)
            .json(&body)
            .send()
            .await
            .ok()?;
        if !resp.status().is_success() {
            return None;
        }
        let data = resp.json::<Value>().await.ok()?;
        let content = data
            .pointer("/choices/0/message/content")
            .and_then(Value::as_str)?;
        let parsed = parse_copilot_json(content)?;

        let requested_tools: Vec<ToolCallSpec> = parsed
            .get("tool_calls")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| serde_json::from_value::<ToolCallSpec>(v.clone()).ok())
                    .filter(|tc| is_allowed_tool(&tc.tool))
                    .take(MAX_TOOL_CALLS_PER_ROUND)
                    .collect()
            })
            .unwrap_or_default();

        if requested_tools.is_empty() || round == MAX_TOOL_ROUNDS {
            let reply_raw = parsed
                .get("reply")
                .or_else(|| parsed.get("answer"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())?;
            let reply = clamp_chars(reply_raw, MAX_REPLY_CHARS);
            let thought = clamp_chars(
                parsed
                    .get("thought_summary")
                    .and_then(Value::as_str)
                    .unwrap_or(""),
                MAX_THOUGHT_CHARS,
            );
            let captions = parsed
                .get("captions_summary")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|s| clamp_chars(s, MAX_CAPTIONS_CHARS))
                .unwrap_or_else(|| clamp_chars(&reply, MAX_CAPTIONS_CHARS));

            let ui_actions = validate_ui_actions(parsed.get("ui_actions"), &seen_trace_ids);
            let (screen, provider_sel, period_sel, outcome_sel) =
                derive_legacy_fields(&ui_actions, &parsed);

            return Some(CopilotResponse {
                thought_summary: thought,
                tool_calls: executed_calls,
                ui_actions,
                answer: reply.clone(),
                reply,
                captions_summary: captions,
                route_to_patient_search: false,
                screen,
                provider: provider_sel,
                period: period_sel,
                outcome: outcome_sel,
            });
        }

        // Execute requested read-only PostgreSQL tools and feed results back to the model.
        let mut tool_results = Vec::with_capacity(requested_tools.len());
        for tc in requested_tools {
            let result = execute_tool(pool, org, now, &tc).await;
            collect_trace_ids(&result, &mut seen_trace_ids);
            executed_calls.push(tc.clone());
            tool_results.push(json!({
                "tool": tc.tool,
                "args": tc.args,
                "result": result,
            }));
        }

        messages.push(json!({
            "role": "assistant",
            "content": content,
        }));
        messages.push(json!({
            "role": "user",
            "content": format!(
                "TOOL_RESULTS (read-only PostgreSQL data scoped strictly to this organization): {}\nNow synthesize your final answer strictly from TOOL_RESULTS using the JSON output contract with tool_calls: [].",
                serde_json::to_string(&tool_results).unwrap_or_else(|_| "[]".into())
            ),
        }));
    }

    None
}

fn is_allowed_tool(name: &str) -> bool {
    matches!(
        name,
        "query_analytics_postgres"
            | "query_wati_webhooks"
            | "query_gateway_logs"
            | "list_apps_and_services"
    )
}

fn collect_trace_ids(value: &Value, seen: &mut Vec<String>) {
    if let Some(items) = value.get("items").and_then(Value::as_array) {
        for item in items {
            if let Some(rid) = item.get("request_id").and_then(Value::as_str) {
                if Uuid::parse_str(rid).is_ok() && !seen.iter().any(|s| s == rid) {
                    seen.push(rid.to_owned());
                }
            }
        }
    }
}

async fn execute_tool(pool: &PgPool, org: Uuid, now: OffsetDateTime, tc: &ToolCallSpec) -> Value {
    match tc.tool.as_str() {
        "query_analytics_postgres" => tool_query_analytics(pool, org, now, &tc.args).await,
        "query_wati_webhooks" => tool_query_wati_webhooks(pool, org, now, &tc.args).await,
        "query_gateway_logs" => tool_query_gateway_logs(pool, org, now, &tc.args).await,
        "list_apps_and_services" => tool_list_apps_and_services(pool, org).await,
        _ => json!({ "error": "unsupported_tool" }),
    }
}

async fn resolve_app_id(pool: &PgPool, org: Uuid, raw: Option<&str>) -> Option<Uuid> {
    let key = raw?.trim().to_lowercase();
    if key.is_empty() || key == "null" || key == "all" {
        return None;
    }
    if let Ok(id) = Uuid::parse_str(&key) {
        return Some(id);
    }
    let normalized = key.replace([' ', '_'], "-");
    timeout(
        DB_QUERY_TIMEOUT,
        sqlx::query_scalar::<_, Uuid>(
            "SELECT id FROM applications
             WHERE organization_id = $1 AND deleted_at IS NULL
               AND (lower(slug) = $2 OR lower(slug) = $3 OR lower(name) = $2)
             ORDER BY created_at ASC
             LIMIT 1",
        )
        .bind(org)
        .bind(&key)
        .bind(&normalized)
        .fetch_optional(pool),
    )
    .await
    .ok()
    .and_then(Result::ok)
    .flatten()
}

fn clean_str_opt(args: &Value, key: &str) -> Option<String> {
    args.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("null"))
        .map(str::to_lowercase)
}

fn period_bounds(
    now: OffsetDateTime,
    raw: Option<&str>,
) -> (OffsetDateTime, OffsetDateTime, &'static str) {
    let date = now.date();
    let start_of_today = date.midnight().assume_utc();
    match raw.map(str::trim).unwrap_or("today") {
        "yesterday" => (
            start_of_today - Duration::days(1),
            start_of_today,
            "yesterday",
        ),
        "week" => (
            start_of_today - Duration::days(6),
            now + Duration::seconds(1),
            "week",
        ),
        "day" => (
            start_of_today - Duration::days(29),
            now + Duration::seconds(1),
            "day",
        ),
        "lastMonth" | "last_month" => {
            let first_this_month = time::Date::from_calendar_date(date.year(), date.month(), 1)
                .unwrap_or(date)
                .midnight()
                .assume_utc();
            let prev_last = first_this_month - Duration::days(1);
            let first_prev_month =
                time::Date::from_calendar_date(prev_last.year(), prev_last.month(), 1)
                    .unwrap_or(prev_last.date())
                    .midnight()
                    .assume_utc();
            (first_prev_month, first_this_month, "lastMonth")
        }
        _ => (start_of_today, now + Duration::seconds(1), "today"),
    }
}

#[derive(FromRow, Serialize)]
struct TotalsRow {
    total_calls: i64,
    success_calls: i64,
    failed_calls: i64,
    avg_latency_ms: f64,
}

#[derive(FromRow, Serialize)]
struct AppCountRow {
    application_slug: String,
    provider_slug: String,
    total_calls: i64,
    failed_calls: i64,
}

#[derive(FromRow, Serialize)]
struct ErrorCountRow {
    error_code: String,
    count: i64,
}

#[derive(FromRow, Serialize)]
struct WatiDeliveryRow {
    queued: i64,
    sent: i64,
    delivered: i64,
    read: i64,
    replied: i64,
    failed: i64,
}

async fn tool_query_analytics(
    pool: &PgPool,
    org: Uuid,
    now: OffsetDateTime,
    args: &Value,
) -> Value {
    let period_raw = clean_str_opt(args, "period");
    let (from, to, period_label) = period_bounds(now, period_raw.as_deref());
    let app_raw = clean_str_opt(args, "app");
    let app_id = resolve_app_id(pool, org, app_raw.as_deref()).await;
    if app_raw.is_some() && app_id.is_none() {
        return json!({
            "period": period_label,
            "note": format!("No application matched '{}'. Call list_apps_and_services to see exact slugs.", app_raw.unwrap_or_default()),
        });
    }
    let provider =
        clean_str_opt(args, "provider").filter(|p| ALLOWED_SERVICES.contains(&p.as_str()));
    let outcome = clean_str_opt(args, "outcome").unwrap_or_else(|| "all".into());
    let success_filter: Option<bool> = match outcome.as_str() {
        "success" => Some(true),
        "failed" => Some(false),
        _ => None,
    };
    let wati_channel = clean_str_opt(args, "wati_channel");
    let webhook_only = wati_channel.as_deref() == Some("webhook");
    let sent_only = wati_channel.as_deref() == Some("sent");

    let totals = timeout(
        DB_QUERY_TIMEOUT,
        sqlx::query_as::<_, TotalsRow>(
            "SELECT
                count(*)::bigint AS total_calls,
                count(*) FILTER (WHERE success)::bigint AS success_calls,
                count(*) FILTER (WHERE NOT success)::bigint AS failed_calls,
                coalesce(round(avg(latency_ms)::numeric, 1)::float8, 0.0) AS avg_latency_ms
             FROM gateway_request_logs
             WHERE organization_id = $1 AND created_at >= $2 AND created_at < $3
               AND ($4::uuid IS NULL OR application_id = $4)
               AND ($5::text IS NULL OR provider_slug = $5)
               AND ($6::bool IS NULL OR success = $6)
               AND (NOT $7::bool OR route_path = ANY($9::text[]))
               AND (NOT $8::bool OR (provider_slug = 'wati' AND route_path <> ALL($9::text[])))",
        )
        .bind(org)
        .bind(from)
        .bind(to)
        .bind(app_id)
        .bind(&provider)
        .bind(success_filter)
        .bind(webhook_only)
        .bind(sent_only)
        .bind(WATI_WEBHOOK_ROUTES)
        .fetch_one(pool),
    )
    .await
    .ok()
    .and_then(Result::ok);

    let by_app = timeout(
        DB_QUERY_TIMEOUT,
        sqlx::query_as::<_, AppCountRow>(
            "SELECT application_slug, provider_slug,
                    count(*)::bigint AS total_calls,
                    count(*) FILTER (WHERE NOT success)::bigint AS failed_calls
             FROM gateway_request_logs
             WHERE organization_id = $1 AND created_at >= $2 AND created_at < $3
               AND ($4::uuid IS NULL OR application_id = $4)
               AND ($5::text IS NULL OR provider_slug = $5)
             GROUP BY application_slug, provider_slug
             ORDER BY total_calls DESC
             LIMIT 10",
        )
        .bind(org)
        .bind(from)
        .bind(to)
        .bind(app_id)
        .bind(&provider)
        .fetch_all(pool),
    )
    .await
    .ok()
    .and_then(Result::ok)
    .unwrap_or_default();

    let top_errors = timeout(
        DB_QUERY_TIMEOUT,
        sqlx::query_as::<_, ErrorCountRow>(
            "SELECT coalesce(error_code, 'UNKNOWN') AS error_code, count(*)::bigint AS count
             FROM gateway_request_logs
             WHERE organization_id = $1 AND created_at >= $2 AND created_at < $3
               AND NOT success
               AND ($4::uuid IS NULL OR application_id = $4)
               AND ($5::text IS NULL OR provider_slug = $5)
             GROUP BY error_code
             ORDER BY count DESC
             LIMIT 8",
        )
        .bind(org)
        .bind(from)
        .bind(to)
        .bind(app_id)
        .bind(&provider)
        .fetch_all(pool),
    )
    .await
    .ok()
    .and_then(Result::ok)
    .unwrap_or_default();

    let wati_delivery = timeout(
        DB_QUERY_TIMEOUT,
        sqlx::query_as::<_, WatiDeliveryRow>(
            "SELECT
                count(*) FILTER (WHERE delivery_status = 'queued')::bigint AS queued,
                count(*) FILTER (WHERE delivery_status = 'sent')::bigint AS sent,
                count(*) FILTER (WHERE delivery_status = 'delivered')::bigint AS delivered,
                count(*) FILTER (WHERE delivery_status = 'read')::bigint AS read,
                count(*) FILTER (WHERE delivery_status = 'replied')::bigint AS replied,
                count(*) FILTER (WHERE delivery_status = 'failed')::bigint AS failed
             FROM gateway_request_logs
             WHERE organization_id = $1 AND created_at >= $2 AND created_at < $3
               AND provider_slug = 'wati'
               AND ($4::uuid IS NULL OR application_id = $4)",
        )
        .bind(org)
        .bind(from)
        .bind(to)
        .bind(app_id)
        .fetch_one(pool),
    )
    .await
    .ok()
    .and_then(Result::ok);

    let wati_incoming_events: i64 = timeout(
        DB_QUERY_TIMEOUT,
        sqlx::query_scalar(
            "SELECT count(*)::bigint
             FROM wati_webhook_events
             WHERE organization_id = $1 AND received_at >= $2 AND received_at < $3
               AND ($4::uuid IS NULL OR application_id = $4)",
        )
        .bind(org)
        .bind(from)
        .bind(to)
        .bind(app_id)
        .fetch_one(pool),
    )
    .await
    .ok()
    .and_then(Result::ok)
    .unwrap_or(0);

    json!({
        "period": period_label,
        "from_utc": from.format(&Rfc3339).unwrap_or_default(),
        "to_utc": to.format(&Rfc3339).unwrap_or_default(),
        "provider": provider,
        "application_filter": app_raw,
        "totals": totals,
        "by_application_provider": by_app,
        "top_errors": top_errors,
        "wati_delivery_latest": wati_delivery,
        "wati_incoming_webhook_events": wati_incoming_events,
    })
}

#[derive(FromRow, Serialize)]
struct WebhookEventRow {
    event_type: String,
    normalized_status: Option<String>,
    application_slug: Option<String>,
    request_id: Option<Uuid>,
    template_name: Option<String>,
    failed_code: Option<String>,
    failed_detail: Option<String>,
    #[serde(with = "time::serde::rfc3339")]
    received_at: OffsetDateTime,
}

async fn tool_query_wati_webhooks(
    pool: &PgPool,
    org: Uuid,
    now: OffsetDateTime,
    args: &Value,
) -> Value {
    let (from, to, period_label) = period_bounds(now, clean_str_opt(args, "period").as_deref());
    let app_raw = clean_str_opt(args, "app");
    let app_id = resolve_app_id(pool, org, app_raw.as_deref()).await;
    let status = clean_str_opt(args, "status");
    let limit = args
        .get("limit")
        .and_then(Value::as_i64)
        .unwrap_or(10)
        .clamp(1, MAX_LOG_LIMIT);

    let items = timeout(
        DB_QUERY_TIMEOUT,
        sqlx::query_as::<_, WebhookEventRow>(
            "SELECT w.event_type, w.normalized_status, a.slug AS application_slug,
                    w.request_id, w.template_name, w.failed_code, w.failed_detail, w.received_at
             FROM wati_webhook_events AS w
             LEFT JOIN applications AS a ON a.id = w.application_id
             WHERE w.organization_id = $1 AND w.received_at >= $2 AND w.received_at < $3
               AND ($4::uuid IS NULL OR w.application_id = $4)
               AND ($5::text IS NULL OR w.normalized_status = $5)
             ORDER BY w.received_at DESC
             LIMIT $6",
        )
        .bind(org)
        .bind(from)
        .bind(to)
        .bind(app_id)
        .bind(&status)
        .bind(limit)
        .fetch_all(pool),
    )
    .await
    .ok()
    .and_then(Result::ok)
    .unwrap_or_default();

    json!({
        "period": period_label,
        "status_filter": status,
        "count": items.len(),
        "items": items,
    })
}

#[derive(FromRow, Serialize)]
struct GatewayLogRow {
    request_id: Uuid,
    application_slug: String,
    provider_slug: String,
    method: String,
    route_path: String,
    template_name: Option<String>,
    http_status: i32,
    upstream_status: Option<i32>,
    success: bool,
    error_code: Option<String>,
    failure_reason: Option<String>,
    delivery_status: Option<String>,
    delivery_failed_code: Option<String>,
    delivery_failed_detail: Option<String>,
    latency_ms: i32,
    #[serde(with = "time::serde::rfc3339")]
    created_at: OffsetDateTime,
}

async fn tool_query_gateway_logs(
    pool: &PgPool,
    org: Uuid,
    now: OffsetDateTime,
    args: &Value,
) -> Value {
    let (from, to, period_label) = period_bounds(now, clean_str_opt(args, "period").as_deref());
    let app_raw = clean_str_opt(args, "app");
    let app_id = resolve_app_id(pool, org, app_raw.as_deref()).await;
    let provider =
        clean_str_opt(args, "provider").filter(|p| ALLOWED_SERVICES.contains(&p.as_str()));
    let outcome = clean_str_opt(args, "outcome").unwrap_or_else(|| "all".into());
    let success_filter: Option<bool> = match outcome.as_str() {
        "success" => Some(true),
        "failed" => Some(false),
        _ => None,
    };
    let wati_channel = clean_str_opt(args, "wati_channel");
    let webhook_only = wati_channel.as_deref() == Some("webhook");
    let sent_only = wati_channel.as_deref() == Some("sent");
    let limit = args
        .get("limit")
        .and_then(Value::as_i64)
        .unwrap_or(10)
        .clamp(1, MAX_LOG_LIMIT);

    let items = timeout(
        DB_QUERY_TIMEOUT,
        sqlx::query_as::<_, GatewayLogRow>(
            "SELECT request_id, application_slug, provider_slug, method, route_path,
                    template_name, http_status, upstream_status, success,
                    error_code, failure_reason, delivery_status,
                    delivery_failed_code, delivery_failed_detail, latency_ms, created_at
             FROM gateway_request_logs
             WHERE organization_id = $1 AND created_at >= $2 AND created_at < $3
               AND ($4::uuid IS NULL OR application_id = $4)
               AND ($5::text IS NULL OR provider_slug = $5)
               AND ($6::bool IS NULL OR success = $6)
               AND (NOT $7::bool OR route_path = ANY($9::text[]))
               AND (NOT $8::bool OR (provider_slug = 'wati' AND route_path <> ALL($9::text[])))
             ORDER BY created_at DESC
             LIMIT $10",
        )
        .bind(org)
        .bind(from)
        .bind(to)
        .bind(app_id)
        .bind(&provider)
        .bind(success_filter)
        .bind(webhook_only)
        .bind(sent_only)
        .bind(WATI_WEBHOOK_ROUTES)
        .bind(limit)
        .fetch_all(pool),
    )
    .await
    .ok()
    .and_then(Result::ok)
    .unwrap_or_default();

    json!({
        "period": period_label,
        "outcome_filter": outcome,
        "count": items.len(),
        "items": items,
    })
}

#[derive(FromRow, Serialize)]
struct AppServiceSummaryRow {
    application_name: String,
    application_slug: String,
    application_status: String,
    provider_slug: String,
    connection_status: Option<String>,
}

async fn tool_list_apps_and_services(pool: &PgPool, org: Uuid) -> Value {
    let items = timeout(
        DB_QUERY_TIMEOUT,
        sqlx::query_as::<_, AppServiceSummaryRow>(
            "SELECT a.name AS application_name,
                    a.slug AS application_slug,
                    a.status AS application_status,
                    p.slug AS provider_slug,
                    COALESCE(pc.status, active_pc.status) AS connection_status
             FROM applications AS a
             LEFT JOIN application_services AS aps
               ON aps.application_id = a.id AND aps.organization_id = a.organization_id
             LEFT JOIN providers AS p ON p.id = aps.provider_id
             LEFT JOIN provider_connections AS pc
               ON pc.id = aps.provider_connection_id AND pc.organization_id = a.organization_id
             LEFT JOIN LATERAL (
                 SELECT c.status
                 FROM provider_connections AS c
                 WHERE c.organization_id = a.organization_id
                   AND c.provider_id = aps.provider_id
                   AND c.status = 'active'
                 ORDER BY c.created_at ASC
                 LIMIT 1
             ) AS active_pc ON pc.id IS NULL
             WHERE a.organization_id = $1 AND a.deleted_at IS NULL
               AND p.slug IS NOT NULL
             ORDER BY a.name ASC, p.slug ASC
             LIMIT 100",
        )
        .bind(org)
        .fetch_all(pool),
    )
    .await
    .ok()
    .and_then(Result::ok)
    .unwrap_or_default();

    json!({ "items": items })
}

fn is_patient_query(raw: &str) -> bool {
    let lower = raw.to_lowercase();
    let keywords = [
        "patient",
        "uhid",
        "haemoglobin",
        "hemoglobin",
        "hba1c",
        "bilirubin",
        "urine glucose",
        "packed cell volume",
        "pcv",
        "check patient data",
    ];
    if keywords.iter().any(|k| lower.contains(k)) {
        return true;
    }
    // Detect IP encounter identifiers such as IP07039480 or IP999001.
    lower
        .split(|c: char| !c.is_ascii_alphanumeric())
        .any(|tok| {
            tok.starts_with("ip") && tok.len() >= 6 && tok[2..].chars().all(|c| c.is_ascii_digit())
        })
}

fn parse_copilot_json(raw: &str) -> Option<Value> {
    let trimmed = raw.trim();
    if let Ok(v) = serde_json::from_str::<Value>(trimmed) {
        if v.is_object() {
            return Some(v);
        }
    }
    let unfenced = trimmed
        .trim_start_matches("```json")
        .trim_start_matches("```")
        .trim_end_matches("```")
        .trim();
    if let Ok(v) = serde_json::from_str::<Value>(unfenced) {
        if v.is_object() {
            return Some(v);
        }
    }
    let start = trimmed.find('{')?;
    let end = trimmed.rfind('}')?;
    if end <= start {
        return None;
    }
    serde_json::from_str::<Value>(&trimmed[start..=end])
        .ok()
        .filter(Value::is_object)
}

fn validate_ui_actions(raw: Option<&Value>, seen_trace_ids: &[String]) -> Vec<Value> {
    let Some(items) = raw.and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for item in items.iter().take(8) {
        let Some(kind) = item.get("type").and_then(Value::as_str) else {
            continue;
        };
        match kind {
            "NAVIGATE" => {
                if let Some(route) = item.get("route").and_then(Value::as_str) {
                    let screen = route.trim().trim_start_matches('/').to_lowercase();
                    if ALLOWED_SCREENS.contains(&screen.as_str()) {
                        out.push(json!({ "type": "NAVIGATE", "route": format!("/{screen}") }));
                    }
                }
            }
            "SET_SERVICE_THEME" => {
                if let Some(svc) = item.get("service").and_then(Value::as_str) {
                    let s = svc.trim().to_lowercase();
                    if s.is_empty() || ALLOWED_SERVICES.contains(&s.as_str()) {
                        out.push(json!({ "type": "SET_SERVICE_THEME", "service": s }));
                    }
                }
            }
            "SET_FILTERS" => {
                let mut action = serde_json::Map::new();
                action.insert("type".into(), json!("SET_FILTERS"));
                if let Some(p) = item.get("period").and_then(Value::as_str) {
                    if ALLOWED_PERIODS.contains(&p) {
                        action.insert("period".into(), json!(p));
                    }
                }
                if let Some(app) = item.get("app").and_then(Value::as_str) {
                    let clean = app.trim().to_lowercase();
                    if !clean.is_empty() && clean != "null" && clean.len() <= 80 {
                        action.insert("app".into(), json!(clean));
                    }
                }
                if let Some(svc) = item.get("provider").and_then(Value::as_str) {
                    let s = svc.trim().to_lowercase();
                    if ALLOWED_SERVICES.contains(&s.as_str()) {
                        action.insert("provider".into(), json!(s));
                    }
                }
                if let Some(sent) = item.get("sent").and_then(Value::as_bool) {
                    action.insert("sent".into(), json!(sent));
                }
                if let Some(webhook) = item.get("webhook").and_then(Value::as_bool) {
                    action.insert("webhook".into(), json!(webhook));
                }
                if let Some(o) = item.get("outcome").and_then(Value::as_str) {
                    let out_str = o.trim().to_lowercase();
                    if ALLOWED_OUTCOMES.contains(&out_str.as_str()) {
                        action.insert("outcome".into(), json!(out_str));
                    }
                }
                if let Some(status) = item.get("status").and_then(Value::as_str) {
                    let st = status.trim().to_lowercase();
                    if matches!(
                        st.as_str(),
                        "queued" | "sent" | "delivered" | "read" | "replied" | "failed"
                    ) {
                        action.insert("status".into(), json!(st));
                    }
                }
                out.push(Value::Object(action));
            }
            "OPEN_CALL_MODAL" => {
                if let Some(tid) = item.get("trace_id").and_then(Value::as_str) {
                    if Uuid::parse_str(tid).is_ok()
                        && (seen_trace_ids.is_empty() || seen_trace_ids.iter().any(|s| s == tid))
                    {
                        out.push(json!({ "type": "OPEN_CALL_MODAL", "trace_id": tid }));
                    }
                }
            }
            "OPEN_PATIENT_SEARCH" => {
                out.push(json!({ "type": "OPEN_PATIENT_SEARCH" }));
            }
            _ => {}
        }
    }
    out
}

fn derive_legacy_fields(
    ui_actions: &[Value],
    parsed: &Value,
) -> (
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
) {
    let mut screen = parsed
        .get("screen")
        .and_then(Value::as_str)
        .map(str::to_lowercase)
        .filter(|s| ALLOWED_SCREENS.contains(&s.as_str()));
    let mut provider = parsed
        .get("provider")
        .and_then(Value::as_str)
        .map(str::to_lowercase)
        .filter(|s| ALLOWED_SERVICES.contains(&s.as_str()));
    let mut period = parsed
        .get("period")
        .and_then(Value::as_str)
        .filter(|s| ALLOWED_PERIODS.contains(s))
        .map(str::to_owned);
    let mut outcome = parsed
        .get("outcome")
        .and_then(Value::as_str)
        .filter(|s| ALLOWED_OUTCOMES.contains(s))
        .map(str::to_owned);

    for act in ui_actions {
        match act.get("type").and_then(Value::as_str) {
            Some("NAVIGATE") => {
                if let Some(route) = act.get("route").and_then(Value::as_str) {
                    screen = Some(route.trim_start_matches('/').to_owned());
                }
            }
            Some("SET_SERVICE_THEME") => {
                if let Some(svc) = act.get("service").and_then(Value::as_str) {
                    if !svc.is_empty() {
                        provider = Some(svc.to_owned());
                    }
                }
            }
            Some("SET_FILTERS") => {
                if let Some(p) = act.get("provider").and_then(Value::as_str) {
                    provider = Some(p.to_owned());
                }
                if let Some(pd) = act.get("period").and_then(Value::as_str) {
                    period = Some(pd.to_owned());
                }
                if let Some(o) = act.get("outcome").and_then(Value::as_str) {
                    outcome = Some(o.to_owned());
                }
            }
            _ => {}
        }
    }
    (screen, provider, period, outcome)
}

fn clamp_chars(text: &str, max_chars: usize) -> String {
    let trimmed = text.trim();
    if trimmed.chars().count() <= max_chars {
        return trimmed.to_owned();
    }
    let mut s: String = trimmed.chars().take(max_chars.saturating_sub(1)).collect();
    s.push('…');
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_patient_queries_strictly() {
        assert!(is_patient_query("What was the PCV for IP999001 last week?"));
        assert!(is_patient_query("Check UHID AB-12345"));
        assert!(is_patient_query("Find patient name Priya"));
        assert!(!is_patient_query(
            "Why are WATI messages failing for ip-report today?"
        ));
        assert!(!is_patient_query("Show Groq latency yesterday"));
    }

    #[test]
    fn parses_fenced_and_inline_copilot_json() {
        let fenced = "```json\n{\"thought_summary\":\"check\",\"tool_calls\":[],\"ui_actions\":[],\"reply\":\"All good.\"}\n```";
        let v = parse_copilot_json(fenced).unwrap();
        assert_eq!(v["reply"], "All good.");

        let prose = "Sure! {\"reply\":\"3 failed calls.\",\"tool_calls\":[]}";
        let v2 = parse_copilot_json(prose).unwrap();
        assert_eq!(v2["reply"], "3 failed calls.");
    }

    #[test]
    fn validates_and_filters_ui_actions() {
        let allowed_tid = "11111111-1111-4111-8111-111111111111".to_owned();
        let raw = json!([
            { "type": "NAVIGATE", "route": "/analytics" },
            { "type": "NAVIGATE", "route": "/evil" },
            { "type": "SET_SERVICE_THEME", "service": "wati" },
            { "type": "SET_FILTERS", "period": "today", "app": "ip-report", "sent": true, "webhook": true, "outcome": "failed" },
            { "type": "OPEN_CALL_MODAL", "trace_id": allowed_tid },
            { "type": "OPEN_CALL_MODAL", "trace_id": "22222222-2222-4222-8222-222222222222" },
            { "type": "DELETE_EVERYTHING" }
        ]);
        let clean = validate_ui_actions(Some(&raw), std::slice::from_ref(&allowed_tid));
        assert_eq!(clean.len(), 4);
        assert_eq!(clean[0]["route"], "/analytics");
        assert_eq!(clean[1]["service"], "wati");
        assert_eq!(clean[2]["app"], "ip-report");
        assert_eq!(clean[3]["trace_id"], allowed_tid);
    }

    #[test]
    fn clamps_captions_and_computes_period_bounds() {
        let long = "a".repeat(250);
        let c = clamp_chars(&long, MAX_CAPTIONS_CHARS);
        assert_eq!(c.chars().count(), MAX_CAPTIONS_CHARS);
        assert!(c.ends_with('…'));

        let now = OffsetDateTime::from_unix_timestamp(1_766_140_800).unwrap();
        let (f, t, lbl) = period_bounds(now, Some("lastMonth"));
        assert_eq!(lbl, "lastMonth");
        assert!(f < t);
    }
}
