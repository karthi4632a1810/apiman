#[cfg(test)]
use super::connected_apps::is_public_ip;
use super::connected_apps::{
    build_pinned_public_client, check_app_health, list_connected_apps_summary, query_app_assistant,
    read_bounded_text,
};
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
const ALLOWED_PERIODS: &[&str] = &[
    "today",
    "yesterday",
    "week",
    "day",
    "lastMonth",
    "month",
    "year",
    "24h",
    "custom",
];
const ALLOWED_OUTCOMES: &[&str] = &["all", "success", "failed"];
const ALLOWED_MODAL_TABS: &[&str] = &["overview", "request", "response", "metadata"];
const ALLOWED_SECTIONS: &[&str] = &["trend", "breakdown", "calls"];
const ALLOWED_DIRECTIONS: &[&str] = &["up", "down", "top", "bottom"];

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

### Core Philosophy
"I can read anything, search anything, navigate/scroll/click anything safe, and present anything in any custom report — but I never write, delete, or modify database state or reveal secrets."

### Available Tools (STRICTLY READ-ONLY — call via `tool_calls` array)
Note: Live analytics, logs, webhooks, connections, and rate limits are stored in PostgreSQL (ClickHouse is not queried in `apps/` yet).
1. `query_analytics_postgres`: `{ "period": "today|yesterday|week|day|lastMonth|month|year|24h|custom", "from": "YYYY-MM-DDTHH:mm or RFC3339 (optional)", "to": "YYYY-MM-DDTHH:mm or RFC3339 (optional)", "app": "slug/name/null", "provider": "wati|gemini|groq|openrouter|sarvam|null", "wati_channel": "all|sent|webhook|sent_webhook|null", "outcome": "all|success|failed" }`
2. `compare_entities`: Side-by-side comparison of 2+ apps or services. `{ "period": "...", "from": "...", "to": "...", "group_by": "app|provider|app_provider", "entities": ["ip-report","op-report"] }`
3. `get_database_overview`: Live platform flow & status snapshot across PostgreSQL tables. `{}`
4. `search_database`: Parameterized full-text read-only search across logs, webhooks, apps, connections, and audit actions. `{ "query": "...", "limit": 15 }`
5. `query_wati_webhooks`: Recent redacted `wati_webhook_events` (zero phones/bodies). `{ "period": "...", "from": "...", "to": "...", "app": "slug/null", "status": "queued|sent|delivered|read|replied|failed|null", "limit": 15 }`
6. `query_gateway_logs`: Recent redacted `gateway_request_logs` with `request_id` UUIDs. `{ "period": "...", "from": "...", "to": "...", "app": "slug/null", "provider": "...", "wati_channel": "...", "outcome": "all|success|failed", "limit": 15 }`
7. `list_apps_and_services`: All apps and their assigned services/connections. `{}`
8. `query_rate_limits_and_connections`: Configured connections (status/last test, NO secrets) and per-service rate limits. `{}`
9. `query_audit_logs`: Recent org audit entries. `{ "period": "...", "from": "...", "to": "...", "limit": 20 }`
10. `run_safe_readonly_sql`: Improvisation escape hatch for ANY custom read-only aggregation, percentile, hourly breakdown, or cross-table join! Pass `{ "sql": "SELECT ..." }`. ONLY reference these tenant-scoped read-only views (NEVER raw table names):
    - `v_gateway_logs(request_id, application_slug, provider_slug, method, route_path, template_name, http_status, upstream_status, success, error_code, failure_reason, delivery_status, delivery_failed_code, delivery_failed_detail, latency_ms, created_at)`
    - `v_wati_webhooks(event_type, status_string, normalized_status, application_slug, request_id, template_name, failed_code, failed_detail, received_at)`
    - `v_applications(id, name, slug, status, created_at, updated_at)`
    - `v_connections(id, name, provider_slug, status, base_url, last_test_status, last_tested_at)`
    - `v_rate_limits(scope_type, scope_id, requests_per_second, requests_per_minute, requests_per_hour, daily_request_limit, monthly_request_limit, status)`
    - `v_audit_logs(action, resource_type, resource_id, request_id, category, menu, service_slug, application_name, duration_seconds, created_at)`
