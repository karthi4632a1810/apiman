# APIMAN Architecture and Phase 1 Specification

**Decision:** APIMAN will support both transparent provider proxy APIs and unified APIs. Both modes share the same gateway security, provider connections, application keys, policy evaluation, metering, and analytics infrastructure.

**Status:** Architecture and implementation specification. This document is not evidence that the described components have been implemented.

See the [Phase 0 audit](phase-0-audit.md) for verified behavior and the current delivery order. Section 7 describes the original, broader Phase 1 scope. Its milestones span several phases in the current roadmap. The TypeScript adapter examples illustrate the contract. The backend implementation language is Rust.

The management service now owns SQLx startup migrations and checks PostgreSQL on readiness. See [ADR 0002](architecture/decision-records/0002-management-migrations.md) and the [current HTTP contract](api/openapi.yaml). Section 3.3 lists proposed administrative routes.

## 1. Product requirements

APIMAN is a centralized API access and governance layer. Client applications must not store WATI, OpenRouter, Sarvam, Gemini, or other upstream provider credentials. They receive APIMAN application keys with explicit scopes and limits.

Primary outcomes:

- One managed provider credential per configured provider connection.
- Separate APIMAN credentials for each consuming application/environment.
- Control of which application can call which provider, model, and endpoint.
- Request-rate limits, quotas, and optional spend limits.
- Usage visibility by application, provider, model, route, and time period.
- Compatibility with native provider APIs plus an optional normalized API contract.

### Non-goals for Phase 1

- Full billing invoicing and payment collection.
- Every endpoint of every provider.
- Automatic provider failover for all API types.
- A public marketplace or self-service external tenant signup.
- Claiming exact provider charges where provider pricing/usage data is unavailable.

## 2. Product architecture

### 2.1 Logical components

```text
Client Applications
  |  APIMAN key
  v
APIMAN Data Plane / Gateway
  |-- Request ID and safe metadata capture
  |-- APIMAN key authentication
  |-- Application and scope authorization
  |-- Rate limit / quota / spend checks
  |-- Route resolver
  |      |-- Transparent proxy route
  |      |-- Unified API route
  |-- Provider adapter
  |-- Upstream credential injection
  |-- Response / stream forwarding
  +-- Usage event publisher
          |
          v
     RabbitMQ (or durable event transport)
          |
          v
     Usage consumer ---> PostgreSQL aggregates / ClickHouse

APIMAN Control Plane
  |-- Applications and environments
  |-- Provider catalog and connections
  |-- Credential vault and rotation
  |-- API keys and scopes
  |-- Route and model access policies
  |-- Quotas, rate limits, budgets
  +-- Pricing configuration
          |
          +---- PostgreSQL
          +---- DragonflyDB (distributed counters/cache)
```

### 2.2 Control plane vs data plane

**Control plane** owns configuration and administration. It creates provider connections, stores encrypted upstream credentials, registers applications, issues/revokes APIMAN keys, defines access policies, and publishes versioned gateway configuration.

**Data plane** handles runtime requests. It must not trust client-supplied provider identity or credential fields. It authenticates the APIMAN key, resolves its application and scopes, evaluates policy, selects the adapter, injects the server-side provider credential, forwards the request, and emits a usage event.

The initial deployment runs these as separate Rust/Axum services and containers in one Docker Compose environment. Keep their crates and interfaces separate so they can scale independently.

### 2.3 Request lifecycle

1. Receive request and assign/propagate a request ID.
2. Authenticate APIMAN key using a one-way hash lookup strategy.
3. Resolve application, environment, key status, expiry, and scopes.
4. Resolve requested provider/route from server-side route configuration.
5. Authorize provider, endpoint, model, and HTTP method.
6. Atomically enforce rate and quota policies using DragonflyDB.
7. Resolve active provider connection and decrypt its credential only inside the trusted gateway/adapter boundary.
8. Apply provider-specific authentication and forward to upstream.
9. Forward status, safe headers, body, and streaming chunks to the client.
10. Emit usage metadata asynchronously; never let analytics failure leak secrets or corrupt the upstream response.
11. Return provider-compatible response in transparent mode or normalized response in unified mode.

For quota/spend enforcement, reserve a conservative amount before dispatch when the final usage is unknown, then reconcile against actual usage returned by the provider. Define behavior for timeouts and unknown outcomes. Do not promise hard spend caps unless reservations and reconciliation are atomic and safe under concurrency.

## 3. API routing specification

