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
echo "Migration checks passed"
