# Changelog

## Unreleased

- Migration 0002 enforces matching route and provider connection ownership. Existing mismatches block the upgrade. See the [preflight query](docs/database/schema.md#local-migration-procedure) before applying it.
- Restored Rust and dashboard builds, added dependency locks, and enabled Clippy and locked installs in CI.
- Added gateway and management health route tests. The gateway reads its environment once at startup.
- Rust service images now run as UID 10001. The dashboard development container installs its own dependencies without rewriting host files.