Base domain: `https://apiman.mapims.edu.in`

All routes require an APIMAN application key unless explicitly marked as a public health endpoint. Use TLS only.

### 3.1 Transparent provider proxy

Pattern:

```http
/{gateway-prefix}/{provider}/{provider-path}
```

Examples:

```http
POST /api/wati/sendTemplateMessage
POST /api/openrouter/api/v1/chat/completions
POST /api/sarvam/<provider-path>
POST /api/gemini/<provider-path>
```

Rules:

- The first path segment after `/api` identifies a registered provider slug.
- The remainder of the path is matched against that provider's configured upstream base URL and allowed path/method policy.
- The gateway must not accept an arbitrary upstream URL from the caller. This prevents SSRF.
- Query parameters may be forwarded according to provider route policy.
- Strip inbound authorization and provider-secret headers before constructing upstream authentication.
- Inject the configured upstream credential using the provider adapter's auth strategy.
- Forward only allowlisted request/response headers. Remove hop-by-hop headers and rewrite host/connection headers as required.
- Preserve provider request and response payloads as much as possible. Avoid wrapping or renaming response fields in transparent mode.
- Support streaming and binary payloads where the provider adapter explicitly declares support.
- Provider-specific errors should remain recognizable; APIMAN authentication/policy errors use APIMAN's own error envelope.

APIMAN error example:

```json
{
  "error": {
    "code": "QUOTA_EXCEEDED",
    "message": "The application quota has been exceeded.",
    "request_id": "21e92815-9ca2-4dd7-a6b1-dfb365f0454a",
    "correlation_id": "0902af65-d86a-49c4-bcc0-a686796c377c"
  }
}
```

The gateway and management API currently use this envelope for routing errors (`NOT_FOUND` and `METHOD_NOT_ALLOWED`). The quota example illustrates a planned policy error. See the [request identity decision](architecture/decision-records/0003-request-identity.md) for propagation and logging.

Suggested gateway error codes: `INVALID_API_KEY`, `KEY_REVOKED`, `SCOPE_DENIED`, `PROVIDER_DISABLED`, `RATE_LIMITED`, `QUOTA_EXCEEDED`, `SPEND_LIMIT_EXCEEDED`, `UPSTREAM_TIMEOUT`, `UPSTREAM_UNAVAILABLE`, `UNSUPPORTED_CAPABILITY`.

### 3.2 Unified API

Initial normalized AI endpoint:

```http
POST /api/ai/v1/chat/completions
Authorization: Bearer <APIMAN_KEY>
Content-Type: application/json
```

Request:

```json
{
  "provider": "openrouter",
  "model": "provider/model-name",
  "messages": [
    { "role": "user", "content": "Hello" }
  ],
  "temperature": 0.7,
  "max_tokens": 500,
  "stream": false
}
```

Design rules:

- `provider` selects an explicitly enabled provider connection; it is not an arbitrary URL.
- `model` is validated against the application's provider/model allowlist.
- A future policy may select a provider/model automatically, but Phase 1 requires explicit provider selection.
- Define a canonical internal request model and provider-specific mapping functions.
- Normalize common response fields, finish reasons, usage counters, and errors.
- Preserve provider metadata in a namespaced metadata field where useful.
- Unsupported provider features must return `UNSUPPORTED_CAPABILITY` or a validation error. Never silently drop a meaningful option.
- Streaming responses use a documented common SSE event format. If exact provider event semantics cannot be normalized safely, expose the native stream via transparent mode.
- Keep transparent mode available for provider-specific capabilities not covered by the unified contract.

The first unified contract should be deliberately small: chat messages, model, temperature, max output tokens, stream flag, common usage. Add embeddings, image, audio, and other modalities as separately versioned capabilities after contract tests exist.

### 3.3 Management API (control plane)

Suggested initial routes:

| Method | Path | Purpose |
|---|---|---|
| POST | /management/v1/providers | Register provider definition |
| GET | /management/v1/providers | List provider definitions |
| POST | /management/v1/provider-connections | Create credential connection |
| POST | /management/v1/provider-connections/:id/rotate | Rotate upstream credential |
| POST | /management/v1/applications | Register application |
| POST | /management/v1/applications/:id/keys | Issue APIMAN key |
| POST | /management/v1/keys/:id/revoke | Revoke APIMAN key |
| PUT | /management/v1/access-policies/:id | Update provider/model/route access |
| PUT | /management/v1/usage-policies/:id | Update rate, quota, and budget limits |
| GET | /management/v1/usage | Query usage aggregates |
| GET | /management/v1/requests/:requestId | Inspect safe request metadata |

