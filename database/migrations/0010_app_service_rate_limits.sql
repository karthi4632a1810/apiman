-- APIMAN Application Services selection & per-service rate limits.
-- Preserves existing applications, provider_connections, and application_provider_connections rows.

CREATE TABLE application_services (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    organization_id UUID NOT NULL REFERENCES organizations(id) ON DELETE CASCADE,
    application_id UUID NOT NULL,
    provider_id UUID NOT NULL REFERENCES providers(id) ON DELETE CASCADE,
    provider_connection_id UUID REFERENCES provider_connections(id) ON DELETE SET NULL,
    status TEXT NOT NULL DEFAULT 'active' CHECK (status IN ('active', 'disabled')),
    created_by_user_id UUID REFERENCES users(id) ON DELETE SET NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    UNIQUE (application_id, provider_id),
    FOREIGN KEY (application_id, organization_id)
        REFERENCES applications (id, organization_id) ON DELETE CASCADE
);

CREATE INDEX application_services_org_app_idx
    ON application_services (organization_id, application_id, status);

INSERT INTO application_services (
    organization_id,
    application_id,
    provider_id,
    provider_connection_id,
    status,
    created_by_user_id,
    created_at,
    updated_at
)
SELECT DISTINCT ON (apc.organization_id, apc.application_id, pc.provider_id)
    apc.organization_id,
    apc.application_id,
    pc.provider_id,
    apc.provider_connection_id,
    apc.status,
    apc.created_by_user_id,
    apc.created_at,
    apc.updated_at
FROM application_provider_connections AS apc
JOIN provider_connections AS pc
  ON pc.organization_id = apc.organization_id
 AND pc.id = apc.provider_connection_id
ORDER BY
    apc.organization_id,
    apc.application_id,
    pc.provider_id,
    CASE WHEN apc.status = 'active' THEN 0 ELSE 1 END,
    apc.created_at ASC
ON CONFLICT (application_id, provider_id) DO NOTHING;

DO $$
DECLARE
    con_name TEXT;
BEGIN
    FOR con_name IN
        SELECT c.conname
        FROM pg_constraint AS c
        WHERE c.conrelid = 'usage_policies'::regclass
          AND c.contype = 'c'
          AND pg_get_constraintdef(c.oid) LIKE '%scope_type%'
    LOOP
        EXECUTE format('ALTER TABLE usage_policies DROP CONSTRAINT %I', con_name);
    END LOOP;
END
$$;

ALTER TABLE usage_policies
    ADD CONSTRAINT usage_policies_scope_type_check
        CHECK (scope_type IN (
            'api_key',
            'application',
            'provider_connection',
            'application_service',
            'application_provider_connection'
        )),
    ADD COLUMN requests_per_hour INTEGER
        CHECK (requests_per_hour IS NULL OR requests_per_hour >= 1);
