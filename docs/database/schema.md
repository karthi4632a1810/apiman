# PostgreSQL control plane

The SQL files under `database/migrations` are ordered, forward migrations. Compose and the Rust services do not execute them yet. There is no migration history table. Test on PostgreSQL 17 with `database/tests/run.sh`.

| Version | Scope |
|---|---|
| 0001 | Creates pgcrypto and ten tables. Seeds the provider slugs `wati`, `openrouter`, `sarvam` and `gemini`. |
| 0002 | Constrains each gateway route to a connection in the same organization. Adds indexes for the composite reference. See [ADR 0001](../architecture/decision-records/0001-route-organization.md). |

Organizations and users link through `organization_memberships`. Applications belong to organizations. Environments belong to applications. The composite foreign key on `api_keys` requires the environment to belong to the selected application. Providers form a shared catalog. Each organization can have several named connections per provider. Routes reference those connections. Audit records allow nullable actor and organization references.

The hash and ciphertext columns are storage fields. No service currently issues keys, encrypts credentials, or writes audit entries. Row-level security is absent.

## Local migration procedure

Use an empty development database or a verified copy of one. Set `PGDATABASE`, `PGUSER` and `PGHOST` for the target and use a local PostgreSQL credential file if required. Verify the target with `psql -X -c '\conninfo'`. Run the following from the repository root. The database role needs permission to create the extension and tables. Each file must run in a single transaction.

On an empty database only, start with 0001.

```sh
psql -X -v ON_ERROR_STOP=1 --single-transaction -f database/migrations/0001_initial_control_plane.sql
```

For a database at 0001, check for mismatches without reading credentials.

```sql
SELECT r.id AS route_id, r.organization_id AS route_owner,
       c.id AS connection_id, c.organization_id AS connection_owner
FROM gateway_routes AS r
JOIN provider_connections AS c ON c.id = r.provider_connection_id
WHERE r.organization_id <> c.organization_id;
```

Stop if any rows appear. Confirm the correct relationship with the organization owners and review any correction separately. The migration never reassigns or deletes a route. It validates existing rows and takes locks while building constraints and indexes. Plan a maintenance window and verify a restorable backup before changing a populated database.

```sh
psql -X -v ON_ERROR_STOP=1 --single-transaction -f database/migrations/0002_route_connection_organization.sql
psql -X -c '\d gateway_routes'
```

Confirm that `gateway_routes_connection_org_fk` references both organization and connection. A failed transaction leaves the previous schema in place. Investigate the error before retrying. Do not replay successful migrations. Keep the constraint if rolling back service binaries. A schema reversal would remove the organization check and requires separate review.
