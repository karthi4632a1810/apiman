# ADR 0007. Authenticated gateway transparent proxy

Accepted on 14 December 2026.

## Decision

Phase 4 enables the data-plane transparent proxy in `apps/gateway` under `/{provider}` and `/{provider}/{*path}` mounted at `/api/{provider}` and `/api/{provider}/{*path}`.

- **API key authentication and scoping.** Clients supply an `apm_*` application key via a single `Authorization: Bearer <key>` or `X-API-Key: <key>` header (dual or repeated headers are rejected with `401 INVALID_API_KEY`). Keys are hashed with the shared `APIMAN_MASTER_KEY`-derived HMAC-SHA256 pepper (`crates/shared/src/crypto.rs`) and looked up in PostgreSQL against `api_keys`, `application_environments`, `applications`, and `organizations`. Inactive, expired, or revoked keys return `401 KEY_REVOKED`; suspended tenants, apps, or environments return `403 FORBIDDEN`; keys missing `proxy:{provider}` or `proxy:all` return `403 SCOPE_DENIED`.
- **PostgreSQL readiness without migrations.** The gateway validates `DATABASE_URL` (requiring `sslmode=verify-full` in production) and checks `_sqlx_migrations.version >= 5` within a 2s bounded readiness probe, without running schema migrations itself.
- **Tenant-scoped connection resolution and header injection.** Connections are resolved exclusively through `application_provider_connections` for `(organization_id, application_id, provider.slug)`. Ambiguous multi-connection providers return `409 CONFLICT` unless the caller supplies a single UUID in `X-APIMAN-Connection-ID` (never leaking cross-tenant connection IDs). Client `Authorization`, `X-API-Key`, `Cookie`, provider secret headers, and `X-APIMAN-Connection-ID` are stripped; the gateway decrypts `credential_ciphertext` with tenant/connection/provider/key-version AAD, injects only the provider's `auth_scheme` header (`bearer_header`, `gemini_api_key_header`, `sarvam_subscription_header`), zeroizes the plaintext key, and marks unreadable ciphertexts `'invalid'`.
- **Trusted destinations and SSRF guardrails.** Upstream URLs are constructed exclusively via `join_upstream_url` (`crates/shared/src/ssrf.rs`) onto the connection's validated `base_url` (or catalog `default_base_url`), rejecting traversal segments, encoded `%2e`/`%2f`/`%5c`, authority overrides, redirects (`Policy::none()`), and private/link-local/metadata IPs (or loopback unless `GATEWAY_ALLOW_LOOPBACK_UPSTREAMS=true` in non-production). DNS resolution occurs ahead of connection and pins `reqwest` via `resolve_to_addrs`.
- **Streaming, bounded timeouts, and concurrency permits.** Inbound bodies are bounded by `GATEWAY_MAX_REQUEST_BODY_BYTES`. Response headers are filtered to a safe allowlist (excluding `Set-Cookie`, `Location`, `WWW-Authenticate`, and hop-by-hop headers) and bodies stream over a bounded `mpsc` pump task owning global and per-organization Semaphore permits while enforcing connect, upstream-header, chunk-idle, and max-stream timeouts.

## Consequences

- Client applications receive upstream provider responses/streams directly in transparent mode while upstream credentials, internal headers, and cross-tenant connections remain isolated inside the gateway boundary.
- Unified chat normalization (`POST /api/ai/v1/chat/completions`), rate/quota counters in DragonflyDB, and RabbitMQ/ClickHouse usage metering remain isolated for Phases 5–7.
