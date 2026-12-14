-- Verify Phase 3 provider catalog, multi-connection support, ciphertext/config checks, and cross-org assignment guards.
BEGIN;
DO $test$
DECLARE
    org_a UUID;
    org_b UUID;
    app_a UUID;
    app_b UUID;
    openrouter_id UUID;
    conn_a1 UUID;
    conn_a2 UUID;
    provider_count INTEGER;
BEGIN
    SELECT count(*) INTO provider_count
    FROM providers
    WHERE slug IN ('wati', 'openrouter', 'sarvam', 'gemini', 'openai', 'openai-compatible');
    IF provider_count <> 6 THEN
        RAISE EXCEPTION 'Expected 6 seeded providers, got %', provider_count;
    END IF;

    SELECT id INTO STRICT openrouter_id FROM providers WHERE slug = 'openrouter';
    INSERT INTO organizations (name, slug) VALUES ('Vault Org A', 'vault-org-a') RETURNING id INTO org_a;
    INSERT INTO organizations (name, slug) VALUES ('Vault Org B', 'vault-org-b') RETURNING id INTO org_b;
    INSERT INTO applications (organization_id, name, slug) VALUES (org_a, 'App A', 'app-a') RETURNING id INTO app_a;
    INSERT INTO applications (organization_id, name, slug) VALUES (org_b, 'App B', 'app-b') RETURNING id INTO app_b;

    -- Non-object config or empty ciphertext must fail.
    BEGIN
        INSERT INTO provider_connections (organization_id, provider_id, name, credential_ciphertext, encryption_key_version, config)
            VALUES (org_a, openrouter_id, 'Bad Config', '\x01'::bytea, 'v1', '[]'::jsonb);
        RAISE EXCEPTION 'Accepted array config on provider_connections';
    EXCEPTION WHEN check_violation THEN
        NULL;
    END;

    BEGIN
        INSERT INTO provider_connections (organization_id, provider_id, name, credential_ciphertext, encryption_key_version)
            VALUES (org_a, openrouter_id, 'Empty Cipher', ''::bytea, 'v1');
        RAISE EXCEPTION 'Accepted empty credential_ciphertext';
    EXCEPTION WHEN check_violation THEN
        NULL;
    END;

    -- Multiple named connections for the same org and provider succeed; duplicate name fails.
    INSERT INTO provider_connections (organization_id, provider_id, name, base_url, credential_ciphertext, encryption_key_version)
        VALUES (org_a, openrouter_id, 'Primary OpenRouter', 'https://openrouter.ai/api', '\x0102'::bytea, 'v1')
        RETURNING id INTO conn_a1;
    INSERT INTO provider_connections (organization_id, provider_id, name, base_url, credential_ciphertext, encryption_key_version)
        VALUES (org_a, openrouter_id, 'Backup OpenRouter', 'https://openrouter.ai/api', '\x0304'::bytea, 'v1')
        RETURNING id INTO conn_a2;

    BEGIN
        INSERT INTO provider_connections (organization_id, provider_id, name, credential_ciphertext, encryption_key_version)
            VALUES (org_a, openrouter_id, 'Primary OpenRouter', '\x0506'::bytea, 'v1');
        RAISE EXCEPTION 'Accepted duplicate connection name for same org and provider';
    EXCEPTION WHEN unique_violation THEN
        NULL;
    END;

    -- Same-org assignment succeeds; cross-org assignment fails with 23503.
    INSERT INTO application_provider_connections (organization_id, application_id, provider_connection_id)
        VALUES (org_a, app_a, conn_a1);

    BEGIN
        INSERT INTO application_provider_connections (organization_id, application_id, provider_connection_id)
            VALUES (org_b, app_b, conn_a2);
        RAISE EXCEPTION 'Accepted cross-organization provider connection assignment';
    EXCEPTION WHEN foreign_key_violation THEN
        NULL;
    END;
END
$test$;
ROLLBACK;
