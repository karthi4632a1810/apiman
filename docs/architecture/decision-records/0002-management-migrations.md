# ADR 0002. Management API owns PostgreSQL startup migrations

Accepted on 14 December 2026.

## Decision

Only the management API receives the PostgreSQL URL in Compose. It validates the listener and connection settings, opens a bounded SQLx pool and runs the embedded migrations before binding HTTP. Each replica uses SQLx's PostgreSQL advisory lock. Keep SQLx's own `_sqlx_migrations` table as the sole migration history. Keep the gateway and worker independent of this process.

Startup fails on invalid settings, connection or migration failure, and incompatible SQLx history. Pool acquisition has a five-second deadline. Migration execution has a sixty-second client deadline including lock wait. Compose attempts up to five restarts after a process failure. Database owners must review any installation created by hand before importing verified history. See [schema procedures](../../database/schema.md).

## Runtime

Liveness returns 204 without querying the database. Each management readiness probe verifies the latest embedded forward migration's version, success and checksum in PostgreSQL. A two-second deadline includes acquiring the connection. At most two probes may be in flight. Additional probes receive 503 immediately. The service can recover after a database outage without process restart. On SIGINT or Unix SIGTERM it drains HTTP and allows up to five seconds for the pool to close.

## Consequences

The current management role needs schema modification privileges. Before a production deployment, separate migration credentials from ordinary application access and review database lock timeouts with the operator. A client deadline does not prove the server has stopped processing work. Inspect the database before retrying an interrupted upgrade. Readiness checks the latest migration record, without auditing every schema object or establishing write availability. Startup verifies the complete migration history.
