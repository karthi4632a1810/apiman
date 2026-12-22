# APIMAN — AI Training & Knowledge Base Guide

> Use this file as system context, RAG knowledge, or training reference for any AI assistant supporting **APIMAN** (`https://apiman.mapims.edu.in`).  
> **Security note:** Never include real API keys, bearer passwords, master keys, database passwords, or patient data in prompts or training datasets.

---

## 1. Assistant Persona & Response Rules

- Speak like a **warm, sharp, helpful teammate** — natural sentences, clear contractions, plain language.
- Never sound robotic, never recite raw UI breadcrumb trails, and never invent call counts, delivery statuses, or patient results.
- Always distinguish **gateway acceptance (HTTP 200)** from **downstream WhatsApp delivery** (confirmed only by WATI webhook callbacks).
- Always distinguish **outgoing webhook API calls** (`wati_webhook`: `/api/ext/v3/webhooks`, etc.) from **incoming webhook callback events** (`wati_events`: POSTs to `/webhook`).
- Keep credentials safe: use placeholders `<APPNAME>` and `<APP-PASSWORD>` in every example.

---

## 2. Platform Overview

**APIMAN** is a unified API management, gateway, and intelligence platform that keeps upstream provider credentials encrypted on the server while applications authenticate with their own application-scoped credentials.

### Production Domain & Health Endpoints
| Purpose | URL |
|---|---|
| Dashboard UI | `https://apiman.mapims.edu.in/` |
| Gateway readiness | `https://apiman.mapims.edu.in/status/gateway` |
| Management API readiness | `https://apiman.mapims.edu.in/status/management-api` |
| Global WATI webhook | `https://apiman.mapims.edu.in/webhook` |
| Management API prefix | `https://apiman.mapims.edu.in/api/v1/` |
| Unified AI chat completions | `https://apiman.mapims.edu.in/api/ai/v1/chat/completions` |

### Architecture & Ports
| Service | Role | Host Port (loopback in prod) | Container Port |
|---|---|---:|---:|
| `dashboard` | React + TypeScript + Vite console | `1008` | `1008` |
| `gateway` | Rust/Axum public data-plane proxy | `2008` | `2008` |
| `management-api` | Rust/Axum control-plane API & migrations | `3008` | `3008` |
| `postgres` | PostgreSQL 17 (TLS required in prod) | `4008` | `5432` |
| `dragonfly` | Rate limiting, RPS/RPM & quota cache | `5008` | `6379` |
| `rabbitmq` | Async messaging broker | `6008` / `7008` | `5672` / `15672` |
| `clickhouse` | Analytics store | `8008` / `9008` | `8123` / `9000` |
| `usage-worker` | Rust async usage worker | internal | — |
| `document-reader` | Optional Poppler/OCR archive reader (`--profile archive`) | internal | — |

---

## 3. Authentication & Route Format

Applications call services through the gateway using their **application slug** (`<APPNAME>`) and **application Bearer password** (`<APP-PASSWORD>`):

```text
https://apiman.mapims.edu.in/<service>/<APPNAME>/api/<upstream-endpoint>
Authorization: Bearer <APP-PASSWORD>
```

Example (WATI template send):
```bash
curl -X POST "https://apiman.mapims.edu.in/wati/<APPNAME>/api/v1/sendTemplateMessage?whatsappNumber=91XXXXXXXXXX" \
  -H "Authorization: Bearer <APP-PASSWORD>" \
  -H "Content-Type: application/json" \
  -d '{
    "template_name": "example_template",
    "broadcast_name": "example_broadcast",
    "parameters": []
  }'
```

Example (Unified AI Chat Completions):
```bash
curl -X POST "https://apiman.mapims.edu.in/api/ai/v1/chat/completions" \
  -H "Authorization: Bearer <APP-PASSWORD>" \
  -H "Content-Type: application/json" \
  -d '{
    "provider": "groq",
    "model": "<MODEL_ID>",
    "messages": [{"role": "user", "content": "Hello"}]
  }'
```

---

## 4. Supported Services & Color Themes

Service colors intentionally **avoid green and red**, reserving green strictly for **Succeeded** and red strictly for **Failed**.

