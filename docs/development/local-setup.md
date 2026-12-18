# Local development

Use Rust 1.85.1 with rustfmt and Clippy, Node 22 and npm 10 to reproduce the local checks. Run from the repository root.

```sh
cargo fmt --all -- --check
cargo check --locked --workspace --all-targets
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace
cargo build --locked --workspace --release
(cd frontend/dashboard && npm ci && npm test && npm run build)
test -f .env || cp .env.example .env
docker compose config --quiet
database/tests/run.sh
python3 database/tests/management.py target/release/apiman-management-api
python3 database/tests/gateway.py target/release/apiman-management-api target/release/apiman-gateway
```

Database tests need Bash, Python 3, OpenSSL and a Docker daemon with pause support. Each suite creates a temporary PostgreSQL 17 instance (and a temporary DragonflyDB instance in `gateway.py`) and ignores the developer's `DATABASE_URL` and `DRAGONFLY_URL`. The SQL suite disables networking. The binary tests publish random loopback ports and connect the API directly. If you set `CARGO_TARGET_DIR`, adjust the binary path accordingly.

Keep both lockfiles under version control. Review lockfile changes when updating dependencies. The dashboard development container mounts source read-only and installs Linux packages under its own home directory.

## Configuration

The binaries load an optional `.env` before starting Tokio. Existing process variables take precedence. Malformed files stop startup. Compose passes only the environment values consumed by each service. In particular, it gives the database URL only to the management API. Check for exported overrides before using Compose. Keep secrets out of logs, command lines and version control.

