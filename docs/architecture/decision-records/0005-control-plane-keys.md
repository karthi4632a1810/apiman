# ADR 0005. Control-plane organizations, memberships and scoped API keys

Accepted on 14 December 2026.

## Decision

Phase 2B adds tenant-scoped management endpoints for organizations, memberships, applications, environments, application API keys and audit log inspection under `/api/v1`.

- **Application key format and hashing.** Keys use the format `apm_<env_short>_<8-char-base64url-id>_<43-char-base64url-secret>` (`dev`, `stg`, `prd`) with 256 bits of random secret entropy from `OsRng`. Only the non-secret `key_prefix` (`apm_<env>_<8-char-id>`) and `hmac-sha256-v1:<hex>` keyed digest are stored in PostgreSQL. The HMAC pepper is derived from `APIMAN_MASTER_KEY` (`HMAC-SHA256(master_key, "apiman:api-key-pepper:v1")`). Production mode requires `APIMAN_MASTER_KEY` (>= 32 bytes, non-placeholder); non-production falls back to a documented development key when unset.
- **One-time display, rotation and revocation.** Plaintext keys are returned only in the `201 Created` response of issuance or rotation and held ephemerally in React component state until dismissed. Rotation runs inside one transaction, optionally revoking the predecessor (`revocation_reason = 'rotated'`) and linking `rotated_from_key_id`. Keys cannot be issued for suspended/archived applications or disabled environments.
- **Membership and last-owner safety.** `POST /api/v1/organizations` and `PATCH /api/v1/platform/organizations/{organization_id}/status` require `PlatformRole::SuperAdmin`, keeping platform status separate from tenant roles. Adding an existing user to a second organization rejects any supplied `password` with `409 Conflict` so one tenant cannot overwrite another tenant's user password. Updating memberships locks active organization owners (`FOR UPDATE`) and refuses demoting or disabling the last active owner.
- **Tenant-scoped audit visibility.** `GET /api/v1/organizations/{organization_id}/audit-logs` requires `audit:read` (`owner`, `admin`, `analyst`) and queries only rows matching `organization_id`, returning key prefixes and safe identifiers without secrets.

## Consequences

- Gateway key verification in Phase 4 will derive the same `api_key_pepper` from `APIMAN_MASTER_KEY` to authenticate incoming `Authorization: Bearer` application keys without storing plaintext secrets.
- Rotating `APIMAN_MASTER_KEY` without key-versioned pepper support would invalidate existing key hashes; key-versioned peppers or dual-pepper verification will be needed before supporting online master-key rotation.
