# ADR 0009. Access policies, DragonflyDB rate/quota enforcement, and transactional budgets

Accepted on 14 December 2026.

## Decision

Phase 6 introduces deterministic policy enforcement, distributed DragonflyDB fixed-window counters, and transactional PostgreSQL monthly spend reservations inside `apps/management-api` and `apps/gateway`, backed by `database/migrations/0007_policies_and_budgets_phase6.sql`.

- **Control-plane policy management and RBAC (`apps/management-api/src/control_plane/policies.rs`).**
  - `access_policies` scopes one policy row per `(organization_id, application_id, provider_connection_id)` with composite foreign keys enforcing same-organization ownership and server-validated exact or trailing-`*` route/model pattern lists (`allowed_modes`, `allowed_methods`, `allowed_routes`, `denied_routes`, `allowed_models`, `denied_models`).
  - `usage_policies` scopes rate/quota/budget rules by `api_key`, `application`, or `provider_connection`, requiring at least one limit and validating tight positive/non-negative bounds.
  - Endpoints require `PoliciesRead` (`owner`, `admin`, `developer`, `analyst`) for list/budget queries and `PoliciesManage` (`owner`, `admin`) plus session/CSRF verification for upserts and deletes, recording every mutation in `audit_logs`.

- **Deterministic route and model access enforcement (`apps/gateway/src/policy.rs`).**
  - Before resolving upstream transport or decrypting provider credentials, the gateway checks active `access_policies` for the caller `(organization_id, application_id, provider_connection_id)`.
  - Mode, HTTP method, route path, and model (required in unified mode and extracted when present in transparent JSON POST bodies on chat/model routes) follow strict **deny-over-allow** semantics, failing with `403 ROUTE_DENIED` or `403 MODEL_DENIED` with zero upstream calls.

- **Atomic multi-instance DragonflyDB rate limits and quotas (`apps/gateway/src/dragonfly.rs`).**
  - `DragonflyClient` uses a pure Tokio RESP2 TCP client with bounded connection pooling, explicit timeouts (`DRAGONFLY_TIMEOUT_MS`, default 500 ms), redacted URL parsing (never logging passwords), and `/health/ready` `PING` probing (degrading `/health/ready` to `503 not_ready` while preserving `204 /health/live`).
  - Applicable `requests_per_second`, `requests_per_minute`, `daily_request_limit`, and `monthly_request_limit` counters across all active scopes execute in a single atomic Lua `EVAL` pass so counters increment only if **all** configured windows stay within limit; rejections return `429 RATE_LIMITED` or `429 QUOTA_EXCEEDED` with a bucket-aligned `Retry-After` header.
  - When a request matches at least one active cache-backed rate/quota limit and DragonflyDB is unreachable or errors, the gateway fails closed with `503 SERVICE_UNAVAILABLE`.

- **Transactional PostgreSQL monthly budgets (`budget_periods`, `budget_reservations`).**
  - For policies configuring `monthly_budget_microusd`, the gateway computes `reservation = max(estimated_request_cost_microusd, estimated_token_cost)` (using `ceil(input_bytes / 4)` and `max_tokens` when provided) and acquires `FOR UPDATE` row locks on `(usage_policy_id, period_month)` in deterministic UUID order inside one PostgreSQL transaction, reclaiming expired `reserved` rows before checking `settled_microusd + reserved_microusd + reservation <= monthly_budget_microusd`. Exhaustion fails immediately with `402 SPEND_LIMIT_EXCEEDED`.
  - Pre-upstream failures and non-2xx upstream responses release reserved funds idempotently (`Released`); header/body read timeouts and missing upstream token counts settle at the conservative reservation (`SettledEstimated`); non-streaming and streaming completions with reported token usage reconcile to exact integer micro-USD token cost (`SettledExact`).

## Consequences

- Horizontal gateway replicas enforce shared RPS/RPM limits, daily/monthly quotas, and hard monthly spend ceilings without double-billing or calling upstreams past configured limits.
- Real-time RabbitMQ usage publishing and ClickHouse analytical rollups remain cleanly decoupled for Phases 7 and 8.
