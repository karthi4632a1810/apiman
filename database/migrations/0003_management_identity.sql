-- APIMAN Phase 2A: management identity, bootstrap singleton, sessions, and audit extensions.
-- Preserves existing users, organizations, memberships, and role names.

ALTER TABLE users
    ADD COLUMN platform_role TEXT NOT NULL DEFAULT 'user'
        CHECK (platform_role IN ('user', 'super_admin')),
    ADD COLUMN password_updated_at TIMESTAMPTZ;

CREATE UNIQUE INDEX users_email_lower_uidx ON users (lower(email));

ALTER TABLE organization_memberships
    DROP CONSTRAINT organization_memberships_role_check,
    ADD CONSTRAINT organization_memberships_role_check
        CHECK (role IN ('owner', 'admin', 'developer', 'analyst', 'viewer')),
    ADD COLUMN status TEXT NOT NULL DEFAULT 'active'
        CHECK (status IN ('active', 'disabled')),
    ADD COLUMN updated_at TIMESTAMPTZ NOT NULL DEFAULT now();

CREATE INDEX organization_memberships_user_idx
    ON organization_memberships (user_id, status);

CREATE TABLE system_bootstrap (
    singleton BOOLEAN PRIMARY KEY DEFAULT TRUE CHECK (singleton),
    initial_organization_id UUID NOT NULL REFERENCES organizations(id) ON DELETE RESTRICT,
    initial_admin_user_id UUID NOT NULL REFERENCES users(id) ON DELETE RESTRICT,
    bootstrapped_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TABLE management_sessions (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    user_id UUID NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    active_organization_id UUID REFERENCES organizations(id) ON DELETE SET NULL,
    token_hash BYTEA NOT NULL UNIQUE CHECK (octet_length(token_hash) = 32),
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    last_seen_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    idle_expires_at TIMESTAMPTZ NOT NULL,
    absolute_expires_at TIMESTAMPTZ NOT NULL,
    revoked_at TIMESTAMPTZ,
    revocation_reason TEXT,
    CHECK (idle_expires_at <= absolute_expires_at),
    CHECK (absolute_expires_at > created_at)
);

CREATE INDEX management_sessions_user_active_idx
    ON management_sessions (user_id, revoked_at, idle_expires_at);

CREATE INDEX management_sessions_expiry_idx
    ON management_sessions (absolute_expires_at)
    WHERE revoked_at IS NULL;

ALTER TABLE audit_logs
    ADD COLUMN correlation_id TEXT;

CREATE INDEX audit_logs_actor_created_idx
    ON audit_logs (actor_user_id, created_at DESC);

CREATE INDEX audit_logs_action_created_idx
    ON audit_logs (action, created_at DESC);
