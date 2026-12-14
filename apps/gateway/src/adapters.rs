use apiman_shared::{
    http::{ApiError, RequestIds},
    ssrf::join_upstream_url,
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use url::Url;
use uuid::Uuid;

use crate::proxy::is_valid_provider_slug;

const MAX_MODEL_LEN: usize = 128;
const MAX_MESSAGES: usize = 256;
const MAX_MESSAGE_BYTES: usize = 262_144;
const MAX_TOKENS_LIMIT: u32 = 131_072;

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum MessageRole {
    System,
    User,
    Assistant,
}

impl MessageRole {
    fn as_openai_str(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::User => "user",
            Self::Assistant => "assistant",
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChatMessage {
    pub role: MessageRole,
    pub content: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UnifiedChatRequest {
    pub provider: String,
    pub model: String,
    pub messages: Vec<ChatMessage>,
    pub temperature: Option<f64>,
    pub max_tokens: Option<u32>,
    #[serde(default)]
    pub stream: bool,
}

impl UnifiedChatRequest {
    pub fn validate(&self) -> Result<(), ApiError> {
        if !is_valid_provider_slug(&self.provider) {
            return Err(ApiError::BadRequest);
        }
        if !is_valid_model_name(&self.model) {
            return Err(ApiError::BadRequest);
        }
        if self.messages.is_empty() || self.messages.len() > MAX_MESSAGES {
            return Err(ApiError::BadRequest);
        }

        let mut has_non_system = false;
        for msg in &self.messages {
            if msg.content.is_empty()
                || msg.content.len() > MAX_MESSAGE_BYTES
                || msg.content.bytes().any(|b| b == 0)
            {
                return Err(ApiError::BadRequest);
            }
            if msg.role != MessageRole::System {
                has_non_system = true;
            }
        }
        if !has_non_system {
            return Err(ApiError::BadRequest);
        }

        if let Some(temp) = self.temperature {
            if !temp.is_finite() || !(0.0..=2.0).contains(&temp) {
                return Err(ApiError::BadRequest);
            }
        }
        if let Some(max_tokens) = self.max_tokens {
            if max_tokens == 0 || max_tokens > MAX_TOKENS_LIMIT {
                return Err(ApiError::BadRequest);
            }
        }

        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum FinishReason {
    Stop,
    Length,
    ContentFilter,
    ToolCalls,
    Other,
}

#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub struct AssistantMessage {
    pub role: &'static str,
    pub content: String,
}

#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub struct AssistantDelta {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub role: Option<&'static str>,
    pub content: String,
}

#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub struct UnifiedChoice {
    pub index: u32,
    pub message: AssistantMessage,
    pub finish_reason: FinishReason,
}

#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub struct NormalizedUsage {
    pub prompt_tokens: u64,
    pub completion_tokens: u64,
    pub total_tokens: u64,
    pub exact: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct UnifiedChatResponse {
    pub id: String,
    pub object: &'static str,
    pub provider: String,
    pub connection_id: Uuid,
    pub model: String,
    pub choices: Vec<UnifiedChoice>,
    pub usage: Option<NormalizedUsage>,
    pub provider_metadata: Value,
}

#[derive(Clone, Debug, Serialize)]
pub struct UnifiedStreamDelta {
    pub id: String,
    pub provider: String,
    pub model: String,
    pub delta: AssistantDelta,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub finish_reason: Option<FinishReason>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub usage: Option<NormalizedUsage>,
}

#[derive(Clone, Debug, Serialize)]
pub struct UnifiedStreamDone {
    pub id: String,
    pub provider: String,
    pub model: String,
    pub finish_reason: FinishReason,
    pub usage: Option<NormalizedUsage>,
}

#[derive(Clone, Debug)]
pub enum SseParsedChunk {
    Delta {
        id: Option<String>,
        model: Option<String>,
        role: Option<&'static str>,
        content: Option<String>,
        finish_reason: Option<FinishReason>,
        usage: Option<NormalizedUsage>,
    },
    Done,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnifiedAdapter {
    OpenAiCompatible {
        adapter_key: &'static str,
        send_stream_options: bool,
    },
    Gemini,
}

impl UnifiedAdapter {
    pub fn from_adapter_key(adapter_key: &str) -> Result<Self, ApiError> {
        match adapter_key {
            "openrouter" => Ok(Self::OpenAiCompatible {
                adapter_key: "openrouter",
                send_stream_options: true,
            }),
            "openai" => Ok(Self::OpenAiCompatible {
                adapter_key: "openai",
                send_stream_options: true,
            }),
            "openai_compatible" => Ok(Self::OpenAiCompatible {
                adapter_key: "openai_compatible",
                send_stream_options: true,
            }),
            "sarvam" => Ok(Self::OpenAiCompatible {
                adapter_key: "sarvam",
                send_stream_options: false,
            }),
            "gemini" => Ok(Self::Gemini),
            _ => Err(ApiError::UnsupportedCapability),
        }
    }

    pub fn build_upstream_request(
        self,
        base_url: &Url,
        req: &UnifiedChatRequest,
    ) -> Result<(Url, Value), ApiError> {
        match self {
            Self::OpenAiCompatible {
                send_stream_options,
                ..
            } => {
                let suffix = if base_url.path().trim_end_matches('/').ends_with("/v1") {
                    "chat/completions"
                } else {
                    "v1/chat/completions"
                };
                let url = join_upstream_url(base_url, suffix, None)
                    .map_err(|_| ApiError::ProviderDisabled)?;

                let messages: Vec<Value> = req
                    .messages
                    .iter()
                    .map(|m| {
                        json!({
                            "role": m.role.as_openai_str(),
                            "content": m.content,
                        })
                    })
                    .collect();

                let mut body = Map::new();
                body.insert("model".to_owned(), Value::String(req.model.clone()));
                body.insert("messages".to_owned(), Value::Array(messages));
                if let Some(temp) = req.temperature {
                    body.insert("temperature".to_owned(), json!(temp));
                }
                if let Some(max_tokens) = req.max_tokens {
                    body.insert("max_tokens".to_owned(), json!(max_tokens));
                }
                body.insert("stream".to_owned(), Value::Bool(req.stream));
                if req.stream && send_stream_options {
                    body.insert(
                        "stream_options".to_owned(),
                        json!({ "include_usage": true }),
                    );
                }
                Ok((url, Value::Object(body)))
            }
            Self::Gemini => {
                let model = normalize_gemini_model(&req.model)?;
                let action = if req.stream {
                    format!("v1beta/models/{model}:streamGenerateContent")
                } else {
                    format!("v1beta/models/{model}:generateContent")
                };
                let query = if req.stream { Some("alt=sse") } else { None };
                let url = join_upstream_url(base_url, &action, query)
                    .map_err(|_| ApiError::ProviderDisabled)?;

                let mut system_parts = Vec::new();
                let mut contents = Vec::new();
                for msg in &req.messages {
                    match msg.role {
                        MessageRole::System => {
                            system_parts.push(json!({ "text": msg.content }));
                        }
                        MessageRole::User => {
                            contents.push(json!({
                                "role": "user",
                                "parts": [{ "text": msg.content }],
                            }));
                        }
                        MessageRole::Assistant => {
                            contents.push(json!({
                                "role": "model",
                                "parts": [{ "text": msg.content }],
                            }));
                        }
                    }
                }

                let mut body = Map::new();
                if !system_parts.is_empty() {
                    body.insert(
                        "systemInstruction".to_owned(),
                        json!({ "parts": system_parts }),
                    );
                }
                body.insert("contents".to_owned(), Value::Array(contents));

                let mut gen_config = Map::new();
                if let Some(temp) = req.temperature {
                    gen_config.insert("temperature".to_owned(), json!(temp));
                }
                if let Some(max_tokens) = req.max_tokens {
                    gen_config.insert("maxOutputTokens".to_owned(), json!(max_tokens));
                }
                if !gen_config.is_empty() {
                    body.insert("generationConfig".to_owned(), Value::Object(gen_config));
                }

                Ok((url, Value::Object(body)))
            }
        }
    }

    pub fn normalize_response(
        self,
        ids: RequestIds,
        provider_slug: &str,
        connection_id: Uuid,
        requested_model: &str,
        payload: &Value,
    ) -> Result<UnifiedChatResponse, ApiError> {
        match self {
            Self::OpenAiCompatible { adapter_key, .. } => {
                let choices_arr = payload
                    .get("choices")
                    .and_then(Value::as_array)
                    .filter(|arr| !arr.is_empty())
                    .ok_or(ApiError::UpstreamUnavailable)?;
                let first = &choices_arr[0];
                let content =
                    extract_openai_message_content(first).ok_or(ApiError::UpstreamUnavailable)?;
                let finish_reason =
                    map_openai_finish_reason(first.get("finish_reason").and_then(Value::as_str));
                let id = non_empty_str(payload.get("id"))
                    .map(str::to_owned)
                    .unwrap_or_else(|| format!("chatcmpl-{}", ids.request_id));
                let model = non_empty_str(payload.get("model"))
                    .unwrap_or(requested_model)
                    .to_owned();
                let usage = parse_openai_usage(payload.get("usage"));

                let mut metadata = Map::new();
                metadata.insert("adapter".to_owned(), json!(adapter_key));
                if let Some(sfp) = non_empty_str(payload.get("system_fingerprint")) {
                    metadata.insert("system_fingerprint".to_owned(), json!(sfp));
                }

                Ok(UnifiedChatResponse {
                    id,
                    object: "chat.completion",
                    provider: provider_slug.to_owned(),
                    connection_id,
                    model,
                    choices: vec![UnifiedChoice {
                        index: 0,
                        message: AssistantMessage {
                            role: "assistant",
                            content,
                        },
                        finish_reason,
                    }],
                    usage,
                    provider_metadata: Value::Object(metadata),
                })
            }
            Self::Gemini => {
                let candidate = payload
                    .get("candidates")
                    .and_then(Value::as_array)
                    .and_then(|arr| arr.first())
                    .ok_or(ApiError::UpstreamUnavailable)?;
                let finish_reason =
                    map_gemini_finish_reason(candidate.get("finishReason").and_then(Value::as_str));
                let content = extract_gemini_text(candidate).unwrap_or_default();
                let id = non_empty_str(payload.get("responseId"))
                    .map(str::to_owned)
                    .unwrap_or_else(|| format!("chatcmpl-{}", ids.request_id));
                let model = non_empty_str(payload.get("modelVersion"))
                    .unwrap_or(requested_model)
                    .to_owned();
                let usage = parse_gemini_usage(payload.get("usageMetadata"));

                let mut metadata = Map::new();
                metadata.insert("adapter".to_owned(), json!("gemini"));
                if let Some(mv) = non_empty_str(payload.get("modelVersion")) {
                    metadata.insert("model_version".to_owned(), json!(mv));
                }
                if let Some(cached) = payload
                    .get("usageMetadata")
                    .and_then(|u| u.get("cachedContentTokenCount"))
                    .and_then(Value::as_u64)
                {
                    metadata.insert("cached_content_tokens".to_owned(), json!(cached));
                }

                Ok(UnifiedChatResponse {
                    id,
                    object: "chat.completion",
                    provider: provider_slug.to_owned(),
                    connection_id,
                    model,
                    choices: vec![UnifiedChoice {
                        index: 0,
                        message: AssistantMessage {
                            role: "assistant",
                            content,
                        },
                        finish_reason,
                    }],
                    usage,
                    provider_metadata: Value::Object(metadata),
                })
            }
        }
    }

    pub fn parse_sse_data(self, raw_data: &str) -> Result<SseParsedChunk, ApiError> {
        let trimmed = raw_data.trim();
        if trimmed == "[DONE]" {
            return Ok(SseParsedChunk::Done);
        }
        let payload: Value =
            serde_json::from_str(trimmed).map_err(|_| ApiError::UpstreamUnavailable)?;

        match self {
            Self::OpenAiCompatible { .. } => {
                let id = non_empty_str(payload.get("id")).map(str::to_owned);
                let model = non_empty_str(payload.get("model")).map(str::to_owned);
                let usage = parse_openai_usage(payload.get("usage"));

                let mut role = None;
                let mut content = None;
                let mut finish_reason = None;
                if let Some(first) = payload
                    .get("choices")
                    .and_then(Value::as_array)
                    .and_then(|arr| arr.first())
                {
                    if let Some(delta) = first.get("delta") {
                        if non_empty_str(delta.get("role")) == Some("assistant") {
                            role = Some("assistant");
                        }
                        if let Some(text) = delta.get("content").and_then(Value::as_str) {
                            if !text.is_empty() {
                                content = Some(text.to_owned());
                            }
                        }
                    }
                    if let Some(raw_reason) = first.get("finish_reason").and_then(Value::as_str) {
                        finish_reason = Some(map_openai_finish_reason(Some(raw_reason)));
                    }
                }

                Ok(SseParsedChunk::Delta {
                    id,
                    model,
                    role,
                    content,
                    finish_reason,
                    usage,
                })
            }
            Self::Gemini => {
                let id = non_empty_str(payload.get("responseId")).map(str::to_owned);
                let model = non_empty_str(payload.get("modelVersion")).map(str::to_owned);
                let usage = parse_gemini_usage(payload.get("usageMetadata"));

                let mut content = None;
                let mut finish_reason = None;
                if let Some(candidate) = payload
                    .get("candidates")
                    .and_then(Value::as_array)
                    .and_then(|arr| arr.first())
                {
                    if let Some(text) = extract_gemini_text(candidate) {
                        if !text.is_empty() {
                            content = Some(text);
                        }
                    }
                    if let Some(raw_reason) = candidate.get("finishReason").and_then(Value::as_str)
                    {
                        finish_reason = Some(map_gemini_finish_reason(Some(raw_reason)));
                    }
                }

                Ok(SseParsedChunk::Delta {
                    id,
                    model,
                    role: content.as_ref().map(|_| "assistant"),
                    content,
                    finish_reason,
                    usage,
                })
            }
        }
    }
}

fn is_valid_model_name(raw: &str) -> bool {
    !raw.is_empty()
        && raw.len() <= MAX_MODEL_LEN
        && !raw.contains("..")
        && !raw.contains("//")
        && !raw.contains('\\')
        && !raw.contains('?')
        && !raw.contains('#')
        && !raw.contains('@')
        && raw.bytes().all(|b| (0x21..=0x7e).contains(&b))
}

fn normalize_gemini_model(raw: &str) -> Result<&str, ApiError> {
    let trimmed = raw.strip_prefix("models/").unwrap_or(raw);
    if trimmed.is_empty()
        || trimmed.len() > MAX_MODEL_LEN
        || trimmed.contains("..")
        || !trimmed
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
    {
        return Err(ApiError::BadRequest);
    }
    Ok(trimmed)
}

fn non_empty_str(value: Option<&Value>) -> Option<&str> {
    value.and_then(Value::as_str).filter(|s| !s.is_empty())
}

fn extract_openai_message_content(choice: &Value) -> Option<String> {
    let message = choice.get("message")?;
    if let Some(text) = message.get("content").and_then(Value::as_str) {
        return Some(text.to_owned());
    }
    if let Some(parts) = message.get("content").and_then(Value::as_array) {
        let mut out = String::new();
        for part in parts {
            if let Some(text) = part.get("text").and_then(Value::as_str) {
                out.push_str(text);
            }
        }
        return Some(out);
    }
    if message.get("content").is_some_and(Value::is_null) {
        return Some(String::new());
    }
    None
}

fn extract_gemini_text(candidate: &Value) -> Option<String> {
    let parts = candidate
        .get("content")
        .and_then(|c| c.get("parts"))
        .and_then(Value::as_array)?;
    let mut out = String::new();
    for part in parts {
        if let Some(text) = part.get("text").and_then(Value::as_str) {
            out.push_str(text);
        }
    }
    Some(out)
}

fn map_openai_finish_reason(raw: Option<&str>) -> FinishReason {
    match raw {
        Some("stop") | None => FinishReason::Stop,
        Some("length") => FinishReason::Length,
        Some("content_filter") => FinishReason::ContentFilter,
        Some("tool_calls" | "function_call") => FinishReason::ToolCalls,
        Some(_) => FinishReason::Other,
    }
}

fn map_gemini_finish_reason(raw: Option<&str>) -> FinishReason {
    match raw {
        Some("STOP") | None => FinishReason::Stop,
        Some("MAX_TOKENS") => FinishReason::Length,
        Some("SAFETY" | "RECITATION" | "BLOCKLIST" | "PROHIBITED_CONTENT" | "SPII") => {
            FinishReason::ContentFilter
        }
        Some(_) => FinishReason::Other,
    }
}

fn parse_openai_usage(value: Option<&Value>) -> Option<NormalizedUsage> {
    let obj = value?.as_object()?;
    let prompt = obj.get("prompt_tokens").and_then(Value::as_u64);
    let completion = obj.get("completion_tokens").and_then(Value::as_u64);
    let total = obj.get("total_tokens").and_then(Value::as_u64);
    if prompt.is_none() && completion.is_none() && total.is_none() {
        return None;
    }
    let prompt_tokens = prompt.unwrap_or(0);
    let completion_tokens = completion.unwrap_or(0);
    let total_tokens = total.unwrap_or(prompt_tokens.saturating_add(completion_tokens));
    Some(NormalizedUsage {
        prompt_tokens,
        completion_tokens,
        total_tokens,
        exact: true,
    })
}

fn parse_gemini_usage(value: Option<&Value>) -> Option<NormalizedUsage> {
    let obj = value?.as_object()?;
    let prompt = obj.get("promptTokenCount").and_then(Value::as_u64);
    let completion = obj.get("candidatesTokenCount").and_then(Value::as_u64);
    let total = obj.get("totalTokenCount").and_then(Value::as_u64);
    if prompt.is_none() && completion.is_none() && total.is_none() {
        return None;
    }
    let prompt_tokens = prompt.unwrap_or(0);
    let completion_tokens = completion.unwrap_or(0);
    let total_tokens = total.unwrap_or(prompt_tokens.saturating_add(completion_tokens));
    Some(NormalizedUsage {
        prompt_tokens,
        completion_tokens,
        total_tokens,
        exact: true,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_req(provider: &str, model: &str, stream: bool) -> UnifiedChatRequest {
        UnifiedChatRequest {
            provider: provider.to_owned(),
            model: model.to_owned(),
            messages: vec![
                ChatMessage {
                    role: MessageRole::System,
                    content: "Be concise.".to_owned(),
                },
                ChatMessage {
                    role: MessageRole::User,
                    content: "Hello".to_owned(),
                },
            ],
            temperature: Some(0.5),
            max_tokens: Some(128),
            stream,
        }
    }

    #[test]
    fn validates_canonical_request_and_rejects_bad_inputs() {
        assert!(
            sample_req("openrouter", "openai/gpt-4o-mini:free", false)
                .validate()
                .is_ok()
        );

        let system_only = UnifiedChatRequest {
            provider: "openrouter".to_owned(),
            model: "gpt-4o".to_owned(),
            messages: vec![ChatMessage {
                role: MessageRole::System,
                content: "Only system".to_owned(),
            }],
            temperature: None,
            max_tokens: None,
            stream: false,
        };
        assert!(system_only.validate().is_err());

        let mut bad_temp = sample_req("openai", "gpt-4o", false);
        bad_temp.temperature = Some(2.5);
        assert!(bad_temp.validate().is_err());

        let mut bad_model = sample_req("openai", "../secret", false);
        assert!(bad_model.validate().is_err());
        bad_model.model = "bad model".to_owned();
        assert!(bad_model.validate().is_err());

        let unknown_field = json!({
            "provider": "openrouter",
            "model": "gpt-4o",
            "messages": [{"role": "user", "content": "hi"}],
            "upstream_url": "https://evil.test"
        });
        assert!(serde_json::from_value::<UnifiedChatRequest>(unknown_field).is_err());

        assert!(UnifiedAdapter::from_adapter_key("wati").is_err());
    }

    #[test]
    fn maps_requests_and_normalizes_responses_and_sse_for_all_adapters() {
        let ids = RequestIds {
            request_id: Uuid::new_v4(),
            correlation_id: Uuid::new_v4(),
        };
        let conn_id = Uuid::new_v4();

        // OpenRouter streaming request
        let or_adapter = UnifiedAdapter::from_adapter_key("openrouter").unwrap();
        let or_base = Url::parse("https://openrouter.ai/api").unwrap();
        let (or_url, or_body) = or_adapter
            .build_upstream_request(
                &or_base,
                &sample_req("openrouter", "openai/gpt-4o-mini", true),
            )
            .unwrap();
        assert_eq!(
            or_url.as_str(),
            "https://openrouter.ai/api/v1/chat/completions"
        );
        assert_eq!(or_body["stream"], true);
        assert_eq!(or_body["stream_options"]["include_usage"], true);

        // OpenAI-Compatible base ending in /v1 avoids duplicate /v1
        let compat_adapter = UnifiedAdapter::from_adapter_key("openai_compatible").unwrap();
        let compat_base = Url::parse("https://llm.example.com/v1").unwrap();
        let (compat_url, _) = compat_adapter
            .build_upstream_request(
                &compat_base,
                &sample_req("openai-compatible", "llama-3.3", false),
            )
            .unwrap();
        assert_eq!(
            compat_url.as_str(),
            "https://llm.example.com/v1/chat/completions"
        );

        // Sarvam omits stream_options
        let sarvam_adapter = UnifiedAdapter::from_adapter_key("sarvam").unwrap();
        let sarvam_base = Url::parse("https://api.sarvam.ai").unwrap();
        let (sarvam_url, sarvam_body) = sarvam_adapter
            .build_upstream_request(&sarvam_base, &sample_req("sarvam", "sarvam-m", true))
            .unwrap();
        assert_eq!(
            sarvam_url.as_str(),
            "https://api.sarvam.ai/v1/chat/completions"
        );
        assert!(sarvam_body.get("stream_options").is_none());

        let oa_norm = or_adapter
            .normalize_response(
                ids,
                "openrouter",
                conn_id,
                "openai/gpt-4o-mini",
                &json!({
                    "id": "chatcmpl-99",
                    "model": "openai/gpt-4o-mini",
                    "choices": [{"index": 0, "message": {"role": "assistant", "content": "Hi there!"}, "finish_reason": "stop"}],
                    "usage": {"prompt_tokens": 11, "completion_tokens": 4, "total_tokens": 15}
                }),
            )
            .unwrap();
        assert_eq!(oa_norm.choices[0].message.content, "Hi there!");
        assert_eq!(oa_norm.choices[0].finish_reason, FinishReason::Stop);
        assert_eq!(
            oa_norm.usage,
            Some(NormalizedUsage {
                prompt_tokens: 11,
                completion_tokens: 4,
                total_tokens: 15,
                exact: true
            })
        );

        // Gemini non-streaming & SSE
        let gem_adapter = UnifiedAdapter::from_adapter_key("gemini").unwrap();
        let gem_base = Url::parse("https://generativelanguage.googleapis.com").unwrap();
        assert!(
            gem_adapter
                .build_upstream_request(&gem_base, &sample_req("gemini", "gemini-2.5:inject", true))
                .is_err()
        );
        let (gem_url, gem_body) = gem_adapter
            .build_upstream_request(
                &gem_base,
                &sample_req("gemini", "models/gemini-2.5-flash", true),
            )
            .unwrap();
        assert_eq!(
            gem_url.as_str(),
            "https://generativelanguage.googleapis.com/v1beta/models/gemini-2.5-flash:streamGenerateContent?alt=sse"
        );
        assert_eq!(
            gem_body["systemInstruction"]["parts"][0]["text"],
            "Be concise."
        );
        assert_eq!(gem_body["contents"][0]["role"], "user");
        assert_eq!(gem_body["generationConfig"]["maxOutputTokens"], 128);

        let gem_norm = gem_adapter
            .normalize_response(
                ids,
                "gemini",
                conn_id,
                "gemini-2.5-flash",
                &json!({
                    "candidates": [{"content": {"parts": [{"text": "Gem response"}], "role": "model"}, "finishReason": "MAX_TOKENS"}],
                    "usageMetadata": {"promptTokenCount": 7, "candidatesTokenCount": 9, "totalTokenCount": 16},
                    "modelVersion": "gemini-2.5-flash-001"
                }),
            )
            .unwrap();
        assert_eq!(gem_norm.choices[0].message.content, "Gem response");
        assert_eq!(gem_norm.choices[0].finish_reason, FinishReason::Length);
        assert_eq!(gem_norm.usage.unwrap().total_tokens, 16);
        assert_eq!(
            gem_norm.provider_metadata["model_version"],
            "gemini-2.5-flash-001"
        );

        match gem_adapter
            .parse_sse_data(
                r#"{"candidates":[{"content":{"parts":[{"text":"part "}],"role":"model"},"finishReason":"STOP"}],"usageMetadata":{"promptTokenCount":3,"candidatesTokenCount":2,"totalTokenCount":5}}"#,
            )
            .unwrap()
        {
            SseParsedChunk::Delta {
                content,
                finish_reason,
                usage,
                ..
            } => {
                assert_eq!(content.as_deref(), Some("part "));
                assert_eq!(finish_reason, Some(FinishReason::Stop));
                assert_eq!(usage.unwrap().total_tokens, 5);
            }
            SseParsedChunk::Done => panic!("expected delta"),
        }

        assert!(matches!(
            or_adapter.parse_sse_data("[DONE]").unwrap(),
            SseParsedChunk::Done
        ));
    }
}
