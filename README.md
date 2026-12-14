# APIMAN

**Unified API Management, Gateway & Intelligence Platform**

APIMAN centralizes upstream provider credentials and exposes governed APIs to internal and external applications. Applications authenticate with APIMAN-issued keys; provider secrets remain on the server.

## Technology stack

- **Backend:** Rust, Axum, Tokio, Tower, Reqwest, SQLx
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

Requirements: Docker Engine and Docker Compose plugin.

1. Clone the repository and enter the project directory.
2. Create your local environment file:
   ```bash
   cp .env.example .env
   ```
3. Replace the development-only passwords and master-key placeholder in `.env`.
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

Stop the stack with `docker compose down`. Persistent database data remains in Docker volumes. To remove the volumes too, use `docker compose down -v` (this permanently deletes local database data).

## Run Rust services directly

For development outside Docker:

```bash
GATEWAY_PORT=2008 cargo run -p apiman-gateway
MANAGEMENT_PORT=3008 cargo run -p apiman-management-api
cargo run -p apiman-usage-worker
```

## Current implementation status

Phase 1 foundation scaffold:

- Rust workspace with separate gateway, management API and usage-worker packages.
- Axum health endpoints and tracing.
- React + TypeScript dashboard shell.
- Docker Compose infrastructure for PostgreSQL, DragonflyDB, RabbitMQ and ClickHouse.

Not implemented yet: provider proxying, API-key authentication, credential encryption, database migration execution, policy enforcement, rate limiting, usage ingestion, and production observability. These remain follow-on implementation milestones.

## API architecture

APIMAN supports both provider-transparent proxy routes and a unified AI API. See [the architecture and Phase 1 specification](docs/architecture-and-phase-1.md).

## Security

Never commit real provider credentials, APIMAN master keys, production database passwords or API keys. The values in the local Compose file are development-only placeholders. Production secrets must be injected through a secret manager or deployment environment.
