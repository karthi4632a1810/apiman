# ADR 0008. Unified chat completions and provider adapters

Accepted on 14 December 2026.

## Decision

Phase 5 adds the normalized unified chat endpoint `POST /api/ai/v1/chat/completions` inside `apps/gateway` (`apps/gateway/src/adapters.rs` and `apps/gateway/src/unified.rs`), reusing Phase 4's API key authentication, tenant-isolated connection assignment, `EnvelopeVault` decryption, SSRF/DNS pinning, non-redirecting transport, and global/per-organization concurrency permits.

- **Supported adapters and migration 0006.** `UnifiedAdapter` supports `openrouter`, `openai`, `openai_compatible`, `sarvam` (enabled via `0006_sarvam_unified_chat_phase5.sql`), and `gemini`. Providers without `unified_chat` capability (such as `wati`) fail with `400 UNSUPPORTED_CAPABILITY`.
- **Strict request validation and authorization.** `UnifiedChatRequest` enforces `#[serde(deny_unknown_fields)]`, `application/json` content type (`415`), `chat:completions` / `chat:all` / `chat:{provider}` scope enforcement (`403 SCOPE_DENIED`), validated provider slug and model identifier (`1..=128` safe ASCII characters; Gemini strips optional `models/` prefix and restricts to `[A-Za-z0-9._-]`), `1..=256` messages with at least one non-system message and bounded sizes, finite `temperature` (`0.0..=2.0`), and bounded `max_tokens` (`1..=131072`).
- **Provider request/response mapping and usage extraction.**
  - OpenAI-compatible adapters (`openrouter`, `openai`, `openai_compatible`, `sarvam`) join `v1/chat/completions` (or `chat/completions` when `base_url` ends with `/v1`), forward `stream`, attach `stream_options.include_usage = true` for OpenRouter/OpenAI/OpenAI-Compatible (omitted for Sarvam), and normalize `choices[0]`, `finish_reason`, and `usage` (`exact: true`).
  - Gemini adapter maps `system` messages into `systemInstruction`, `user`/`assistant` into `contents` (`user`/`model`), `temperature`/`max_tokens` into `generationConfig`, targets `v1beta/models/{model}:generateContent` or `:streamGenerateContent?alt=sse`, and extracts `candidates[0]` and `usageMetadata` (`exact: true`).
- **Bounded SSE normalization and redacted error mapping.** Streaming responses normalize upstream chunks inside bounded 256 KiB SSE line buffers under `stream_idle_timeout` and `max_stream_duration`, emitting `event: delta`, terminal `event: done` (with extracted token counts), and `data: [DONE]`. Non-2xx upstream errors are mapped safely (`400`/`422` -> `400 INVALID_REQUEST`, `429` -> `429 RATE_LIMITED` with clamped `Retry-After`, `504` -> `504 UPSTREAM_TIMEOUT`, others -> `502 UPSTREAM_UNAVAILABLE`) without leaking prompts, completions, raw upstream error bodies, or credentials into responses or logs.

## Consequences

- Consuming applications can invoke multiple LLM providers through a single canonical contract (`POST /api/ai/v1/chat/completions`) without storing upstream credentials or branching per provider wire format.
- Distributed DragonflyDB rate/quota/budget reservations and RabbitMQ/ClickHouse durable usage delivery remain isolated for Phases 6 and 7.