| Setting | Behavior |
|---|---|
| `GATEWAY_HOST`, `MANAGEMENT_HOST` | IP addresses, default `0.0.0.0`. Use `127.0.0.1` for loopback-only host processes. |
| `GATEWAY_PORT`, `MANAGEMENT_PORT` | Valid range 1–65535. Defaults 2008 and 3008 respectively. Compose fixes the original service ports. |
| `APIMAN_ENV` | Defaults to `development`. Use 1–64 ASCII letters, digits, dots, dashes or underscores. |
| `DATABASE_URL` | Required for both management and gateway startup. Use `postgres://USER:PASSWORD@HOST:5432/DATABASE` or `postgresql://`. Percent-encode credentials. Supported query keys are `sslmode`, `sslrootcert`, `sslcert` and `sslkey`. Production and prod require `sslmode=verify-full` and a trusted certificate. The local Compose database is for development. |
| `MANAGEMENT_DB_MAX_CONNECTIONS` | Pool size per management process, 1–100, default 10. Reserve database capacity for other services and administration. |
| `GATEWAY_DB_MAX_CONNECTIONS` | Pool size per gateway process, 1–200, default 20. |
| `DRAGONFLY_URL` | Optional (configured in Compose and `.env.example`), `redis://[:password@]host[:port]` (or `rediss://`). Used by the gateway `/health/ready` probe and atomic Lua rate-limit/quota enforcement; unset values fail closed with `503` whenever an active cache-backed policy applies. |
| `DRAGONFLY_TIMEOUT_MS` | Per-operation DragonflyDB connect/command timeout in ms (50–10000, default 500). |
| `MANAGEMENT_ALLOWED_ORIGINS` | Comma-separated exact `http(s)://host[:port]` browser origins allowed for `/api/v1` (no wildcards or paths). Defaults to `http://localhost:1008,http://127.0.0.1:1008` in non-production. Production requires explicit `https://` origins. |
| `MANAGEMENT_COOKIE_SECURE` | `true` or `false`. Defaults to `true` in production (`production`/`prod`) and `false` in non-production so local `http://localhost:1008` sessions work over HTTP. Production refuses `false`. |
| `MANAGEMENT_COOKIE_SAMESITE` | `lax` (default) or `strict`. |
| `MANAGEMENT_SESSION_IDLE_SECS` | Sliding idle expiry window in seconds (5–604800, default 28800). |
| `MANAGEMENT_SESSION_ABSOLUTE_SECS` | Maximum session lifetime in seconds (5–2592000, default 86400; must be >= idle). |
| `MANAGEMENT_SESSION_RENEW_INTERVAL_SECS` | Minimum seconds between sliding idle extensions (1–86400, default 300). |
| `MANAGEMENT_LOGIN_MAX_ATTEMPTS` | Failed login threshold before lockout (1–100, default 5). |
| `MANAGEMENT_LOGIN_WINDOW_SECS` | Failure counting window in seconds (5–86400, default 300). |
| `MANAGEMENT_LOGIN_LOCKOUT_SECS` | Lockout duration in seconds (1–86400, default 60). |
| `APIMAN_MASTER_KEY` | Secret >= 32 bytes used to derive the HMAC-SHA256 pepper for `api_keys.key_hash` and the AES-256-GCM KEK for `provider_connections.credential_ciphertext`. Production requires an explicit non-placeholder value; non-production falls back to a development key if unset. |
| `APIMAN_MASTER_KEY_VERSION` | Active encryption key version label (1–32 safe ASCII chars, default `v1`) recorded on new and rotated provider credentials. |
| `MANAGEMENT_ALLOW_LOOPBACK_UPSTREAMS` | `true` or `false` (default `false`). Allows non-production connection probes against `http://127.0.0.1` or `http://localhost` mock servers. Startup rejects `true` in `production`/`prod`. |
| `GATEWAY_ALLOW_LOOPBACK_UPSTREAMS` | `true` or `false` (default `false`). Allows non-production gateway proxying against `http://127.0.0.1` or `http://localhost` mock servers. Startup rejects `true` in `production`/`prod`. |
| `GATEWAY_CONNECT_TIMEOUT_MS` | TCP/TLS connect timeout per upstream request in ms (100–30000, default 5000). |
| `GATEWAY_UPSTREAM_HEADER_TIMEOUT_MS` | Time allowed waiting for upstream HTTP response headers in ms (200–300000, default 30000). |
| `GATEWAY_STREAM_IDLE_TIMEOUT_MS` | Idle timeout between streamed response chunks in ms (200–300000, default 30000). |
| `GATEWAY_MAX_STREAM_DURATION_MS` | Total maximum lifetime of a streamed response in ms (500–3600000, default 300000). |
| `GATEWAY_MAX_REQUEST_BODY_BYTES` | Maximum inbound request payload size in bytes (1024–52428800, default 10485760). |
| `GATEWAY_MAX_CONCURRENT_REQUESTS` | Global gateway in-flight request semaphore limit (1–10000, default 256). |
| `GATEWAY_MAX_CONCURRENT_PER_ORG` | Per-organization in-flight request semaphore limit (1–10000, default 64, `<= GATEWAY_MAX_CONCURRENT_REQUESTS`). |
| `APIMAN_DASHBOARD_NETWORK` | The Compose dashboard sets this to `compose` for service DNS. Leave unset when running Vite on the host. It is read by the Vite server only. |

For a host process, use the same development URLs with hosts changed to `127.0.0.1` and host ports `4008` (PostgreSQL) / `5008` (DragonflyDB). This Bash example reads the URL without echoing it or putting it in shell history. Use a dedicated database. The API will apply [pending migrations](../database/schema.md) before binding its socket.

```bash
docker compose up -d --wait postgres
(
  read -r -s -p "Enter the local PostgreSQL URL " DATABASE_URL || exit 1
  export DATABASE_URL
  cargo run --locked -p apiman-management-api
)
```

## Initial administrator bootstrap

APIMAN ships with no default users or default passwords. Before signing in on a fresh database, an operator must initialize the first organization, `super_admin` user and `owner` membership using `bootstrap-admin`. Command-line password flags (`--password`, `-p`) are rejected, and re-running bootstrap after initialization fails safely.

With Docker Compose running:

```bash
(
  read -r -s -p "Initial admin password (12-128 chars): " APIMAN_PW || exit 1
  printf '%s\n' "$APIMAN_PW" | docker compose exec -T management-api \
    /usr/local/bin/apiman-service bootstrap-admin \
    --organization-name "Primary Organization" \
    --organization-slug "primary-org" \
    --email "admin@example.com" \
    --display-name "Platform Admin" \
    --password-stdin
)
```

Or with the host binary (passing JSON over stdin without keeping secrets in shell history):

```bash
(
  read -r -s -p "Initial admin password (12-128 chars): " APIMAN_PW || exit 1
  printf '{"organization_name":"Primary Organization","organization_slug":"primary-org","email":"admin@example.com","display_name":"Platform Admin","password":%s}\n' \
    "$(python3 -c 'import json,sys; print(json.dumps(sys.stdin.read()))' <<<"$APIMAN_PW")" \
    | target/release/apiman-management-api bootstrap-admin --stdin-json
)
```

## Smoke check

Run the [Rust commands](../../README.md#run-rust-services-directly) in separate terminals. Run `npm run dev` from `frontend/dashboard` after installing dependencies. Alternatively, use the [local Compose stack](../../README.md#run-locally-with-docker).

```sh
curl -fsS -o /dev/null -w '%{http_code}\n' http://localhost:2008/health/live
curl -fsS http://localhost:2008/health/ready
curl -fsS -o /dev/null -w '%{http_code}\n' http://localhost:3008/health/live
curl -fsS http://localhost:3008/health/ready
curl -fsS http://localhost:1008/
```

Both live probes return 204. Readiness returns HTTP 200 with the service name and `status` set to `ready`. The gateway also includes `environment`. Management readiness checks the latest embedded migration against PostgreSQL. The gateway checks for schema version `9` or newer and verifies DragonflyDB connectivity. Only management runs migrations. Each database probe has a two-second deadline. Failure or probe saturation returns 503 with status `not_ready`. Liveness remains available during a runtime database outage. Neither endpoint checks provider or queue access. The worker currently waits for Ctrl+C. The dashboard returns the sign-in screen until authenticated against `/api/v1/auth/login`.

The dashboard reloads source edits while the Rust services run compiled images. After pulling changes that add WATI routes, follow the [service upgrade and catalog checks](../api/wati.md#upgrade) even if both existing containers report healthy.

## Dashboard connectivity

The browser uses two separate same-origin proxy paths in Vite (`vite.config.ts`). A separate static host for `dist/` needs equivalent reverse proxy rules:

| Browser path | Local backend | Compose backend | Purpose |
|---|---|---|---|
| `/status/gateway` | `http://127.0.0.1:2008/health/ready` | `http://gateway:2008/health/ready` | Fixed GET-only readiness proxy (`credentials: "omit"`, strips all headers except `host`, `accept`, `x-correlation-id`). |
| `/status/management-api` | `http://127.0.0.1:3008/health/ready` | `http://management-api:3008/health/ready` | Fixed GET-only readiness proxy (`credentials: "omit"`, strips all headers except `host`, `accept`, `x-correlation-id`). |
| `/api/v1/*` | `http://127.0.0.1:3008/api/v1/*` | `http://management-api:3008/api/v1/*` | Credentialed control-plane API proxy (`credentials: "same-origin"`, preserves `Origin`, `Cookie`, `X-CSRF-Token`, `Sec-Fetch-Site`, `X-Correlation-ID`). |

Use Compose for port 1008 on Linux hosts that restrict unprivileged ports below 1024. The browser measures elapsed time including the dashboard proxy. Once signed in, readiness checks run on load and 30 seconds after the previous round completes. Switch off automatic checks to refresh manually. Gray history marks are unrecorded slots. Only the latest 30 rounds are held in memory. No usage-worker status or traffic counts are inferred.

On localhost or HTTPS, the browser sends a shared correlation ID for each pair of checks. When browser UUID generation is unavailable, each service supplies its own ID. If clipboard access is unavailable, select the full ID in an expanded row. Search the logs for its value, for example with `docker compose logs --no-log-prefix gateway management-api | grep -F 'PASTE_ID_HERE'`.