Management routes require administrator authentication and RBAC. Do not use a consumer APIMAN key for management operations.

### 3.4 Key and policy precedence

Evaluate policy in this order:

1. Key active, not expired, and bound to the expected environment.
2. Application active.
3. Provider connection active.
4. Provider and route allowed for the application/key.
5. Model allowed if unified AI route.
6. Per-key limits.
7. Per-application limits.
8. Per-provider connection limits and global safety limits.
9. Spend budget policy.

The most restrictive applicable limit wins. A key cannot grant access that its parent application does not have.

## 4. Provider adapter design

### 4.1 Adapter responsibilities

Every adapter implements a common internal contract while retaining provider-specific behavior:

- Provider identifier and supported capabilities.
- Validate route, method, payload, and required options.
- Build upstream URL from trusted configuration plus validated path.
- Construct provider authentication headers securely.
- Forward request body and approved headers.
- Handle timeout, cancellation, retries where safe, and streaming.
- Parse provider usage metadata when available.
- Normalize errors only for unified mode; preserve upstream response in transparent mode.
- Redact secrets and sensitive data from logs.

Illustrative TypeScript contract:

```ts
type GatewayMode = "transparent" | "unified";

interface ProviderAdapter {
  provider: string;
  capabilities: {
    transparentProxy: boolean;
    unifiedChat: boolean;
    streaming: boolean;
    usageExtraction: boolean;
  };

  buildUpstreamRequest(input: {
    mode: GatewayMode;
    baseUrl: string;
    path: string;
    method: string;
    query: URLSearchParams;
    headers: Headers;
    body?: Uint8Array;
    credential: SecretHandle;
    config: Record<string, unknown>;
  }): Promise<UpstreamRequest>;

  parseUsage(input: {
    status: number;
    headers: Headers;
    responseBody?: Uint8Array;
    streamUsage?: unknown;
  }): Promise<UsageMetrics | null>;

  normalizeError?(input: ProviderErrorInput): ApimanError;
}
```

This is an interface proposal; implementation may refine types after the first provider contract tests.

### 4.2 Adapter layout

```text
src/
  providers/
    contracts/
      provider-adapter.ts
      provider-capabilities.ts
      provider-errors.ts
    registry/
      adapter-registry.ts
    wati/
      wati.adapter.ts
      wati.auth.ts
      wati.routes.ts
      wati.usage.ts
    openrouter/
      openrouter.adapter.ts
      openrouter.auth.ts
      openrouter.unified-chat.ts
      openrouter.usage.ts
    sarvam/
      sarvam.adapter.ts
      sarvam.auth.ts
      sarvam.routes.ts
      sarvam.usage.ts
    gemini/
      gemini.adapter.ts
      gemini.auth.ts
      gemini.unified-chat.ts
      gemini.usage.ts
```

### 4.3 Provider-specific notes

**WATI**
- Transparent proxy is the primary Phase 1 mode.
- Preserve WATI's endpoint paths, payloads, and response structures.
- Support configured authentication header/token placement and base URL per WATI account/tenant.
- Meter API requests separately from WhatsApp messages. A successful API call does not prove message delivery.
- Delivery status should be tracked from WATI callbacks/webhooks as a separate event stream, not inferred from the send response alone.

**OpenRouter**
- Transparent proxy should preserve OpenAI-compatible paths and provider-specific options.
- Unified chat adapter maps the canonical chat contract to OpenRouter's chat completions endpoint.
- Extract model and token usage from response bodies and streaming usage events when available.
- Treat cost as estimated unless authoritative cost data is returned or reconciled from provider reporting.

**Sarvam AI**
- Start with transparent proxy for the provider endpoints needed by the first consuming application.
- Add unified capabilities only after defining modality-specific canonical contracts and tests. Do not force speech or translation APIs into a chat-only abstraction.

**Gemini**
- Support transparent proxy for required Gemini API endpoints.
- Add unified chat mapping for supported model operations.
- Handle provider-specific model naming, safety settings, token usage, and streaming differences explicitly.

Provider URLs, authentication schemes, endpoint paths, and payload formats must be verified against current official provider documentation during adapter implementation. Never infer a production endpoint from an example name.

### 4.4 Reliability rules

