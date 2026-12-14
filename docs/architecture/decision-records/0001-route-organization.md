# ADR 0001. Scope a route's connection by organization

Accepted on 14 December 2026.

## Evidence

Migration 0001 checked the route's organization and connection independently. A PostgreSQL 17 test inserted a route in organization B that referenced a connection owned by A. Both identifiers existed, so both foreign keys passed. This finding concerns the schema. The gateway does not yet perform credential lookup.

## Decision

In migration 0002, replace the single-column connection foreign key with a validated reference from `gateway_routes(organization_id, provider_connection_id)` to `provider_connections(organization_id, id)`. Retain the existing UUID primary keys and organization foreign keys. Add a unique constraint on the parent pair and index the child pair. Apply in one transaction so any invalid legacy row halts the entire change.

## Consequences

The constraint applies to both route modes and to updates on either side of the relationship. It adds index maintenance and an upgrade-time validation scan. Existing mismatches require owner review. [Migration checks](../../database/schema.md) cover valid references, invalid writes and a failed upgrade followed by retry.

This constraint cannot determine which tenant a caller may access. Future handlers must derive the tenant from authenticated identity and scope every read and write. A caller allowed to change both identifiers together still needs explicit authorization. Evaluate row-level security alongside SQLx pooling and transaction-local tenant context in the identity phase.
