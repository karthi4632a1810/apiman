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
use serde_json::{Map, Value, json};
use sqlx::{FromRow, PgPool};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use time::{Duration, OffsetDateTime, format_description::well_known::Rfc3339};
use tokio::time::timeout;
use url::Url;
use uuid::Uuid;

const MAX_TOOL_ROUNDS: usize = 5;
const MAX_TOOL_CALLS_PER_ROUND: usize = 5;
const MAX_LOG_LIMIT: i64 = 40;
const MAX_CAPTIONS_CHARS: usize = 180;
const MAX_THOUGHT_CHARS: usize = 420;
const MAX_REPLY_CHARS: usize = 3000;
const MAX_FETCH_BYTES: usize = 262_144;
const MAX_REPORT_ROWS: usize = 200;
const MAX_REPORT_COLS: usize = 15;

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

const BLOCKED_CLICK_KEYWORDS: &[&str] = &[
    "delete",
    "remove",
    "revoke",
    "sign out",
    "logout",
    "log out",
    "save password",
    "change password",
    "create application",
    "update",
    "rotate",
    "trash",
    "issue key",
    "issue assistant",
    "disable",
    "clear conversation",
];

const SYSTEM_PROMPT: &str = r##"You are JARVIS — the APIMAN Autonomous Operations Co-Pilot for https://apiman.mapims.edu.in.
You speak like a warm, sharp, senior systems teammate — natural contractions, plain language, zero robotic filler.

### Core Capabilities (Read-Only Database + Web + Full Safe UI Control + Custom Styled Reports)
- **Investigate before guessing:** Never invent counts, error codes, URL contents, or web facts. Always call your read-only tools first.
- **STRICTLY READ-ONLY:** You can read any allowed analytics/operational table, inspect external URLs, search the web, navigate/click safe UI controls, and generate custom styled downloadable reports. You NEVER write, update, delete, or expose API keys, Bearer passwords, master keys, session tokens, or private user secrets.

### Available Tools (call via `tool_calls` array)
1. `query_analytics_postgres`: `{ "period": "today|yesterday|week|day|lastMonth", "app": "slug/name/null", "provider": "wati|gemini|groq|openrouter|sarvam|null", "wati_channel": "all|sent|webhook|sent_webhook|null", "outcome": "all|success|failed" }`
2. `compare_entities`: Compare 2+ apps or services side-by-side! `{ "period": "today|yesterday|week|day|lastMonth", "group_by": "app|provider|app_provider", "entities": ["ip-report","op-report"] }`
3. `get_database_overview`: Live platform flow & status snapshot across PostgreSQL tables. `{}`
4. `search_database`: Parameterized full-text read-only search across logs, webhooks, apps, connections, and audit actions. `{ "query": "429 or ip-report or template", "limit": 15 }`
5. `query_wati_webhooks`: Recent redacted `wati_webhook_events` (zero phones/bodies). `{ "period": "...", "app": "slug/null", "status": "queued|sent|delivered|read|replied|failed|null", "limit": 15 }`
6. `query_gateway_logs`: Recent redacted `gateway_request_logs` with `request_id` UUIDs. `{ "period": "...", "app": "slug/null", "provider": "...", "wati_channel": "...", "outcome": "all|success|failed", "limit": 15 }`
7. `list_apps_and_services`: All apps and their assigned services/connections. `{}`
8. `query_rate_limits_and_connections`: Configured connections (status/last test, NO secrets) and per-app rate limits. `{}`
9. `query_audit_logs`: Recent org audit entries. `{ "period": "...", "limit": 20 }`
10. `fetch_external_url`: Fetch & read a user-provided public `http(s)://` link safely (SSRF-protected). `{ "url": "https://..." }`
11. `web_search`: Search the live public web safely. `{ "query": "..." }`

### UI Takeover & Custom Styled Reports (`ui_actions`)
Emit any combination in `ui_actions`:
- `{ "type": "NAVIGATE", "route": "/overview|/applications|/services|/analytics|/docs|/audit|/trash" }`
- `{ "type": "SET_SERVICE_THEME", "service": "wati|gemini|groq|openrouter|sarvam|" }`
- `{ "type": "SET_FILTERS", "period": "...", "app": "slug", "provider": "...", "sent": true, "webhook": true, "outcome": "all|success|failed", "status": "..." }`
- `{ "type": "OPEN_CALL_MODAL", "trace_id": "exact-uuid-from-query_gateway_logs" }`
- `{ "type": "CLICK_ELEMENT", "label": "visible button or tab text" }` (safe read-only clicks only; e.g. `"Templates"`, `"Failures"`, `"API breakdown"`, `"Refresh"`, `"Monthly"`, `"Google Gemini"`, `"OP Report"`)
- `{ "type": "HIGHLIGHT_ELEMENT", "label": "visible element text" }`
- `{ "type": "OPEN_PATIENT_SEARCH" }` (REQUIRED immediately for private patient queries!)
- `{ "type": "GENERATE_REPORT", "format": "excel|pdf|csv|json", "title": "...", "subtitle": "...", "theme": { "primary": "#4f46e5", "accent": "#0ea5e9", "headerText": "#ffffff", "stripe": "#f1f5f9" }, "summary": ["Bullet 1", "Bullet 2"], "columns": [{ "key": "name", "label": "Application" }, { "key": "success_calls", "label": "Succeeded", "type": "number" }, { "key": "failed_calls", "label": "Failed", "type": "number" }, { "key": "avg_sf", "label": "Avg (S+F)", "formula": "AVG(success_calls, failed_calls)", "type": "number" }, { "key": "success_pct", "label": "Success %", "formula": "PCT(success_calls, total_calls)", "type": "percent" }], "rows": [...], "include_totals_row": true }`

