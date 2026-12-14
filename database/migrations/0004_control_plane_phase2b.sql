-- APIMAN Phase 2B: control-plane organization, environment, and scoped API key lifecycle extensions.
-- Preserves existing applications, environments, api_keys, and audit logs.

ALTER TABLE application_environments
    ADD COLUMN updated_at TIMESTAMPTZ NOT NULL DEFAULT now();

ALTER TABLE api_keys
    ADD COLUMN created_by_user_id UUID REFERENCES users(id) ON DELETE SET NULL,
    ADD COLUMN revoked_by_user_id UUID REFERENCES users(id) ON DELETE SET NULL,
    ADD COLUMN rotated_from_key_id UUID REFERENCES api_keys(id) ON DELETE SET NULL,
    ADD COLUMN revocation_reason TEXT,
    ADD CONSTRAINT api_keys_scopes_array_check CHECK (jsonb_typeof(scopes) = 'array'),
    ADD CONSTRAINT api_keys_revoked_consistency_check CHECK ((status = 'revoked') = (revoked_at IS NOT NULL));

CREATE INDEX applications_org_status_idx
    ON applications (organization_id, status, created_at DESC);

CREATE INDEX api_keys_env_status_idx
    ON api_keys (environment_id, status, created_at DESC);

CREATE INDEX api_keys_rotated_from_idx
    ON api_keys (rotated_from_key_id)
    WHERE rotated_from_key_id IS NOT NULL;
