# APIMAN

**Unified API Management, Gateway & Intelligence Platform**

APIMAN aims to let applications call providers with organization-issued keys while keeping upstream credentials on the server. **Development only.** The management API now includes operator bootstrap, Argon2id password authentication, opaque session cookies, CSRF protection, server-side RBAC, organization/member management, application/environment management, one-time scoped API key issuance/rotation/revocation, route/model access policies, rate/quota/budget usage policies, tenant-scoped audit views, and a six-provider envelope-encrypted credential vault with rotation, connection testing and application assignment; the gateway now implements authenticated transparent proxying (`/api/{provider}/{path}`) and unified chat completions (`POST /api/ai/v1/chat/completions`) across OpenRouter, Sarvam AI, Google Gemini, OpenAI, and OpenAI-Compatible providers with SSRF checks, protected header injection, streaming SSE normalization, token usage extraction, route/model access enforcement, distributed DragonflyDB RPS/RPM and daily/monthly quotas, transactional PostgreSQL monthly spend reservations/reconciliation, bounded timeouts and concurrency limits. Management startup applies PostgreSQL migrations. Async RabbitMQ/ClickHouse metering remains pending.

See the [Phase 0 audit and roadmap](docs/phase-0-audit.md) and [local verification steps](docs/development/local-setup.md).

## WhatsApp applications

Open **WATI Apps** to create an application, browse APIs, set per-app operation limits, submit and select templates, and inspect individual calls. See [WATI setup, integration and upgrade steps](docs/api/wati.md). Updating an existing checkout requires rebuilding management and gateway together.

See [assistant setup, optional call capture and report exports](docs/assistant.md).

