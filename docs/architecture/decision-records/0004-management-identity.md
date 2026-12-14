# ADR 0004. Management identity, session cookies, CSRF and tenant separation

Accepted on 14 December 2026.

## Decision

Management authentication uses PostgreSQL-backed opaque sessions, Argon2id password hashing and a one-time operator bootstrap CLI (`apiman-management-api bootstrap-admin`) guarded by an advisory lock and the `system_bootstrap` singleton table.

- Passwords are read from stdin (`--password-stdin` or `--stdin-json`) and never accepted as command arguments or seeded with defaults. They are hashed with Argon2id v19 (`m=19456, t=2, p=1`) using 16-byte random salts, verified outside the Tokio executor behind a bounded semaphore, and run a dummy verification path when an account is absent, invited or disabled.
- Login rotates any existing active sessions for the user inside the same transaction that stores the SHA-256 hash of a 256-bit random session token, binds idle and absolute expiry windows, and issues an `HttpOnly`, `SameSite=Lax|Strict` cookie (`Secure` mandatory in `production`/`prod`).
- Authenticated browser mutations require an exact allowlisted `Origin`, must not send `Sec-Fetch-Site: cross-site`, and must supply `X-CSRF-Token` derived via HMAC-SHA256 from the session token and session ID.
- Platform roles (`user`, `super_admin`) and organization roles (`owner`, `admin`, `developer`, `analyst`, `viewer` for Read Only) are evaluated separately. `super_admin` grants zero implicit access to tenant resources without an active organization membership, and every tenant handler checks user, organization and membership status on the server.
- Audit records are written transactionally with bootstrap, login outcomes, logout, active-organization switches and session revocations, omitting secrets, tokens, cookies and raw credentials.

## Consequences

- Browser traffic uses same-origin `/api/v1/*` proxying with `credentials: "same-origin"`, while `/status/gateway` and `/status/management-api` remain unauthenticated GET-only readiness checks.
- Login throttling uses bounded in-memory SHA-256 buckets per management process until distributed DragonflyDB counters are added in a later phase.
- Production deployments must explicitly configure `MANAGEMENT_ALLOWED_ORIGINS` with `https://` origins and run behind TLS so `Secure` session cookies are transmitted and enforced.