- Default to no automatic retry for non-idempotent requests such as message sends.
- Retry only when the operation is known to be safe or the provider supports an idempotency key.
- Apply bounded connect/read timeouts and cancellation propagation.
- Use circuit breakers per provider connection, not one global breaker for all providers.
- Prevent SSRF with trusted base URLs, strict path joining, DNS/IP validation where applicable, and blocked private/link-local destinations unless explicitly configured for an internal provider.
- Never buffer unbounded response bodies. Enforce configurable request/response size limits.
- Stream through without collecting full bodies when streaming is enabled; usage extraction may rely on provider stream metadata or a bounded tee parser.

## 5. Database schema

PostgreSQL is the system of record for configuration and transactional usage. DragonflyDB holds distributed counters and short-lived runtime cache; PostgreSQL remains the durable source of truth. ClickHouse is the long-term high-volume analytics store. Do not store every raw payload in analytics.

### 5.1 Core tables

| Table | Important columns / purpose |
|---|---|
| organizations | id, name, status, created_at |
| users | id, email, password_hash/identity_ref, status |
| memberships | organization_id, user_id, role_id |
| roles | id, organization_id, name |
| permissions | id, code, description |
| role_permissions | role_id, permission_id |
| applications | id, organization_id, name, slug, status |
| application_environments | id, application_id, name, status |
| api_keys | id, application_id, environment_id, key_prefix, key_hash, scopes, expires_at, last_used_at, revoked_at |
| providers | id, slug, display_name, adapter_key, status |
| provider_connections | id, organization_id, provider_id, name, base_url, credential_ciphertext, credential_key_version, config_json, status |
| provider_models | id, provider_id, model_key, capabilities_json, status |
| application_provider_access | id, application_id, provider_connection_id, allowed_routes_json, allowed_models_json, status |
| gateway_routes | id, provider_id, route_key, path_pattern, methods, mode, upstream_path, status |
| usage_policies | id, scope_type, scope_id, requests_per_second, requests_per_minute, daily_limit, monthly_limit, budget_limit, action |
| provider_pricing | id, provider_id, model_key, input_unit_price, output_unit_price, currency, effective_from, effective_to, source |
| usage_events | id, request_id, organization_id, application_id, api_key_id, provider_connection_id, route_id, model_key, status_code, latency_ms, input_tokens, output_tokens, provider_units, estimated_cost, currency, occurred_at |
| usage_aggregates | bucket_start, bucket_size, application_id, provider_id, model_key, request_count, error_count, token totals, estimated_cost |
| audit_logs | id, actor_user_id, organization_id, action, resource_type, resource_id, safe_metadata, created_at |

### 5.2 Additional tables as features mature

- `webhook_endpoints` and `webhook_deliveries` for provider callbacks and delivery tracking.
- `gateway_config_revisions` for versioned data-plane configuration.
- `provider_health_checks` for connection health history.
- `usage_reservations` for pre-authorized spend/quota reservations and reconciliation.
- `request_diagnostics` for safe, redacted request metadata with retention controls.

### 5.3 Data and credential handling

- Generate high-entropy APIMAN keys with a recognizable non-secret prefix; store only a strong hash (HMAC/hash with server-side pepper or an appropriate password-hashing construction).
- Display an APIMAN key once. Rotation creates a new key; revocation is immediate at the policy/cache layer.
- Encrypt provider credentials using envelope encryption. Store ciphertext and key version; keep the encryption key outside PostgreSQL and source control.
- Never return credential ciphertext or plaintext from management APIs.
- Do not store Authorization headers or raw provider secrets in request logs.
- Make request-body logging disabled by default; if debugging capture is ever enabled, require explicit policy, redaction, and short retention.
- Index usage by occurred_at, application_id, provider_connection_id, and request_id. Partition high-volume event tables by time.
- Define retention and deletion policies before production launch.

## 6. Usage, quota, and cost semantics

Track separate dimensions:

- Gateway request count.
- Upstream success/error count.
- Provider-specific billable units (for example, WhatsApp messages when confirmed by provider events).
- AI input/output/total tokens.
- Estimated provider cost and currency.
- Latency, response status, and timeout outcomes.

A request is not automatically a billable unit. WATI API calls and delivered WhatsApp messages must be separate metrics. Token counts may be absent on errors or some streaming responses. Cost calculations must include pricing version/effective date and must be labeled estimated when not authoritative.

Rate limiting should use atomic DragonflyDB operations (for example, Lua scripts) and documented algorithms such as token bucket or sliding window. Define whether a rejected request counts toward a request quota. For spend caps, reserve estimated maximum cost before dispatch where possible, then reconcile actual usage. Unknown upstream outcomes need an explicit reservation expiry/reconciliation policy.

