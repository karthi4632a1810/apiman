# Phase 0 engineering audit

14 December 2026 · Local baseline `b4a0596` · 24 tracked files reviewed. The existing `origin/main` commit `0886cb6` supplies the missing shared dependency. The working branch was fast-forwarded to use it.

This audit records the Phase 0 snapshot. The subsequent [SQLx and readiness decision](architecture/decision-records/0002-management-migrations.md) and [test strategy](testing/test-strategy.md) cover the first Phase 1 changes.

## What runs at the baseline

| Location | Implemented | Missing or unsafe |
|---|---|---|
| `apps/gateway`, `apps/management-api` | Separate Tokio/Axum binaries with Tower tracing, GET `/health/live` and `/health/ready` | Readiness always succeeds. No control-plane operations, auth, provider routing, proxy, policy or usage events. |
| `apps/usage-worker` | Startup log, waits for Ctrl+C | No broker client, storage, retries, deduplication, shutdown drain or probes. |
| `crates/shared` | dotenv, host, port, environment and text tracing | Both ports default to 8080 if unset. dotenv errors are ignored. No typed secrets, error envelope, request IDs or telemetry redaction tests. |
| `frontend/dashboard` | Responsive React, TypeScript and Vite shell | Hardcoded counts and service labels, inactive navigation, no API client, authentication or tests. |
| `database/migrations/0001_initial_control_plane.sql` | Ten tables, four provider seeds, key hash and ciphertext columns. Composite key constrains a key to its application's environment. | No migration runner or SQLx client. A route can reference another organization's connection. |
| `docker-compose.yml`, `deploy/docker` | Eight services, multistage Rust build, persistent PostgreSQL, RabbitMQ and ClickHouse volumes | No migration step. Compose defines health checks for PostgreSQL and RabbitMQ. The tested Dragonfly image also provides its own probe. Development dashboard, floating images including Dragonfly `latest`, root Rust runtime, no restart policy or restore drill. |
| `.github/workflows/ci.yml` | Rust format, check and test. Dashboard install and build. | No committed lockfiles, no actual Rust tests, no Clippy invocation, database tests, dependency audit or end-to-end checks. |

## Evidence and first task

| Check | Baseline observation | Phase 0 result |
|---|---|---|
| Rust 1.85.1 | Formatting fails in all four crates. Check and test stop with E0433 in `apiman-shared`. After the dependency fix, zero tests run. | Formatting, locked check, Clippy with warnings denied, two Axum health tests and workspace release build pass. |
| Node 22 | TypeScript TS2882 on the `./styles.css` import. Every package selected `latest`. | Vite client types, exact direct versions and npm lockfile. Clean install and build pass, including on Alpine. |
| Docker | Compose configuration parses. Rust Dockerfile exposed unrelated ports and omitted lockfiles. | All three Rust images build and run as UID 10001. Both live probes returned 204 and both readiness probes returned 200. Worker handled SIGINT. Dashboard served HTML on 1008. |
| PostgreSQL 17 | Applying 0001 in a disposable database succeeded. A route owned by tenant B referencing tenant A's connection also succeeded. | Migration 0002 and the regression suite pass for clean databases and upgrades. See [schema notes](database/schema.md). |

Checks ran locally. All eight Compose services started together using temporary storage, no published infrastructure ports and ephemeral loopback bindings for the apps. Both HTTP probes, dashboard loading, PostgreSQL readiness, RabbitMQ ping, Dragonfly PING and ClickHouse SELECT 1 succeeded. A test-only 768 MiB limit was too small for four Dragonfly threads. The repeat run used 1536 MiB for Dragonfly and ClickHouse each. Persistent-volume recovery, hosted CI and product workflows remain unverified. See [local checks](development/local-setup.md) and the [test strategy](testing/test-strategy.md).

**First task completed after baseline repair.** [Migration 0002](../database/migrations/0002_route_connection_organization.sql) now enforces matching organization IDs. The [database tests](../database/tests/run.sh) cover same-tenant success, invalid inserts, updates to either side, transactional failure on legacy mismatches and retry. The original migration remains unchanged. The next task is to integrate SQLx migrations and database-aware management readiness.

## Remaining risks

- **Secrets and access.** Compose passes the same environment file to every Rust service, publishes infrastructure ports on all host interfaces and embeds development passwords. Editing client URLs does not change those passwords. No vault, password hashing, session security, key lifecycle, authorization or audit writers exist. Keep real credentials out.
- **Data model.** Memberships have four fixed roles. Sessions, normalized permissions, application access grants, policy and reservation tables, versioned pricing, webhook delivery and migration history are missing. Ciphertext fields lack an implemented encryption format or rotation path. Only WATI, OpenRouter, Sarvam and Gemini names are seeded. No ClickHouse schema or retention.
- **Gateway safety.** Before dispatch, require key-derived identity, tenant checks, server-configured destinations, header controls, size and time bounds, and safe stream cancellation. Both modes need the same deny and accounting path. No provider traffic has been tested.

## Dependency-aware delivery order

| Phase | Prerequisite and deliverable | Verification before progression |
|---|---|---|
| 0 · Baseline | Repair builds, lock dependencies, enforce the route relationship | Locked builds, HTTP contract tests, isolated migration checks |
| 1 · Foundation | Use the validated schema for a SQLx pool and migration runner. Validate configuration, add safe errors and IDs, dependency readiness, Compose startup and a health client. | Fresh and repeated startup, wrong credentials, database outage and recovery. Liveness stays independent. |
| 2 · Identity | Use transactions for sessions, organization roles, applications, environments, keys and audit writes | Cross-tenant denials, one-time key display, expiry, rotation and immediate revocation |
| 3 · Providers | Bind a six-provider catalog, versioned encrypted credentials and multiple connections to authorized organizations | Tampering, rotation, redaction, connection assignment and connection checks against a mock |
| 4 · Proxy | Derive identity and resolve grants before any dispatch. Implement trusted routing, bounded streaming, timeout and safe retry controls. | Mock checks injected credentials, native responses, cancellation and rejection before dispatch |
| 5 · AI | Reuse the proxy transport and authorization for four explicit chat adapters | Provider contract fixtures, validation, SSE, usage extraction and normalized failures |
| 6 · Policy | Apply common route and model grants, atomic Dragonfly counters, and durable PostgreSQL quota and cost reservations | Concurrent limits, denial precedence, outage behavior and reconciliation |
| 7 · Metering | Persist events durably, publish to RabbitMQ, consume idempotently into ClickHouse, expose scoped aggregates | Duplicate delivery, delayed replay, dead letters and worker restart without double counting |
| 8 · Console | Integrate management contracts, real analytics, explorer, logs and settings | Browser journeys verify permissions, error states, safe exports and actual usage |
| 9 · Reliability | Exercise the integrated system with redaction, dependency audits, telemetry, load, failure and restore tests | Reconcile measured results against the security checklist and acceptance workflow |
| 10 · Release | Pin images, restrict exposure, review migrations, backups, secrets, upgrades and rollback | Clean deployment and recovery drill with the complete mock-provider workflow |

Work on threat modeling, audit records, security tests and API contracts belongs with each feature. Keep provider traffic confined to automated fixtures until the shared controls and metering are verified.
