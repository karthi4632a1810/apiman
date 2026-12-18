-- Verify gateway_request_logs tenant composite FK, mode, status, and latency checks.
BEGIN;
DO $test$
DECLARE
    org_a UUID;
    org_b UUID;
    app_a UUID;
    app_b UUID;
BEGIN
    INSERT INTO organizations (name, slug) VALUES ('Analytics Org A', 'analytics-org-a') RETURNING id INTO org_a;
    INSERT INTO organizations (name, slug) VALUES ('Analytics Org B', 'analytics-org-b') RETURNING id INTO org_b;
    INSERT INTO applications (organization_id, name, slug) VALUES (org_a, 'IP Report', 'ipreport') RETURNING id INTO app_a;
    INSERT INTO applications (organization_id, name, slug) VALUES (org_b, 'Other App', 'other-app') RETURNING id INTO app_b;

    -- Cross-org application reference must fail with foreign_key_violation (23503).
    BEGIN
        INSERT INTO gateway_request_logs (
            organization_id, application_id, request_id, correlation_id,
            provider_slug, application_slug, mode, method, route_path,
            http_status, success
        ) VALUES (
            org_b, app_a, gen_random_uuid(), gen_random_uuid(),
            'wati', 'ipreport', 'transparent', 'POST', '/api/v1/sendTemplateMessage',
            200, true
        );
        RAISE EXCEPTION 'Accepted cross-organization gateway_request_logs row';
    EXCEPTION WHEN foreign_key_violation THEN
        NULL;
    END;

    -- Invalid mode or negative latency must fail.
    BEGIN
        INSERT INTO gateway_request_logs (
            organization_id, application_id, request_id, correlation_id,
            provider_slug, application_slug, mode, method, route_path,
            http_status, success, latency_ms
        ) VALUES (
            org_a, app_a, gen_random_uuid(), gen_random_uuid(),
            'wati', 'ipreport', 'custom', 'POST', '/api/v1/sendTemplateMessage',
            200, true, 12
        );
        RAISE EXCEPTION 'Accepted invalid mode in gateway_request_logs';
    EXCEPTION WHEN check_violation THEN
        NULL;
    END;

    BEGIN
        INSERT INTO gateway_request_logs (
            organization_id, application_id, request_id, correlation_id,
            provider_slug, application_slug, mode, method, route_path,
            http_status, success, latency_ms
        ) VALUES (
            org_a, app_a, gen_random_uuid(), gen_random_uuid(),
            'wati', 'ipreport', 'transparent', 'POST', '/api/v1/sendTemplateMessage',
            200, true, -1
        );
        RAISE EXCEPTION 'Accepted negative latency in gateway_request_logs';
    EXCEPTION WHEN check_violation THEN
        NULL;
    END;

    INSERT INTO gateway_request_logs (
        organization_id, application_id, request_id, correlation_id,
        provider_slug, application_slug, mode, method, route_path,
        template_name, http_status, upstream_status, success, latency_ms
    ) VALUES (
        org_a, app_a, gen_random_uuid(), gen_random_uuid(),
        'wati', 'ipreport', 'transparent', 'POST', '/api/v1/sendTemplateMessage',
        'ip_alert_v1', 200, 200, true, 42
    );
END
$test$;
ROLLBACK;