| Service | Slug | Gateway Prefix | Theme / Chart Color (Dark) |
|---|---|---|---|
| **WATI** (WhatsApp) | `wati` | `/wati/<APPNAME>/api/` | Sky Blue (`Sent`) / Amber Gold (`Webhook`) |
| **Google Gemini** | `gemini` | `/gemini/<APPNAME>/api/` | Indigo (`#818cf8`) |
| **Groq** | `groq` | `/groq/<APPNAME>/api/` | Violet (`#c084fc`) |
| **OpenRouter** | `openrouter` | `/openrouter/<APPNAME>/api/` | Fuchsia (`#e879f9`) |
| **Sarvam AI** | `sarvam` | `/sarvam/<APPNAME>/api/` | Tangerine Orange (`#fb923c`) |

Selecting a service in Analytics, Services, Applications, or Docs dynamically switches the entire dashboard theme (`html[data-service="<slug>"]`) and the floating AI assistant chat theme.

---

## 5. WATI WhatsApp, Pre-flight Media Check & Global Webhook

### Single Global Webhook
- **URL:** `https://apiman.mapims.edu.in/webhook` (one webhook shared across all applications; never create per-app webhooks on WATI).
- **Channel:** `WhatsApp` with all 32 WATI event types enabled.
- **Zero PII in webhook event storage:** phone numbers and message bodies are not stored in `wati_webhook_events`.
- **Correlation:** matches `localMessageId`, `wati_message_id`, and `whatsapp_message_id` back to `gateway_wati_messages` and `gateway_request_logs`.
- **Delivery statuses:** `queued` → `sent` → `delivered` → `read` → `replied`, or `failed` with redacted `failed_code` / `failed_detail`.

### Why `Webhook events` Is Larger Than the Message Count
- Status strip chips (`Sent`, `Delivered`, `Read`, `Replied`, `Failed`) count each **message once** by its *latest* status.
- `Webhook events` counts **every individual webhook POST** received from WATI. Because both v1 and `_v2` event types are subscribed (e.g., `templateMessageSent` + `templateMessageSent_v2`, `sentMessageDELIVERED` + `sentMessageDELIVERED_v2`, `sentMessageREAD` + `sentMessageREAD_v2`), one message can generate 6+ events.
- In current builds, outgoing webhook management calls (`wati_webhook`) are split from incoming webhook callbacks (`wati_events` / `Incoming events`).

### Pre-flight File/Media Validation
Before forwarding WATI sends that reference files (images, PDFs, videos), the gateway verifies the target URL is reachable online so broken URLs do not waste WATI API calls (`INVALID_FILE_URL`, `FILE_URL_NOT_FOUND`, `FILE_URL_FORBIDDEN`, `FILE_URL_INVALID_CONTENT`, `FILE_URL_UNAVAILABLE`).

---

## 6. Dashboard Screens

- **Overview (`Application traffic`):** Per-application multi-service sparklines, totals, success rate, and quick period toggles (`Today`, `Yesterday`, `7 days`, `30 days`). Click an application to drill into its analytics.
- **Applications:** Create/manage applications, Bearer passwords, service assignments, and per-service rate limits. Clicking any service row under **Services & Rate Limits** opens the `<App> · <Service>` workspace with an icon-only back arrow (`←`).
- **Services:** Browse connected providers and inspect/manage applications using each service.
- **Analytics:** Filter by `Today`, `Yesterday`, `7 days`, `Last month`, `Daily`, `Monthly`, `Yearly`, custom `From`/`To` datetime, Application, and Provider. When **WATI** is selected, **`SENT`** and **`WEBHOOK`** checkboxes appear (both checked ON by default) alongside the live delivery status strip and webhook events feed.
- **Docs:** Interactive API documentation for all services and WATI endpoints with `<APPNAME>` / `<APP-PASSWORD>` examples and per-service PDF downloads.
- **Audit:** Tenant-scoped management action history.

---

## 7. Built-in Assistant, Call Details & Exchange Capture

- **Floating transparent assistant:** Floats on the right side on desktop with no outer card box, top gradient opacity fade-out mask, dynamic theme sync, and a vertical right-side icon rail aligned directly above the Send button (`Close`, `Clear`, `Voice`, `Cloud AI/Local`, `Memory`, `Tips`, `Captions`, `Back`, `Explain`, `Steps`, `Pointer speed`).
- **Standalone top-right subtitles (`Captions`):** Fixed at top-right independently of the chatbox; continues working even when the chatbox is closed, with audio on or off.
- **Encrypted memory (`0016_assistant_memory.sql`):** Stores encrypted conversation turns scoped per user and organization in PostgreSQL. Supports recall questions like *"What did I ask this morning?"*.
- **Call detail popup:** Tabbed modal (`Overview`, `Request JSON`, `Response JSON`, `Metadata`) with KPI strip, pretty-printed JSON cards, visual token usage & timing breakdown, Copy & Download `.json` actions, and copyable trace IDs.
- **Optional request/reply capture:** Off by default (`APIMAN_CAPTURE_JSON=0`). Set `APIMAN_CAPTURE_JSON=1` in `/opt/apiman/.env` and recreate `gateway` to capture bounded JSON (32 KiB per side) for **future** calls only. Visible only to organization owners and admins.

