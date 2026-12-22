# Connected Applications Integration Guide (JARVIS Co-Pilot)

APIMAN's AI Co-Pilot can read live data from **external MAPIMS applications** through a single, strictly **read-only**, config-driven registry:

- Registry file: [`config/connected_apps.json`](../config/connected_apps.json)
- Mounted in production at: `/etc/apiman/config/connected_apps.json` (read-only)
- Hot-reloaded automatically by file modification time (`mtime`) — no Rust rebuild required when adding new apps!

---

## Currently Connected: `ip-report`

- **Domain:** `https://ipreport.mapims.edu.in`
- **Specs:**
  - `Apllication/ip_report/ASK_AI_API.md`
  - `Apllication/ip_report/Patient_Reports_API_Specification.pdf`
- **Endpoints wired:**
  1. `GET /api/health` — Public health check (works immediately, zero credentials).
  2. `POST /api/assistant` — Full multi-turn read-only Ask AI proxy (`messages` up to 16 turns, `chatId`, `context`) using cached `inv_session` cookie with **`apiman_ai`** (`ai: ask`, `reports: read`, `labFinder: read`, `search: read`, `monitor: read`, `whatsappButton: false`). Supports **every read-only tool** from `investigation-chart`, including **AOSTA HIS / EMR lab lookups (`lab_report_lookup` for OP & IP PDFs)**, discharge reports/counts, patient search/details/journey/compare, Lab Finder cross-patient queries, WhatsApp monitor, portal manual/help, and `#1/#2` bundle exports (`export_results`).
  3. `GET /api/reports` & `GET /api/reports/download` — Public Lab PDF / Discharge Summary PDF / ZIP lookup by UHID or IP Number (direct `https://ipreport.mapims.edu.in` links).
  4. `GET /api/v1/organizations/{org}/connected-apps/ip-report/file?path=...` — Authenticated same-origin streaming proxy (allowlisted prefixes only, zero traversal, 15 MiB cap) attaching `inv_session` server-side so **Open PDF**, **Download PDF**, **Excel**, and **CSV** files from `/api/assistant/lookup/...`, `/api/assistant/export/...`, `/api/discharges/export`, `/api/admin/whatsapp/export`, and `/api/reports/:date/:ip/(pdf|summary-pdf)` open and download directly from APIMAN!
- All responses carry `knowledge_domain: "connected_application"`, `knowledge_source: "app:ip-report"`, and the blue **`ip-report app`** badge.

### Privacy, Source Tagging & Safety Guardrails
- **Explicit Knowledge Ownership (`knowledge_sources`):**
  - `app:ip-report` (or any future `app:<slug>`) — internal application knowledge returned by `query_connected_app` or `/reports` (e.g., discharge counts, department breakdowns, portal health, Lab/Discharge Summary PDFs). Rendered with a blue **`<slug> app`** badge in chat.
  - `apiman` — APIMAN platform knowledge (gateway traffic, today's WATI status for `ip-report` or any other app, Gemini/Groq/OpenRouter/Sarvam calls, HTTP 200/429/502, webhooks, rate limits, audit logs). Rendered with an indigo **`APIMAN`** badge in chat.
  - `web` — external web knowledge (`fetch_external_url` / `web_search`). Rendered with an orange **`Web`** badge in chat.
  - Combined questions (e.g., discharge count vs. WATI sends) display **both** badges and keep each figure explicitly attributed.
- **Cloud AI mode:** `query_connected_app` blocks patient identifiers (`patient`, `uhid`, `pcv`, `haemoglobin`, `hba1c`, `bilirubin`, `IP\d{4,}`) before calling any upstream app, strips individual patient rows (`rows`, `patient`, `patients`, `mobile`, `phone`, `abha`, `address`, `ipNo`, `uhid`, `bedNo`, etc.) from returned `blocks`, and removes all WhatsApp action/send blocks (`offerWhatsappShare`, `offerLookupWhatsapp`, `sendTestWhatsapp`, `offerDownload`).
- **Private local Patient Search:** Searches by `IP` number or `UHID` directly call `POST /api/v1/organizations/{org}/connected-apps/ip-report/reports` (owner/admin + CSRF required), verifying download URLs stay strictly on `https://ipreport.mapims.edu.in`.
- **SSRF protection:** All outbound calls use DNS-pinned public-IP validation with zero redirects and a 256 KiB response cap.

---

## How to Add Any Future Application (Zero Code Rewrite)

1. Drop the new app's API docs in `Apllication/<app_slug>/`.
2. Add a new object to `"apps"` in `config/connected_apps.json`:
   ```json
   {
     "slug": "op-report",
     "name": "OP Report Portal",
     "base_url": "https://opreport.mapims.edu.in",
     "timezone": "Asia/Kolkata",
     "description": "What business data and endpoints this app provides.",
     "auth": {
       "type": "cookie_login",
       "login_path": "/api/login",
       "cookie_name": "session",
       "username_env": "OPREPORT_AI_USER",
       "password_env": "OPREPORT_AI_PASS"
     },
     "endpoints": {
       "health": { "method": "GET", "path": "/api/health", "public": true },
       "assistant": { "method": "POST", "path": "/api/assistant", "public": false, "read_only": true }
     },
     "capabilities": ["health_check", "aggregate_queries"],
     "blocked_block_types": [],
     "privacy": {
       "strip_patient_rows_for_cloud_llm": true,
       "patient_lookup_local_only": true
     },
     "sample_questions": ["today OP count"]
   }
   ```
   Supported `auth.type` values: `"cookie_login"`, `"bearer"` (set `token_env`), or omit `auth` for public APIs.
3. Add only the credential **values** to `/opt/apiman/.env` on the VPS (never commit passwords to Git) and add the env var pass-through lines under `management-api.environment` in `docker-compose.yml`, then recreate `management-api`:
   ```bash
   docker compose -f docker-compose.yml -f docker-compose.prod.yml up -d --force-recreate management-api
   ```
4. JARVIS immediately discovers the new app via `list_connected_apps` and can query it with `query_connected_app`!

## Currently Connected Applications
- **`ip-report`** (`https://ipreport.mapims.edu.in`) — Inpatient Diagnostics Summary Portal (`IPREPORT_AI_USER` / `IPREPORT_AI_PASS`, `discharge_report`, `lab_report_lookup`, `/api/discharges/export`, Lab + Discharge Summary PDFs).
- **`op-report`** (`https://opreport.mapims.edu.in`, trained from `investigation-chart` branch `op-report`) — Outpatient (OP) Lab Reports Portal (`OPREPORT_AI_USER` / `OPREPORT_AI_PASS`, `op_report`, `list_op_patients`, `lab_report_lookup`, `/api/op-reports/export`, OP Lab PDFs by `uhid` only; no IP numbers or discharge summaries). Public `/api/health` and `/api/reports?uhid=...` work immediately; add a least-privilege read-only user (`OPREPORT_AI_USER` / `OPREPORT_AI_PASS`) to `/opt/apiman/.env` and recreate `management-api` to enable authenticated `@op-report` Ask AI queries.
