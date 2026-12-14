-- Only for the disposable 0001 database created by run.sh.
INSERT INTO organizations (name, slug) VALUES ('A', 'a'), ('B', 'b');

INSERT INTO provider_connections
    (organization_id, provider_id, name, credential_ciphertext, encryption_key_version)
SELECT o.id, p.id, 'First', '\x01', 'fixture'
FROM organizations o CROSS JOIN providers p
WHERE o.slug = 'a' AND p.slug = 'wati';

INSERT INTO gateway_routes
    (organization_id, provider_connection_id, route_key, route_mode, upstream_base_url)
SELECT o.id, c.id, 'send', 'transparent', 'https://example.invalid'
FROM organizations o CROSS JOIN provider_connections c
WHERE o.slug = 'b';
