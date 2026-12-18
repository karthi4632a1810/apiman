-- APIMAN gateway call, WATI template, and failure analytics table.
-- Stores per-request metadata and safe redacted error reasons; never stores secrets or tokens.

CREATE TABLE gateway_request_logs (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    organization_id UUID NOT NULL REFERENCES organizations(id) ON DELETE CASCADE,
    application_id UUID NOT NULL,
    environment_id UUID REFERENCES application_environments(id) ON DELETE SET NULL,
    api_key_id UUID REFERENCES api_keys(id) ON DELETE SET NULL,
    provider_connection_id UUID REFERENCES provider_connections(id) ON DELETE SET NULL,
    request_id UUID NOT NULL,
    correlation_id UUID NOT NULL,
    provider_slug TEXT NOT NULL,
    application_slug TEXT NOT NULL,
    mode TEXT NOT NULL CHECK (mode IN ('transparent', 'unified')),
    method TEXT NOT NULL,
    route_path TEXT NOT NULL,
    template_name TEXT,
    http_status INTEGER NOT NULL CHECK (http_status >= 100 AND http_status <= 599),
    upstream_status INTEGER CHECK (upstream_status IS NULL OR (upstream_status >= 100 AND upstream_status <= 599)),
    success BOOLEAN NOT NULL,
    error_code TEXT,
    failure_reason TEXT,
    latency_ms INTEGER NOT NULL DEFAULT 0 CHECK (latency_ms >= 0),
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    CONSTRAINT gateway_request_logs_app_org_fk
        FOREIGN KEY (application_id, organization_id)
        REFERENCES applications (id, organization_id) ON DELETE CASCADE
);

CREATE INDEX gateway_request_logs_org_created_idx
    ON gateway_request_logs (organization_id, created_at DESC);

CREATE INDEX gateway_request_logs_org_app_created_idx
    ON gateway_request_logs (organization_id, application_id, created_at DESC);

CREATE INDEX gateway_request_logs_org_template_idx
    ON gateway_request_logs (organization_id, provider_slug, template_name, created_at DESC)
    WHERE template_name IS NOT NULL;