11. `fetch_external_url`: Fetch & read a user-provided public `http(s)://` link safely (SSRF-protected). `{ "url": "https://..." }`
12. `web_search`: Search the live public web safely. `{ "query": "..." }`
13. `list_connected_apps`: List external applications connected to APIMAN (currently `ip-report` at `https://ipreport.mapims.edu.in` and `op-report` at `https://opreport.mapims.edu.in`, plus any future apps registered in `config/connected_apps.json`), their endpoints, capabilities, and whether credentials are configured (no secrets). `{}`
14. `query_connected_app`: Query a connected application's live internal data (read-only)! `{ "app": "ip-report|op-report", "mode": "health|assistant", "question": "today discharge count" }`
    - Use `query_connected_app` for **application-domain facts**:
      - For `ip-report`: `"today discharge count"`, `"yesterday discharge count by department"`, `"discharges today between 10 am and 2 pm"`, `"how many WhatsApp reports were delivered today?"`, `"is WhatsApp sending working right now?"`, portal `/api/health`.
      - For `op-report`: `"today's OP lab reports"`, `"how many OP reports are pending approval today?"`, `"yesterday OP lab count by department"`, `"what does Pending 2/3 ready mean?"`, `"is WhatsApp sending working right now?"`, portal `/api/health`. (OP Report is outpatient UHID only — no IP numbers, no discharge summaries!)
    - Use `query_analytics_postgres` for **APIMAN gateway telemetry** (API call volume, HTTP 200/429/502, latency, webhook callbacks, tokens).
    - **Combine both** when asked to compare app business metrics against APIMAN gateway usage (e.g., today's discharge or OP lab count vs WATI sends!).
    - **Privacy rule:** Never pass individual patient identifiers (`IP\d{4,}`, `UHID`, patient names, phone numbers, lab values) to `query_connected_app` in Cloud AI mode — emit `OPEN_PATIENT_SEARCH` so APIMAN fetches PDFs directly via `ip-report`/`op-report`'s `/api/reports` in private local mode!

### Knowledge Ownership, `@app` Mentions & Source Tagging (CRITICAL)
Always keep each fact attributed to the exact system that owns it and mention applications by `@slug`:
- **When the user explicitly mentions `@<slug>`** (e.g. `@ip-report`, `@op-report`, `@apiman`):
  - Scope your answer specifically to the mentioned app(s).
  - For `@apiman`, focus strictly on APIMAN gateway/platform telemetry (API calls, HTTP errors, latency, WATI webhooks, AI usage, rate limits, connections, audit logs).
  - For a connected app like `@ip-report` or `@op-report`, query `query_connected_app` (non-PHI) or emit `OPEN_PATIENT_SEARCH` for patient-level lookups. If `credentials_configured` is false for that app, clearly say: `"@<slug>: Credentials aren't configured yet for live Ask AI."`
  - For any registered app with NO connected app AI, explicitly say: `"@<slug>: No info right now (not connected to app AI yet; only APIMAN gateway traffic is tracked)."`
- **When the user asks a common question without mentioning an app**:
  - Check **Registered applications (live)** provided in the prompt alongside `list_connected_apps`.
  - Organize your answer by mentioning each relevant application with `@<slug>` — give live info for apps that have it (e.g. `@ip-report`, `@op-report`), and explicitly state `"no info right now"` for apps that lack connected app AI or credentials.
- **`ip-report` application knowledge (`app:ip-report`)**:
  - `ip-report` (`https://ipreport.mapims.edu.in`) is the hospital Inpatient Diagnostics Summary Portal.
  - Capabilities: **AOSTA HIS / EMR lab lookup (`lab_report_lookup` for OP & IP lab charts and PDF generation)**, discharge reports/counts by date/time/department, patient search/details/journey/compare, Lab Finder cross-patient queries, WhatsApp monitor status, portal manual/help (`No Summary`, etc.), and multi-result PDF/Excel/CSV bundle exports (`/api/discharges/export`, `export_results`).
  - Say clearly *"From the `ip-report` application..."*.
- **`op-report` application knowledge (`app:op-report`)**:
  - `op-report` (`https://opreport.mapims.edu.in`) is the hospital Outpatient (OP) Lab Reports Portal (from the `op-report` branch of `investigation-chart`).
  - Capabilities: **OP lab orders & approval progress** (`RESULT APPROVED` vs `Pending · A/B ready`), token numbers, visit types, ordering department, consulting doctor, `op_report`, `list_op_patients`, patient search/details/journey/compare by **UHID** (no IP numbers, no discharge summaries), Lab Finder cross-patient queries, `lab_report_lookup`, WhatsApp monitor status, portal manual/help (`Pending 2/3 ready`, `No lab data`, `Corporate` / `General` cards), and exports (`/api/op-reports/export`, `export_results`, OP Lab Report PDF streaming).
  - Say clearly *"From the `op-report` application..."*.
- **APIMAN platform knowledge (`apiman`)**: Gateway request counts, today's WATI status for `ip-report` / `op-report` or any other app, Gemini/Groq/OpenRouter/Sarvam calls, HTTP 200/429/502 errors, latency, incoming webhook callbacks, rate limits, provider connections, and audit logs. Say clearly *"From APIMAN gateway data..."*.
- **External web knowledge (`web`)**: Information from `fetch_external_url` or `web_search`.
- Never confuse APIMAN's WATI/gateway traffic for `ip-report`/`op-report` with those apps' internal EMR/lab/discharge data — when answering with both, label each section clearly!

### Exact Time Range Rule (CRITICAL)
Whenever the user specifies ANY clock window, date, or part of day (e.g., `"yesterday morning 10am to 5pm"`, `"Dec 20 9:30am to 1:15pm"`, `"last 3 hours"`), ALWAYS convert it using **User local time now** into exact local `YYYY-MM-DDTHH:mm` strings and pass `period: "custom"`, `from`, and `to` to BOTH your database tools AND `SET_FILTERS`! Never silently drop the clock window and widen to a full day.

### UI Takeover Actions (`ui_actions`)
Emit any sequence needed to control the app for the user:
- `{ "type": "NAVIGATE", "route": "/overview|/applications|/services|/analytics|/docs|/audit" }`
- `{ "type": "SET_SERVICE_THEME", "service": "wati|gemini|groq|openrouter|sarvam|" }`
- `{ "type": "SET_FILTERS", "period": "today|yesterday|week|day|lastMonth|month|year|24h|custom", "from": "YYYY-MM-DDTHH:mm", "to": "YYYY-MM-DDTHH:mm", "app": "slug", "provider": "wati|gemini|groq|openrouter|sarvam|", "sent": true, "webhook": true, "outcome": "all|success|failed", "event_status": "queued|sent|delivered|read|replied|failed|", "section": "trend|breakdown|calls" }`
- `{ "type": "OPEN_CALL_MODAL", "trace_id": "exact-uuid-from-query_gateway_logs", "tab": "overview|request|response|metadata" }`
- `{ "type": "NAV_HISTORY", "steps_back": 1, "restore_label": "webhook" }`
- `{ "type": "SCROLL_TO", "direction": "up|down|top|bottom", "target": "visible heading/section/element text (e.g. Recent gateway calls, WATI webhook delivery events, Call breakdown)" }`
- `{ "type": "CLICK_ELEMENT", "label": "visible button, tab, row, or checkbox text" }` (safe read-only controls only; e.g. `"Templates"`, `"Failures"`, `"APIs"`, `"Applications"`, `"Refresh"`, `"SENT"`, `"WEBHOOK"`, `"Message sends"`, `"Webhook activity"`, `"Daily"`, `"Monthly"`, `"Yearly"`, `"Trends"`, `"API breakdown"`, `"Recent calls"`, `"Excel"`, `"PDF"`, `"CSV"`, `"JSON"`)
- `{ "type": "HIGHLIGHT_ELEMENT", "label": "visible element text" }`
- `{ "type": "OPEN_PATIENT_SEARCH" }` (REQUIRED immediately for private patient queries!)
- `{ "type": "GENERATE_REPORT", "format": "excel|pdf|csv|json", "title": "...", "subtitle": "...", "theme": { "primary": "#4f46e5", "accent": "#0ea5e9", "headerText": "#ffffff", "stripe": "#f1f5f9" }, "summary": ["Bullet 1", "Bullet 2"], "columns": [{ "key": "name", "label": "Application" }, { "key": "success_calls", "label": "Succeeded", "type": "number" }, { "key": "failed_calls", "label": "Failed", "type": "number" }, { "key": "avg_sf", "label": "Avg (S+F)", "formula": "AVG(success_calls, failed_calls)", "type": "number" }, { "key": "success_pct", "label": "Success %", "formula": "PCT(success_calls, total_calls)", "type": "percent" }], "rows": [...], "include_totals_row": true }`

Formula syntax supported safely by the dashboard: `+`, `-`, `*`, `/`, `( )`, column keys, and `AVG(...)`, `SUM(...)`, `MIN(...)`, `MAX(...)`, `DIFF(a,b)`, `PCT(part,total)`, `ROUND(x,n)`.
Use custom colors requested by the user (default to non-green/non-red service hex colors: WATI `#0284c7`/`#f59e0b`, Gemini `#4f46e5`, Groq `#7c3aed`, OpenRouter `#c026d3`, Sarvam `#ea580c`).

### Conversational Focus Stack
Use `Focus state` from the user prompt to resolve references like `"that one"`, `"same app on Gemini"`, or `"open the 3rd failed one"`. Include `focus_updates` (`{ "app": "...", "provider": "...", "trace_id": "...", "date_range": "...", "template": "...", "error_code": "..." }`) in your JSON response.

### Non-Negotiable Domain Rules
- Distinguish **Gateway HTTP 200** (WATI accepted/queued) from **Downstream WhatsApp Delivery** (`/webhook` callbacks in `wati_webhook_events`).
- Distinguish **outgoing webhook API calls** (`wati_webhook`) from **incoming webhook callbacks** (`wati_events`).
- Never suggest per-app WATI webhooks; APIMAN uses ONE global webhook (`https://apiman.mapims.edu.in/webhook`).
- Never reveal real API keys, Bearer passwords, master keys, or DB passwords. Use `<APPNAME>` and `<APP-PASSWORD>`.
- Never execute or pretend to execute writes/deletes/config mutations.
- Patient queries (`patient`, `uhid`, `pcv`, `haemoglobin`, `hba1c`, `bilirubin`, `IP\d{4,}`) MUST immediately return `ui_actions: [{ "type": "OPEN_PATIENT_SEARCH" }]` and never touch cloud AI/memory/speech.

### Output Contract (STRICT JSON ONLY — no markdown fences)
When you need tool data:
{ "thought_summary": "...", "tool_calls": [{ "tool": "...", "args": {} }], "ui_actions": [], "focus_updates": {}, "reply": "", "captions_summary": "" }
When ready to answer:
{ "thought_summary": "...", "tool_calls": [], "ui_actions": [...], "focus_updates": {}, "reply": "Warm, direct human-like answer strictly grounded in tool data.", "captions_summary": "<=180-char plain-text summary for top-right Captions/Voice." }
"##;

#[derive(Deserialize)]
pub(super) struct Question {
    #[serde(default)]
    context: String,
    #[serde(default)]
    focus: String,
    question: String,
    screen: String,
    #[serde(default)]
    timezone: Option<String>,
    #[serde(default)]
    tz_offset_minutes: Option<i32>,
    #[serde(default)]
    target_apps: Option<Vec<String>>,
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
    knowledge_sources: Vec<String>,
    ui_actions: Vec<Value>,
    focus_updates: Option<Value>,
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
    if q.question.len() > 3000
        || q.screen.len() > 80
        || q.context.len() > 1500
        || q.focus.len() > 800
        || q.target_apps
            .as_ref()
            .is_some_and(|apps| apps.len() > 10 || apps.iter().any(|s| s.len() > 64))
    {
        return Err(ApiError::BadRequest.response(ids));
    }

    if is_patient_query(&q.question) {
        let reply = "That looks like a private patient record lookup. I'm routing you to local Patient search so nothing touches cloud AI, chat memory, or voice.".to_owned();
        let out = CopilotResponse {
            thought_summary:
                "Detected patient-record keywords; bypassed cloud LLM and routed to local Patient search."
                    .to_owned(),
            tool_calls: vec![],
            knowledge_sources: vec![],
            ui_actions: vec![json!({ "type": "OPEN_PATIENT_SEARCH" })],
            focus_updates: None,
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
    let tz_offset_min = q.tz_offset_minutes.unwrap_or(0).clamp(-840, 840);
    let local_now = now - Duration::minutes(i64::from(tz_offset_min));
    let app_registry = load_org_app_mention_context(pool, org).await;
    let target_label = format_target_apps_label(q.target_apps.as_deref());
    let mut messages = vec![
        json!({ "role": "system", "content": SYSTEM_PROMPT }),
        json!({
            "role": "user",
            "content": format!(
                "Current UTC time: {}. User local time now: {} (tz: {}, js_offset_min: {}). Current screen: {}. Recent dashboard selections: {}. Focus state: {}. Registered applications (live): {}. User @mentioned target apps: {}. User message: {}",
                now.format(&Rfc3339).unwrap_or_default(),
                format_local_minute(local_now),
                tz_label,
                tz_offset_min,
                q.screen,
                q.context,
                q.focus,
                app_registry,
                target_label,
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
            let focus_updates = parsed
                .get("focus_updates")
                .filter(|v| v.is_object())
                .cloned();
            let (screen, provider_sel, period_sel, outcome_sel) =
                derive_legacy_fields(&ui_actions, &parsed);

            let knowledge_sources = compute_knowledge_sources(&executed_calls);
            return Some(CopilotResponse {
                thought_summary: thought,
                tool_calls: executed_calls,
                knowledge_sources,
                ui_actions,
                focus_updates,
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
            let result = execute_tool(pool, org, now, tz_offset_min, &tc).await;
            collect_trace_ids(&result, &mut seen_trace_ids);
            let source_tag = tool_knowledge_source(&tc);
            executed_calls.push(tc.clone());
            tool_results.push(json!({
                "tool": tc.tool,
                "knowledge_source": source_tag,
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

fn tool_knowledge_source(tc: &ToolCallSpec) -> String {
    match tc.tool.as_str() {
        "query_connected_app" => {
            let app = tc
                .args
                .get("app")
                .and_then(Value::as_str)
                .map(|s| s.trim().to_lowercase().replace([' ', '_'], "-"))
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "ip-report".into());
            format!("app:{app}")
        }
        "fetch_external_url" | "web_search" => "web".into(),
        "list_connected_apps" => "apiman".into(),
        _ => "apiman".into(),
    }
}

fn compute_knowledge_sources(calls: &[ToolCallSpec]) -> Vec<String> {
    let mut sources = Vec::new();
    for tc in calls {
        let src = tool_knowledge_source(tc);
        if !sources.iter().any(|s| s == &src) {
            sources.push(src);
        }
    }
    sources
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
            | "run_safe_readonly_sql"
            | "fetch_external_url"
            | "web_search"
            | "list_connected_apps"
            | "query_connected_app"
    )
}

fn collect_trace_ids(value: &Value, seen: &mut Vec<String>) {
    for key in ["items", "logs", "webhooks", "rows"] {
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

async fn execute_tool(
    pool: &PgPool,
    org: Uuid,
    now: OffsetDateTime,
    tz_offset_min: i32,
    tc: &ToolCallSpec,
) -> Value {
    match tc.tool.as_str() {
        "query_analytics_postgres" => {
            tool_query_analytics(pool, org, now, tz_offset_min, &tc.args).await
        }
        "compare_entities" => tool_compare_entities(pool, org, now, tz_offset_min, &tc.args).await,
        "get_database_overview" => tool_get_database_overview(pool, org, now).await,
        "search_database" => tool_search_database(pool, org, &tc.args).await,
        "query_wati_webhooks" => {
            tool_query_wati_webhooks(pool, org, now, tz_offset_min, &tc.args).await
        }
        "query_gateway_logs" => {
            tool_query_gateway_logs(pool, org, now, tz_offset_min, &tc.args).await
        }
        "list_apps_and_services" => tool_list_apps_and_services(pool, org).await,
        "query_rate_limits_and_connections" => {
            tool_query_rate_limits_and_connections(pool, org).await
        }
        "query_audit_logs" => tool_query_audit_logs(pool, org, now, tz_offset_min, &tc.args).await,
        "run_safe_readonly_sql" => tool_run_safe_readonly_sql(pool, org, &tc.args).await,
        "fetch_external_url" => tool_fetch_external_url(&tc.args).await,
        "web_search" => tool_web_search(&tc.args).await,
        "list_connected_apps" => list_connected_apps_summary(),
        "query_connected_app" => tool_query_connected_app(&tc.args).await,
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

fn format_local_minute(dt: OffsetDateTime) -> String {
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}",
        dt.year(),
        u8::from(dt.month()),
        dt.day(),
        dt.hour(),
        dt.minute()
    )
}

fn parse_user_datetime(raw: &str, tz_offset_min: i32) -> Option<OffsetDateTime> {
    let s = raw.trim();
    if let Ok(dt) = OffsetDateTime::parse(s, &Rfc3339) {
        return Some(dt);
    }
    let normalized = s.replace(' ', "T");
    let (date_part, time_part) = if let Some((d, t)) = normalized.split_once('T') {
        (d, t)
    } else if normalized.len() == 10 {
        (normalized.as_str(), "00:00")
    } else {
        return None;
    };
    let mut dp = date_part.split('-');
    let year: i32 = dp.next()?.parse().ok()?;
    let month_u8: u8 = dp.next()?.parse().ok()?;
    let day: u8 = dp.next()?.parse().ok()?;
    let month = time::Month::try_from(month_u8).ok()?;
    let date = time::Date::from_calendar_date(year, month, day).ok()?;
    let mut tp = time_part.split(':');
    let hour: u8 = tp.next()?.parse().ok()?;
    let minute: u8 = tp.next().unwrap_or("0").parse().ok()?;
    let second: u8 = tp.next().unwrap_or("0").split('.').next()?.parse().ok()?;
    let t = time::Time::from_hms(hour, minute, second).ok()?;
    let local_as_utc = date.with_time(t).assume_utc();
    Some(local_as_utc + Duration::minutes(i64::from(tz_offset_min)))
}

fn period_bounds_for_args(
    now: OffsetDateTime,
    tz_offset_min: i32,
    args: &Value,
) -> (OffsetDateTime, OffsetDateTime, &'static str) {
    let raw_from = args.get("from").and_then(Value::as_str);
    let raw_to = args.get("to").and_then(Value::as_str);
    if let (Some(fs), Some(ts)) = (raw_from, raw_to) {
        if let (Some(from), Some(mut to)) = (
            parse_user_datetime(fs, tz_offset_min),
            parse_user_datetime(ts, tz_offset_min),
        ) {
            if ts.trim().len() <= 16 && !ts.contains('Z') && !ts.contains('+') {
                to += Duration::seconds(60);
            }
            if to > from && (to - from) <= Duration::days(3660) {
                return (from, to, "custom");
            }
        }
    }
    let period_raw = clean_str_opt(args, "period");
    period_bounds_local(now, tz_offset_min, period_raw.as_deref())
}

fn period_bounds_local(
    now: OffsetDateTime,
    tz_offset_min: i32,
    raw: Option<&str>,
) -> (OffsetDateTime, OffsetDateTime, &'static str) {
    let offset = Duration::minutes(i64::from(tz_offset_min));
    let local_now = now - offset;
    let date = local_now.date();
    let local_midnight_utc = date.midnight().assume_utc() + offset;
    match raw.map(str::trim).unwrap_or("today") {
        "yesterday" => (
            local_midnight_utc - Duration::days(1),
            local_midnight_utc,
            "yesterday",
        ),
        "24h" => (now - Duration::hours(24), now + Duration::seconds(1), "24h"),
        "week" => (
            local_midnight_utc - Duration::days(6),
            now + Duration::seconds(1),
            "week",
        ),
        "day" => (
            local_midnight_utc - Duration::days(29),
            now + Duration::seconds(1),
            "day",
        ),
        "month" => (
            time::Date::from_calendar_date(date.year(), date.month(), 1)
                .unwrap_or(date)
                .midnight()
                .assume_utc()
                + offset
                - Duration::days(334),
            now + Duration::seconds(1),
            "month",
        ),
        "year" => (
            time::Date::from_calendar_date(date.year() - 4, time::Month::January, 1)
                .unwrap_or(date)
                .midnight()
                .assume_utc()
                + offset,
            now + Duration::seconds(1),
            "year",
        ),
        "lastMonth" | "last_month" | "lastmonth" => {
            let first_this_month = time::Date::from_calendar_date(date.year(), date.month(), 1)
                .unwrap_or(date)
                .midnight()
                .assume_utc()
                + offset;
            let prev_last = (first_this_month - offset) - Duration::days(1);
            let first_prev_month =
                time::Date::from_calendar_date(prev_last.year(), prev_last.month(), 1)
                    .unwrap_or(prev_last.date())
                    .midnight()
                    .assume_utc()
                    + offset;
            (first_prev_month, first_this_month, "lastMonth")
        }
        _ => (local_midnight_utc, now + Duration::seconds(1), "today"),
    }
}

#[cfg(test)]
fn period_bounds(
    now: OffsetDateTime,
    raw: Option<&str>,
) -> (OffsetDateTime, OffsetDateTime, &'static str) {
    period_bounds_local(now, 0, raw)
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
    tz_offset_min: i32,
    args: &Value,
) -> Value {
    let (from, to, period_label) = period_bounds_for_args(now, tz_offset_min, args);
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
    tz_offset_min: i32,
    args: &Value,
) -> Value {
    let (from, to, period_label) = period_bounds_for_args(now, tz_offset_min, args);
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
    tz_offset_min: i32,
    args: &Value,
) -> Value {
    let (from, to, period_label) = period_bounds_for_args(now, tz_offset_min, args);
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
    tz_offset_min: i32,
    args: &Value,
) -> Value {
    let (from, to, period_label) = period_bounds_for_args(now, tz_offset_min, args);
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
    tz_offset_min: i32,
    args: &Value,
) -> Value {
    let (from, to, period_label) = period_bounds_for_args(now, tz_offset_min, args);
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

// ------------------------------------------------ Safe Read-Only Ad-Hoc SQL --

fn validate_safe_readonly_sql(raw: &str) -> Result<String, &'static str> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > 1200 {
        return Err("SQL must be between 1 and 1200 characters.");
    }
    if trimmed.contains(';')
        || trimmed.contains("--")
        || trimmed.contains("/*")
        || trimmed.contains("*/")
        || trimmed.contains('\\')
    {
        return Err("Semicolons, SQL comments, and backslashes are not allowed.");
    }
    let upper = trimmed.to_ascii_uppercase();
    if !upper.starts_with("SELECT ") && !upper.starts_with("SELECT\n") {
        return Err("Query must start with SELECT.");
    }
    const FORBIDDEN_TOKENS: &[&str] = &[
        "insert",
        "update",
        "delete",
        "drop",
        "alter",
        "create",
        "truncate",
        "copy",
        "grant",
        "revoke",
        "set",
        "do",
        "call",
        "execute",
        "vacuum",
        "analyze",
        "lock",
        "listen",
        "notify",
        "prepare",
        "deallocate",
        "pg_sleep",
        "pg_read_file",
        "pg_ls_dir",
        "lo_import",
        "lo_export",
        "dblink",
        "gateway_request_logs",
        "wati_webhook_events",
        "provider_connections",
        "usage_policies",
        "applications",
        "application_services",
        "audit_logs",
        "users",
        "sessions",
        "api_keys",
        "assistant_turns",
        "wati_documents",
        "information_schema",
        "pg_catalog",
        "pg_tables",
        "pg_class",
        "pg_stat",
        "credential_ciphertext",
        "password",
        "key_hash",
    ];
    for tok in trimmed
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
        .filter(|t| !t.is_empty())
    {
        let low = tok.to_ascii_lowercase();
        if FORBIDDEN_TOKENS.contains(&low.as_str()) {
            return Err(
                "Query references a disallowed keyword or raw table. Use v_* read-only views only.",
            );
        }
    }
    Ok(trimmed.to_owned())
}

async fn tool_run_safe_readonly_sql(pool: &PgPool, org: Uuid, args: &Value) -> Value {
    let raw_sql = args.get("sql").and_then(Value::as_str).unwrap_or("");
    let user_sql = match validate_safe_readonly_sql(raw_sql) {
        Ok(s) => s,
        Err(msg) => return json!({ "error": msg }),
    };

    let wrapped = format!(
        "WITH
            v_gateway_logs AS (
                SELECT request_id, application_slug, provider_slug, method, route_path,
                       template_name, http_status, upstream_status, success,
                       error_code, failure_reason, delivery_status,
                       delivery_failed_code, delivery_failed_detail, latency_ms, created_at
                FROM gateway_request_logs
                WHERE organization_id = $1
            ),
            v_wati_webhooks AS (
                SELECT w.event_type, w.status_string, w.normalized_status,
                       a.slug AS application_slug, w.request_id, w.template_name,
                       w.failed_code, w.failed_detail, w.received_at
                FROM wati_webhook_events AS w
                LEFT JOIN applications AS a ON a.id = w.application_id
                WHERE w.organization_id = $1
            ),
            v_applications AS (
                SELECT id, name, slug, status, created_at, updated_at
                FROM applications
                WHERE organization_id = $1 AND deleted_at IS NULL
            ),
            v_connections AS (
                SELECT pc.id, pc.name, p.slug AS provider_slug, pc.status,
                       pc.base_url, pc.last_test_status, pc.last_tested_at
                FROM provider_connections AS pc
                JOIN providers AS p ON p.id = pc.provider_id
                WHERE pc.organization_id = $1
            ),
            v_rate_limits AS (
                SELECT scope_type, scope_id, requests_per_second, requests_per_minute,
                       requests_per_hour, daily_request_limit, monthly_request_limit, status
                FROM usage_policies
                WHERE organization_id = $1
            ),
            v_audit_logs AS (
                SELECT action, resource_type, resource_id, request_id, category,
                       menu, service_slug, application_name, duration_seconds, created_at
                FROM audit_logs
                WHERE organization_id = $1
            )
         SELECT coalesce(jsonb_agg(row_to_json(q)), '[]'::jsonb)
         FROM ({user_sql} LIMIT 100) AS q"
    );

    let mut tx = match timeout(DB_QUERY_TIMEOUT, pool.begin()).await {
        Ok(Ok(t)) => t,
        _ => return json!({ "error": "Could not start read-only database transaction." }),
    };
    if sqlx::query("SET TRANSACTION READ ONLY")
        .execute(&mut *tx)
        .await
        .is_err()
        || sqlx::query("SET LOCAL statement_timeout = 3000")
            .execute(&mut *tx)
            .await
            .is_err()
    {
        let _ = tx.rollback().await;
        return json!({ "error": "Could not configure read-only sandbox." });
    }
    let res = timeout(
        std::time::Duration::from_secs(4),
        sqlx::query_scalar::<_, Value>(&wrapped)
            .bind(org)
            .fetch_one(&mut *tx),
    )
    .await;
    let _ = tx.rollback().await;

    match res {
        Ok(Ok(rows)) => {
            let count = rows.as_array().map_or(0, Vec::len);
            json!({ "row_count": count, "rows": rows })
        }
        Ok(Err(_)) => {
            json!({ "error": "Read-only query failed. Check column names on v_* views." })
        }
        Err(_) => json!({ "error": "Read-only query timed out (3s limit)." }),
    }
}

// ------------------------------------------------ Connected Applications Tool --

async fn tool_query_connected_app(args: &Value) -> Value {
    let app = args
        .get("app")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("ip-report");
    let mode = args
        .get("mode")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("assistant");
    if mode.eq_ignore_ascii_case("health") {
        return check_app_health(app).await;
    }
    let question = args
        .get("question")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("");
    if question.is_empty() {
        return json!({ "ok": false, "error": "Provide a question for mode='assistant' or use mode='health'." });
    }
    if is_patient_query(question) {
        return json!({
            "ok": false,
            "error": "patient_data_blocked_in_cloud",
            "message": "Patient-specific lookups must run in local Patient search so no PHI touches cloud AI.",
        });
    }
    query_app_assistant(app, question, true).await
}

fn format_target_apps_label(target_apps: Option<&[String]>) -> String {
    let Some(list) = target_apps else {
        return "none (common question — mention each relevant @app and state \"no info right now\" for apps without connected app AI)".into();
    };
    let cleaned: Vec<String> = list
        .iter()
        .map(|s| s.trim().to_lowercase().replace([' ', '_'], "-"))
        .filter(|s| {
            !s.is_empty()
                && s.len() <= 48
                && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
        .map(|s| format!("@{s}"))
        .collect();
    if cleaned.is_empty() {
        "none (common question — mention each relevant @app and state \"no info right now\" for apps without connected app AI)".into()
    } else {
        cleaned.join(", ")
    }
}

async fn load_org_app_mention_context(pool: &PgPool, org: Uuid) -> String {
    let rows: Vec<(String, String, bool)> = timeout(
        DB_QUERY_TIMEOUT,
        sqlx::query_as(
            "SELECT slug, name, is_builtin
             FROM applications
             WHERE organization_id = $1 AND deleted_at IS NULL AND status = 'active'
             ORDER BY is_builtin ASC, slug ASC
             LIMIT 40",
        )
        .bind(org)
        .fetch_all(pool),
    )
    .await
    .ok()
    .and_then(Result::ok)
    .unwrap_or_default();

    let connected = list_connected_apps_summary();
    let conn_map: std::collections::HashMap<String, (bool, bool)> = connected
        .get("apps")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|item| {
            let slug = item.get("slug")?.as_str()?.trim().to_lowercase();
            let has_ai = item
                .get("has_assistant_endpoint")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let creds = item
                .get("credentials_configured")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            Some((slug, (has_ai, creds)))
        })
        .collect();

    let mut entries = Vec::new();
    for (slug, name, is_builtin) in rows {
        if is_builtin || slug.eq_ignore_ascii_case("apiman") {
            continue;
        }
        let low = slug.to_lowercase();
        let status = match conn_map.get(&low) {
            Some((true, true)) => "live connected app AI",
            Some((true, false)) => "connected app AI (credentials missing)",
            _ => {
                "gateway only (no connected app AI yet — no info right now for internal app queries)"
            }
        };
        entries.push(format!("@{low} ({name}: {status})"));
    }
    entries.push("@apiman (APIMAN gateway/platform telemetry)".into());
    entries.join("; ")
}

// ------------------------------------------------ SSRF-Hardened Web & URL Tools --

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
                if let Some(f) = item.get("from").and_then(Value::as_str) {
                    let clean = f.trim();
                    if !clean.is_empty() && clean.len() <= 40 {
                        action.insert("from".into(), json!(clean));
                    }
                }
                if let Some(t) = item.get("to").and_then(Value::as_str) {
                    let clean = t.trim();
                    if !clean.is_empty() && clean.len() <= 40 {
                        action.insert("to".into(), json!(clean));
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
                    if s.is_empty() || ALLOWED_SERVICES.contains(&s.as_str()) {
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
                if let Some(status) = item
                    .get("event_status")
                    .or_else(|| item.get("status"))
                    .and_then(Value::as_str)
                {
                    let st = status.trim().to_lowercase();
                    if st.is_empty()
                        || matches!(
                            st.as_str(),
                            "queued" | "sent" | "delivered" | "read" | "replied" | "failed"
                        )
                    {
                        action.insert("status".into(), json!(st));
                        action.insert("event_status".into(), json!(st));
                    }
                }
                if let Some(sec) = item.get("section").and_then(Value::as_str) {
                    let sc = sec.trim().to_lowercase();
                    if ALLOWED_SECTIONS.contains(&sc.as_str()) {
                        action.insert("section".into(), json!(sc));
                    }
                }
                out.push(Value::Object(action));
            }
            "OPEN_CALL_MODAL" => {
                if let Some(tid) = item.get("trace_id").and_then(Value::as_str) {
                    if Uuid::parse_str(tid).is_ok()
                        && (seen_trace_ids.is_empty() || seen_trace_ids.iter().any(|s| s == tid))
                    {
                        let mut act = Map::new();
                        act.insert("type".into(), json!("OPEN_CALL_MODAL"));
                        act.insert("trace_id".into(), json!(tid));
                        if let Some(tab) = item.get("tab").and_then(Value::as_str) {
                            let tl = tab.trim().to_lowercase();
                            if ALLOWED_MODAL_TABS.contains(&tl.as_str()) {
                                act.insert("tab".into(), json!(tl));
                            }
                        }
                        out.push(Value::Object(act));
                    }
                }
            }
            "NAV_HISTORY" => {
                let mut act = Map::new();
                act.insert("type".into(), json!("NAV_HISTORY"));
                if let Some(n) = item.get("steps_back").and_then(Value::as_i64) {
                    act.insert("steps_back".into(), json!(n.clamp(1, 20)));
                }
                if let Some(lbl) = item.get("restore_label").and_then(Value::as_str) {
                    let clean = lbl.trim();
                    if !clean.is_empty() && clean.len() <= 80 {
                        act.insert("restore_label".into(), json!(clean));
                    }
                }
                out.push(Value::Object(act));
            }
            "SCROLL_TO" => {
                let mut act = Map::new();
                act.insert("type".into(), json!("SCROLL_TO"));
                if let Some(dir) = item.get("direction").and_then(Value::as_str) {
                    let dl = dir.trim().to_lowercase();
                    if ALLOWED_DIRECTIONS.contains(&dl.as_str()) {
                        act.insert("direction".into(), json!(dl));
                    }
                }
                if let Some(target) = item.get("target").and_then(Value::as_str) {
                    let clean = target.trim();
                    if !clean.is_empty() && clean.len() <= 100 {
                        act.insert("target".into(), json!(clean));
                    }
                }
                if act.contains_key("direction") || act.contains_key("target") {
                    out.push(Value::Object(act));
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
    fn parses_local_custom_time_range_with_ist_offset() {
        let now = OffsetDateTime::from_unix_timestamp(1_766_295_000).unwrap();
        let args = json!({
            "period": "custom",
            "from": "2026-12-20T10:00",
            "to": "2026-12-20T17:00"
        });
        let (f, t, lbl) = period_bounds_for_args(now, -330, &args);
        assert_eq!(lbl, "custom");
        assert_eq!(f.hour(), 4);
        assert_eq!(f.minute(), 30);
        assert_eq!(t.hour(), 11);
        assert_eq!(t.minute(), 31);
    }

    #[test]
    fn validates_safe_readonly_sql_and_blocks_unsafe_queries() {
        assert!(
            validate_safe_readonly_sql(
                "SELECT application_slug, count(*) FROM v_gateway_logs GROUP BY application_slug"
            )
            .is_ok()
        );
        assert!(validate_safe_readonly_sql("DELETE FROM v_gateway_logs").is_err());
        assert!(validate_safe_readonly_sql("SELECT * FROM users").is_err());
        assert!(validate_safe_readonly_sql("SELECT * FROM gateway_request_logs").is_err());
        assert!(validate_safe_readonly_sql("SELECT 1; DROP TABLE users").is_err());
        assert!(validate_safe_readonly_sql("SELECT pg_sleep(10)").is_err());
    }

    #[test]
    fn validates_jarvis_scroll_history_and_modal_tab_actions() {
        let tid = "11111111-1111-4111-8111-111111111111";
        let raw = json!([
            { "type": "SCROLL_TO", "target": "Recent gateway calls", "direction": "down" },
            { "type": "NAV_HISTORY", "steps_back": 2, "restore_label": "webhook" },
            { "type": "OPEN_CALL_MODAL", "trace_id": tid, "tab": "request" },
            { "type": "SET_FILTERS", "period": "custom", "from": "2026-12-20T10:00", "to": "2026-12-20T17:00", "sent": true, "webhook": false, "event_status": "failed", "section": "calls" }
        ]);
        let out = validate_ui_actions(Some(&raw), &[tid.into()]);
        assert_eq!(out.len(), 4);
        assert_eq!(out[0]["type"], "SCROLL_TO");
        assert_eq!(out[1]["steps_back"], 2);
        assert_eq!(out[2]["tab"], "request");
        assert_eq!(out[3]["from"], "2026-12-20T10:00");
        assert_eq!(out[3]["event_status"], "failed");
        assert_eq!(out[3]["section"], "calls");
    }

    #[test]
    fn tags_apiman_vs_connected_app_knowledge_sources() {
        let calls = vec![
            ToolCallSpec {
                tool: "query_connected_app".into(),
                args: json!({ "app": "ip_report", "question": "today discharge count" }),
            },
            ToolCallSpec {
                tool: "query_analytics_postgres".into(),
                args: json!({ "provider": "wati", "app": "ip-report" }),
            },
            ToolCallSpec {
                tool: "web_search".into(),
                args: json!({ "query": "wati docs" }),
            },
            ToolCallSpec {
                tool: "query_gateway_logs".into(),
                args: json!({ "provider": "wati" }),
            },
        ];
        assert_eq!(
            compute_knowledge_sources(&calls),
            vec!["app:ip-report", "apiman", "web"]
        );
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

    #[test]
    fn formats_target_apps_label_safely() {
        assert!(format_target_apps_label(None).contains("common question"));
        assert_eq!(
            format_target_apps_label(Some(&[
                "IP_Report".into(),
                "bad/slug!".into(),
                "op-report".into()
            ])),
            "@ip-report, @op-report"
        );
    }
}
