# ADR 0006. Provider catalog, envelope encryption vault and connection testing

Accepted on 14 December 2026.

## Decision

Phase 3 expands the shared provider catalog to six providers (`wati`, `openrouter`, `sarvam`, `gemini`, `openai`, `openai-compatible`), stores multiple named provider connections per organization with envelope-encrypted credentials, and isolates connection testing and application assignment per tenant.

- **Envelope encryption (`EnvelopeVault` in `crates/shared/src/crypto.rs`).** Each credential is encrypted with AES-256-GCM under a fresh 256-bit random data encryption key (DEK), and the DEK is wrapped with AES-256-GCM under a key-versioned KEK derived from `APIMAN_MASTER_KEY` (`HMAC-SHA256(master_key, "apiman:vault:kek:" || version)`). Both AEAD operations bind `CredentialAad` (`organization_id`, `connection_id`, `provider_id`, `key_version`) so ciphertexts cannot be transplanted across tenants, connections, or providers.
- **Rotation and tamper detection.** Rotating a credential generates a fresh DEK and nonces, increments `credential_version`, records `credential_rotated_at`, and restores `'invalid'` connections to `'active'`. Any decryption failure during testing marks the connection `'invalid'`, records `last_test_status = 'failed'`, and returns `{ ok: false, outcome: "decryption_failed" }` without dispatching an upstream request.
- **SSRF protection on connection probes.** Connection base URLs require `https://` and reject credentials, queries, fragments, private/link-local/metadata/multicast/reserved IPs, and loopback addresses unless `MANAGEMENT_ALLOW_LOOPBACK_UPSTREAMS=true` in non-production environments (startup rejects `true` in `production`/`prod`). Probes resolve DNS ahead of connection, bind `reqwest` to verified addresses with redirects disabled, enforce 3s connect / 5s total timeouts, inject the provider auth header, zeroize the plaintext credential, and omit response bodies/headers.
- **Tenant-scoped application assignments.** `application_provider_connections` uses composite foreign keys on `(application_id, organization_id)` and `(organization_id, provider_connection_id)` so applications can only be bound to connections owned by the same organization.

## Consequences

- Decryption keys and credentials never appear in HTTP responses, PostgreSQL columns outside `credential_ciphertext`, audit metadata, or service logs.
- Online master-key rotation across mixed `encryption_key_version` rows will require loading historical key versions in `EnvelopeVault` when key-version migration is introduced.