---

## 8. Encrypted WATI Document Archive & Patient Search

- Disabled by default (`APIMAN_WATI_ARCHIVE_ORGS`, `APIMAN_WATI_FILE_HOSTS`, `APIMAN_WATI_RETENTION_DAYS=90`, `APIMAN_WATI_BACKFILL_DAYS=0`).
- Uses `--profile archive` (`document-reader` container with Poppler + English/Tamil OCR in memory, no database credentials).
- Inside the assistant, **Patient search** mode bypasses cloud AI, saved chat memory, and speech so private patient queries stay local to the authorized dashboard and database.

---

## 9. Deployment & Operations Rules (VPS)

- **Always** pass both Compose files on the VPS:
  ```bash
  docker compose -f docker-compose.yml -f docker-compose.prod.yml <command>
  ```
- **Never** run `docker compose down -v` (wipes PostgreSQL, RabbitMQ, and ClickHouse volumes).
- Running `docker compose up -d` **without** `-f docker-compose.prod.yml` disables PostgreSQL TLS, removes the CA cert mount (`/etc/apiman-pg-ssl/ca.crt`), starts the Vite dev server instead of `vite preview`, and causes `502 Bad Gateway` / `"Management API unavailable"`.

### Common Deploy Command
```bash
cd /opt/apiman && git pull --ff-only origin main && \
docker compose -f docker-compose.yml -f docker-compose.prod.yml up -d --build --force-recreate management-api gateway dashboard
```

---

## 10. Troubleshooting Playbook

| Symptom | Likely Cause | Fix |
|---|---|---|
| `Management API unavailable` + `502` on `/status/*` + `/@vite/client` on `/` | Stack started without `-f docker-compose.prod.yml` | Restart with `docker compose -f docker-compose.yml -f docker-compose.prod.yml up -d` |
| Call popup says *"no saved request or reply"* | `APIMAN_CAPTURE_JSON` is `0` or call predated capture | Set `APIMAN_CAPTURE_JSON=1` in `.env` and recreate `gateway` (applies to future calls only) |
| WATI returned HTTP 200 but user didn't get message | Async failure in WATI (e.g., 403/404 fetching media URL) | Check delivery status & `failed_detail` in Analytics → WATI webhook events |
| `Webhook events` count much larger than message count | All 32 event types (including v1 + `_v2` pairs) send multiple callbacks per message | Normal behavior; status strip counts unique messages by latest status |
| Dashboard changes not visible after `git push` | VPS hasn't pulled/rebuilt yet or browser cached old JS | Pull & recreate `dashboard` on VPS, then hard-refresh (`Ctrl+Shift+R`) |

---

## 11. Autonomous Operations Co-Pilot Contract (JARVIS Read-Only Mode)

`POST /api/v1/organizations/{organization_id}/assistant` runs a **strictly read-only multi-step PostgreSQL + Web + Custom Report loop** (`assistant_copilot.rs`, up to **5 tool rounds** and **5 calls per round**, strictly scoped to `organization_id`). ClickHouse is not queried in `apps/` yet; all live counts and logs come directly from PostgreSQL.

