-- APIMAN Super Admin UI activity, menu dwell, presence tracking, and structured audit filters.

ALTER TABLE audit_logs
    ADD COLUMN category TEXT,
    ADD COLUMN menu TEXT,
    ADD COLUMN service_slug TEXT,
    ADD COLUMN application_id UUID REFERENCES applications(id) ON DELETE SET NULL,
    ADD COLUMN application_name TEXT,
    ADD COLUMN tab_state TEXT CHECK (tab_state IS NULL OR tab_state IN ('live', 'inactive')),
    ADD COLUMN duration_seconds BIGINT CHECK (duration_seconds IS NULL OR duration_seconds >= 0);

CREATE INDEX audit_logs_org_cat_id_idx
    ON audit_logs (organization_id, category, id DESC);

CREATE INDEX audit_logs_org_menu_id_idx
    ON audit_logs (organization_id, menu, id DESC);

CREATE INDEX audit_logs_org_service_id_idx
    ON audit_logs (organization_id, service_slug, id DESC);

CREATE INDEX audit_logs_org_app_id_idx
    ON audit_logs (organization_id, application_id, id DESC);

CREATE TABLE admin_presence_sessions (
    session_id UUID PRIMARY KEY REFERENCES management_sessions(id) ON DELETE CASCADE,
    organization_id UUID NOT NULL REFERENCES organizations(id) ON DELETE CASCADE,
    user_id UUID NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    current_menu TEXT NOT NULL DEFAULT 'overview',
    menu_entered_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    tab_state TEXT NOT NULL DEFAULT 'live' CHECK (tab_state IN ('live', 'inactive')),
    state_changed_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    live_seconds_total BIGINT NOT NULL DEFAULT 0 CHECK (live_seconds_total >= 0),
    inactive_seconds_total BIGINT NOT NULL DEFAULT 0 CHECK (inactive_seconds_total >= 0),
    current_service_slug TEXT,
    current_application_id UUID REFERENCES applications(id) ON DELETE SET NULL,
    current_application_name TEXT,
    last_heartbeat_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE INDEX admin_presence_org_updated_idx
    ON admin_presence_sessions (organization_id, updated_at DESC);
