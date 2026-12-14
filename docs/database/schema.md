# PostgreSQL control plane

The management API embeds `database/migrations` at compile time and applies pending files at startup. Rebuild the binary or image to pick up a migration. SQLx serializes concurrent migration runs with a PostgreSQL advisory lock. Each migration and its record in `public._sqlx_migrations` commit together. Never edit a previously applied file. Add the next numbered migration instead. See [ADR 0002](../architecture/decision-records/0002-management-migrations.md).

| Version | Scope |
|---|---|
| 0001 | Creates pgcrypto and ten tables. Seeds the provider slugs `wati`, `openrouter`, `sarvam` and `gemini`. |
| 0002 | Constrains each gateway route to a connection in the same organization. Adds indexes for the composite reference. See [ADR 0001](../architecture/decision-records/0001-route-organization.md). |

Organizations and users link through `organization_memberships`. Applications belong to organizations. Environments belong to applications. The composite foreign key on `api_keys` requires the environment to belong to the selected application. Providers form a shared catalog. Each organization can have several named connections per provider. Routes reference those connections. Audit records allow nullable actor and organization references.

The hash and ciphertext columns are storage fields. No service currently issues keys, encrypts credentials, or writes audit entries. Row-level security is absent.

## Local migration procedure

Start the management API with a dedicated, existing database and a role that can create tables and the pgcrypto extension in a trusted public schema. See [local configuration](../development/local-setup.md#configuration). Do not pre-apply SQL files to a fresh database. The gateway and worker do not run migrations.

Before upgrading a populated installation, verify a restorable backup, check the pending migration SQL and plan a maintenance window. The 0002 constraints and indexes can lock tables. Use a local PostgreSQL credential file and the standard `PGHOST`, `PGUSER` and `PGDATABASE` settings with psql. Confirm the target with `psql -X -c '\conninfo'`. For SQLx-managed databases, check the history before and after startup.

```sql
SELECT version, description, installed_on, success
FROM public._sqlx_migrations ORDER BY version;
```

A fresh database should show successful versions 1 and 2. A failed migration leaves earlier successful versions in place. Investigate the error, correct its cause and restart the service. A missing file, failed history entry or checksum mismatch stops startup. Restore the matching build and investigate drift before retrying. Keep 0002 when rolling back a compatible binary. Removing that constraint would require a separate security review.

For a database at 0001, check for mismatches without reading credentials.

```sql
SELECT r.id AS route_id, r.organization_id AS route_owner,
       c.id AS connection_id, c.organization_id AS connection_owner
FROM gateway_routes AS r
JOIN provider_connections AS c ON c.id = r.provider_connection_id
WHERE r.organization_id <> c.organization_id;
```

Stop if any rows appear. Confirm the correct relationship with the organization owners and review any correction separately. The migration never reassigns or deletes a route.

## Existing manual installations

Use this procedure only for a database created by manually running the original SQL files without SQLx history. Never use it to bypass an existing checksum error. The API refuses to assume that tables with familiar names match the embedded migrations.

1. Stop all writers. Back up the database and rehearse the upgrade on a copy. Verify that the schema corresponds to 0001 or 0002 and that SQLx history is absent or empty. If only 0001 was applied manually, run the preflight query above, then apply 0002 once with `psql -X -v ON_ERROR_STOP=1 --single-transaction -f database/migrations/0002_route_connection_organization.sql`.
2. Start the same management binary against a separate empty, trusted reference database. Wait for readiness and stop that instance. Verify successful versions 1 and 2 and no others.
3. On the manual installation, a first startup attempt creates an empty `_sqlx_migrations` table and exits on the existing schema. Keep automatic restarts off during adoption. Confirm the history table is empty. If startup fails for another reason, stop and investigate.
4. Compare schema-only dumps of both databases using the same `pg_dump --schema-only --no-owner --no-privileges`. Ignore only the per-run psql restrict tokens. Compare tables, constraints, indexes, extension and migration history table definitions. Review owners and grants separately. Check the four provider slugs and the preflight query above. Stop on unexplained differences.
5. Only after verifying equivalence, import the reference **history metadata only**. The example uses Bash and libpq service names `reference` and `legacy` configured for the two verified targets. The imported entries use the adoption time and an unknown execution duration of -1.

```bash
history=$(psql -Xq -v ON_ERROR_STOP=1 "service=reference" \
  -c 'COPY (SELECT version, description, success, checksum, -1 FROM public._sqlx_migrations ORDER BY version) TO STDOUT') &&
  printf '%s\n' "$history" |
  psql -X -v ON_ERROR_STOP=1 "service=legacy" \
    -c 'COPY public._sqlx_migrations (version, description, success, checksum, execution_time) FROM STDIN'
```

6. Verify both rows against the reference, record the adoption in the maintenance log, restart the management API and confirm readiness and existing data. The [integration suite](../../database/tests/management.py) exercises refusal, schema comparison, history import and restart in isolated PostgreSQL databases.
