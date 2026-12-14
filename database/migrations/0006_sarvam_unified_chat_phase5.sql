-- APIMAN Phase 5: enable unified chat and streaming capabilities on Sarvam AI.
-- Preserves existing providers and provider_connections rows.

UPDATE providers
SET capabilities = jsonb_set(
    jsonb_set(capabilities, '{unified_chat}', 'true'::jsonb, true),
    '{streaming}',
    'true'::jsonb,
    true
)
WHERE slug = 'sarvam';
