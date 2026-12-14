-- Verify Phase 2A identity, bootstrap singleton, and session constraints.
BEGIN;
DO $test$
DECLARE
    org_id UUID;
    owner_id UUID;
    analyst_id UUID;
    valid_hash BYTEA := decode(repeat('ab', 32), 'hex');
    other_hash BYTEA := decode(repeat('cd', 32), 'hex');
    failed_constraint TEXT;
BEGIN
    INSERT INTO organizations (name, slug) VALUES ('Primary Org', 'primary-org') RETURNING id INTO org_id;
    INSERT INTO users (email, display_name, status, platform_role)
        VALUES ('admin@example.com', 'Admin', 'active', 'super_admin')
        RETURNING id INTO owner_id;
    INSERT INTO users (email, display_name, status)
        VALUES ('analyst@example.com', 'Analyst', 'active')
        RETURNING id INTO analyst_id;

    -- Case-insensitive email uniqueness.
    BEGIN
        INSERT INTO users (email, display_name, status)
            VALUES ('ADMIN@Example.com', 'Duplicate', 'active');
        RAISE EXCEPTION 'Accepted case-insensitive duplicate email';
    EXCEPTION WHEN unique_violation THEN
        GET STACKED DIAGNOSTICS failed_constraint = CONSTRAINT_NAME;
        IF failed_constraint <> 'users_email_lower_uidx' THEN RAISE; END IF;
    END;

    -- Reject unknown platform roles.
    BEGIN
        INSERT INTO users (email, display_name, status, platform_role)
            VALUES ('badrole@example.com', 'Bad Role', 'active', 'root');
        RAISE EXCEPTION 'Accepted invalid platform role';
    EXCEPTION WHEN check_violation THEN
        GET STACKED DIAGNOSTICS failed_constraint = CONSTRAINT_NAME;
        IF failed_constraint <> 'users_platform_role_check' THEN RAISE; END IF;
    END;

    -- All five organization roles and membership statuses.
    INSERT INTO organization_memberships (organization_id, user_id, role, status)
        VALUES (org_id, owner_id, 'owner', 'active');
    INSERT INTO organization_memberships (organization_id, user_id, role, status)
        VALUES (org_id, analyst_id, 'analyst', 'disabled');

    BEGIN
        INSERT INTO organization_memberships (organization_id, user_id, role)
            VALUES (org_id, analyst_id, 'super_admin');
        RAISE EXCEPTION 'Accepted invalid organization role';
    EXCEPTION WHEN check_violation THEN
        NULL;
    END;

    BEGIN
        INSERT INTO organization_memberships (organization_id, user_id, role, status)
            VALUES (org_id, owner_id, 'viewer', 'suspended');
        RAISE EXCEPTION 'Accepted invalid membership status';
    EXCEPTION WHEN check_violation THEN
        NULL;
    END;

    -- Singleton bootstrap table rejects false or second row.
    BEGIN
        INSERT INTO system_bootstrap (singleton, initial_organization_id, initial_admin_user_id)
            VALUES (FALSE, org_id, owner_id);
        RAISE EXCEPTION 'Accepted non-singleton bootstrap row';
    EXCEPTION WHEN check_violation THEN
        NULL;
    END;

    INSERT INTO system_bootstrap (initial_organization_id, initial_admin_user_id)
        VALUES (org_id, owner_id);

    BEGIN
        INSERT INTO system_bootstrap (initial_organization_id, initial_admin_user_id)
            VALUES (org_id, analyst_id);
        RAISE EXCEPTION 'Accepted duplicate bootstrap row';
    EXCEPTION WHEN unique_violation THEN
        NULL;
    END;

    -- Session token hash length, uniqueness, and expiry ordering.
    BEGIN
        INSERT INTO management_sessions (
            user_id, active_organization_id, token_hash, idle_expires_at, absolute_expires_at
        ) VALUES (
            owner_id, org_id, '\x0102'::bytea, now() + interval '1 hour', now() + interval '8 hours'
        );
        RAISE EXCEPTION 'Accepted non-32-byte session token hash';
    EXCEPTION WHEN check_violation THEN
        NULL;
    END;

    BEGIN
        INSERT INTO management_sessions (
            user_id, active_organization_id, token_hash, idle_expires_at, absolute_expires_at
        ) VALUES (
            owner_id, org_id, valid_hash, now() + interval '9 hours', now() + interval '8 hours'
        );
        RAISE EXCEPTION 'Accepted idle expiry after absolute expiry';
    EXCEPTION WHEN check_violation THEN
        NULL;
    END;

    INSERT INTO management_sessions (
        user_id, active_organization_id, token_hash, idle_expires_at, absolute_expires_at
    ) VALUES (
        owner_id, org_id, valid_hash, now() + interval '1 hour', now() + interval '8 hours'
    );

    BEGIN
        INSERT INTO management_sessions (
            user_id, active_organization_id, token_hash, idle_expires_at, absolute_expires_at
        ) VALUES (
            analyst_id, org_id, valid_hash, now() + interval '1 hour', now() + interval '8 hours'
        );
        RAISE EXCEPTION 'Accepted duplicate session token hash';
    EXCEPTION WHEN unique_violation THEN
        NULL;
    END;

    INSERT INTO management_sessions (
        user_id, active_organization_id, token_hash, idle_expires_at, absolute_expires_at
    ) VALUES (
        analyst_id, org_id, other_hash, now() + interval '1 hour', now() + interval '8 hours'
    );
END
$test$;
ROLLBACK;
