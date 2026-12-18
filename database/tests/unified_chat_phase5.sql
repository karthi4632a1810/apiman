-- Verify Phase 5 unified chat and streaming capability flags across all six catalog providers.
BEGIN;
DO $test$
DECLARE
    unified_count INTEGER;
    wati_unified BOOLEAN;
    wati_streaming BOOLEAN;
BEGIN
    SELECT count(*) INTO unified_count
    FROM providers
    WHERE slug IN ('openrouter', 'sarvam', 'gemini', 'groq', 'openai', 'openai-compatible')
      AND (capabilities->>'unified_chat')::boolean = true
      AND (capabilities->>'streaming')::boolean = true
      AND (capabilities->>'usage_extraction')::boolean = true;

    IF unified_count <> 6 THEN
        RAISE EXCEPTION 'Expected 6 unified-chat providers with streaming and usage_extraction, got %', unified_count;
    END IF;

    SELECT (capabilities->>'unified_chat')::boolean,
           (capabilities->>'streaming')::boolean
    INTO STRICT wati_unified, wati_streaming
    FROM providers
    WHERE slug = 'wati';

    IF wati_unified OR wati_streaming THEN
        RAISE EXCEPTION 'Expected WATI unified_chat and streaming to remain false';
    END IF;
END
$test$;
ROLLBACK;
