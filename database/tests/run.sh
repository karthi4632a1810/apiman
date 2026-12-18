#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")"

# Never connect to a developer's DATABASE_URL or Compose volumes.
password=$(openssl rand -hex 32)
db=$(POSTGRES_PASSWORD="$password" docker run -d --rm --network none \
    --tmpfs /var/lib/postgresql/data -e POSTGRES_PASSWORD postgres:17-alpine)
trap 'docker stop "$db" >/dev/null' EXIT

for attempt in {1..60}; do
    # Only the final post-init server listens on TCP.
    if docker exec "$db" pg_isready -q -h 127.0.0.1 -U postgres; then
        break
    fi
    if [[ $attempt == 60 ]]; then
        echo "PostgreSQL did not become ready within 60 attempts" >&2
        exit 1
    fi
    sleep 1
done

run_sql() {
    docker exec -i "$db" psql -X -v ON_ERROR_STOP=1 -U postgres "$@"
}

for migration in ../migrations/*.sql; do
    echo "Applying $migration"
    run_sql --single-transaction -f - < "$migration"
done
for test in ./*.sql; do
    echo "Checking $test"
    run_sql -f - < "$test"
done

echo "Checking upgrade from 0001 with an existing foreign connection"
run_sql -c 'CREATE DATABASE legacy'
legacy_sql() {
    run_sql -d legacy --single-transaction -f - "$@"
}
legacy_sql < ../migrations/0001_initial_control_plane.sql
legacy_sql < fixtures/mismatched_route.sql
upgrade=../migrations/0002_route_connection_organization.sql
if output=$(legacy_sql -v VERBOSITY=verbose < "$upgrade" 2>&1); then
    echo "Upgrade unexpectedly accepted a mismatched route" >&2
    exit 1
fi
if [[ $output != *23503*gateway_routes_connection_org_fk* ]]; then
    echo "$output" >&2
    exit 1
fi

# Check transaction rollback before correcting the synthetic fixture and retrying.
legacy_sql <<'SQL'
DO $$
BEGIN
    IF (SELECT count(*) FROM gateway_routes) <> 1
       OR EXISTS (SELECT FROM pg_constraint WHERE conname = 'provider_connections_organization_id_key')
       OR NOT EXISTS (SELECT FROM pg_constraint WHERE conname = 'gateway_routes_provider_connection_id_fkey')
    THEN
        RAISE EXCEPTION 'Failed migration did not roll back cleanly';
    END IF;
END
$$;
UPDATE gateway_routes SET organization_id = (SELECT organization_id FROM provider_connections);
SQL
legacy_sql < "$upgrade"
if [[ $(run_sql -d legacy -Atc 'SELECT count(*) FROM gateway_routes') != 1 ]]; then
    echo "Upgrade did not preserve the valid route" >&2
    exit 1
fi

echo "Checking upgrade from 0002 to 0003 with existing memberships"
run_sql -c 'CREATE DATABASE upgrade_0003'
u3_sql() {
    run_sql -d upgrade_0003 --single-transaction -f - "$@"
}
u3_sql < ../migrations/0001_initial_control_plane.sql
u3_sql < ../migrations/0002_route_connection_organization.sql
u3_sql <<'SQL'
WITH org AS (
    INSERT INTO organizations (name, slug) VALUES ('Existing Org', 'existing-org') RETURNING id
), u AS (
    INSERT INTO users (email, display_name, status)
    VALUES
        ('owner@existing.test', 'Owner', 'active'),
        ('admin@existing.test', 'Admin', 'active'),
        ('dev@existing.test', 'Dev', 'invited'),
        ('viewer@existing.test', 'Viewer', 'disabled')
    RETURNING id, email
)
INSERT INTO organization_memberships (organization_id, user_id, role)
SELECT org.id, u.id,
    CASE u.email
        WHEN 'owner@existing.test' THEN 'owner'
        WHEN 'admin@existing.test' THEN 'admin'
        WHEN 'dev@existing.test' THEN 'developer'
        ELSE 'viewer'
    END
FROM org CROSS JOIN u;
SQL
u3_sql < ../migrations/0003_management_identity.sql
u3_sql <<'SQL'
DO $$
BEGIN
    IF (SELECT count(*) FROM users WHERE platform_role = 'user') <> 4
       OR (SELECT count(*) FROM organization_memberships WHERE status = 'active') <> 4
       OR (SELECT string_agg(role, ',' ORDER BY role) FROM organization_memberships) <> 'admin,developer,owner,viewer'
    THEN
        RAISE EXCEPTION 'Upgrade 0003 did not preserve existing users or membership roles';
    END IF;
END
$$;
SQL

echo "Checking upgrade from 0003 to 0004 with existing applications and API keys"
run_sql -c 'CREATE DATABASE upgrade_0004'
u4_sql() {
    run_sql -d upgrade_0004 --single-transaction -f - "$@"
}
u4_sql < ../migrations/0001_initial_control_plane.sql
u4_sql < ../migrations/0002_route_connection_organization.sql
u4_sql < ../migrations/0003_management_identity.sql
u4_sql <<'SQL'
WITH org AS (
    INSERT INTO organizations (name, slug) VALUES ('Existing Keys Org', 'existing-keys-org') RETURNING id
), app AS (
    INSERT INTO applications (organization_id, name, slug)
    SELECT id, 'Legacy App', 'legacy-app' FROM org RETURNING id
), env AS (
    INSERT INTO application_environments (application_id, name)
    SELECT id, 'production' FROM app RETURNING id, application_id
)
INSERT INTO api_keys (application_id, environment_id, name, key_prefix, key_hash, scopes, status, revoked_at)
SELECT
    env.application_id,
    env.id,
    v.name,
    v.prefix,
    v.hash,
    '["proxy:read"]'::jsonb,
    v.status,
    v.revoked_at
FROM env
CROSS JOIN (
    VALUES
        ('Active Key', 'apm_prd_legacy01', 'hmac-sha256-v1:legacy1', 'active', NULL::timestamptz),
        ('Revoked Key', 'apm_prd_legacy02', 'hmac-sha256-v1:legacy2', 'revoked', now())
) AS v(name, prefix, hash, status, revoked_at);
SQL
u4_sql < ../migrations/0004_control_plane_phase2b.sql
u4_sql <<'SQL'
DO $$
BEGIN
    IF (SELECT count(*) FROM api_keys) <> 2
       OR (SELECT count(*) FROM application_environments WHERE updated_at IS NOT NULL) <> 1
    THEN
        RAISE EXCEPTION 'Upgrade 0004 did not preserve existing applications, environments, or keys';
    END IF;
END
$$;
SQL

echo "Checking upgrade from 0004 to 0005 with existing provider connections"
run_sql -c 'CREATE DATABASE upgrade_0005'
u5_sql() {
    run_sql -d upgrade_0005 --single-transaction -f - "$@"
}
u5_sql < ../migrations/0001_initial_control_plane.sql
u5_sql < ../migrations/0002_route_connection_organization.sql
u5_sql < ../migrations/0003_management_identity.sql
u5_sql < ../migrations/0004_control_plane_phase2b.sql
u5_sql <<'SQL'
WITH org AS (
    INSERT INTO organizations (name, slug) VALUES ('Existing Vault Org', 'existing-vault-org') RETURNING id
), p AS (
    SELECT id FROM providers WHERE slug = 'openrouter'
)
INSERT INTO provider_connections (organization_id, provider_id, name, credential_ciphertext, encryption_key_version)
SELECT org.id, p.id, 'Legacy Connection', '\xdeadbeef'::bytea, 'v1'
FROM org CROSS JOIN p;
SQL
u5_sql < ../migrations/0005_provider_vault_phase3.sql
u5_sql <<'SQL'
DO $$
BEGIN
    IF (SELECT count(*) FROM providers) <> 6
       OR (SELECT count(*) FROM provider_connections WHERE credential_version = 1) <> 1
    THEN
        RAISE EXCEPTION 'Upgrade 0005 did not expand providers or preserve existing provider_connections';
    END IF;
END
$$;
SQL

echo "Checking upgrade from 0005 to 0006 with existing Sarvam connections"
run_sql -c 'CREATE DATABASE upgrade_0006'
u6_sql() {
    run_sql -d upgrade_0006 --single-transaction -f - "$@"
}
u6_sql < ../migrations/0001_initial_control_plane.sql
u6_sql < ../migrations/0002_route_connection_organization.sql
u6_sql < ../migrations/0003_management_identity.sql
u6_sql < ../migrations/0004_control_plane_phase2b.sql
u6_sql < ../migrations/0005_provider_vault_phase3.sql
u6_sql <<'SQL'
WITH org AS (
    INSERT INTO organizations (name, slug) VALUES ('Existing Sarvam Org', 'existing-sarvam-org') RETURNING id
), p AS (
    SELECT id FROM providers WHERE slug = 'sarvam'
)
INSERT INTO provider_connections (organization_id, provider_id, name, base_url, credential_ciphertext, encryption_key_version)
SELECT org.id, p.id, 'Legacy Sarvam', 'https://api.sarvam.ai', '\xdeadbeef'::bytea, 'v1'
FROM org CROSS JOIN p;
SQL
u6_sql < ../migrations/0006_sarvam_unified_chat_phase5.sql
u6_sql <<'SQL'
DO $$
BEGIN
    IF NOT EXISTS (
        SELECT 1 FROM providers
        WHERE slug = 'sarvam'
          AND (capabilities->>'unified_chat')::boolean = true
          AND (capabilities->>'streaming')::boolean = true
          AND (capabilities->>'transparent_proxy')::boolean = true
          AND (capabilities->>'usage_extraction')::boolean = true
    ) OR (SELECT count(*) FROM provider_connections WHERE name = 'Legacy Sarvam') <> 1 THEN
        RAISE EXCEPTION 'Upgrade 0006 did not enable Sarvam unified chat cleanly';
    END IF;
END
$$;
SQL

echo "Checking upgrade from 0006 to 0007 with existing apps and policies"
run_sql -c 'CREATE DATABASE upgrade_0007'
u7_sql() {
    run_sql -d upgrade_0007 --single-transaction -f - "$@"
}
u7_sql < ../migrations/0001_initial_control_plane.sql
u7_sql < ../migrations/0002_route_connection_organization.sql
u7_sql < ../migrations/0003_management_identity.sql
u7_sql < ../migrations/0004_control_plane_phase2b.sql
u7_sql < ../migrations/0005_provider_vault_phase3.sql
u7_sql < ../migrations/0006_sarvam_unified_chat_phase5.sql
u7_sql <<'SQL'
INSERT INTO organizations (name, slug) VALUES ('Upgrade Phase6 Org', 'upgrade-phase6-org');
SQL
u7_sql < ../migrations/0007_policies_and_budgets_phase6.sql
u7_sql <<'SQL'
DO $$
BEGIN
    IF (SELECT count(*) FROM organizations WHERE slug = 'upgrade-phase6-org') <> 1
       OR to_regclass('public.access_policies') IS NULL
       OR to_regclass('public.usage_policies') IS NULL
       OR to_regclass('public.budget_periods') IS NULL
       OR to_regclass('public.budget_reservations') IS NULL
    THEN
        RAISE EXCEPTION 'Upgrade 0007 did not preserve organizations or create policy/budget tables';
    END IF;
END
$$;
SQL
echo "Checking upgrade from 0007 to 0008 with existing apps"
run_sql -c 'CREATE DATABASE upgrade_0008'
u8_sql() {
    run_sql -d upgrade_0008 --single-transaction -f - "$@"
}
u8_sql < ../migrations/0001_initial_control_plane.sql
u8_sql < ../migrations/0002_route_connection_organization.sql
u8_sql < ../migrations/0003_management_identity.sql
u8_sql < ../migrations/0004_control_plane_phase2b.sql
u8_sql < ../migrations/0005_provider_vault_phase3.sql
u8_sql < ../migrations/0006_sarvam_unified_chat_phase5.sql
u8_sql < ../migrations/0007_policies_and_budgets_phase6.sql
u8_sql <<'SQL'
INSERT INTO organizations (name, slug) VALUES ('Upgrade Analytics Org', 'upgrade-analytics-org');
SQL
u8_sql < ../migrations/0008_gateway_request_analytics.sql
u8_sql <<'SQL'
DO $$
BEGIN
    IF (SELECT count(*) FROM organizations WHERE slug = 'upgrade-analytics-org') <> 1
       OR to_regclass('public.gateway_request_logs') IS NULL
    THEN
        RAISE EXCEPTION 'Upgrade 0008 did not preserve organizations or create gateway_request_logs';
    END IF;
END
$$;
SQL
echo "Checking upgrade from 0009 to 0010 preserves service assignments"
run_sql -c 'CREATE DATABASE upgrade_0010'
u10_sql() {
    run_sql -d upgrade_0010 --single-transaction -f - "$@"
}
u10_sql < ../migrations/0001_initial_control_plane.sql
u10_sql < ../migrations/0002_route_connection_organization.sql
u10_sql < ../migrations/0003_management_identity.sql
u10_sql < ../migrations/0004_control_plane_phase2b.sql
u10_sql < ../migrations/0005_provider_vault_phase3.sql
u10_sql < ../migrations/0006_sarvam_unified_chat_phase5.sql
u10_sql < ../migrations/0007_policies_and_budgets_phase6.sql
u10_sql < ../migrations/0008_gateway_request_analytics.sql
u10_sql < ../migrations/0009_wati_endpoint_limits.sql
u10_sql <<'SQL'
INSERT INTO organizations (id, name, slug)
VALUES ('11111111-1111-1111-1111-111111111111', 'Upgrade AppSvc Org', 'upgrade-appsvc-org');
INSERT INTO applications (id, organization_id, name, slug)
VALUES ('22222222-2222-2222-2222-222222222222', '11111111-1111-1111-1111-111111111111', 'Billing App', 'billing-app');
INSERT INTO provider_connections (id, organization_id, provider_id, name, base_url, credential_ciphertext, encryption_key_version)
SELECT '33333333-3333-3333-3333-333333333333', '11111111-1111-1111-1111-111111111111', id, 'WATI Conn', 'https://live-mt-server.wati.io', '\x0102'::bytea, 'v1'
FROM providers WHERE slug = 'wati';
INSERT INTO application_provider_connections (organization_id, application_id, provider_connection_id, status)
VALUES ('11111111-1111-1111-1111-111111111111', '22222222-2222-2222-2222-222222222222', '33333333-3333-3333-3333-333333333333', 'active');
SQL
u10_sql < ../migrations/0010_app_service_rate_limits.sql
u10_sql <<'SQL'
DO $$
BEGIN
    IF (SELECT count(*) FROM application_services
        WHERE organization_id = '11111111-1111-1111-1111-111111111111'
          AND application_id = '22222222-2222-2222-2222-222222222222'
          AND status = 'active') <> 1
    THEN
        RAISE EXCEPTION 'Upgrade 0010 did not backfill application_services';
    END IF;
END
$$;
SQL
echo "Migration checks passed"
