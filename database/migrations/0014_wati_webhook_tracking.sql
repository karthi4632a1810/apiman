-- WATI message ID correlation and global webhook delivery tracking.
-- Stores technical IDs and delivery statuses without storing phone numbers or message text.

ALTER TABLE gateway_request_logs
    ADD COLUMN delivery_status TEXT,
    ADD COLUMN wati_local_message_id TEXT,
    ADD COLUMN wati_message_id TEXT,
    ADD COLUMN whatsapp_message_id TEXT,
    ADD COLUMN delivery_failed_code TEXT,
    ADD COLUMN delivery_failed_detail TEXT,
    ADD COLUMN last_webhook_event TEXT,
    ADD COLUMN webhook_received_at TIMESTAMPTZ;

CREATE INDEX gateway_request_logs_request_id_idx
    ON gateway_request_logs (request_id);

CREATE INDEX gateway_request_logs_org_wati_delivery_idx
    ON gateway_request_logs (organization_id, provider_slug, delivery_status, created_at DESC)
    WHERE delivery_status IS NOT NULL;

CREATE TABLE gateway_wati_messages (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    organization_id UUID NOT NULL REFERENCES organizations(id) ON DELETE CASCADE,
    application_id UUID NOT NULL REFERENCES applications(id) ON DELETE CASCADE,
    request_id UUID NOT NULL,
    provider_connection_id UUID REFERENCES provider_connections(id) ON DELETE SET NULL,
    template_name TEXT,
    local_message_id TEXT,
    wati_message_id TEXT,
    whatsapp_message_id TEXT,
    delivery_status TEXT NOT NULL DEFAULT 'queued',
    failed_code TEXT,
    failed_detail TEXT,
    last_event_type TEXT,
    last_event_at TIMESTAMPTZ,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE INDEX gateway_wati_messages_local_id_idx
    ON gateway_wati_messages (local_message_id)
    WHERE local_message_id IS NOT NULL;

CREATE INDEX gateway_wati_messages_wati_id_idx
    ON gateway_wati_messages (wati_message_id)
    WHERE wati_message_id IS NOT NULL;

CREATE INDEX gateway_wati_messages_wa_id_idx
    ON gateway_wati_messages (whatsapp_message_id)
    WHERE whatsapp_message_id IS NOT NULL;

CREATE INDEX gateway_wati_messages_request_idx
    ON gateway_wati_messages (request_id);

CREATE INDEX gateway_wati_messages_org_app_created_idx
    ON gateway_wati_messages (organization_id, application_id, created_at DESC);

CREATE TABLE wati_webhook_events (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    organization_id UUID REFERENCES organizations(id) ON DELETE CASCADE,
    application_id UUID REFERENCES applications(id) ON DELETE SET NULL,
    request_id UUID,
    provider_connection_id UUID REFERENCES provider_connections(id) ON DELETE SET NULL,
    event_type TEXT NOT NULL,
    status_string TEXT,
    normalized_status TEXT,
    local_message_id TEXT,
    wati_message_id TEXT,
    whatsapp_message_id TEXT,
    conversation_id TEXT,
    ticket_id TEXT,
    template_name TEXT,
    failed_code TEXT,
    failed_detail TEXT,
    received_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE INDEX wati_webhook_events_org_received_idx
    ON wati_webhook_events (organization_id, received_at DESC);

CREATE INDEX wati_webhook_events_app_received_idx
    ON wati_webhook_events (application_id, received_at DESC);

CREATE INDEX wati_webhook_events_local_id_idx
    ON wati_webhook_events (local_message_id)
    WHERE local_message_id IS NOT NULL;

CREATE INDEX wati_webhook_events_wati_id_idx
    ON wati_webhook_events (wati_message_id)
    WHERE wati_message_id IS NOT NULL;
