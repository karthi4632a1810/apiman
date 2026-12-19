ALTER TABLE gateway_request_logs ADD COLUMN exchange jsonb;
ALTER TABLE applications ADD COLUMN is_builtin boolean NOT NULL DEFAULT false;
CREATE UNIQUE INDEX one_builtin_per_org ON applications(organization_id) WHERE is_builtin;

CREATE FUNCTION create_apiman(org uuid) RETURNS void LANGUAGE plpgsql AS $$
DECLARE app uuid;
BEGIN
  INSERT INTO applications(organization_id,name,slug,is_builtin)
  VALUES(org,'apiman',CASE WHEN EXISTS(SELECT FROM applications WHERE organization_id=org AND slug='apiman')
    THEN 'apiman-' || gen_random_uuid()::text ELSE 'apiman' END,true) RETURNING id INTO app;
  INSERT INTO application_environments(application_id,name) VALUES(app,'production');
END $$;
SELECT create_apiman(id) FROM organizations;
CREATE FUNCTION init_apiman() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN PERFORM create_apiman(NEW.id); RETURN NEW; END $$;
CREATE TRIGGER init_apiman AFTER INSERT ON organizations FOR EACH ROW EXECUTE FUNCTION init_apiman();

CREATE FUNCTION protect_apiman() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
 IF OLD.is_builtin AND EXISTS(SELECT FROM organizations WHERE id=OLD.organization_id) THEN
   IF TG_OP='DELETE' OR NEW.deleted_at IS NOT NULL OR NOT NEW.is_builtin OR NEW.organization_id<>OLD.organization_id THEN
     RAISE EXCEPTION 'Built-in application cannot be deleted' USING ERRCODE='23514';
   END IF;
 END IF;
 IF TG_OP='DELETE' THEN RETURN OLD; END IF;
 RETURN NEW;
END $$;
CREATE TRIGGER protect_apiman BEFORE DELETE OR UPDATE ON applications FOR EACH ROW EXECUTE FUNCTION protect_apiman();

CREATE FUNCTION assign_apiman(org uuid, provider uuid, connection uuid) RETURNS void LANGUAGE plpgsql AS $$
DECLARE app uuid;
BEGIN
 INSERT INTO application_services(organization_id,application_id,provider_id,provider_connection_id)
 SELECT org,id,provider,connection FROM applications WHERE organization_id=org AND is_builtin
 ON CONFLICT DO NOTHING RETURNING application_id INTO app;
 IF app IS NOT NULL THEN
   INSERT INTO application_provider_connections(organization_id,application_id,provider_connection_id)
   VALUES(org,app,connection) ON CONFLICT DO NOTHING;
 END IF;
END $$;
SELECT assign_apiman(organization_id,provider_id,id) FROM
 (SELECT DISTINCT ON(organization_id,provider_id) * FROM provider_connections WHERE status='active'
 ORDER BY organization_id,provider_id,created_at,id) c;
CREATE FUNCTION connect_apiman() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN PERFORM assign_apiman(NEW.organization_id,NEW.provider_id,NEW.id); RETURN NEW; END $$;
CREATE TRIGGER connect_apiman AFTER INSERT OR UPDATE OF status ON provider_connections FOR EACH ROW
 WHEN (NEW.status='active') EXECUTE FUNCTION connect_apiman();
