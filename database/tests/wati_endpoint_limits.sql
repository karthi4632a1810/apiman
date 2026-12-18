BEGIN;
DO $test$
DECLARE
    tenant UUID;
    other UUID;
    app UUID;
BEGIN
    INSERT INTO organizations (name,slug) VALUES ('Limit test','limit-test') RETURNING id INTO tenant;
    INSERT INTO organizations (name,slug) VALUES ('Other','limit-other') RETURNING id INTO other;
    INSERT INTO applications (name,slug,organization_id) VALUES ('Example','example',tenant) RETURNING id INTO app;
    BEGIN
        INSERT INTO wati_endpoint_limits (organization_id,application_id,operation,requests_per_minute)
        VALUES (other,app,'sendtemplatemessage',5);
        RAISE EXCEPTION 'Foreign app accepted';
    EXCEPTION WHEN foreign_key_violation THEN NULL;
    END;
    BEGIN
        INSERT INTO wati_endpoint_limits (organization_id,application_id,operation,requests_per_minute)
        VALUES (tenant,app,'sendtemplatemessage',0);
        RAISE EXCEPTION 'Invalid limit accepted';
    EXCEPTION WHEN check_violation THEN NULL;
    END;
    INSERT INTO wati_endpoint_limits (organization_id,application_id,operation,requests_per_minute)
    VALUES (tenant,app,'sendtemplatemessage',5),(tenant,app,'sendsessionmessage',10);
    BEGIN
        INSERT INTO wati_endpoint_limits (organization_id,application_id,operation,requests_per_minute)
        VALUES (tenant,app,'sendtemplatemessage',2);
        RAISE EXCEPTION 'Duplicate accepted';
    EXCEPTION WHEN unique_violation THEN NULL;
    END;
END;
$test$;
ROLLBACK;
