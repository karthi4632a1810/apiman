# APIMAN

**Unified API Management, Gateway & Intelligence Platform**

APIMAN aims to let applications call providers with organization-issued keys while keeping upstream credentials on the server. **Development only.** The services expose health checks. The dashboard shows static examples. No requests are proxied or metered yet.

See the [Phase 0 audit and roadmap](docs/phase-0-audit.md) and [local verification steps](docs/development/local-setup.md).

## Technology stack

- **Backend:** Rust, Axum, Tokio, Tower. Reqwest and SQLx integration is planned.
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
| PostgreSQL | 5432 | 5432 |
| DragonflyDB | 6379 | 6379 |
| RabbitMQ | 5672 | 5672 |
| RabbitMQ management UI | 15672 | 15672 |
| ClickHouse HTTP | 8123 | 8123 |
| ClickHouse native | 9000 | 9000 |

## Run locally with Docker

Use Docker Engine and the Docker Compose plugin on an isolated development host. Compose publishes all listed ports on the host interfaces. Keep this stack off untrusted networks.

1. Clone the repository and enter the project directory.
2. Create your local environment file:
   ```bash
   test -f .env || cp .env.example .env
   ```
3. Review `.env` before starting. The PostgreSQL and RabbitMQ containers set development passwords directly in `docker-compose.yml`. Editing client URLs alone does not rotate server passwords. Keep real provider secrets out of this stack.
4. Start all services:
   ```bash
   docker compose up --build -d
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
- RabbitMQ management: http://localhost:15672

Stop the stack with `docker compose down`. Persistent database data remains in Docker volumes.

## Run Rust services directly

For development outside Docker:

```bash
GATEWAY_PORT=2008 cargo run --locked -p apiman-gateway
MANAGEMENT_PORT=3008 cargo run --locked -p apiman-management-api
cargo run --locked -p apiman-usage-worker
```

## Current implementation status

The current foundation includes the following components.

- Rust workspace with separate gateway, management API and usage-worker packages.
- Axum health endpoints and tracing. Readiness checks the process only.
- Locked Rust and dashboard dependency graphs with CI checks.
- [PostgreSQL migrations](docs/database/schema.md) with isolated tests for route and connection ownership. Run `database/tests/run.sh` to verify them. Compose does not apply migrations automatically.
- React + TypeScript dashboard shell.
- Docker Compose infrastructure for PostgreSQL, DragonflyDB, RabbitMQ and ClickHouse.

Provider proxying, API-key authentication, credential encryption, automated migrations, policy enforcement, rate limiting, usage ingestion and production observability remain planned.

## API architecture

The [architecture specification](docs/architecture-and-phase-1.md) describes the planned transparent proxy and unified AI API.

## Security

Never commit real provider credentials, APIMAN master keys, production database passwords or API keys. The values in the local Compose file are development-only placeholders. Production secrets must be injected through a secret manager or deployment environment.
