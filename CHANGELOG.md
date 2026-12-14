# Changelog

## Unreleased

- Added Phase 3 provider vault and catalog: migration 0005 (6-provider catalog including `openai` and `openai-compatible`, connection test/rotation metadata, `application_provider_connections` composite same-org assignments), `EnvelopeVault` AES-256-GCM encryption bound to tenant/connection/provider/key-version AAD, connection credential rotation, SSRF-guarded live connection probing, application assignment APIs and the dashboard Providers view.
- Added Phase 2B control-plane management: migration 0004 (`application_environments.updated_at`, API key lifecycle metadata and check constraints), `APIMAN_MASTER_KEY`-derived HMAC-SHA256 API key hashing, organization/member/application/environment CRUD, one-time scoped API key issuance/rotation/revocation, tenant-scoped audit log queries, and dashboard Applications & Keys, Members and Audit views.
- Added Phase 2A management identity and authentication: migration 0003 (`platform_role`, case-insensitive unique email, `analyst` role and membership status, `system_bootstrap`, `management_sessions`, `audit_logs.correlation_id`), operator-only `bootstrap-admin` CLI, Argon2id hashing/verification, rotated SHA-256 session cookies, strict origin/CSRF checks, login throttling, separate platform and tenant RBAC, and transactional audit logging.
- Added accessible sign-in, current-user/role/organization display, organization switching and sign-out to the React dashboard behind a separate `/api/v1/` Vite proxy while keeping `/status/*` health proxies unauthenticated.
- Replaced the static overview with live gateway and management readiness checks, a bounded history, issue filters and copyable request details. Vite and Compose now serve two same-origin health routes.
- The gateway and management API return request and correlation IDs. Route misses and unsupported methods have a shared JSON error body. All three Rust services emit JSON logs.
- The management API now validates `DATABASE_URL`, opens a bounded SQLx pool and applies embedded migrations before serving HTTP. Review [manual schema adoption](docs/database/schema.md#existing-manual-installations) before starting against a pre-existing database.
- Management readiness returns 503 on failed database checks. Liveness remains independent. Compose checks both HTTP services and passes only the settings each service currently uses.
- Listener defaults match ports 2008 and 3008. Invalid listeners and malformed environment files now stop startup.
- Migration 0002 enforces matching route and provider connection ownership. Existing mismatches block the upgrade. See the [preflight query](docs/database/schema.md#local-migration-procedure) before applying it.
- Restored Rust and dashboard builds, added dependency locks, and enabled Clippy and locked installs in CI.
- Added gateway and management health route tests. The gateway reads its environment once at startup.
- Rust service images now run as UID 10001. The dashboard development container installs its own dependencies without rewriting host files.
