-- PostgreSQL coalesces identical notices within a transaction and only
-- publishes on commit. Never include row contents or credentials.
CREATE FUNCTION apiman_notify_dashboard() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE
    org uuid;
BEGIN
    IF TG_OP = 'DELETE' THEN
        org := OLD.organization_id;
    ELSE
        org := NEW.organization_id;
    END IF;
    IF org IS NOT NULL THEN
        PERFORM pg_notify('apiman_dashboard', org::text || ':' || TG_ARGV[0]);
    END IF;
    RETURN NULL;
END;
$$;

CREATE TRIGGER live_requests AFTER INSERT OR UPDATE OR DELETE ON gateway_request_logs
FOR EACH ROW EXECUTE FUNCTION apiman_notify_dashboard('traffic');
CREATE TRIGGER live_webhooks AFTER INSERT OR UPDATE OR DELETE ON wati_webhook_events
FOR EACH ROW EXECUTE FUNCTION apiman_notify_dashboard('traffic');
CREATE TRIGGER live_apps AFTER INSERT OR UPDATE OR DELETE ON applications
FOR EACH ROW EXECUTE FUNCTION apiman_notify_dashboard('catalog');
CREATE TRIGGER live_connections AFTER INSERT OR UPDATE OR DELETE ON provider_connections
FOR EACH ROW EXECUTE FUNCTION apiman_notify_dashboard('catalog');
CREATE TRIGGER live_assignments AFTER INSERT OR UPDATE OR DELETE ON application_provider_connections
FOR EACH ROW EXECUTE FUNCTION apiman_notify_dashboard('catalog');
