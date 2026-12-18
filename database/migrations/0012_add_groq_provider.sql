-- APIMAN: Add Groq provider to the service catalog (OpenAI-compatible upstream at https://api.groq.com/openai).

INSERT INTO providers (
    slug,
    display_name,
    adapter_key,
    category,
    auth_scheme,
    default_base_url,
    capabilities
)
VALUES (
    'groq',
    'Groq',
    'openai_compatible',
    'ai',
    'bearer_header',
    'https://api.groq.com/openai',
    '{"transparent_proxy":true,"unified_chat":true,"streaming":true,"usage_extraction":true}'::jsonb
)
ON CONFLICT (slug) DO NOTHING;
