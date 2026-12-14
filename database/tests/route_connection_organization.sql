-- Test both sides of the relationship. Roll back all fixtures on success.
BEGIN;
DO $test$
DECLARE
    org_a UUID;
    org_b UUID;
    provider UUID;
    connection_a UUID;
    connection_b UUID;
    route UUID;
    failed_constraint TEXT;
BEGIN
    INSERT INTO organizations (name, slug) VALUES ('A', 'test-a') RETURNING id INTO org_a;
    INSERT INTO organizations (name, slug) VALUES ('B', 'test-b') RETURNING id INTO org_b;
    SELECT id INTO STRICT provider FROM providers WHERE slug = 'wati';
    INSERT INTO provider_connections
        (organization_id, provider_id, name, credential_ciphertext, encryption_key_version)
        VALUES (org_a, provider, 'First', '\x01', 'fixture') RETURNING id INTO connection_a;
    INSERT INTO provider_connections
        (organization_id, provider_id, name, credential_ciphertext, encryption_key_version)
        VALUES (org_b, provider, 'First', '\x02', 'fixture') RETURNING id INTO connection_b;

    INSERT INTO gateway_routes
        (organization_id, provider_connection_id, route_key, route_mode, upstream_base_url)
        VALUES (org_a, connection_a, 'send', 'transparent', 'https://example.invalid')
        RETURNING id INTO route;

    BEGIN
        INSERT INTO gateway_routes
            (organization_id, provider_connection_id, route_key, route_mode, upstream_base_url)
            VALUES (org_b, connection_a, 'chat', 'unified', 'https://example.invalid');
        RAISE EXCEPTION 'Accepted a route referencing a foreign connection';
    EXCEPTION WHEN foreign_key_violation THEN
        GET STACKED DIAGNOSTICS failed_constraint = CONSTRAINT_NAME;
        IF failed_constraint <> 'gateway_routes_connection_org_fk' THEN RAISE; END IF;
    END;

    BEGIN
        UPDATE gateway_routes SET provider_connection_id = connection_b WHERE id = route;
        RAISE EXCEPTION 'Accepted a route update to a foreign connection';
    EXCEPTION WHEN foreign_key_violation THEN
        GET STACKED DIAGNOSTICS failed_constraint = CONSTRAINT_NAME;
        IF failed_constraint <> 'gateway_routes_connection_org_fk' THEN RAISE; END IF;
    END;

    BEGIN
        UPDATE provider_connections SET organization_id = org_b, name = 'Moved'
        WHERE id = connection_a;
        RAISE EXCEPTION 'Moved a referenced connection to another organization';
    EXCEPTION WHEN foreign_key_violation THEN
        GET STACKED DIAGNOSTICS failed_constraint = CONSTRAINT_NAME;
        IF failed_constraint <> 'gateway_routes_connection_org_fk' THEN RAISE; END IF;
    END;
END
$test$;
ROLLBACK;
