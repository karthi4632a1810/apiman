# Live dashboard updates

The dashboard opens one same-origin WebSocket per signed-in tab for the active organization. The endpoint is `/api/v1/organizations/{organization_id}/live`. It requires an allowed Origin, session cookie and usage read permission. It carries refresh signals only. Detail data still comes from normal authorized HTTP reads.

The management API automatically installs migration 0017 and uses one additional persistent PostgreSQL connection for LISTEN. Use a direct database connection or session pooling. Committed gateway requests, WATI delivery and webhook events refresh the active analytics view. Application and provider changes also refresh the visible lists. Live updates respect time presets, custom dates, provider filters and call pagination. A call detail dialog or focused date input defers updates until you close or leave it. Chat answers and downloads remain snapshots.

The logo indicator shows **Live** after the server confirms the subscription. **Polling** means the visible dashboard checks for changes every 15 seconds while reconnecting. Returning to a background tab or reconnecting schedules a catch-up read. The WATI calls checkbox pauses live refresh for that list and paging away from its first page pauses it too.

## Existing HTTPS installation

Pull the updated main branch. Keep your existing TLS certificates, secrets and Compose environment. Apply the following once in the active Nginx configuration. The repository example is HTTP-only, so avoid replacing your HTTPS site with it.

Place this map once at HTTP scope, outside any server block.

```nginx
map $http_upgrade $apiman_connection_upgrade {
    default upgrade;
    ''      close;
}
```

Inside the existing `location ^~ /api/v1/` pointing to management on port 3008, retain the existing Host and forwarding headers. Add or update these directives, replacing the old timeout.

```nginx
proxy_http_version 1.1;
proxy_set_header Upgrade $http_upgrade;
proxy_set_header Connection $apiman_connection_upgrade;
proxy_read_timeout 75s;
```

Validate, reload and rebuild from the deployment directory.

```sh
nginx -t && systemctl reload nginx
cd /opt/apiman
docker compose -f docker-compose.yml -f docker-compose.prod.yml up -d --build --no-deps --force-recreate management-api dashboard
docker compose -f docker-compose.yml -f docker-compose.prod.yml logs --tail=40 management-api dashboard
```

Reload the dashboard. In browser developer tools, Network → WS should show HTTP 101 and a `ready` frame. If it stays on Polling, check that the HTTPS origin is allowed in MANAGEMENT_ALLOWED_ORIGINS, that Nginx forwards the upgrade, and that the management API can LISTEN on PostgreSQL. No separate WebSocket port or message payload capture is required.
