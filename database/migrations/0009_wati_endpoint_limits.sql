-- An app's endpoint limit is shared by all credentials and WATI connections.
CREATE TABLE wati_endpoint_limits (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    organization_id UUID NOT NULL REFERENCES organizations(id) ON DELETE CASCADE,
    application_id UUID NOT NULL,
    operation TEXT NOT NULL CHECK (operation ~ '^[a-z0-9_-]{1,100}$'),
    requests_per_minute INTEGER NOT NULL CHECK (requests_per_minute BETWEEN 1 AND 1000000),
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    UNIQUE (application_id, operation),
    FOREIGN KEY (application_id, organization_id) REFERENCES applications (id, organization_id) ON DELETE CASCADE
);

CREATE INDEX gateway_request_logs_wati_operation_idx
    ON gateway_request_logs (organization_id, application_id, method, route_path, created_at DESC)
    WHERE provider_slug = 'wati';