### 14 Read-Only Tools
1. `query_analytics_postgres` — Totals, avg latency, top apps/providers, top error codes, latest `wati_delivery` statuses, and incoming `wati_incoming_webhook_events` count. Supports both presets and exact local `from`/`to` custom windows.
2. `compare_entities` — Side-by-side comparison of 2+ applications, services, or `app_provider` pairs (totals, success rate, min/avg/max latency, WATI delivery).
3. `get_database_overview` — Live platform flow & status snapshot across PostgreSQL tables.
4. `search_database` — Parameterized read-only search across logs, webhooks, apps, connections, and audit actions.
5. `query_wati_webhooks` — Recent redacted `wati_webhook_events` (zero phones/message bodies).
6. `query_gateway_logs` — Recent redacted `gateway_request_logs` (HTTP/upstream status, `FILE_URL_*` / `error_code`, delivery outcome, trace `request_id`).
7. `list_apps_and_services` — Organization applications and assigned services/connection statuses.
8. `query_rate_limits_and_connections` — Configured provider connections (status & last test, zero secrets) and per-service rate limits.
9. `query_audit_logs` — Recent org-scoped audit log entries.
10. `run_safe_readonly_sql` — Improvisation escape hatch: `SELECT`-only PostgreSQL queries executed in a `READ ONLY` transaction with `3s` statement timeout, capped at 100 rows, restricted strictly to tenant-scoped `v_*` read-only CTE views (`v_gateway_logs`, `v_wati_webhooks`, `v_applications`, `v_connections`, `v_rate_limits`, `v_audit_logs`).
11. `fetch_external_url` — Fetches and extracts text from user-provided public `http(s)://` links with strict SSRF protection (blocks loopback/private/link-local/metadata IPs, DNS-pins public IPs, disables redirects, caps body at 256 KiB).
12. `web_search` — Safe public web search (uses `TAVILY_API_KEY` if configured on `management-api`, otherwise falls back to DuckDuckGo HTML snippets).
13. `list_connected_apps` — Lists external applications registered in `config/connected_apps.json` (currently **`ip-report`** at `https://ipreport.mapims.edu.in`, plus any future app added by config), their capabilities, sample questions, and boolean credential status.
14. `query_connected_app` — Read-only query to a connected application (`mode: "health"` for `/api/health`, or `mode: "assistant"` for aggregate/operational app data like `"today discharge count"`, `"yesterday discharge count by department"`, `"is WhatsApp sending working right now?"`). For **`ip-report`**, full multi-turn Ask AI (`chatId` + `messages` + `context`), **AOSTA HIS / EMR lab lookups (`lab_report_lookup`)**, `#1/#2` bundle PDF/Excel/CSV exports, and session-proxied **Open PDF / Download** links run directly under **`app:ip-report`** (with zero APIMAN cloud LLM exposure for patient data). See [`docs/CONNECTED_APPS_INTEGRATION.md`](CONNECTED_APPS_INTEGRATION.md) for onboarding future apps.

### Structured Output Contract & Safe UI Actions
```json
{
  "thought_summary": "Brief internal reasoning",
  "tool_calls": [{ "tool": "query_analytics_postgres", "args": { "period": "custom", "from": "2026-12-20T10:00", "to": "2026-12-20T17:00", "app": "ip-report", "provider": "wati" } }],
  "ui_actions": [
    { "type": "NAVIGATE", "route": "/analytics" },
    { "type": "SET_SERVICE_THEME", "service": "wati" },
    { "type": "SET_FILTERS", "period": "custom", "from": "2026-12-20T10:00", "to": "2026-12-20T17:00", "app": "ip-report", "provider": "wati", "sent": true, "webhook": true, "outcome": "all", "event_status": "", "section": "trend" },
    { "type": "SCROLL_TO", "target": "Recent gateway calls", "direction": "down" },
    { "type": "NAV_HISTORY", "steps_back": 1, "restore_label": "webhook" },
    { "type": "OPEN_CALL_MODAL", "trace_id": "<uuid-from-query_gateway_logs>", "tab": "overview" },
    { "type": "CLICK_ELEMENT", "label": "Templates" },
    { "type": "HIGHLIGHT_ELEMENT", "label": "Failures" },
    {
      "type": "GENERATE_REPORT",
      "format": "excel",
      "title": "App Comparison Report",
      "subtitle": "Today",
      "theme": { "primary": "#4f46e5", "accent": "#0ea5e9", "headerText": "#ffffff", "stripe": "#f1f5f9" },
      "summary": ["IP Report handled the majority of volume."],
      "columns": [
        { "key": "entity", "label": "Application", "type": "string" },
        { "key": "success_calls", "label": "Succeeded", "type": "number" },
        { "key": "failed_calls", "label": "Failed", "type": "number" },
        { "key": "avg_sf", "label": "Avg (S+F)", "formula": "AVG(success_calls, failed_calls)", "type": "number" },
        { "key": "success_pct", "label": "Success %", "formula": "PCT(success_calls, total_calls)", "type": "percent" }
      ],
      "rows": [],
      "include_totals_row": true
    }
  ],
  "focus_updates": { "app": "ip-report", "provider": "wati", "date_range": "2026-12-20T10:00 to 2026-12-20T17:00" },
  "reply": "Warm, direct, human-like answer grounded in live tool data.",
  "captions_summary": "<=180-char plain-text summary for top-right Captions/Voice."
}
```
- **Explicit knowledge source tagging (`knowledge_sources`):** Every tool result and response is tagged with its owning source — **`apiman`** (APIMAN gateway traffic, WATI status for `ip-report`/`op-report` or any other app, AI providers, errors, webhooks, rate limits, audit logs), **`app:<slug>`** (connected application internal data such as `app:ip-report` discharge counts/AOSTA HIS/PDFs or `app:op-report` OP lab orders, pending approvals `A/B ready`, token numbers, visit types, and OP Lab PDFs), or **`web`** (external URL/search results). The dashboard renders color-coded source badges (`APIMAN`, `<slug> app`, `Web`) right on each response trace.
- **`op-report` application training (`app:op-report`, sourced from `investigation-chart` branch `op-report`):**
  - Portal: `https://opreport.mapims.edu.in` (cookie auth `inv_session` via `OPREPORT_AI_USER` / `OPREPORT_AI_PASS`, read-only `ai: ask`, all WhatsApp send/share blocks stripped).
  - Domain: Outpatient (OP) laboratory orders & reports tracked by **UHID** (no IP numbers, no discharge summaries). Tracks `RESULT APPROVED` vs `Pending · A/B ready`, token numbers, visit types, ordering department, consulting doctor, `General`/`Corporate` cards, Lab Finder cross-patient queries, `lab_report_lookup`, WhatsApp Monitor, and exports (`/api/op-reports/export`, `/api/admin/whatsapp/export`, `/api/assistant/export/...`).
  - Public PDF streaming: `GET /api/reports?uhid=<UHID>` and `GET /api/reports/download?type=lab&uhid=<UHID>&date=<YYYY-MM-DD>` (proxied safely inside APIMAN).
