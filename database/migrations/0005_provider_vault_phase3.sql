-- APIMAN Phase 3: six-provider catalog, provider connection vault metadata, and application connection assignments.
-- Preserves existing providers and provider_connections rows.

ALTER TABLE providers
    ADD COLUMN adapter_key TEXT NOT NULL DEFAULT 'custom',
    ADD COLUMN category TEXT NOT NULL DEFAULT 'ai',
    ADD COLUMN auth_scheme TEXT NOT NULL DEFAULT 'bearer_header',
    ADD COLUMN default_base_url TEXT,
    ADD COLUMN capabilities JSONB NOT NULL DEFAULT '{}'::jsonb;

UPDATE providers
SET adapter_key = 'wati',
    category = 'messaging',
    auth_scheme = 'bearer_header',
    capabilities = '{"transparent_proxy":true,"unified_chat":false,"streaming":false,"usage_extraction":false}'::jsonb
WHERE slug = 'wati';

UPDATE providers
SET adapter_key = 'openrouter',
    category = 'ai',
    auth_scheme = 'bearer_header',
    default_base_url = 'https://openrouter.ai/api',
    capabilities = '{"transparent_proxy":true,"unified_chat":true,"streaming":true,"usage_extraction":true}'::jsonb
WHERE slug = 'openrouter';

UPDATE providers
SET adapter_key = 'sarvam',
    category = 'ai',
    auth_scheme = 'sarvam_subscription_header',
    default_base_url = 'https://api.sarvam.ai',
    capabilities = '{"transparent_proxy":true,"unified_chat":false,"streaming":false,"usage_extraction":true}'::jsonb
WHERE slug = 'sarvam';

UPDATE providers
SET adapter_key = 'gemini',
    category = 'ai',
    auth_scheme = 'gemini_api_key_header',
    default_base_url = 'https://generativelanguage.googleapis.com',
    capabilities = '{"transparent_proxy":true,"unified_chat":true,"streaming":true,"usage_extraction":true}'::jsonb
WHERE slug = 'gemini';

INSERT INTO providers (slug, display_name, adapter_key, category, auth_scheme, default_base_url, capabilities) VALUES
    (
        'openai',
        'OpenAI',
        'openai',
        'ai',
        'bearer_header',
        'https://api.openai.com',
        '{"transparent_proxy":true,"unified_chat":true,"streaming":true,"usage_extraction":true}'::jsonb
    ),
    (
        'openai-compatible',
        'OpenAI-Compatible',
        'openai_compatible',
        'ai',
        'bearer_header',
        NULL,
        '{"transparent_proxy":true,"unified_chat":true,"streaming":true,"usage_extraction":true}'::jsonb
    )
ON CONFLICT (slug) DO NOTHING;

ALTER TABLE provider_connections
    ADD COLUMN base_url TEXT,
    ADD COLUMN credential_version INTEGER NOT NULL DEFAULT 1 CHECK (credential_version >= 1),
    ADD COLUMN credential_rotated_at TIMESTAMPTZ,
    ADD COLUMN last_tested_at TIMESTAMPTZ,
    ADD COLUMN last_test_status TEXT CHECK (last_test_status IN ('ok', 'failed')),
    ADD COLUMN last_test_http_status INTEGER,
    ADD COLUMN created_by_user_id UUID REFERENCES users(id) ON DELETE SET NULL,
    ADD COLUMN updated_by_user_id UUID REFERENCES users(id) ON DELETE SET NULL,
    ADD CONSTRAINT provider_connections_config_object_check CHECK (jsonb_typeof(config) = 'object'),
    ADD CONSTRAINT provider_connections_ciphertext_nonempty_check CHECK (octet_length(credential_ciphertext) > 0);

CREATE INDEX provider_connections_org_provider_idx
    ON provider_connections (organization_id, provider_id, status);

CREATE TABLE application_provider_connections (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    organization_id UUID NOT NULL REFERENCES organizations(id) ON DELETE CASCADE,
    application_id UUID NOT NULL,
    provider_connection_id UUID NOT NULL,
    status TEXT NOT NULL DEFAULT 'active' CHECK (status IN ('active', 'disabled')),
    created_by_user_id UUID REFERENCES users(id) ON DELETE SET NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    UNIQUE (application_id, provider_connection_id),
    FOREIGN KEY (application_id, organization_id)
        REFERENCES applications (id, organization_id) ON DELETE CASCADE,
    FOREIGN KEY (organization_id, provider_connection_id)
        REFERENCES provider_connections (organization_id, id) ON DELETE CASCADE
);

CREATE INDEX app_provider_connections_org_app_idx
    ON application_provider_connections (organization_id, application_id, status);
