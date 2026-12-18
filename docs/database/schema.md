# PostgreSQL control plane

The management API embeds `database/migrations` at compile time and applies pending files at startup. Rebuild the binary or image to pick up a migration. SQLx serializes concurrent migration runs with a PostgreSQL advisory lock. Each migration and its record in `public._sqlx_migrations` commit together. Never edit a previously applied file. Add the next numbered migration instead. See [ADR 0002](../architecture/decision-records/0002-management-migrations.md).

| Version | Scope |
|---|---|
| 0001 | Creates pgcrypto and ten tables. Seeds the provider slugs `wati`, `openrouter`, `sarvam` and `gemini`. |
| 0002 | Constrains each gateway route to a connection in the same organization. Adds indexes for the composite reference. See [ADR 0001](../architecture/decision-records/0001-route-organization.md). |
| 0003 | Adds `users.platform_role`, `users.password_updated_at` and `users_email_lower_uidx`; expands `organization_memberships` with `analyst` role, `status` and `updated_at`; creates `system_bootstrap` singleton and `management_sessions`; adds `audit_logs.correlation_id` and audit query indexes. See [ADR 0004](../architecture/decision-records/0004-management-identity.md). |
| 0004 | Adds `application_environments.updated_at`, API key lifecycle metadata (`created_by_user_id`, `revoked_by_user_id`, `rotated_from_key_id`, `revocation_reason`), array/revocation check constraints on `api_keys` and application/key lookup indexes. See [ADR 0005](../architecture/decision-records/0005-control-plane-keys.md). |
| 0005 | Expands `providers` metadata and seeds `openai` and `openai-compatible` (6 providers total); adds `base_url`, `credential_version`, rotation/test metadata and ciphertext/config checks to `provider_connections`; adds `application_provider_connections` with composite same-organization FKs. See [ADR 0006](../architecture/decision-records/0006-provider-envelope-vault.md). |
| 0006 | Enables `unified_chat` and `streaming` capabilities on `sarvam` so all five AI providers (`openrouter`, `sarvam`, `gemini`, `openai`, `openai-compatible`) support unified chat while preserving existing rows. See [ADR 0008](../architecture/decision-records/0008-unified-chat-adapters.md). |
| 0007 | Creates `access_policies` (same-organization composite FKs to `applications` and `provider_connections`, route/model deny-over-allow pattern lists), `usage_policies` (`api_key`, `application`, `provider_connection` RPS/RPM/daily/monthly limits & monthly spend ceilings), `budget_periods`, and `budget_reservations`. See [ADR 0009](../architecture/decision-records/0009-policies-rate-limits-budgets.md). |
| 0008 | Records tenant-scoped gateway request metadata, outcomes and latency in `gateway_request_logs`. |
| 0009 | Adds `wati_endpoint_limits` with a same-organization app constraint, unique operation per app, and a partial log index for WATI queries. |

Organizations and users link through `organization_memberships`. Platform privileges (`users.platform_role`) stay separate from tenant roles (`owner`, `admin`, `developer`, `analyst`, `viewer`). `system_bootstrap` prevents re-running initial admin setup. `management_sessions` stores only SHA-256 hashes of opaque session tokens along with `idle_expires_at`, `absolute_expires_at`, and revocation metadata. Applications belong to organizations. Environments belong to applications. The composite foreign key on `api_keys` requires the environment to belong to the selected application, and `api_keys.key_hash` stores a keyed `hmac-sha256-v1` digest while `key_prefix` holds the displayable prefix. Providers form a shared six-provider catalog. Each organization can have several named connections per provider, storing AES-256-GCM envelope-encrypted credentials in `provider_connections.credential_ciphertext` bound to `(organization_id, connection_id, provider_id, encryption_key_version)`. `application_provider_connections` binds applications only to connections within the same organization. `access_policies` governs allowed modes, HTTP methods, routes, and models per `(organization_id, application_id, provider_connection_id)`. `usage_policies` configures DragonflyDB rate/quota thresholds and monthly micro-USD ceilings across `api_key`, `application`, and `provider_connection` scopes, backed by transactional `budget_periods` and `budget_reservations` ledgers. Routes reference those connections. Audit records allow nullable actor and organization references.

