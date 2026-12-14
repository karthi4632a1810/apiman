-- APIMAN Phase 6: deterministic route/model access policies, rate/quota usage policies, and transactional budget reservations.
-- Preserves all existing tables and rows cleanly.

CREATE TABLE access_policies (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    organization_id UUID NOT NULL REFERENCES organizations(id) ON DELETE CASCADE,
    application_id UUID NOT NULL,
    provider_connection_id UUID NOT NULL,
    allowed_modes TEXT[] NOT NULL DEFAULT ARRAY['transparent', 'unified'],
    allowed_methods TEXT[] NOT NULL DEFAULT ARRAY['GET', 'HEAD', 'POST', 'PUT', 'PATCH', 'DELETE', 'OPTIONS'],
    allowed_routes JSONB NOT NULL DEFAULT '[]'::jsonb,
    denied_routes JSONB NOT NULL DEFAULT '[]'::jsonb,
    allowed_models JSONB NOT NULL DEFAULT '[]'::jsonb,
    denied_models JSONB NOT NULL DEFAULT '[]'::jsonb,
    status TEXT NOT NULL DEFAULT 'active' CHECK (status IN ('active', 'disabled')),
    created_by_user_id UUID REFERENCES users(id) ON DELETE SET NULL,
    updated_by_user_id UUID REFERENCES users(id) ON DELETE SET NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    UNIQUE (organization_id, application_id, provider_connection_id),
    FOREIGN KEY (application_id, organization_id)
        REFERENCES applications (id, organization_id) ON DELETE CASCADE,
    FOREIGN KEY (organization_id, provider_connection_id)
        REFERENCES provider_connections (organization_id, id) ON DELETE CASCADE,
    CONSTRAINT access_policies_allowed_modes_check
        CHECK (cardinality(allowed_modes) >= 1 AND allowed_modes <@ ARRAY['transparent', 'unified']::text[]),
    CONSTRAINT access_policies_allowed_methods_check
        CHECK (cardinality(allowed_methods) >= 1 AND allowed_methods <@ ARRAY['GET', 'HEAD', 'POST', 'PUT', 'PATCH', 'DELETE', 'OPTIONS']::text[]),
    CONSTRAINT access_policies_allowed_routes_array CHECK (jsonb_typeof(allowed_routes) = 'array'),
    CONSTRAINT access_policies_denied_routes_array CHECK (jsonb_typeof(denied_routes) = 'array'),
    CONSTRAINT access_policies_allowed_models_array CHECK (jsonb_typeof(allowed_models) = 'array'),
    CONSTRAINT access_policies_denied_models_array CHECK (jsonb_typeof(denied_models) = 'array')
);

CREATE INDEX access_policies_lookup_idx
    ON access_policies (organization_id, application_id, provider_connection_id)
    WHERE status = 'active';

CREATE TABLE usage_policies (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    organization_id UUID NOT NULL REFERENCES organizations(id) ON DELETE CASCADE,
    scope_type TEXT NOT NULL CHECK (scope_type IN ('api_key', 'application', 'provider_connection')),
    scope_id UUID NOT NULL,
    requests_per_second INTEGER CHECK (requests_per_second IS NULL OR requests_per_second >= 1),
    requests_per_minute INTEGER CHECK (requests_per_minute IS NULL OR requests_per_minute >= 1),
    daily_request_limit BIGINT CHECK (daily_request_limit IS NULL OR daily_request_limit >= 1),
    monthly_request_limit BIGINT CHECK (monthly_request_limit IS NULL OR monthly_request_limit >= 1),
    monthly_budget_microusd BIGINT CHECK (monthly_budget_microusd IS NULL OR monthly_budget_microusd >= 1),
    estimated_request_cost_microusd BIGINT NOT NULL DEFAULT 10000 CHECK (estimated_request_cost_microusd >= 0),
    input_token_cost_microusd_per_1k BIGINT NOT NULL DEFAULT 1000 CHECK (input_token_cost_microusd_per_1k >= 0),
    output_token_cost_microusd_per_1k BIGINT NOT NULL DEFAULT 3000 CHECK (output_token_cost_microusd_per_1k >= 0),
    status TEXT NOT NULL DEFAULT 'active' CHECK (status IN ('active', 'disabled')),
    created_by_user_id UUID REFERENCES users(id) ON DELETE SET NULL,
    updated_by_user_id UUID REFERENCES users(id) ON DELETE SET NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    UNIQUE (organization_id, scope_type, scope_id)
);

CREATE INDEX usage_policies_active_scope_idx
    ON usage_policies (organization_id, scope_type, scope_id)
    WHERE status = 'active';

CREATE TABLE budget_periods (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    organization_id UUID NOT NULL REFERENCES organizations(id) ON DELETE CASCADE,
    usage_policy_id UUID NOT NULL REFERENCES usage_policies(id) ON DELETE CASCADE,
    period_month TEXT NOT NULL CHECK (period_month ~ '^[0-9]{4}-[0-9]{2}$'),
    reserved_microusd BIGINT NOT NULL DEFAULT 0 CHECK (reserved_microusd >= 0),
    settled_microusd BIGINT NOT NULL DEFAULT 0 CHECK (settled_microusd >= 0),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    UNIQUE (usage_policy_id, period_month)
);

CREATE TABLE budget_reservations (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    organization_id UUID NOT NULL REFERENCES organizations(id) ON DELETE CASCADE,
    usage_policy_id UUID NOT NULL REFERENCES usage_policies(id) ON DELETE CASCADE,
    period_month TEXT NOT NULL CHECK (period_month ~ '^[0-9]{4}-[0-9]{2}$'),
    request_id UUID NOT NULL,
    application_id UUID NOT NULL,
    api_key_id UUID NOT NULL,
    provider_connection_id UUID NOT NULL,
    reserved_microusd BIGINT NOT NULL CHECK (reserved_microusd >= 0),
    actual_microusd BIGINT CHECK (actual_microusd IS NULL OR actual_microusd >= 0),
    status TEXT NOT NULL DEFAULT 'reserved' CHECK (status IN ('reserved', 'settled', 'released', 'expired')),
    expires_at TIMESTAMPTZ NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    reconciled_at TIMESTAMPTZ,
    UNIQUE (usage_policy_id, request_id)
);

CREATE INDEX budget_reservations_expiry_idx
    ON budget_reservations (usage_policy_id, period_month, expires_at)
    WHERE status = 'reserved';
