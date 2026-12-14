# Test strategy

## Current checks

Run the [local verification commands](../development/local-setup.md). CI runs the Rust and frontend checks and the disposable PostgreSQL tests. The release builds and container smoke tests were run locally. See the [audit](../phase-0-audit.md) for the tested environment.

- Rust checks the gateway router, management liveness, closed-pool refusal, healthy response shape, URL redaction, TLS configuration and pool-size bounds.
- `database/tests/management.py` starts the compiled management API and a temporary PostgreSQL 17 container. It exercises concurrent startup, idempotent restart, existing-data preservation, incorrect credentials, credential redaction in captured logs, migration checksum drift, and [manual schema adoption](../database/schema.md#existing-manual-installations). It pauses the database and separately terminates pooled sessions while refusing new connections, then checks HTTP 503, independent liveness and recovery in the same process.
- The TLS test generates a temporary server certificate. The production configuration must reject the untrusted certificate, connect after the test supplies its trust root and report an encrypted connection in PostgreSQL's `pg_stat_ssl`.
- The dashboard CI job runs `npm test` on Node 22, then type-checks and bundles. Its four tests cover correlation, independent results, invalid responses, network and timeout failures, cancellation and bounded history.
- Shared Rust tests exercise concurrent requests, spoofed and duplicate IDs, 404 and 405 bodies and the Allow header. The management integration suite also parses JSON logs at trace level, checks IDs against a real response and checks that a random sentinel in authorization, path, query and body stays out of logs.
- `database/tests/run.sh` starts PostgreSQL 17 on temporary storage with networking disabled and applies every migration in order, one transaction per file. It checks a valid route, rejects a foreign connection on insert and update, and rejects moving a referenced connection. A separate database starts at 0001 with a mismatched route. The test requires SQLSTATE 23503 from the new foreign key, checks rollback, corrects the fixture and retries successfully.

## Phase 1 PostgreSQL verification

On 14 December 2026 the local Rust 1.85.1 release build, formatting, Clippy, five Rust tests, four management integration tests and the SQL migration suite passed. The OpenAPI document validated and the dashboard built on Node 22. An isolated eight-service Compose run used temporary database storage and ephemeral loopback ports. The management API became ready, restarted against the same database and still had exactly two successful migration records. These checks did not exercise hosted CI, persistent-volume restoration or production infrastructure.

## Dashboard browser check

Start a local Compose stack with both readiness checks passing. With Python Playwright and Chromium installed, run `python3 frontend/dashboard/tests/browser.py` from the repository root. Set `PLAYWRIGHT_CHROMIUM_CHANNEL=chrome` to use an installed Chrome browser. The test uses real readiness endpoints, then aborts one response within its browser tab to verify the failure and recovery views without stopping a service. It also checks the refresh timer, clipboard, filtering and horizontal overflow from 320 to 1440 pixels.

The local run passed with eight Rust tests, five management integration tests, four client tests, the dashboard build and all eight Compose services. A separate browser run paused a disposable PostgreSQL instance. The dashboard showed management HTTP 503 while the gateway remained ready, then recovered on refresh. Hosted CI has not been verified.

## Product acceptance plan

All scenarios below are pending. Use two isolated organizations, two environments, a local mock provider, generated test credentials and a clean test stack. Capture request IDs and safe metadata only. Implement these as automated integration and browser tests as each feature lands. The numbers refer to the product acceptance criteria.

| Criteria | Verification steps and expected result |
|---|---|
| 1–3 | As an administrator create an organization, application and production environment. Reload them, verify the parent IDs and check that the second organization's administrator cannot read or edit them. |
| 4–5 | Create two connections to the same provider. Verify the saved records contain authenticated ciphertext and key metadata. Change the test ciphertext and require decryption failure. Confirm API responses and logs omit both secrets. |
| 6–8 | Issue an environment-scoped key. Check one-time display and hash-only storage. Assign only one connection. Authenticate and verify the assigned connection is selected. A key from the second tenant must never resolve it. |
| 9–11 | Call the transparent route with a query and body. Have the mock verify the injected credential without echoing it. Compare status, approved headers, body and streamed chunks. Repeat with each unified chat adapter and compare normalized responses and usage. |
| 12–14 | Deny a route and a model, then exhaust a rate limit and a quota or budget. Check error codes and that denied calls never reach the mock. Repeat concurrently across gateway instances and with the cache unavailable. |
| 15–17 | Trace one request through RabbitMQ, worker and ClickHouse. Redeliver the event and verify a single contribution to totals. Filter the dashboard to that tenant and time range and compare counts, tokens and costs to stored data. |
| 18–19 | Inspect the audit trail for organization, credential, policy and key changes. Check actor, tenant and request IDs, verify redaction, revoke the key and require immediate rejection on every gateway instance. |
| 20 | Interrupt each dependency in the isolated stack in turn. Check liveness, dependency readiness, bounded delays and safe refusal where authorization or budgets cannot be checked. Restore connectivity and verify recovery, replay and reconciliation without duplicate billing. |
