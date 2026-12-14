-- Verify Phase 2B application environment, API key scope/revocation, and composite FK constraints.
BEGIN;
DO $test$
DECLARE
    org_id UUID;
    user_id UUID;
    app_a UUID;
    app_b UUID;
    env_a UUID;
    env_b UUID;
    first_key UUID;
BEGIN
    INSERT INTO organizations (name, slug) VALUES ('Keys Org', 'keys-org') RETURNING id INTO org_id;
    INSERT INTO users (email, display_name, status)
        VALUES ('dev@keys.test', 'Key Dev', 'active')
        RETURNING id INTO user_id;
    INSERT INTO applications (organization_id, name, slug)
        VALUES (org_id, 'App A', 'app-a')
        RETURNING id INTO app_a;
    INSERT INTO applications (organization_id, name, slug)
        VALUES (org_id, 'App B', 'app-b')
        RETURNING id INTO app_b;
    INSERT INTO application_environments (application_id, name)
        VALUES (app_a, 'production')
        RETURNING id INTO env_a;
    INSERT INTO application_environments (application_id, name)
        VALUES (app_b, 'staging')
        RETURNING id INTO env_b;

    -- Non-array scopes must fail.
    BEGIN
        INSERT INTO api_keys (application_id, environment_id, name, key_prefix, key_hash, scopes)
            VALUES (app_a, env_a, 'Bad Scopes', 'apm_prd_12345678', 'hash-bad-scopes', '{}'::jsonb);
        RAISE EXCEPTION 'Accepted object scopes on api_keys';
    EXCEPTION WHEN check_violation THEN
        NULL;
    END;

    -- Revoked status without revoked_at must fail.
    BEGIN
        INSERT INTO api_keys (application_id, environment_id, name, key_prefix, key_hash, status)
            VALUES (app_a, env_a, 'Bad Revoke', 'apm_prd_12345678', 'hash-bad-revoke', 'revoked');
        RAISE EXCEPTION 'Accepted revoked status without revoked_at';
    EXCEPTION WHEN check_violation THEN
        NULL;
    END;

    -- Active status with revoked_at must fail.
    BEGIN
        INSERT INTO api_keys (application_id, environment_id, name, key_prefix, key_hash, status, revoked_at)
            VALUES (app_a, env_a, 'Bad Active', 'apm_prd_12345678', 'hash-bad-active', 'active', now());
        RAISE EXCEPTION 'Accepted active status with revoked_at';
    EXCEPTION WHEN check_violation THEN
        NULL;
    END;

    -- Mismatched (environment_id, application_id) must fail composite foreign key.
    BEGIN
        INSERT INTO api_keys (application_id, environment_id, name, key_prefix, key_hash, scopes)
            VALUES (app_a, env_b, 'Cross Env', 'apm_stg_12345678', 'hash-cross-env', '["proxy:read"]'::jsonb);
        RAISE EXCEPTION 'Accepted api_key referencing another application environment';
    EXCEPTION WHEN foreign_key_violation THEN
        NULL;
    END;

    -- Valid active, rotated, and revoked keys succeed.
    INSERT INTO api_keys (
        application_id, environment_id, name, key_prefix, key_hash, scopes, status, created_by_user_id, revoked_at, revoked_by_user_id, revocation_reason
    ) VALUES (
        app_a, env_a, 'Initial Key', 'apm_prd_aaaaaaaa', 'hmac-sha256-v1:1111', '["chat:completions"]'::jsonb, 'revoked', user_id, now(), user_id, 'rotated'
    ) RETURNING id INTO first_key;

    INSERT INTO api_keys (
        application_id, environment_id, name, key_prefix, key_hash, scopes, status, created_by_user_id, rotated_from_key_id
    ) VALUES (
        app_a, env_a, 'Rotated Key', 'apm_prd_bbbbbbbb', 'hmac-sha256-v1:2222', '["chat:completions"]'::jsonb, 'active', user_id, first_key
    );
END
$test$;
ROLLBACK;
