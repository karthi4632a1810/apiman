# APIMAN

**Unified API Management, Gateway & Intelligence Platform**

APIMAN is a centralized API access layer for external providers such as WATI, OpenRouter, Sarvam AI, Gemini, and custom REST APIs. Applications call APIMAN instead of holding vendor credentials directly. APIMAN authenticates each application, enforces policies, forwards requests through provider adapters, and records usage.

## Product model

APIMAN supports **both API styles**:

1. **Transparent provider proxy** — preserve a provider's URL structure, request format, response format, and streaming behavior while routing through APIMAN.
2. **Unified API** — expose a stable APIMAN contract across compatible providers, initially focused on AI chat and model operations.

Both styles use the same application identity, APIMAN API keys, provider credential vault, policy engine, metering pipeline, and analytics.

## Example endpoints

### Transparent provider proxy

```http
POST https://apiman.mapims.edu.in/api/wati/{provider-path}
Authorization: Bearer <APIMAN_APPLICATION_KEY>
Content-Type: application/json
```

```http
POST https://apiman.mapims.edu.in/api/openrouter/api/v1/chat/completions
Authorization: Bearer <APIMAN_APPLICATION_KEY>
Content-Type: application/json
```

The provider-specific adapter maps the incoming path and forwards the request to the configured upstream base URL. Provider credentials are injected server-side and are never returned to client applications.

### Unified API

```http
POST https://apiman.mapims.edu.in/api/ai/v1/chat/completions
Authorization: Bearer <APIMAN_APPLICATION_KEY>
Content-Type: application/json
```

Example request:

```json
{
  "provider": "openrouter",
  "model": "provider/model-name",
  "messages": [
    { "role": "user", "content": "Hello" }
  ],
  "stream": false
}
```

The unified endpoint normalizes supported request fields and maps them to the selected provider adapter. Provider-specific capabilities remain available through the transparent proxy. Unsupported features must return an explicit compatibility error, not be silently discarded.

## Core capabilities

- Provider connections and encrypted credential management
- Application registration and scoped APIMAN API keys
- Transparent provider proxy and unified API routing
- Per-application, per-provider, per-model, and per-route access policies
- Rate limits, daily/monthly quotas, and spending caps
- Request metering, token usage, provider cost estimates, and analytics
- Streaming proxy support where the upstream provider supports it
- Audit logs, health checks, and operational monitoring

## Architecture

APIMAN is separated into:

- **Control plane:** dashboard and management API for providers, credentials, applications, keys, routes, policies, and pricing.
- **Data plane:** gateway that authenticates APIMAN keys, authorizes access, applies limits, routes requests, and proxies upstream traffic.
- **Metering pipeline:** asynchronous events and aggregates for usage, tokens, latency, status, and estimated costs.

See [Architecture and Phase 1 specification](docs/architecture-and-phase-1.md) for routing rules, adapter contracts, database design, security requirements, and implementation milestones.

## Proposed technology stack

| Layer | Technology |
|---|---|
| Frontend | React + Vite |
| Management API and initial gateway | Node.js + Fastify |
| Primary database | PostgreSQL |
| Distributed counters and cache | Redis |
| Async event transport | RabbitMQ |
| Analytics store | ClickHouse |
| API contracts | OpenAPI |
| Telemetry | OpenTelemetry + SigNoz |
| Deployment | Docker Compose initially; containerized production deployment |

The gateway runtime is an initial implementation choice. Performance testing will determine whether high-throughput data-plane components should later move to a separate runtime.

## Security principles

- Never expose upstream provider keys to client applications.
- Encrypt provider credentials at rest using a managed key or envelope-encryption design.
- Store only hashes of APIMAN application keys; show the plaintext key once at creation.
- Enforce application, provider, model, route, and environment scopes server-side.
- Apply tenant isolation to every management and usage query.
- Do not log authorization headers, secrets, or sensitive request/response bodies.
- Make credential rotation, key revocation, policy changes, and administrative actions auditable.
- Treat quotas and spending limits as server-side enforcement, not dashboard-only warnings.

## Project status

**Current stage:** Product specification and Phase 1 planning. The README and architecture document describe intended behavior; they do not imply that gateway or provider integrations have already been implemented.

## License

No license has been selected. Until one is added, all rights are reserved.
