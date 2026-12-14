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
```

Database tests need Bash, Python 3, OpenSSL and a Docker daemon with pause support. Each suite creates a temporary PostgreSQL 17 instance and ignores the developer's `DATABASE_URL`. The SQL suite disables networking. The binary tests publish a random loopback port and connect the API directly. If you set `CARGO_TARGET_DIR`, adjust the binary path accordingly.

Keep both lockfiles under version control. Review lockfile changes when updating dependencies. The dashboard development container mounts source read-only and installs Linux packages under its own home directory.

## Configuration

The binaries load an optional `.env` before starting Tokio. Existing process variables take precedence. Malformed files stop startup. Compose passes only the environment values consumed by each service. In particular, it gives the database URL only to the management API. Check for exported overrides before using Compose. Keep secrets out of logs, command lines and version control.

| Setting | Behavior |
|---|---|
| `GATEWAY_HOST`, `MANAGEMENT_HOST` | IP addresses, default `0.0.0.0`. Use `127.0.0.1` for loopback-only host processes. |
| `GATEWAY_PORT`, `MANAGEMENT_PORT` | Valid range 1–65535. Defaults 2008 and 3008 respectively. Compose fixes the original service ports. |
| `APIMAN_ENV` | Defaults to `development`. Use 1–64 ASCII letters, digits, dots, dashes or underscores. |
| `DATABASE_URL` | Required for management startup. Use `postgres://USER:PASSWORD@HOST:5432/DATABASE` or `postgresql://`. Percent-encode credentials. Supported query keys are `sslmode`, `sslrootcert`, `sslcert` and `sslkey`. Production and prod require `sslmode=verify-full` and a trusted certificate. The local Compose database is for development. |
| `MANAGEMENT_DB_MAX_CONNECTIONS` | Pool size per management process, 1–100, default 10. Reserve database capacity for other services and administration. |
| `APIMAN_DASHBOARD_NETWORK` | The Compose dashboard sets this to `compose` for service DNS. Leave unset when running Vite on the host. It is read by the Vite server only. |

For a host process, use the same development URL with the host changed from `postgres` to `127.0.0.1`. This Bash example reads the URL without echoing it or putting it in shell history. Use a dedicated database. The API will apply [pending migrations](../database/schema.md) before binding its socket.

```bash
docker compose up -d --wait postgres
(
  read -r -s -p "Enter the local PostgreSQL URL " DATABASE_URL || exit 1
  export DATABASE_URL
  cargo run --locked -p apiman-management-api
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

Both live probes return 204. Readiness returns HTTP 200 with the service name and `status` set to `ready`. The gateway also includes `environment`. Management readiness checks the latest PostgreSQL migration record with a two-second deadline. Failure or probe saturation returns 503 with status `not_ready`. Liveness remains available during a runtime database outage. The gateway does not check PostgreSQL yet. Neither endpoint checks provider or queue access. The worker currently waits for Ctrl+C. The dashboard should return the APIMAN Console HTML.

## Dashboard connectivity

The browser requests two same-origin paths. Vite development and preview servers forward GET requests to fixed readiness endpoints. A separate static host for `dist/` needs equivalent reverse proxy rules. Disable caching, pass the correlation ID, preserve response status and both ID headers, and omit credentials.

| Browser path | Local backend | Compose backend |
|---|---|---|
| `/status/gateway` | `http://127.0.0.1:2008/health/ready` | `http://gateway:2008/health/ready` |
| `/status/management-api` | `http://127.0.0.1:3008/health/ready` | `http://management-api:3008/health/ready` |

Use Compose for port 1008 on Linux hosts that restrict unprivileged ports below 1024. The browser measures elapsed time including the dashboard proxy. Checks run on page load and 30 seconds after the previous round completes. Switch off automatic checks to refresh manually. Gray history marks are unrecorded slots. Only the latest 30 rounds are held in memory. No usage-worker status or traffic counts are inferred.

On localhost or HTTPS, the browser sends a shared correlation ID for each pair of checks. When browser UUID generation is unavailable, each service supplies its own ID. If clipboard access is unavailable, select the full ID in an expanded row. Search the logs for its value, for example with `docker compose logs --no-log-prefix gateway management-api | grep -F 'PASTE_ID_HERE'`.