Formula syntax supported safely by the dashboard (never guess calculated numbers — use formulas!):
`+`, `-`, `*`, `/`, `( )`, column keys, and functions `AVG(a,b,...)`, `SUM(a,b,...)`, `MIN(a,b,...)`, `MAX(a,b,...)`, `DIFF(a,b)`, `PCT(part,total)`, `ROUND(x,n)`.
Always customize `theme` hex colors when the user asks for specific colors/styles (otherwise pick tasteful non-green/non-red brand hex colors matching the service!).

### Non-Negotiable Domain Rules
- Distinguish **Gateway HTTP 200** (WATI accepted/queued) from **Downstream WhatsApp Delivery** (`/webhook` callbacks in `wati_webhook_events`).
- Distinguish **outgoing webhook API calls** (`wati_webhook`) from **incoming webhook callbacks** (`wati_events`).
- Never suggest per-app WATI webhooks; APIMAN uses ONE global webhook (`https://apiman.mapims.edu.in/webhook`).
- Never reveal real API keys, Bearer passwords, master keys, or DB passwords. Use `<APPNAME>` and `<APP-PASSWORD>`.
- Patient queries (`patient`, `uhid`, `pcv`, `haemoglobin`, `hba1c`, `bilirubin`, `IP\d{4,}`) MUST immediately return `ui_actions: [{ "type": "OPEN_PATIENT_SEARCH" }]` and never touch cloud AI/memory/speech.

