-- Verify Phase 6 access_policies, usage_policies, budget_periods, and budget_reservations constraints.
BEGIN;
DO $test$
DECLARE
    org_a UUID;
    org_b UUID;
    app_a UUID;
    app_b UUID;
    openrouter_id UUID;
    conn_a UUID;
    pol_id UUID;
BEGIN
    SELECT id INTO STRICT openrouter_id FROM providers WHERE slug = 'openrouter';
    INSERT INTO organizations (name, slug) VALUES ('Policy Org A', 'policy-org-a') RETURNING id INTO org_a;
    INSERT INTO organizations (name, slug) VALUES ('Policy Org B', 'policy-org-b') RETURNING id INTO org_b;
    INSERT INTO applications (organization_id, name, slug) VALUES (org_a, 'App A', 'app-a') RETURNING id INTO app_a;
    INSERT INTO applications (organization_id, name, slug) VALUES (org_b, 'App B', 'app-b') RETURNING id INTO app_b;
    INSERT INTO provider_connections (organization_id, provider_id, name, base_url, credential_ciphertext, encryption_key_version)
        VALUES (org_a, openrouter_id, 'Conn A', 'https://openrouter.ai/api', '\x0102'::bytea, 'v1')
        RETURNING id INTO conn_a;

    -- Cross-org access_policy must fail with foreign_key_violation (23503).
    BEGIN
        INSERT INTO access_policies (organization_id, application_id, provider_connection_id)
            VALUES (org_b, app_b, conn_a);
        RAISE EXCEPTION 'Accepted cross-organization access_policy';
    EXCEPTION WHEN foreign_key_violation THEN
        NULL;
    END;

    -- Invalid mode must fail with check_violation.
    BEGIN
        INSERT INTO access_policies (organization_id, application_id, provider_connection_id, allowed_modes)
            VALUES (org_a, app_a, conn_a, ARRAY['unknown']);
        RAISE EXCEPTION 'Accepted invalid allowed_modes';
    EXCEPTION WHEN check_violation THEN
        NULL;
    END;

    -- Non-array route/model JSON must fail.
    BEGIN
        INSERT INTO access_policies (organization_id, application_id, provider_connection_id, denied_models)
            VALUES (org_a, app_a, conn_a, '{}'::jsonb);
        RAISE EXCEPTION 'Accepted object denied_models';
    EXCEPTION WHEN check_violation THEN
        NULL;
    END;

    INSERT INTO access_policies (organization_id, application_id, provider_connection_id, allowed_routes, denied_models)
        VALUES (org_a, app_a, conn_a, '["/v1/*"]'::jsonb, '["bad-model"]'::jsonb);

    -- Invalid scope_type or zero/negative limit on usage_policies must fail.
    BEGIN
        INSERT INTO usage_policies (organization_id, scope_type, scope_id, requests_per_second)
            VALUES (org_a, 'organization', org_a, 5);
        RAISE EXCEPTION 'Accepted unsupported scope_type';
    EXCEPTION WHEN check_violation THEN
        NULL;
    END;

    BEGIN
        INSERT INTO usage_policies (organization_id, scope_type, scope_id, monthly_budget_microusd)
            VALUES (org_a, 'application', app_a, 0);
        RAISE EXCEPTION 'Accepted zero monthly_budget_microusd';
    EXCEPTION WHEN check_violation THEN
        NULL;
    END;

    INSERT INTO usage_policies (organization_id, scope_type, scope_id, requests_per_second, requests_per_hour, monthly_budget_microusd)
        VALUES (org_a, 'application', app_a, 5, 500, 50000)
        RETURNING id INTO pol_id;

    -- Per-application-service policy scope must accept valid hourly/minute rate limits.
    BEGIN
        INSERT INTO usage_policies (organization_id, scope_type, scope_id, requests_per_hour)
            VALUES (org_a, 'application_service', gen_random_uuid(), 0);
        RAISE EXCEPTION 'Accepted zero requests_per_hour';
    EXCEPTION WHEN check_violation THEN
        NULL;
    END;

    INSERT INTO usage_policies (organization_id, scope_type, scope_id, requests_per_minute, requests_per_hour)
        VALUES (org_a, 'application_service', gen_random_uuid(), 1000, 10000);

    -- Duplicate (organization_id, scope_type, scope_id) must fail.
    BEGIN
        INSERT INTO usage_policies (organization_id, scope_type, scope_id, requests_per_second)
            VALUES (org_a, 'application', app_a, 10);
        RAISE EXCEPTION 'Accepted duplicate usage policy scope';
    EXCEPTION WHEN unique_violation THEN
        NULL;
    END;

    -- Period month format & negative reservation checks.
    BEGIN
        INSERT INTO budget_periods (organization_id, usage_policy_id, period_month)
            VALUES (org_a, pol_id, '2026-1');
        RAISE EXCEPTION 'Accepted invalid period_month format';
    EXCEPTION WHEN check_violation THEN
        NULL;
    END;

    INSERT INTO budget_periods (organization_id, usage_policy_id, period_month, reserved_microusd, settled_microusd)
        VALUES (org_a, pol_id, '2026-12', 10000, 0);

    INSERT INTO budget_reservations (
        organization_id, usage_policy_id, period_month, request_id,
        application_id, api_key_id, provider_connection_id,
        reserved_microusd, expires_at
    ) VALUES (
        org_a, pol_id, '2026-12', gen_random_uuid(),
        app_a, gen_random_uuid(), conn_a,
        10000, now() + interval '5 minutes'
    );
END
$test$;
ROLLBACK;