## 7. Phase 1 development plan

Phase 1 objective: a secure, usable internal gateway that lets registered applications call WATI and at least one AI provider through APIMAN, with transparent proxying, a small unified chat endpoint, policy enforcement, and usage visibility.

### Milestone 0 — Foundation
- Monorepo or clearly separated workspace layout.
- Rust workspace using Axum/Tokio, shared crates, linting, formatting, and unit/integration test setup.
- React + TypeScript + Vite dashboard.
- Docker Compose for gateway, management API, usage worker, PostgreSQL, DragonflyDB, RabbitMQ, and ClickHouse.
- Environment validation and secret handling.
- Health/readiness endpoints and structured redacted logging.
- CI checks for lint, typecheck, and tests.

### Milestone 1 — Control plane and identity
- Administrator authentication and RBAC.
- Organization, application, and environment CRUD.
- Provider catalog and provider connection CRUD.
- Encrypted provider credential storage and rotation.
- APIMAN key generation, one-time display, hashing, scope assignment, revocation.
- Audit logs for sensitive administrative operations.

### Milestone 2 — Gateway core
- APIMAN key authentication middleware.
- Application/provider/route authorization.
- Trusted route registry; no caller-supplied upstream URL.
- Request IDs, safe header forwarding, timeouts, size limits.
- Provider adapter registry and transparent proxy pipeline.
- Initial WATI transparent adapter.
- Initial OpenRouter transparent adapter.

### Milestone 3 — Policies and metering
- DragonflyDB-backed per-key and per-application rate limits.
- Daily/monthly request quotas.
- Provider connection and model allowlists.
- Async usage event publishing and consumer.
- PostgreSQL usage aggregates for initial dashboard.
- AI token extraction for supported non-streaming and streaming responses where provider reports usage.
- Explicit distinction between API request count and provider billable units.

### Milestone 4 — Unified AI API
- Canonical chat request/response contract.
- OpenRouter unified chat adapter.
- Gemini or Sarvam unified adapter only after contract and capability tests.
- Streaming contract and compatibility tests.
- Explicit errors for unsupported features.

### Milestone 5 — Dashboard and operational readiness
- Overview by application/provider.
- Provider connection status (configured/healthy/disabled).
- Application key management and scopes.
- Rate/quota policy management.
- Usage charts and request metadata explorer.
- Redaction verification, load tests, failure tests, backup/restore runbook.

### Phase 1 acceptance criteria

1. A registered application can call an enabled WATI route using only an APIMAN key.
2. The original WATI credential is never present in the client request or response.
3. A second application with a different key has independent access and quota policies.
4. Disabled, revoked, expired, or out-of-scope keys are rejected before upstream dispatch.
5. Rate limits remain consistent across multiple gateway instances.
6. Transparent mode preserves provider payload/response behavior for tested routes.
7. Unified chat requests map correctly to the configured adapter and return the documented normalized response.
8. Streaming works without buffering the full response for supported routes.
9. Usage records include request ID, application, provider, route, status, latency, and available token/billable metrics.
10. Provider timeouts and analytics outages do not leak credentials or crash the gateway.
11. Secrets and sensitive headers are absent from application logs and analytics.
12. Docker Compose can start the complete Phase 1 development environment from documented instructions.

## 8. Current repository structure

```text
apiman/
  apps/
    management-api/             # Rust + Axum control plane
    gateway/                    # Rust + Axum data plane
    usage-worker/               # Rust + Tokio worker
  crates/
    shared/                     # Runtime configuration and tracing
  frontend/
    dashboard/                  # React + TypeScript + Vite
  database/
    migrations/
    tests/                      # Isolated PostgreSQL integration tests
  deploy/
    docker/
  docs/
    architecture-and-phase-1.md
    phase-0-audit.md
  Cargo.toml
  Cargo.lock
  docker-compose.yml
  .env.example
  README.md
```

## 9. Open decisions before production

- Exact WATI account/API base URL and authentication format for the account being connected.
- Which Sarvam and Gemini endpoints are required first.
- Whether initial deployment is single-organization internal use or multi-tenant from day one.
- Required key scopes and policy hierarchy.
- Usage retention period and expected request volume.
- Whether cost is informational or must enforce a hard spending ceiling.

Resolve these from provider documentation and deployment requirements before production. Do not place live API credentials in GitHub issues, README files, or chat logs.