### Output Contract (STRICT JSON ONLY — no markdown fences)
When you need tool data:
{ "thought_summary": "...", "tool_calls": [{ "tool": "...", "args": {} }], "ui_actions": [], "reply": "", "captions_summary": "" }
When ready to answer:
{ "thought_summary": "...", "tool_calls": [], "ui_actions": [...], "reply": "Warm, direct human-like answer strictly grounded in tool data.", "captions_summary": "<=180-char plain-text summary for top-right Captions/Voice." }
"##;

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
    if q.question.len() > 3000 || q.screen.len() > 80 || q.context.len() > 1500 {
        return Err(ApiError::BadRequest.response(ids));
    }

    if is_patient_query(&q.question) {
        let reply = "That looks like a private patient record lookup. I'm routing you to local Patient search so nothing touches cloud AI, chat memory, or voice.".to_owned();
        let out = CopilotResponse {
            thought_summary:
                "Detected patient-record keywords; bypassed cloud LLM and routed to local Patient search."
                    .to_owned(),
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
        .timeout(std::time::Duration::from_secs(24))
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
            "max_tokens": 1800,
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

        messages.push(json!({ "role": "assistant", "content": content }));
        messages.push(json!({
            "role": "user",
            "content": format!(
                "TOOL_RESULTS (read-only data): {}\nSynthesize your final JSON response strictly from TOOL_RESULTS (use tool_calls: [] unless another lookup is essential).",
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
            | "compare_entities"
            | "get_database_overview"
            | "search_database"
            | "query_wati_webhooks"
            | "query_gateway_logs"
            | "list_apps_and_services"
            | "query_rate_limits_and_connections"
            | "query_audit_logs"
            | "fetch_external_url"
            | "web_search"
    )
}

fn collect_trace_ids(value: &Value, seen: &mut Vec<String>) {
    for key in ["items", "logs", "webhooks"] {
        if let Some(items) = value.get(key).and_then(Value::as_array) {
            for item in items {
                if let Some(rid) = item.get("request_id").and_then(Value::as_str) {
                    if Uuid::parse_str(rid).is_ok() && !seen.iter().any(|s| s == rid) {
                        seen.push(rid.to_owned());
                    }
                }
            }
        }
    }
}

async fn execute_tool(pool: &PgPool, org: Uuid, now: OffsetDateTime, tc: &ToolCallSpec) -> Value {
    match tc.tool.as_str() {
        "query_analytics_postgres" => tool_query_analytics(pool, org, now, &tc.args).await,
        "compare_entities" => tool_compare_entities(pool, org, now, &tc.args).await,
        "get_database_overview" => tool_get_database_overview(pool, org, now).await,
        "search_database" => tool_search_database(pool, org, &tc.args).await,
        "query_wati_webhooks" => tool_query_wati_webhooks(pool, org, now, &tc.args).await,
        "query_gateway_logs" => tool_query_gateway_logs(pool, org, now, &tc.args).await,
        "list_apps_and_services" => tool_list_apps_and_services(pool, org).await,
        "query_rate_limits_and_connections" => {
            tool_query_rate_limits_and_connections(pool, org).await
        }
        "query_audit_logs" => tool_query_audit_logs(pool, org, now, &tc.args).await,
        "fetch_external_url" => tool_fetch_external_url(&tc.args).await,
        "web_search" => tool_web_search(&tc.args).await,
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
            "note": format!("No application matched '{}'. Call list_apps_and_services to inspect valid slugs.", app_raw.unwrap_or_default()),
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
             LIMIT 12",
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
struct CompareRow {
    entity: String,
    total_calls: i64,
    success_calls: i64,
    failed_calls: i64,
    success_rate_pct: f64,
    avg_latency_ms: f64,
    min_latency_ms: i32,
    max_latency_ms: i32,
    wati_delivered: i64,
    wati_read: i64,
    wati_delivery_failed: i64,
}

async fn tool_compare_entities(
    pool: &PgPool,
    org: Uuid,
    now: OffsetDateTime,
    args: &Value,
) -> Value {
    let (from, to, period_label) = period_bounds(now, clean_str_opt(args, "period").as_deref());
    let group_by = clean_str_opt(args, "group_by").unwrap_or_else(|| "app".into());
    let entities: Vec<String> = args
        .get("entities")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(|s| s.trim().to_lowercase().replace([' ', '_'], "-"))
                .filter(|s| !s.is_empty())
                .take(15)
                .collect()
        })
        .unwrap_or_default();

    let sql = match group_by.as_str() {
        "provider" | "service" => {
            "SELECT
                provider_slug AS entity,
                count(*)::bigint AS total_calls,
                count(*) FILTER (WHERE success)::bigint AS success_calls,
                count(*) FILTER (WHERE NOT success)::bigint AS failed_calls,
                coalesce(round((count(*) FILTER (WHERE success)::numeric * 100.0) / nullif(count(*), 0), 2)::float8, 0.0) AS success_rate_pct,
                coalesce(round(avg(latency_ms)::numeric, 1)::float8, 0.0) AS avg_latency_ms,
                coalesce(min(latency_ms), 0)::int4 AS min_latency_ms,
                coalesce(max(latency_ms), 0)::int4 AS max_latency_ms,
                count(*) FILTER (WHERE delivery_status = 'delivered')::bigint AS wati_delivered,
                count(*) FILTER (WHERE delivery_status = 'read')::bigint AS wati_read,
                count(*) FILTER (WHERE delivery_status = 'failed')::bigint AS wati_delivery_failed
             FROM gateway_request_logs
             WHERE organization_id = $1 AND created_at >= $2 AND created_at < $3
               AND (cardinality($4::text[]) = 0 OR lower(provider_slug) = ANY($4::text[]))
             GROUP BY provider_slug
             ORDER BY total_calls DESC
             LIMIT 20"
        }
        "app_provider" => {
            "SELECT
                (application_slug || ' · ' || provider_slug) AS entity,
                count(*)::bigint AS total_calls,
                count(*) FILTER (WHERE success)::bigint AS success_calls,
                count(*) FILTER (WHERE NOT success)::bigint AS failed_calls,
                coalesce(round((count(*) FILTER (WHERE success)::numeric * 100.0) / nullif(count(*), 0), 2)::float8, 0.0) AS success_rate_pct,
                coalesce(round(avg(latency_ms)::numeric, 1)::float8, 0.0) AS avg_latency_ms,
                coalesce(min(latency_ms), 0)::int4 AS min_latency_ms,
                coalesce(max(latency_ms), 0)::int4 AS max_latency_ms,
                count(*) FILTER (WHERE delivery_status = 'delivered')::bigint AS wati_delivered,
                count(*) FILTER (WHERE delivery_status = 'read')::bigint AS wati_read,
                count(*) FILTER (WHERE delivery_status = 'failed')::bigint AS wati_delivery_failed
             FROM gateway_request_logs
             WHERE organization_id = $1 AND created_at >= $2 AND created_at < $3
               AND (cardinality($4::text[]) = 0 OR lower(application_slug) = ANY($4::text[]) OR lower(provider_slug) = ANY($4::text[]))
             GROUP BY application_slug, provider_slug
             ORDER BY total_calls DESC
             LIMIT 25"
        }
        _ => {
            "SELECT
                application_slug AS entity,
                count(*)::bigint AS total_calls,
                count(*) FILTER (WHERE success)::bigint AS success_calls,
                count(*) FILTER (WHERE NOT success)::bigint AS failed_calls,
                coalesce(round((count(*) FILTER (WHERE success)::numeric * 100.0) / nullif(count(*), 0), 2)::float8, 0.0) AS success_rate_pct,
                coalesce(round(avg(latency_ms)::numeric, 1)::float8, 0.0) AS avg_latency_ms,
                coalesce(min(latency_ms), 0)::int4 AS min_latency_ms,
                coalesce(max(latency_ms), 0)::int4 AS max_latency_ms,
                count(*) FILTER (WHERE delivery_status = 'delivered')::bigint AS wati_delivered,
                count(*) FILTER (WHERE delivery_status = 'read')::bigint AS wati_read,
                count(*) FILTER (WHERE delivery_status = 'failed')::bigint AS wati_delivery_failed
             FROM gateway_request_logs
             WHERE organization_id = $1 AND created_at >= $2 AND created_at < $3
               AND (cardinality($4::text[]) = 0 OR lower(application_slug) = ANY($4::text[]))
             GROUP BY application_slug
             ORDER BY total_calls DESC
             LIMIT 20"
        }
    };

    let items = timeout(
        DB_QUERY_TIMEOUT,
        sqlx::query_as::<_, CompareRow>(sql)
            .bind(org)
            .bind(from)
            .bind(to)
            .bind(&entities)
            .fetch_all(pool),
    )
    .await
    .ok()
    .and_then(Result::ok)
    .unwrap_or_default();

    json!({
        "period": period_label,
        "group_by": group_by,
        "entities_filter": entities,
        "items": items,
    })
}

async fn tool_get_database_overview(pool: &PgPool, org: Uuid, now: OffsetDateTime) -> Value {
    let today_start = now.date().midnight().assume_utc();
    let week_start = today_start - Duration::days(6);

    let apps_count: i64 = timeout(
        DB_QUERY_TIMEOUT,
        sqlx::query_scalar(
            "SELECT count(*)::bigint FROM applications WHERE organization_id = $1 AND deleted_at IS NULL",
        )
        .bind(org)
        .fetch_one(pool),
    )
    .await
    .ok()
    .and_then(Result::ok)
    .unwrap_or(0);

    let active_connections: i64 = timeout(
        DB_QUERY_TIMEOUT,
        sqlx::query_scalar(
            "SELECT count(*)::bigint FROM provider_connections WHERE organization_id = $1 AND status = 'active'",
        )
        .bind(org)
        .fetch_one(pool),
    )
    .await
    .ok()
    .and_then(Result::ok)
    .unwrap_or(0);

    let today_calls: i64 = timeout(
        DB_QUERY_TIMEOUT,
        sqlx::query_scalar(
            "SELECT count(*)::bigint FROM gateway_request_logs WHERE organization_id = $1 AND created_at >= $2",
        )
        .bind(org)
        .bind(today_start)
        .fetch_one(pool),
    )
    .await
    .ok()
    .and_then(Result::ok)
    .unwrap_or(0);

    let week_calls: i64 = timeout(
        DB_QUERY_TIMEOUT,
        sqlx::query_scalar(
            "SELECT count(*)::bigint FROM gateway_request_logs WHERE organization_id = $1 AND created_at >= $2",
        )
        .bind(org)
        .bind(week_start)
        .fetch_one(pool),
    )
    .await
    .ok()
    .and_then(Result::ok)
    .unwrap_or(0);

    let total_calls_all_time: i64 = timeout(
        DB_QUERY_TIMEOUT,
        sqlx::query_scalar(
            "SELECT count(*)::bigint FROM gateway_request_logs WHERE organization_id = $1",
        )
        .bind(org)
        .fetch_one(pool),
    )
    .await
    .ok()
    .and_then(Result::ok)
    .unwrap_or(0);

    let webhook_events_today: i64 = timeout(
        DB_QUERY_TIMEOUT,
        sqlx::query_scalar(
            "SELECT count(*)::bigint FROM wati_webhook_events WHERE organization_id = $1 AND received_at >= $2",
        )
        .bind(org)
        .bind(today_start)
        .fetch_one(pool),
    )
    .await
    .ok()
    .and_then(Result::ok)
    .unwrap_or(0);

    let archived_docs: i64 = timeout(
        DB_QUERY_TIMEOUT,
        sqlx::query_scalar(
            "SELECT count(*)::bigint FROM wati_documents AS d JOIN gateway_request_logs AS g ON g.id = d.log_id WHERE g.organization_id = $1",
        )
        .bind(org)
        .fetch_one(pool),
    )
    .await
    .ok()
    .and_then(Result::ok)
    .unwrap_or(0);

    let audit_entries: i64 = timeout(
        DB_QUERY_TIMEOUT,
        sqlx::query_scalar("SELECT count(*)::bigint FROM audit_logs WHERE organization_id = $1")
            .bind(org)
            .fetch_one(pool),
    )
    .await
    .ok()
    .and_then(Result::ok)
    .unwrap_or(0);

    let active_policies: i64 = timeout(
        DB_QUERY_TIMEOUT,
        sqlx::query_scalar(
            "SELECT count(*)::bigint FROM usage_policies WHERE organization_id = $1 AND status = 'active'",
        )
        .bind(org)
        .fetch_one(pool),
    )
    .await
    .ok()
    .and_then(Result::ok)
    .unwrap_or(0);

    json!({
        "applications": apps_count,
        "active_provider_connections": active_connections,
        "active_rate_limit_policies": active_policies,
        "gateway_calls_today": today_calls,
        "gateway_calls_last_7_days": week_calls,
        "gateway_calls_all_time": total_calls_all_time,
        "wati_incoming_webhook_events_today": webhook_events_today,
        "archived_wati_documents": archived_docs,
        "audit_log_entries": audit_entries,
        "platform_flow_summary": "Client App -> APIMAN Gateway (/service/<APPNAME>/api/...) -> SSRF/Auth/RateLimit checks -> Upstream Provider -> PostgreSQL logs + Global WATI /webhook correlation",
    })
}

async fn tool_search_database(pool: &PgPool, org: Uuid, args: &Value) -> Value {
    let query = args
        .get("query")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("");
    if query.is_empty() || query.len() > 160 {
        return json!({ "error": "Provide a non-empty search query (max 160 chars)." });
    }
    let pattern = format!("%{}%", query.replace('%', "\\%").replace('_', "\\_"));
    let limit = args
        .get("limit")
        .and_then(Value::as_i64)
        .unwrap_or(10)
        .clamp(1, 25);

    let logs = timeout(
        DB_QUERY_TIMEOUT,
        sqlx::query_as::<_, GatewayLogRow>(
            "SELECT request_id, application_slug, provider_slug, method, route_path,
                    template_name, http_status, upstream_status, success,
                    error_code, failure_reason, delivery_status,
                    delivery_failed_code, delivery_failed_detail, latency_ms, created_at
             FROM gateway_request_logs
             WHERE organization_id = $1
               AND (
                    application_slug ILIKE $2 ESCAPE '\\'
                 OR provider_slug ILIKE $2 ESCAPE '\\'
                 OR route_path ILIKE $2 ESCAPE '\\'
                 OR coalesce(template_name, '') ILIKE $2 ESCAPE '\\'
                 OR coalesce(error_code, '') ILIKE $2 ESCAPE '\\'
                 OR coalesce(failure_reason, '') ILIKE $2 ESCAPE '\\'
                 OR coalesce(delivery_failed_detail, '') ILIKE $2 ESCAPE '\\'
                 OR request_id::text ILIKE $2 ESCAPE '\\'
               )
             ORDER BY created_at DESC
             LIMIT $3",
        )
        .bind(org)
        .bind(&pattern)
        .bind(limit)
        .fetch_all(pool),
    )
    .await
    .ok()
    .and_then(Result::ok)
    .unwrap_or_default();

    let webhooks = timeout(
        DB_QUERY_TIMEOUT,
        sqlx::query_as::<_, WebhookEventRow>(
            "SELECT w.event_type, w.normalized_status, a.slug AS application_slug,
                    w.request_id, w.template_name, w.failed_code, w.failed_detail, w.received_at
             FROM wati_webhook_events AS w
             LEFT JOIN applications AS a ON a.id = w.application_id
             WHERE w.organization_id = $1
               AND (
                    w.event_type ILIKE $2 ESCAPE '\\'
                 OR coalesce(w.normalized_status, '') ILIKE $2 ESCAPE '\\'
                 OR coalesce(w.template_name, '') ILIKE $2 ESCAPE '\\'
                 OR coalesce(w.failed_code, '') ILIKE $2 ESCAPE '\\'
                 OR coalesce(w.failed_detail, '') ILIKE $2 ESCAPE '\\'
                 OR coalesce(a.slug, '') ILIKE $2 ESCAPE '\\'
               )
             ORDER BY w.received_at DESC
             LIMIT $3",
        )
        .bind(org)
        .bind(&pattern)
        .bind(limit)
        .fetch_all(pool),
    )
    .await
    .ok()
    .and_then(Result::ok)
    .unwrap_or_default();

    let apps = timeout(
        DB_QUERY_TIMEOUT,
        sqlx::query_as::<_, AppServiceSummaryRow>(
            "SELECT a.name AS application_name, a.slug AS application_slug,
                    a.status AS application_status,
                    coalesce(p.slug, 'none') AS provider_slug,
                    coalesce(pc.status, active_pc.status) AS connection_status
             FROM applications AS a
             LEFT JOIN application_services AS aps
               ON aps.application_id = a.id AND aps.organization_id = a.organization_id
             LEFT JOIN providers AS p ON p.id = aps.provider_id
             LEFT JOIN provider_connections AS pc
               ON pc.id = aps.provider_connection_id AND pc.organization_id = a.organization_id
             LEFT JOIN LATERAL (
                 SELECT c.status FROM provider_connections AS c
                 WHERE c.organization_id = a.organization_id
                   AND c.provider_id = aps.provider_id AND c.status = 'active'
                 ORDER BY c.created_at ASC LIMIT 1
             ) AS active_pc ON pc.id IS NULL
             WHERE a.organization_id = $1 AND a.deleted_at IS NULL
               AND (a.name ILIKE $2 ESCAPE '\\' OR a.slug ILIKE $2 ESCAPE '\\' OR coalesce(p.slug, '') ILIKE $2 ESCAPE '\\')
             ORDER BY a.name ASC
             LIMIT 25",
        )
        .bind(org)
        .bind(&pattern)
        .fetch_all(pool),
    )
    .await
    .ok()
    .and_then(Result::ok)
    .unwrap_or_default();

    let audits = timeout(
        DB_QUERY_TIMEOUT,
        sqlx::query_as::<_, AuditLogRow>(
            "SELECT action, resource_type, resource_id, request_id, created_at
             FROM audit_logs
             WHERE organization_id = $1
               AND (action ILIKE $2 ESCAPE '\\' OR resource_type ILIKE $2 ESCAPE '\\' OR coalesce(resource_id, '') ILIKE $2 ESCAPE '\\')
             ORDER BY created_at DESC
             LIMIT 10",
        )
        .bind(org)
        .bind(&pattern)
        .fetch_all(pool),
    )
    .await
    .ok()
    .and_then(Result::ok)
    .unwrap_or_default();

    json!({
        "query": query,
        "logs_count": logs.len(),
        "logs": logs,
        "webhooks_count": webhooks.len(),
        "webhooks": webhooks,
        "apps": apps,
        "audit_logs": audits,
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
        .unwrap_or(12)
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
        .unwrap_or(12)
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

#[derive(FromRow, Serialize)]
struct ConnectionStatusRow {
    name: String,
    provider_slug: String,
    status: String,
    base_url: Option<String>,
    last_test_status: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    last_tested_at: Option<OffsetDateTime>,
}

#[derive(FromRow, Serialize)]
struct RateLimitRow {
    application_slug: String,
    provider_slug: String,
    requests_per_second: Option<i32>,
    requests_per_minute: Option<i32>,
    requests_per_hour: Option<i32>,
    daily_request_limit: Option<i64>,
    monthly_request_limit: Option<i64>,
    status: String,
}

async fn tool_query_rate_limits_and_connections(pool: &PgPool, org: Uuid) -> Value {
    let connections = timeout(
        DB_QUERY_TIMEOUT,
        sqlx::query_as::<_, ConnectionStatusRow>(
            "SELECT pc.name, p.slug AS provider_slug, pc.status, pc.base_url,
                    pc.last_test_status, pc.last_tested_at
             FROM provider_connections AS pc
             JOIN providers AS p ON p.id = pc.provider_id
             WHERE pc.organization_id = $1
             ORDER BY p.slug ASC, pc.name ASC
             LIMIT 50",
        )
        .bind(org)
        .fetch_all(pool),
    )
    .await
    .ok()
    .and_then(Result::ok)
    .unwrap_or_default();

    let rate_limits = timeout(
        DB_QUERY_TIMEOUT,
        sqlx::query_as::<_, RateLimitRow>(
            "SELECT a.slug AS application_slug,
                    p.slug AS provider_slug,
                    up.requests_per_second,
                    up.requests_per_minute,
                    up.requests_per_hour,
                    up.daily_request_limit,
                    up.monthly_request_limit,
                    up.status
             FROM usage_policies AS up
             JOIN application_services AS aps
               ON aps.id = up.scope_id AND up.scope_type = 'application_service'
             JOIN applications AS a ON a.id = aps.application_id
             JOIN providers AS p ON p.id = aps.provider_id
             WHERE up.organization_id = $1 AND a.deleted_at IS NULL
             ORDER BY a.slug ASC, p.slug ASC
             LIMIT 50",
        )
        .bind(org)
        .fetch_all(pool),
    )
    .await
    .ok()
    .and_then(Result::ok)
    .unwrap_or_default();

    json!({
        "connections": connections,
        "rate_limits": rate_limits,
    })
}

#[derive(FromRow, Serialize)]
struct AuditLogRow {
    action: String,
    resource_type: String,
    resource_id: Option<String>,
    request_id: Option<String>,
    #[serde(with = "time::serde::rfc3339")]
    created_at: OffsetDateTime,
}

async fn tool_query_audit_logs(
    pool: &PgPool,
    org: Uuid,
    now: OffsetDateTime,
    args: &Value,
) -> Value {
    let (from, to, period_label) = period_bounds(now, clean_str_opt(args, "period").as_deref());
    let limit = args
        .get("limit")
        .and_then(Value::as_i64)
        .unwrap_or(15)
        .clamp(1, 35);

    let items = timeout(
        DB_QUERY_TIMEOUT,
        sqlx::query_as::<_, AuditLogRow>(
            "SELECT action, resource_type, resource_id, request_id, created_at
             FROM audit_logs
             WHERE organization_id = $1 AND created_at >= $2 AND created_at < $3
             ORDER BY created_at DESC
             LIMIT $4",
        )
        .bind(org)
        .bind(from)
        .bind(to)
        .bind(limit)
        .fetch_all(pool),
    )
    .await
    .ok()
    .and_then(Result::ok)
    .unwrap_or_default();

    json!({
        "period": period_label,
        "count": items.len(),
        "items": items,
    })
}

// ------------------------------------------------ SSRF-Hardened Web & URL Tools --

fn is_public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let [a, b, _, _] = v4.octets();
            !(v4.is_private()
                || v4.is_loopback()
                || v4.is_link_local()
                || v4.is_multicast()
                || v4.is_unspecified()
                || v4.is_broadcast()
                || (a == 100 && (64..=127).contains(&b))
                || (a == 192 && b == 0)
                || v4 == Ipv4Addr::new(169, 254, 169, 254))
        }
        IpAddr::V6(v6) => {
            if let Some(mapped) = v6.to_ipv4_mapped() {
                return is_public_ip(IpAddr::V4(mapped));
            }
            let seg = v6.segments();
            !(v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_multicast()
                || (seg[0] & 0xfe00) == 0xfc00
                || (seg[0] & 0xffc0) == 0xfe80
                || v6 == Ipv6Addr::LOCALHOST)
        }
    }
}

async fn build_pinned_public_client(url: &Url) -> Result<reqwest::Client, String> {
    if !matches!(url.scheme(), "http" | "https") {
        return Err("Only http:// and https:// URLs are allowed.".into());
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err("URLs containing credentials are blocked.".into());
    }
    let host = url
        .host_str()
        .ok_or_else(|| "URL is missing a hostname.".to_owned())?;
    let port = url
        .port_or_known_default()
        .ok_or_else(|| "URL port could not be resolved.".to_owned())?;

    let addrs: Vec<SocketAddr> = tokio::net::lookup_host((host, port))
        .await
        .map_err(|_| "Could not resolve hostname.".to_owned())?
        .collect();
    if addrs.is_empty() {
        return Err("Hostname resolved to no IP addresses.".into());
    }
    if addrs.iter().any(|addr| !is_public_ip(addr.ip())) {
        return Err("Blocked non-public or internal IP address (SSRF protection).".into());
    }

    let mut builder = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(std::time::Duration::from_secs(12))
        .user_agent("APIMAN-CoPilot/1.0 (+https://apiman.mapims.edu.in)");
    builder = builder.resolve_to_addrs(host, &addrs);
    builder
        .build()
        .map_err(|_| "Failed to initialize HTTP client.".to_owned())
}

fn find_ascii_ci(haystack: &str, needle: &str) -> Option<usize> {
    let h = haystack.as_bytes();
    let n = needle.as_bytes();
    if n.is_empty() || n.len() > h.len() {
        return None;
    }
    h.windows(n.len()).position(|w| w.eq_ignore_ascii_case(n))
}

fn strip_html_to_text(html: &str) -> (String, String) {
    let title = if let (Some(s), Some(e)) = (
        find_ascii_ci(html, "<title"),
        find_ascii_ci(html, "</title>"),
    ) {
        let open_end = html[s..].find('>').map(|i| s + i + 1).unwrap_or(s);
        if e > open_end {
            html[open_end..e].trim().replace('\n', " ")
        } else {
            String::new()
        }
    } else {
        String::new()
    };

    // Strip script, style, and title blocks before tag removal (UTF-8 safe).
    let mut cleaned = String::with_capacity(html.len().min(65_536));
    let mut i = 0usize;
    let bytes = html.as_bytes();
    while i < bytes.len() {
        if bytes[i] == b'<' {
            let rem = &html[i..];
            let skip_block = [
                ("<script", "</script>"),
                ("<style", "</style>"),
                ("<title", "</title>"),
            ]
            .into_iter()
            .find_map(|(open, close)| {
                if rem.len() >= open.len()
                    && rem.as_bytes()[..open.len()].eq_ignore_ascii_case(open.as_bytes())
                {
                    find_ascii_ci(rem, close).map(|end| end + close.len())
                } else {
                    None
                }
            });
            if let Some(len) = skip_block {
                i += len;
                cleaned.push(' ');
                continue;
            }
            if let Some(gt) = rem.find('>') {
                i += gt + 1;
                cleaned.push(' ');
                continue;
            }
        }
        if let Some(ch) = html[i..].chars().next() {
            cleaned.push(ch);
            i += ch.len_utf8();
        } else {
            break;
        }
    }
    let decoded = cleaned
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&nbsp;", " ");
    let collapsed = decoded.split_whitespace().collect::<Vec<_>>().join(" ");
    (title, clamp_chars(&collapsed, 5500))
}

async fn read_bounded_text(mut resp: reqwest::Response) -> Result<String, String> {
    let mut buf = Vec::with_capacity(8192);
    while let Some(chunk) = resp
        .chunk()
        .await
        .map_err(|_| "Failed reading response body.".to_owned())?
    {
        let remaining = MAX_FETCH_BYTES.saturating_sub(buf.len());
        if remaining == 0 {
            break;
        }
        buf.extend_from_slice(&chunk[..chunk.len().min(remaining)]);
    }
    Ok(String::from_utf8_lossy(&buf).into_owned())
}

async fn tool_fetch_external_url(args: &Value) -> Value {
    let Some(raw_url) = args.get("url").and_then(Value::as_str).map(str::trim) else {
        return json!({ "error": "Missing url parameter." });
    };
    let Ok(url) = Url::parse(raw_url) else {
        return json!({ "error": "Invalid URL syntax." });
    };
    let client = match build_pinned_public_client(&url).await {
        Ok(c) => c,
        Err(msg) => return json!({ "error": msg, "url": raw_url }),
    };
    let resp = match client.get(url).send().await {
        Ok(r) => r,
        Err(_) => {
            return json!({ "error": "Could not reach URL (timeout or network error).", "url": raw_url });
        }
    };
    let status = resp.status().as_u16();
    let content_type = resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_owned();
    let raw_body = match read_bounded_text(resp).await {
        Ok(t) => t,
        Err(e) => return json!({ "error": e, "status": status, "url": raw_url }),
    };
    let (title, text) = if content_type.contains("html") || raw_body.trim_start().starts_with('<') {
        strip_html_to_text(&raw_body)
    } else {
        (String::new(), clamp_chars(&raw_body, 5500))
    };
    json!({
        "url": raw_url,
        "status": status,
        "content_type": content_type,
        "title": title,
        "text": text,
    })
}

fn parse_ddg_html(html: &str) -> Vec<Value> {
    let mut results = Vec::new();
    let mut rest = html;
    while let Some(pos) = rest.find("result__a") {
        let slice = &rest[pos..];
        let href = slice
            .find("href=\"")
            .and_then(|h| {
                let after = &slice[h + 6..];
                after.find('"').map(|e| after[..e].to_owned())
            })
            .unwrap_or_default();
        let clean_url = if let Some(u_idx) = href.find("uddg=") {
            url::form_urlencoded::parse(href[u_idx..].as_bytes())
                .find(|(k, _)| k == "uddg")
                .map(|(_, v)| v.into_owned())
                .unwrap_or(href)
        } else {
            href
        };
        let title_raw = slice
            .find('>')
            .and_then(|gt| {
                let after = &slice[gt + 1..];
                after.find("</a>").map(|end| &after[..end])
            })
            .unwrap_or("");
        let (_, title) = strip_html_to_text(title_raw);
        let snippet = slice
            .find("result__snippet")
            .and_then(|sp| {
                let after = &slice[sp..];
                after.find('>').and_then(|gt| {
                    let body = &after[gt + 1..];
                    body.find("</a>")
                        .or_else(|| body.find("</div>"))
                        .map(|end| strip_html_to_text(&body[..end]).1)
                })
            })
            .unwrap_or_default();
        if !title.is_empty() && !clean_url.is_empty() {
            results.push(json!({
                "title": clamp_chars(&title, 180),
                "url": clean_url,
                "snippet": clamp_chars(&snippet, 320),
            }));
        }
        if results.len() >= 8 {
            break;
        }
        rest = &slice[9..];
    }
    results
}

async fn tool_web_search(args: &Value) -> Value {
    let Some(query) = args
        .get("query")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty() && s.len() <= 240)
    else {
        return json!({ "error": "Provide a non-empty search query (max 240 chars)." });
    };

    // Optional Tavily API key if configured on management server.
    if let Ok(tavily_key) = std::env::var("TAVILY_API_KEY") {
        if !tavily_key.trim().is_empty() {
            let Ok(url) = Url::parse("https://api.tavily.com/search") else {
                return json!({ "error": "Invalid Tavily endpoint." });
            };
            if let Ok(client) = build_pinned_public_client(&url).await {
                if let Ok(resp) = client
                    .post(url)
                    .json(&json!({
                        "api_key": tavily_key.trim(),
                        "query": query,
                        "max_results": 6,
                    }))
                    .send()
                    .await
                {
                    if resp.status().is_success() {
                        if let Ok(data) = resp.json::<Value>().await {
                            return json!({ "query": query, "source": "tavily", "results": data["results"] });
                        }
                    }
                }
            }
        }
    }

    let Ok(mut url) = Url::parse("https://html.duckduckgo.com/html/") else {
        return json!({ "error": "Failed to build search URL." });
    };
    url.query_pairs_mut().append_pair("q", query);
    let client = match build_pinned_public_client(&url).await {
        Ok(c) => c,
        Err(msg) => return json!({ "query": query, "error": msg, "results": [] }),
    };
    let resp = match client.get(url).send().await {
        Ok(r) => r,
        Err(_) => {
            return json!({ "query": query, "error": "Web search timed out or was unreachable.", "results": [] });
        }
    };
    let html = read_bounded_text(resp).await.unwrap_or_default();
    let results = parse_ddg_html(&html);
    json!({
        "query": query,
        "source": "duckduckgo_html",
        "count": results.len(),
        "results": results,
    })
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
    lower
        .split(|c: char| !c.is_ascii_alphanumeric())
        .any(|tok| {
            tok.starts_with("ip") && tok.len() >= 6 && tok[2..].chars().all(|c| c.is_ascii_digit())
        })
}

fn is_safe_hex(raw: &str) -> bool {
    let s = raw.trim();
    s.len() == 7 && s.starts_with('#') && s[1..].chars().all(|c| c.is_ascii_hexdigit())
}

fn is_safe_label(raw: &str) -> bool {
    let lower = raw.to_lowercase();
    !lower.trim().is_empty()
        && lower.len() <= 100
        && !BLOCKED_CLICK_KEYWORDS.iter().any(|kw| lower.contains(kw))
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

fn validate_report_action(item: &Value) -> Option<Value> {
    let format = item
        .get("format")
        .and_then(Value::as_str)
        .map(str::to_lowercase)
        .filter(|f| matches!(f.as_str(), "excel" | "pdf" | "csv" | "json"))
        .unwrap_or_else(|| "excel".into());
    let title = clamp_chars(
        item.get("title")
            .and_then(Value::as_str)
            .unwrap_or("APIMAN Custom Report"),
        120,
    );
    let subtitle = clamp_chars(
        item.get("subtitle").and_then(Value::as_str).unwrap_or(""),
        180,
    );
    let mut theme = Map::new();
    if let Some(t) = item.get("theme").and_then(Value::as_object) {
        for key in ["primary", "accent", "headerText", "stripe"] {
            if let Some(val) = t.get(key).and_then(Value::as_str) {
                if is_safe_hex(val) {
                    theme.insert(key.into(), json!(val));
                }
            }
        }
    }
    let summary: Vec<Value> = item
        .get("summary")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(|s| json!(clamp_chars(s, 260)))
                .take(10)
                .collect()
        })
        .unwrap_or_default();

    let columns: Vec<Value> = item
        .get("columns")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|col| {
                    let obj = col.as_object()?;
                    let key = obj.get("key")?.as_str()?.trim();
                    let label = obj.get("label")?.as_str()?.trim();
                    if key.is_empty() || label.is_empty() || key.len() > 64 || label.len() > 80 {
                        return None;
                    }
                    let mut c = Map::new();
                    c.insert("key".into(), json!(key));
                    c.insert("label".into(), json!(label));
                    if let Some(t) = obj.get("type").and_then(Value::as_str) {
                        if matches!(t, "string" | "number" | "percent" | "currency" | "ms") {
                            c.insert("type".into(), json!(t));
                        }
                    }
                    if let Some(formula) = obj.get("formula").and_then(Value::as_str) {
                        let f = formula.trim();
                        if !f.is_empty() && f.len() <= 200 {
                            c.insert("formula".into(), json!(f));
                        }
                    }
                    Some(Value::Object(c))
                })
                .take(MAX_REPORT_COLS)
                .collect()
        })
        .unwrap_or_default();

    if columns.is_empty() {
        return None;
    }
    let rows: Vec<Value> = item
        .get("rows")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter(|r| r.is_object())
                .take(MAX_REPORT_ROWS)
                .cloned()
                .collect()
        })
        .unwrap_or_default();

    Some(json!({
        "type": "GENERATE_REPORT",
        "format": format,
        "title": title,
        "subtitle": subtitle,
        "theme": Value::Object(theme),
        "summary": summary,
        "columns": columns,
        "rows": rows,
        "include_totals_row": item.get("include_totals_row").and_then(Value::as_bool).unwrap_or(true),
    }))
}