Row-level security is absent; management handlers verify user, organization and membership status server-side.

## Local migration procedure

Start the management API with a dedicated, existing database and a role that can create tables and the pgcrypto extension in a trusted public schema. See [local configuration](../development/local-setup.md#configuration). Do not pre-apply SQL files to a fresh database. The gateway and worker do not run migrations.

Before upgrading a populated installation, verify a restorable backup, check the pending migration SQL and plan a maintenance window. The 0002 constraints and indexes can lock tables. Migration 0003 adds `users_email_lower_uidx`; verify no case-insensitive duplicate emails exist in `users` before upgrading from `0002`. Use a local PostgreSQL credential file and the standard `PGHOST`, `PGUSER` and `PGDATABASE` settings with psql. Confirm the target with `psql -X -c '\conninfo'`. For SQLx-managed databases, check the history before and after startup.

```sql
SELECT version, description, installed_on, success
FROM public._sqlx_migrations ORDER BY version;
```

A fresh database should show successful versions 1 through 9. A failed migration leaves earlier successful versions in place. Investigate the error, correct its cause and restart the service. A missing file, failed history entry or checksum mismatch stops startup. Restore the matching build and investigate drift before retrying. Keep 0002, 0003, 0004, 0005, 0006, 0007, 0008 and 0009 when rolling back a compatible binary. Removing those constraints would require a separate security review.

For a database at 0001, check for route/connection mismatches without reading credentials.

```sql
SELECT r.id AS route_id, r.organization_id AS route_owner,
       c.id AS connection_id, c.organization_id AS connection_owner
FROM gateway_routes AS r
JOIN provider_connections AS c ON c.id = r.provider_connection_id
WHERE r.organization_id <> c.organization_id;
```

For a database at 0002, check for case-insensitive duplicate user emails before applying 0003:

```sql
SELECT lower(email) AS normalized_email, count(*)
FROM users
GROUP BY lower(email)
HAVING count(*) > 1;
```

Stop if any rows appear. Confirm the correct relationship with the organization owners and review any correction separately. The migrations never reassign or delete user data.

## Existing manual installations

Use this procedure only for a database created by manually running the original SQL files without SQLx history. Never use it to bypass an existing checksum error. The API refuses to assume that tables with familiar names match the embedded migrations.

1. Stop all writers. Back up the database and rehearse the upgrade on a copy. Verify that the schema corresponds to 0001, 0002, 0003, 0004, 0005, 0006, 0007, 0008 or 0009 and that SQLx history is absent or empty. If earlier files were applied manually, run the preflight queries above, then apply any pending files once with `psql -X -v ON_ERROR_STOP=1 --single-transaction -f <migration.sql>`.
2. Start the same management binary against a separate empty, trusted reference database. Wait for readiness and stop that instance. Verify successful versions 1 through 9 and no others.
3. On the manual installation, a first startup attempt creates an empty `_sqlx_migrations` table and exits on the existing schema. Keep automatic restarts off during adoption. Confirm the history table is empty. If startup fails for another reason, stop and investigate.
4. Compare schema-only dumps of both databases using the same `pg_dump --schema-only --no-owner --no-privileges`. Ignore only the per-run psql restrict tokens. Compare tables, constraints, indexes, extension and migration history table definitions. Review owners and grants separately. Check the six provider slugs and the preflight queries above. Stop on unexplained differences.
5. Only after verifying equivalence, import the reference **history metadata only**. The example uses Bash and libpq service names `reference` and `legacy` configured for the two verified targets. The imported entries use the adoption time and an unknown execution duration of -1.

```bash
history=$(psql -Xq -v ON_ERROR_STOP=1 "service=reference" \
  -c 'COPY (SELECT version, description, success, checksum, -1 FROM public._sqlx_migrations ORDER BY version) TO STDOUT') &&
  printf '%s\n' "$history" |
  psql -X -v ON_ERROR_STOP=1 "service=legacy" \
    -c 'COPY public._sqlx_migrations (version, description, success, checksum, execution_time) FROM STDIN'
```

6. Verify all nine rows against the reference, record the adoption in the maintenance log, restart the management API and confirm readiness and existing data. The [integration suite](../../database/tests/management.py) exercises refusal, schema comparison, history import and restart in isolated PostgreSQL databases.