Under **Overview → Application traffic**, select an application to compare gateway calls across providers. **Analytics** covers the whole organization. **WATI Apps → Analytics** lets you [compare API operations and inspect specific periods](docs/api/wati.md#call-analytics).

## Technology stack

- **Backend:** Rust, Axum, Tokio, Tower and SQLx for PostgreSQL. Reqwest integration is planned.
- **Frontend:** React, TypeScript, Vite
- **Data:** PostgreSQL (transactional), DragonflyDB (in-memory), ClickHouse (analytics)
- **Messaging:** RabbitMQ
- **Deployment:** Docker Compose
- **Observability:** OpenTelemetry and SigNoz (integration milestone)

## Repository layout

- `apps/gateway`: public data-plane gateway
- `apps/management-api`: control-plane API for dashboard operations
- `apps/usage-worker`: asynchronous usage/metering worker
- `crates/shared`: shared Rust runtime configuration
- `frontend/dashboard`: React TypeScript management dashboard
- `docs/architecture-and-phase-1.md`: architecture and Phase 1 specification

## Docker ports

| Service | Host port | Container port |
|---|---:|---:|
| Frontend dashboard | 1008 | 1008 |
| Public API gateway | 2008 | 2008 |
| Management backend API | 3008 | 3008 |
| PostgreSQL | 4008 | 5432 |
| DragonflyDB | 5008 | 6379 |
| RabbitMQ | 6008 | 5672 |
| RabbitMQ management UI | 7008 | 15672 |
| ClickHouse HTTP | 8008 | 8123 |
| ClickHouse native | 9008 | 9000 |

## Run locally with Docker

Use Docker Engine and the Docker Compose plugin on an isolated development host. Compose publishes all listed ports on the host interfaces. Keep this stack off untrusted networks.

1. Clone the repository and enter the project directory.
2. Create your local environment file:
   ```bash
   test -f .env || cp .env.example .env
   ```
3. Review `.env` and the shell environment before starting. **Management startup writes to `DATABASE_URL`.** A shell variable overrides the Compose `.env` value. Use a dedicated development database. For schemas created by hand, follow the [adoption procedure](docs/database/schema.md#existing-manual-installations) first. The PostgreSQL and RabbitMQ containers set development passwords directly in `docker-compose.yml`. Editing client URLs alone does not rotate server passwords. Keep real provider secrets out of this stack.
4. Start all services:
   ```bash
   docker compose up --build -d --wait
   ```
5. Check service status and logs:
   ```bash
   docker compose ps
   docker compose logs -f gateway management-api dashboard
   ```

Open these local endpoints:

- Dashboard: http://localhost:1008
- Gateway health: http://localhost:2008/health/ready
- Management API health: http://localhost:3008/health/ready
- RabbitMQ management: http://localhost:7008

Stop the stack with `docker compose down`. Persistent database data remains in Docker volumes.

## Run Rust services directly

Start a development PostgreSQL instance with `docker compose up -d --wait postgres`. Configure `DATABASE_URL` in the management process environment for the database you want to migrate. Use `127.0.0.1:4008` (and `127.0.0.1:5008` for DragonflyDB) for the local Compose instance. The `postgres` hostname in the example file works inside Compose. See [local setup](docs/development/local-setup.md#configuration). Run each binary in its own terminal.

```bash
GATEWAY_PORT=2008 cargo run --locked -p apiman-gateway
MANAGEMENT_PORT=3008 cargo run --locked -p apiman-management-api
cargo run --locked -p apiman-usage-worker
```

## Current implementation status

The current foundation includes the following components.

- Rust workspace with separate gateway, management API and usage-worker packages.
- Axum health endpoints and tracing. Management readiness checks PostgreSQL and the latest migration; gateway readiness checks PostgreSQL schema version 9+ and DragonflyDB connectivity without running migrations.
- Locked Rust and dashboard dependency graphs with CI checks.
- [PostgreSQL migrations](docs/database/schema.md) with isolated tests for route/connection ownership and identity constraints. Run `database/tests/run.sh` to verify them. The management API embeds and applies them automatically.
- Operator-only `bootstrap-admin` CLI, Argon2id password hashing, SHA-256 hashed PostgreSQL sessions, `HttpOnly` cookie + HMAC CSRF protection, per-email/IP login throttling, transactional audit logging and separate platform/organization RBAC.
- Organization, membership, application, environment, and scoped API key lifecycle APIs (`apm_*` keys stored as keyed HMAC-SHA256 digests with one-time display, rotation and immediate revocation) plus tenant-scoped audit logs.
- Six-provider catalog (`wati`, `openrouter`, `sarvam`, `gemini`, `openai`, `openai-compatible`), AES-256-GCM envelope-encrypted multi-connection vault (`APIMAN_MASTER_KEY`), credential rotation, SSRF-guarded connection testing, and same-organization application connection assignments.
- Authenticated gateway transparent proxy (`GET`/`POST`/`PUT`/`PATCH`/`DELETE`/`HEAD`/`OPTIONS /api/{provider}/{path}`) and unified chat completions (`POST /api/ai/v1/chat/completions`) for OpenRouter, Sarvam AI, Gemini, OpenAI and OpenAI-Compatible with `Bearer`/`X-API-Key` validation, scope checks, tenant/connection isolation (`X-APIMAN-Connection-ID`), route/model access policy enforcement (`ROUTE_DENIED`/`MODEL_DENIED`), atomic DragonflyDB RPS/RPM/daily/monthly rate limits & quotas (`RATE_LIMITED`/`QUOTA_EXCEEDED`, fail-closed on cache outage), transactional PostgreSQL monthly budget reservations and token reconciliation (`SPEND_LIMIT_EXCEEDED`), trusted URL joining, DNS SSRF pinning, non-redirecting forwarding, safe header allowlists, SSE delta/done normalization, token usage extraction, bounded timeouts and global/per-org concurrency permits.
- React + TypeScript management console with accessible sign-in/sign-out, current-user/role/organization display, live service health dashboard, Applications & Keys, Providers, Members and Audit views.
- Docker Compose infrastructure for PostgreSQL, DragonflyDB, RabbitMQ and ClickHouse.

Async usage ingestion and production observability remain planned.

## API architecture

See the [management OpenAPI contract](docs/api/openapi.yaml) for the public health endpoints. After startup, management liveness remains independent of PostgreSQL. Readiness returns 503 when the database probe cannot verify the latest migration.

Both HTTP services return `X-Request-ID` and `X-Correlation-ID`. Expand a check and copy either ID to find matching JSON events in the service logs. See [request identity and logging](docs/architecture/decision-records/0003-request-identity.md).

The [architecture specification](docs/architecture-and-phase-1.md) describes the planned transparent proxy and unified AI API.

## Security

Never commit real provider credentials, APIMAN master keys, production database passwords or API keys. The values in the local Compose file are development-only placeholders. Production secrets must be injected through a secret manager or deployment environment.

See [live dashboard sync](docs/live-sync.md) for the WebSocket proxy and deployment steps.