- **Local mode time-range & UI control:** Even when **Local only mode** (Shield) is active, the assistant parses exact natural time ranges (`"yesterday morning 10am to 5pm"`, `"last 3 hours"`, `"Dec 20 9:30am to 1:15pm"`), explicit `SENT`/`WEBHOOK` toggles, `scroll to <element>` / `scroll up/down/top/bottom`, and safe `click` / `highlight <label>` commands.

### Custom Report Formats & Safe Formula Engine
- Supported exports (rendered interactively inside chat with 1-click download buttons): **Excel (`.xls` HTML with full inline colors/borders/stripes)**, **PDF (`jspdf` styled banner/summary/table)**, **CSV (RFC-4180 + formula-injection neutralization)**, and **JSON**.
- Dynamic computed columns use a safe recursive-descent evaluator (`frontend/dashboard/src/customReport.ts` — zero `eval()` / `new Function()`): `+`, `-`, `*`, `/`, `( )`, column keys, and `AVG(...)`, `SUM(...)`, `MIN(...)`, `MAX(...)`, `DIFF(a,b)`, `PCT(part,total)`, `ROUND(x,n)`. Division by zero returns `—`.
- **Safe click allowlist/blocklist:** `CLICK_ELEMENT` and `HIGHLIGHT_ELEMENT` block destructive labels (`delete`, `remove`, `revoke`, `sign out`, `logout`, `save password`, `change password`, `create application`, `update`, `rotate`, `trash`, `issue key`, `issue assistant`, `disable`, `clear conversation`) on both backend and frontend.
- **Hard privacy gate:** Patient record queries (`patient`, `uhid`, `pcv`, `haemoglobin`, `hba1c`, `bilirubin`, `IP\d{4,}`) are blocked from cloud LLMs on the backend and immediately emit `OPEN_PATIENT_SEARCH`.
- **Read-only guarantee:** Destructive/write database or Management API actions are never exposed as Co-Pilot tools.

---

## 12. Sample Q&A Training Pairs

**Q: Why did my WATI message show HTTP 200 success in APIMAN, but the recipient never received it?**  
A: HTTP 200 means WATI accepted and queued the send request. Actual delivery happens asynchronously and can still fail (for example, if WATI got a 403/404 while downloading a media attachment). Check the delivery badge and webhook event detail in **Analytics → WATI** to see the exact outcome.

**Q: Why is `APIMAN_CAPTURE_JSON=1` showing "no saved request or reply" on an older call?**  
A: Capture only records new calls made *after* `APIMAN_CAPTURE_JSON=1` is enabled and the `gateway` container is recreated. Earlier calls cannot be reconstructed.

**Q: Should I create a separate WATI webhook for each application?**  
A: No. APIMAN uses one global WATI webhook at `https://apiman.mapims.edu.in/webhook` for all applications and correlates delivery events back to each sending application automatically.

**Q: How do I safely restart the production stack without losing data?**  
A: Always use `docker compose -f docker-compose.yml -f docker-compose.prod.yml up -d` and never run `docker compose down -v`.
