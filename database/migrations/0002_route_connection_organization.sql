-- Apply in one transaction. A pre-existing mismatch must stop the upgrade.
ALTER TABLE provider_connections
    ADD CONSTRAINT provider_connections_organization_id_key
    UNIQUE (organization_id, id);

ALTER TABLE gateway_routes
    ADD CONSTRAINT gateway_routes_connection_org_fk
        FOREIGN KEY (organization_id, provider_connection_id)
        REFERENCES provider_connections (organization_id, id),
    DROP CONSTRAINT gateway_routes_provider_connection_id_fkey;

CREATE INDEX gateway_routes_connection_idx
    ON gateway_routes (organization_id, provider_connection_id);
