# Local development

Use Rust 1.85.1 with rustfmt and Clippy, Node 22 and npm 10 to reproduce the Phase 0 checks. Run from the repository root.

```sh
cargo fmt --all -- --check
cargo check --locked --workspace --all-targets
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace
cargo build --locked --workspace --release
(cd frontend/dashboard && npm ci && npm run build)
test -f .env || cp .env.example .env
docker compose config --quiet
database/tests/run.sh
```

The migration checks need Bash, OpenSSL and a running Docker daemon. They run against PostgreSQL 17 in a temporary container with no external network or persistent storage. The script ignores `DATABASE_URL` and never connects to Compose. See the [schema and migration procedure](../database/schema.md) to apply the migrations separately.

Keep both lockfiles under version control. Review lockfile changes when updating dependencies. The dashboard development container mounts source read-only and installs Linux packages under its own home directory.

## Smoke check

Run the [Rust commands](../../README.md#run-rust-services-directly) in separate terminals. Set the ports explicitly when working without `.env` because the shared fallback for both listeners is 8080. Run `npm run dev` from `frontend/dashboard` after installing dependencies. Alternatively, use the [local Compose stack](../../README.md#run-locally-with-docker).

```sh
curl -fsS -o /dev/null -w '%{http_code}\n' http://localhost:2008/health/live
curl -fsS http://localhost:2008/health/ready
curl -fsS -o /dev/null -w '%{http_code}\n' http://localhost:3008/health/live
curl -fsS http://localhost:3008/health/ready
curl -fsS http://localhost:1008/
```

Both live probes return 204. Readiness returns HTTP 200 with the service name and `status` set to `ready`. The gateway also includes `environment`. These endpoints do not check PostgreSQL, queues or provider access. The worker currently waits for Ctrl+C. The dashboard should return the APIMAN Console HTML.