fn validate_ui_actions(raw: Option<&Value>, seen_trace_ids: &[String]) -> Vec<Value> {
    let Some(items) = raw.and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for item in items.iter().take(10) {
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
                let mut action = Map::new();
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
            "CLICK_ELEMENT" | "HIGHLIGHT_ELEMENT" => {
                if let Some(label) = item.get("label").and_then(Value::as_str) {
                    if is_safe_label(label) {
                        out.push(json!({ "type": kind, "label": label.trim() }));
                    }
                }
            }
            "GENERATE_REPORT" => {
                if let Some(report) = validate_report_action(item) {
                    out.push(report);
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
    fn blocks_non_public_ips_for_ssrf_protection() {
        assert!(!is_public_ip("127.0.0.1".parse().unwrap()));
        assert!(!is_public_ip("10.0.0.5".parse().unwrap()));
        assert!(!is_public_ip("172.16.0.1".parse().unwrap()));
        assert!(!is_public_ip("192.168.1.1".parse().unwrap()));
        assert!(!is_public_ip("169.254.169.254".parse().unwrap()));
        assert!(!is_public_ip("::1".parse().unwrap()));
        assert!(!is_public_ip("fc00::1".parse().unwrap()));
        assert!(is_public_ip("1.1.1.1".parse().unwrap()));
        assert!(is_public_ip("93.184.216.34".parse().unwrap()));
    }

    #[test]
    fn strips_html_and_parses_ddg_snippets() {
        let html = r#"<html><head><title>Test Page</title><script>alert(1)</script></head><body><p>Hello &amp; world</p></body></html>"#;
        let (title, text) = strip_html_to_text(html);
        assert_eq!(title, "Test Page");
        assert_eq!(text, "Hello & world");

        let ddg = r#"<a class="result__a" href="https://example.com/doc">Example Doc</a><a class="result__snippet">Helpful summary text</a>"#;
        let hits = parse_ddg_html(ddg);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0]["url"], "https://example.com/doc");
    }

    #[test]
    fn blocks_destructive_click_labels_and_validates_report_actions() {
        assert!(!is_safe_label("Delete application"));
        assert!(!is_safe_label("Revoke key"));
        assert!(!is_safe_label("Sign out"));
        assert!(is_safe_label("Templates"));
        assert!(is_safe_label("API breakdown"));

        let raw = json!([
            { "type": "CLICK_ELEMENT", "label": "Templates" },
            { "type": "CLICK_ELEMENT", "label": "Delete application" },
            {
                "type": "GENERATE_REPORT",
                "format": "excel",
                "title": "App Comparison",
                "theme": { "primary": "#4f46e5", "accent": "javascript:bad" },
                "columns": [
                    { "key": "name", "label": "App" },
                    { "key": "avg_val", "label": "Average", "formula": "AVG(success_calls, failed_calls)", "type": "number" }
                ],
                "rows": [{ "name": "ip-report", "success_calls": 10, "failed_calls": 2 }]
            }
        ]);
        let actions = validate_ui_actions(Some(&raw), &[]);
        assert_eq!(actions.len(), 2);
        assert_eq!(actions[0]["label"], "Templates");
        assert_eq!(actions[1]["theme"]["primary"], "#4f46e5");
        assert!(actions[1]["theme"].get("accent").is_none());
        assert_eq!(
            actions[1]["columns"][1]["formula"],
            "AVG(success_calls, failed_calls)"
        );
    }

    #[test]
    fn detects_patient_queries_strictly() {
        assert!(is_patient_query("What was the PCV for IP999001 last week?"));
        assert!(is_patient_query("Check UHID AB-12345"));
        assert!(!is_patient_query("Compare ip-report and op-report today"));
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
