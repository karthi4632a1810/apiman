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

## Run locally
Requirements: Docker Compose, Rust 1.85+, Node.js 22+ and npm.

1. Copy `.env.example` to `.env`.
2. Change local passwords/secrets if needed.
3. Start the stack:

```bash
cp .env.example .env
docker compose up --build
```

Dashboard: http://localhost:5173  
Gateway health: http://localhost:8080/health/ready  
Management API health: http://localhost:8081/health/ready  
RabbitMQ management: http://localhost:15672

Run Rust services locally:

```bash
cargo run -p apiman-gateway
cargo run -p apiman-management-api
cargo run -p apiman-usage-worker
```

## Current implementation status
Phase 1 foundation scaffold:
- Rust workspace with separate gateway, management API and usage worker packages.
- Axum health endpoints and tracing.
- React + TypeScript dashboard shell.
- Local Docker Compose infrastructure for PostgreSQL, DragonflyDB, RabbitMQ and ClickHouse.

Not implemented yet: provider proxying, API-key authentication, credential encryption, database migrations, policy enforcement, rate limiting, usage ingestion, and production observability. These are subsequent implementation milestones.

## API architecture
APIMAN supports both provider-transparent proxy routes and a unified AI API. See [the architecture and Phase 1 specification](docs/architecture-and-phase-1.md).

## Security
Never commit real provider credentials, APIMAN master keys, production database passwords or API keys. The values in the local Compose file are development-only placeholders. Production secrets must be injected through a secret manager or deployment environment.
