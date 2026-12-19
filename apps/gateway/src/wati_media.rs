use crate::proxy::{
    ApiKeyContextRow, AssignedConnectionRow, GatewayState, apply_provider_auth,
    build_pinned_client, decrypt_connection_secret,
};
use apiman_shared::{
    http::{ApiError, RequestIds},
    ssrf::{join_upstream_url, resolve_and_check_ssrf},
};
use axum::http::{Method, Uri};
use reqwest::{StatusCode as ReqwestStatus, redirect::Policy};
use serde_json::Value;
use std::{
    collections::{BTreeMap, HashMap},
    net::IpAddr,
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::{sync::RwLock, task::JoinSet, time::timeout};
use url::Url;
use uuid::Uuid;

const TEMPLATE_CACHE_TTL: Duration = Duration::from_secs(120);
const TEMPLATE_NEGATIVE_TTL: Duration = Duration::from_secs(30);
const TEMPLATE_REFRESH_MIN_AGE: Duration = Duration::from_secs(15);
const TEMPLATE_FETCH_TIMEOUT: Duration = Duration::from_secs(3);
const MEDIA_PROBE_CONNECT_TIMEOUT: Duration = Duration::from_secs(3);
const MEDIA_PROBE_REQUEST_TIMEOUT: Duration = Duration::from_secs(6);
const MEDIA_PROBE_SAMPLE_BYTES: usize = 2048;
const MEDIA_PROBE_MAX_REDIRECTS: usize = 5;
const MEDIA_PROBE_MAX_CONCURRENCY: usize = 5;
const MEDIA_PROBE_MAX_URLS: usize = 50;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MediaKind {
    Image,
    Pdf,
    Document,
    Video,
    Audio,
    AnyFile,
}

impl MediaKind {
    fn specificity(self) -> u8 {
        match self {
            Self::Pdf => 4,
            Self::Image | Self::Video | Self::Audio => 3,
            Self::Document => 2,
            Self::AnyFile => 1,
        }
    }

    fn merge(self, other: Self) -> Self {
        if other.specificity() > self.specificity() {
            other
        } else {
            self
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Image => "image",
            Self::Pdf => "pdf",
            Self::Document => "document",
            Self::Video => "video",
            Self::Audio => "audio",
            Self::AnyFile => "file",
        }
    }
}

#[derive(Debug)]
pub(crate) struct MediaVerificationFailure {
    pub(crate) error: ApiError,
    pub(crate) log_reason: String,
}

impl MediaVerificationFailure {
    fn new(error: ApiError, source: &str, detail: &str) -> Self {
        Self {
            error,
            log_reason: format!("Pre-flight media check failed ({source}): {detail}"),
        }
    }
}

#[derive(Clone, Debug)]
struct TemplateMediaSpec {
    kind: MediaKind,
    link_template: String,
    placeholders: Vec<String>,
}

#[derive(Clone, Debug)]
struct CachedCatalog {
    bodies: HashMap<String, Value>,
    fetched_at: Instant,
    ttl: Duration,
    templates: HashMap<String, TemplateMediaSpec>,
}

#[derive(Clone, Default)]
pub(crate) struct WatiTemplateCache {
    inner: Arc<RwLock<HashMap<Uuid, CachedCatalog>>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WatiMediaScope {
    ExplicitFileByUrl,
    TemplateSend,
    DirectMessage,
}

#[derive(Debug, Clone)]
struct MediaCheckTarget {
    source: String,
    raw_url: String,
    kind: MediaKind,
}

fn classify_wati_operation(
    method: &Method,
    op_id: Option<&str>,
    route_path: &str,
) -> Option<WatiMediaScope> {
    if !matches!(*method, Method::POST | Method::PUT) {
        return None;
    }
    if let Some(id) = op_id {
        return match id {
            "conversations_sendfileviaurl" | "sendsessionfileviaurl" => {
                Some(WatiMediaScope::ExplicitFileByUrl)
            }
            "sendtemplatemessage"
            | "sendtemplatemessages"
            | "v2_sendtemplatemessage"
            | "v2_sendtemplatemessages"
            | "messagetemplate_sendtemplatemessages"
            | "messagetemplate_scheduletemplatemessages"
            | "schedulebroadcast"
            | "schedulebroadcastfromsavedsegment" => Some(WatiMediaScope::TemplateSend),
            "senddirectsendmessage"
            | "senddirectsendmessages"
            | "sendinteractivectaurlmessage"
            | "sendinteractivebuttonsmessage"
            | "sendinteractivelistmessage"
            | "sendorderdetails"
            | "sendorderdetailstemplate"
            | "sendcheckoutbuttontemplate"
            | "conversations_sendinteractivemessage" => Some(WatiMediaScope::DirectMessage),
            _ => None,
        };
    }

    let lower = route_path.trim_matches('/').to_ascii_lowercase();
    if lower == "api/ext/v3/conversations/messages/fileviaurl"
        || lower.starts_with("api/v1/sendsessionfileviaurl")
    {
        return Some(WatiMediaScope::ExplicitFileByUrl);
    }
    if matches!(
        lower.as_str(),
        "api/v1/sendtemplatemessage"
            | "api/v1/sendtemplatemessages"
            | "api/v2/sendtemplatemessage"
            | "api/v2/sendtemplatemessages"
            | "api/ext/v3/messagetemplates/send"
            | "api/ext/v3/messagetemplates/schedule"
            | "api/v1/broadcast/schedulebroadcast"
            | "api/v1/schedulebroadcastfromsegment"
    ) {
        return Some(WatiMediaScope::TemplateSend);
    }
    None
}

#[allow(clippy::too_many_arguments)]
pub(crate) async fn verify_wati_media_urls(
    state: &GatewayState,
    ids: RequestIds,
    key_ctx: &ApiKeyContextRow,
    selected: &AssignedConnectionRow,
    conn_base_url: &Url,
    allow_loopback: bool,
    method: &Method,
    op_id: Option<&str>,
    route_path: &str,
    uri: &Uri,
    content_type: Option<&str>,
    body_bytes: &[u8],
    template_name: Option<&str>,
) -> Result<(), MediaVerificationFailure> {
    let Some(scope) = classify_wati_operation(method, op_id, route_path) else {
        return Ok(());
    };

    let json_body: Option<Value> = if !body_bytes.is_empty()
        && (content_type.is_some_and(|ct| ct.to_ascii_lowercase().contains("json"))
            || body_bytes
                .iter()
                .copied()
                .find(|b| !b.is_ascii_whitespace())
                == Some(b'{'))
    {
        serde_json::from_slice::<Value>(body_bytes).ok()
    } else {
        None
    };

    let form_pairs = parse_query_and_form_pairs(uri, content_type, body_bytes);
    let resolved_template_name = template_name.map(str::to_owned).or_else(|| {
        form_pairs
            .iter()
            .find(|(k, _)| matches!(k.as_str(), "template_name" | "templateName"))
            .map(|(_, v)| v.trim().to_owned())
            .filter(|v| !v.is_empty())
    });

    let template_spec = if scope == WatiMediaScope::TemplateSend {
        if let Some(ref tpl_name) = resolved_template_name {
            lookup_template_media_spec(
                state,
                ids,
                key_ctx,
                selected,
                conn_base_url,
                allow_loopback,
                tpl_name,
            )
            .await
        } else {
            None
        }
    } else {
        None
    };

    let targets = extract_media_targets(
        scope,
        &form_pairs,
        json_body.as_ref(),
        template_spec.as_ref(),
    )?;

    if targets.is_empty() {
        return Ok(());
    }

    probe_all_targets(&targets, allow_loopback).await
}

fn parse_query_and_form_pairs(
    uri: &Uri,
    content_type: Option<&str>,
    body_bytes: &[u8],
) -> Vec<(String, String)> {
    let mut pairs = Vec::new();
    if let Some(query) = uri.query() {
        for (k, v) in url::form_urlencoded::parse(query.as_bytes()) {
            pairs.push((k.into_owned(), v.into_owned()));
        }
    }
    if !body_bytes.is_empty()
        && content_type.is_some_and(|ct| ct.to_ascii_lowercase().contains("x-www-form-urlencoded"))
    {
        for (k, v) in url::form_urlencoded::parse(body_bytes) {
            pairs.push((k.into_owned(), v.into_owned()));
        }
    }
    pairs
}

async fn lookup_template_media_spec(
    state: &GatewayState,
    ids: RequestIds,
    key_ctx: &ApiKeyContextRow,
    selected: &AssignedConnectionRow,
    conn_base_url: &Url,
    allow_loopback: bool,
    template_name: &str,
) -> Option<TemplateMediaSpec> {
    let key = template_name.trim().to_ascii_lowercase();
    if key.is_empty() {
        return None;
    }

    if let Some(found) = state
        .wati_template_cache
        .get_fresh(selected.connection_id, &key)
        .await
    {
        return found;
    }

    if state.db.pool().is_closed() {
        return None;
    }

    let fetched =
        fetch_wati_template_catalog(state, ids, key_ctx, selected, conn_base_url, allow_loopback)
            .await;

    let (ttl, (templates, bodies)) = match fetched {
        Ok(map) => (TEMPLATE_CACHE_TTL, map),
        Err(()) => (TEMPLATE_NEGATIVE_TTL, Default::default()),
    };
    let result = templates.get(&key).cloned();
    state
        .wati_template_cache
        .put(
            selected.connection_id,
            CachedCatalog {
                bodies,
                fetched_at: Instant::now(),
                ttl,
                templates,
            },
        )
        .await;
    result
}

impl WatiTemplateCache {
    pub(crate) async fn template_body(&self, id: Uuid, name: &str) -> Option<Value> {
        let guard = self.inner.read().await;
        let catalog = guard.get(&id)?;
        if catalog.fetched_at.elapsed() >= catalog.ttl {
            return None;
        }
        catalog
            .bodies
            .get(&name.trim().to_ascii_lowercase())
            .cloned()
    }
    async fn get_fresh(
        &self,
        connection_id: Uuid,
        template_key: &str,
    ) -> Option<Option<TemplateMediaSpec>> {
        let guard = self.inner.read().await;
        let entry = guard.get(&connection_id)?;
        let age = entry.fetched_at.elapsed();
        if age >= entry.ttl {
            return None;
        }
        if let Some(spec) = entry.templates.get(template_key) {
            return Some(Some(spec.clone()));
        }
        // If catalog was fetched recently and didn't include this template, refresh once after 15s
        // in case the operator just created/approved a new template.
        if entry.ttl == TEMPLATE_CACHE_TTL && age >= TEMPLATE_REFRESH_MIN_AGE {
            return None;
        }
        Some(None)
    }

    async fn put(&self, connection_id: Uuid, catalog: CachedCatalog) {
        let mut guard = self.inner.write().await;
        if guard.len() > 256 {
            guard.retain(|_, c| c.fetched_at.elapsed() < c.ttl);
        }
        guard.insert(connection_id, catalog);
    }
}

async fn fetch_wati_template_catalog(
    state: &GatewayState,
    ids: RequestIds,
    key_ctx: &ApiKeyContextRow,
    selected: &AssignedConnectionRow,
    conn_base_url: &Url,
    allow_loopback: bool,
) -> Result<(HashMap<String, TemplateMediaSpec>, HashMap<String, Value>), ()> {
    let base = apiman_shared::wati::base_for(conn_base_url.clone(), "api/v1/getMessageTemplates");
    let url = join_upstream_url(
        &base,
        "api/v1/getMessageTemplates",
        Some("pageSize=500&pageNumber=1"),
    )
    .map_err(|_| ())?;
    let client = build_pinned_client(state, ids, &url, allow_loopback)
        .await
        .map_err(|_| ())?;
    let secret = decrypt_connection_secret(state, ids, key_ctx, selected)
        .await
        .map_err(|_| ())?;
    let req = apply_provider_auth(client.get(url), &selected.auth_scheme, secret.as_str())
        .map_err(|_| ())?;
    drop(secret);

    let resp = timeout(TEMPLATE_FETCH_TIMEOUT, req.send())
        .await
        .map_err(|_| ())?
        .map_err(|_| ())?;
    if !resp.status().is_success() {
        return Err(());
    }
    let body = timeout(TEMPLATE_FETCH_TIMEOUT, resp.bytes())
        .await
        .map_err(|_| ())?
        .map_err(|_| ())?;
    let parsed: Value = serde_json::from_slice(&body).map_err(|_| ())?;
    let mut bodies = HashMap::new();
    if std::env::var("APIMAN_CAPTURE_JSON").as_deref() == Ok("1") {
        if let Some(items) = parsed
            .get("messageTemplates")
            .or_else(|| parsed.get("message_templates"))
            .and_then(Value::as_array)
        {
            for tpl in items.iter().take(500) {
                let field = |keys: &[&str]| {
                    keys.iter()
                        .find_map(|key| tpl[*key].as_str().filter(|v| !v.is_empty()))
                };
                if let (Some(name), Some(body)) = (
                    field(&["elementName", "element_name", "name"]),
                    field(&["body", "bodyText", "bodyOriginal", "body_text"]),
                ) {
                    let mut body = Value::String(body.to_owned());
                    crate::analytics::scrub(&mut body);
                    bodies.insert(name.trim().to_ascii_lowercase(), body);
                }
            }
        }
    }
    Ok((parse_wati_template_catalog(&parsed), bodies))
}

fn parse_wati_template_catalog(json: &Value) -> HashMap<String, TemplateMediaSpec> {
    let mut map = HashMap::new();
    let Some(items) = json
        .get("messageTemplates")
        .or_else(|| json.get("message_templates"))
        .and_then(Value::as_array)
    else {
        return map;
    };

    for tpl in items {
        let Some(name) = tpl
            .get("elementName")
            .or_else(|| tpl.get("element_name"))
            .or_else(|| tpl.get("name"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        let Some(header) = tpl.get("header").and_then(Value::as_object) else {
            continue;
        };
        let Some(kind) = parse_header_media_kind(header) else {
            continue;
        };
        let link_template = header
            .get("link")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("");
        if link_template.is_empty() {
            continue;
        }
        let placeholders = extract_placeholders(link_template);
        if placeholders.is_empty() && !looks_like_http_scheme(link_template) {
            continue;
        }
        map.insert(
            name.to_ascii_lowercase(),
            TemplateMediaSpec {
                kind,
                link_template: link_template.to_owned(),
                placeholders,
            },
        );
    }
    map
}

fn parse_header_media_kind(header: &serde_json::Map<String, Value>) -> Option<MediaKind> {
    let type_str = header
        .get("typeString")
        .or_else(|| header.get("headerTypeString"))
        .and_then(Value::as_str)
        .map(|s| s.trim().to_ascii_lowercase());
    if let Some(ref ts) = type_str {
        match ts.as_str() {
            "image" => return Some(MediaKind::Image),
            "video" => return Some(MediaKind::Video),
            "document" => return Some(MediaKind::Document),
            "audio" => return Some(MediaKind::Audio),
            "text" | "none" | "" => {}
            _ => {}
        }
    }
    match header.get("type").and_then(Value::as_u64) {
        Some(2) => Some(MediaKind::Image),
        Some(3) => Some(MediaKind::Video),
        Some(4) => Some(MediaKind::Document),
        _ => None,
    }
}

fn extract_placeholders(template: &str) -> Vec<String> {
    let mut vars = Vec::new();
    let mut rest = template;
    while let Some(start) = rest.find("{{") {
        let after = &rest[start + 2..];
        let Some(end) = after.find("}}") else {
            break;
        };
        let key = after[..end].trim().to_ascii_lowercase();
        if !key.is_empty() && !vars.contains(&key) {
            vars.push(key);
        }
        rest = &after[end + 2..];
    }
    vars
}

fn render_link_template(
    link_template: &str,
    params: &HashMap<String, String>,
) -> Result<String, String> {
    let mut out = String::with_capacity(link_template.len());
    let mut rest = link_template;
    while let Some(start) = rest.find("{{") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        let Some(end) = after.find("}}") else {
            out.push_str(&rest[start..]);
            rest = "";
            break;
        };
        let var_key = after[..end].trim().to_ascii_lowercase();
        let Some(val) = params.get(&var_key) else {
            return Err(var_key);
        };
        let trimmed = val.trim();
        if trimmed.is_empty() {
            return Err(var_key);
        }
        out.push_str(trimmed);
        rest = &after[end + 2..];
    }
    out.push_str(rest);
    Ok(out)
}

fn extract_media_targets(
    scope: WatiMediaScope,
    form_pairs: &[(String, String)],
    json_body: Option<&Value>,
    template_spec: Option<&TemplateMediaSpec>,
) -> Result<Vec<MediaCheckTarget>, MediaVerificationFailure> {
    let mut targets: BTreeMap<String, MediaCheckTarget> = BTreeMap::new();

    match scope {
        WatiMediaScope::ExplicitFileByUrl => {
            let mut found_url: Option<(&str, &str)> = None;
            for (k, v) in form_pairs {
                if is_explicit_url_key(k) {
                    found_url = Some((k.as_str(), v.as_str()));
                    break;
                }
            }
            if found_url.is_none() {
                if let Some(obj) = json_body.and_then(Value::as_object) {
                    for key in ["url", "fileUrl", "file_url", "mediaUrl", "media_url"] {
                        if let Some(val) = obj.get(key) {
                            let s = val.as_str().unwrap_or("");
                            found_url = Some((key, s));
                            break;
                        }
                    }
                }
            }
            let Some((field, raw)) = found_url else {
                return Err(MediaVerificationFailure::new(
                    ApiError::MediaUrlInvalid,
                    "fileViaUrl",
                    "missing required file url parameter",
                ));
            };
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                return Err(MediaVerificationFailure::new(
                    ApiError::MediaUrlInvalid,
                    field,
                    "empty file url",
                ));
            }
            let kind = infer_media_kind_from_url(trimmed).unwrap_or(MediaKind::AnyFile);
            insert_target(&mut targets, field.to_owned(), trimmed.to_owned(), kind);
        }
        WatiMediaScope::TemplateSend => {
            for (k, v) in form_pairs {
                classify_key_value_candidate(&mut targets, k, v)?;
            }
            if let Some(body) = json_body {
                collect_template_json_targets(&mut targets, body, template_spec)?;
            } else if let Some(spec) = template_spec {
                let param_map: HashMap<String, String> = form_pairs
                    .iter()
                    .map(|(k, v)| (k.trim().to_ascii_lowercase(), v.clone()))
                    .collect();
                resolve_template_spec_into_targets(&mut targets, spec, &param_map)?;
            }
        }
        WatiMediaScope::DirectMessage => {
            for (k, v) in form_pairs {
                classify_key_value_candidate(&mut targets, k, v)?;
            }
            if let Some(body) = json_body {
                collect_direct_json_targets(&mut targets, body, None)?;
            }
        }
    }

    Ok(targets.into_values().take(MEDIA_PROBE_MAX_URLS).collect())
}

fn resolve_template_spec_into_targets(
    targets: &mut BTreeMap<String, MediaCheckTarget>,
    spec: &TemplateMediaSpec,
    param_map: &HashMap<String, String>,
) -> Result<(), MediaVerificationFailure> {
    if spec.placeholders.is_empty() {
        if looks_like_http_scheme(&spec.link_template) {
            let kind = infer_media_kind_from_url(&spec.link_template)
                .map_or(spec.kind, |ext| spec.kind.merge(ext));
            insert_target(
                targets,
                "template.header.link".to_owned(),
                spec.link_template.clone(),
                kind,
            );
        }
        return Ok(());
    }

    match render_link_template(&spec.link_template, param_map) {
        Ok(resolved) => {
            if !looks_like_http_scheme(&resolved) {
                return Err(MediaVerificationFailure::new(
                    ApiError::MediaUrlInvalid,
                    &format!("param '{}'", spec.placeholders.join(",")),
                    "resolved template media header is not an http/https URL",
                ));
            }
            let kind =
                infer_media_kind_from_url(&resolved).map_or(spec.kind, |ext| spec.kind.merge(ext));
            insert_target(
                targets,
                format!("param '{}'", spec.placeholders.join(",")),
                resolved,
                kind,
            );
            Ok(())
        }
        Err(missing_var) => Err(MediaVerificationFailure::new(
            ApiError::MediaUrlInvalid,
            &format!("param '{missing_var}'"),
            "missing or empty template media header parameter",
        )),
    }
}

fn collect_template_json_targets(
    targets: &mut BTreeMap<String, MediaCheckTarget>,
    body: &Value,
    template_spec: Option<&TemplateMediaSpec>,
) -> Result<(), MediaVerificationFailure> {
    let Some(root) = body.as_object() else {
        return Ok(());
    };

    let mut checked_any_batch = false;
    for batch_key in ["receivers", "recipients", "items"] {
        if let Some(arr) = root.get(batch_key).and_then(Value::as_array) {
            checked_any_batch = true;
            for item in arr {
                if let Some(obj) = item.as_object() {
                    let params = extract_param_map(obj, Some(root));
                    if let Some(spec) = template_spec {
                        resolve_template_spec_into_targets(targets, spec, &params)?;
                    }
                    collect_named_params_and_media_fields(targets, obj)?;
                }
            }
        }
    }

    if !checked_any_batch {
        let params = extract_param_map(root, None);
        if let Some(spec) = template_spec {
            resolve_template_spec_into_targets(targets, spec, &params)?;
        }
    }
    collect_named_params_and_media_fields(targets, root)?;
    Ok(())
}

fn collect_named_params_and_media_fields(
    targets: &mut BTreeMap<String, MediaCheckTarget>,
    obj: &serde_json::Map<String, Value>,
) -> Result<(), MediaVerificationFailure> {
    for param_key in ["parameters", "customParams", "custom_params"] {
        match obj.get(param_key) {
            Some(Value::Array(items)) => {
                for entry in items {
                    let Some(pair) = entry.as_object() else {
                        continue;
                    };
                    let name = pair
                        .get("name")
                        .or_else(|| pair.get("key"))
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    let value = pair.get("value").and_then(Value::as_str).unwrap_or("");
                    classify_key_value_candidate(targets, name, value)?;
                }
            }
            Some(Value::Object(map)) => {
                for (name, v) in map {
                    if let Some(value) = v.as_str() {
                        classify_key_value_candidate(targets, name, value)?;
                    }
                }
            }
            _ => {}
        }
    }

    for (k, v) in obj {
        if matches!(
            k.as_str(),
            "parameters" | "customParams" | "custom_params" | "receivers" | "recipients" | "items"
        ) {
            continue;
        }
        collect_direct_json_targets(targets, v, Some(k))?;
    }
    Ok(())
}

fn extract_param_map(
    obj: &serde_json::Map<String, Value>,
    fallback_root: Option<&serde_json::Map<String, Value>>,
) -> HashMap<String, String> {
    let mut map = HashMap::new();
    if let Some(root) = fallback_root {
        insert_params_from_object(root, &mut map);
    }
    insert_params_from_object(obj, &mut map);
    map
}

fn insert_params_from_object(
    obj: &serde_json::Map<String, Value>,
    out: &mut HashMap<String, String>,
) {
    for key in ["parameters", "customParams", "custom_params"] {
        match obj.get(key) {
            Some(Value::Array(items)) => {
                for item in items {
                    let Some(pair) = item.as_object() else {
                        continue;
                    };
                    let Some(name) = pair
                        .get("name")
                        .or_else(|| pair.get("key"))
                        .and_then(Value::as_str)
                    else {
                        continue;
                    };
                    let val = match pair.get("value") {
                        Some(Value::String(s)) => s.clone(),
                        Some(Value::Number(n)) => n.to_string(),
                        Some(Value::Bool(b)) => b.to_string(),
                        _ => continue,
                    };
                    out.insert(name.trim().to_ascii_lowercase(), val);
                }
            }
            Some(Value::Object(entries)) => {
                for (name, v) in entries {
                    let val = match v {
                        Value::String(s) => s.clone(),
                        Value::Number(n) => n.to_string(),
                        Value::Bool(b) => b.to_string(),
                        _ => continue,
                    };
                    out.insert(name.trim().to_ascii_lowercase(), val);
                }
            }
            _ => {}
        }
    }
}

fn collect_direct_json_targets(
    targets: &mut BTreeMap<String, MediaCheckTarget>,
    val: &Value,
    parent_key: Option<&str>,
) -> Result<(), MediaVerificationFailure> {
    match val {
        Value::String(s) => {
            if let Some(k) = parent_key {
                if is_explicit_url_key(k) {
                    // Only treat bare "url"/"link" as file URL when nested inside a media container key
                    //?handled via parent recursive context below; standalone top-level "url" on CTA button
                    // is NOT treated as a file unless it ends with a media/document extension.
                    if infer_media_kind_from_url(s).is_some() {
                        classify_key_value_candidate(targets, k, s)?;
                    }
                    return Ok(());
                }
                classify_key_value_candidate(targets, k, s)?;
            } else if looks_like_http_scheme(s) {
                if let Some(kind) = infer_media_kind_from_url(s) {
                    insert_target(targets, "payload".to_owned(), s.trim().to_owned(), kind);
                }
            }
        }
        Value::Array(arr) => {
            for item in arr {
                collect_direct_json_targets(targets, item, parent_key)?;
            }
        }
        Value::Object(map) => {
            let parent_media_kind = parent_key.and_then(infer_media_kind_from_field_name);
            for (k, v) in map {
                let norm = normalize_key(k);
                if let Some(parent_kind) = parent_media_kind {
                    if matches!(norm.as_str(), "url" | "link") {
                        if let Some(s) = v.as_str() {
                            let trimmed = s.trim();
                            if !trimmed.is_empty() {
                                if !looks_like_http_scheme(trimmed) {
                                    return Err(MediaVerificationFailure::new(
                                        ApiError::MediaUrlInvalid,
                                        k,
                                        "media link is not an http/https URL",
                                    ));
                                }
                                let kind = infer_media_kind_from_url(trimmed)
                                    .map_or(parent_kind, |ext| parent_kind.merge(ext));
                                insert_target(
                                    targets,
                                    format!("{}.{k}", parent_key.unwrap_or("media")),
                                    trimmed.to_owned(),
                                    kind,
                                );
                            }
                            continue;
                        }
                    }
                }
                // Check header.link explicitly (WhatsApp interactive header)
                if parent_key == Some("header") && norm == "link" {
                    if let Some(s) = v.as_str() {
                        let trimmed = s.trim();
                        if !trimmed.is_empty() && looks_like_http_scheme(trimmed) {
                            let kind =
                                infer_media_kind_from_url(trimmed).unwrap_or(MediaKind::AnyFile);
                            insert_target(
                                targets,
                                "header.link".to_owned(),
                                trimmed.to_owned(),
                                kind,
                            );
                        }
                        continue;
                    }
                }
                collect_direct_json_targets(targets, v, Some(k))?;
            }
        }
        _ => {}
    }
    Ok(())
}

fn classify_key_value_candidate(
    targets: &mut BTreeMap<String, MediaCheckTarget>,
    field_name: &str,
    raw_value: &str,
) -> Result<(), MediaVerificationFailure> {
    let trimmed = raw_value.trim();
    if trimmed.is_empty() {
        return Ok(());
    }
    let field_kind = infer_media_kind_from_field_name(field_name);
    let ext_kind = if looks_like_http_scheme(trimmed) {
        infer_media_kind_from_url(trimmed)
    } else {
        None
    };

    if let Some(fk) = field_kind {
        if !looks_like_http_scheme(trimmed) {
            return Err(MediaVerificationFailure::new(
                ApiError::MediaUrlInvalid,
                field_name,
                "file parameter is not a valid http/https URL",
            ));
        }
        let merged = ext_kind.map_or(fk, |ek| fk.merge(ek));
        insert_target(
            targets,
            format!("param '{field_name}'"),
            trimmed.to_owned(),
            merged,
        );
        return Ok(());
    }

    if let Some(ek) = ext_kind {
        let source = if field_name.is_empty() {
            "url".to_owned()
        } else {
            format!("param '{field_name}'")
        };
        insert_target(targets, source, trimmed.to_owned(), ek);
    }

    Ok(())
}

fn insert_target(
    targets: &mut BTreeMap<String, MediaCheckTarget>,
    source: String,
    raw_url: String,
    kind: MediaKind,
) {
    targets
        .entry(raw_url.clone())
        .and_modify(|existing| {
            existing.kind = existing.kind.merge(kind);
        })
        .or_insert(MediaCheckTarget {
            source,
            raw_url,
            kind,
        });
}

fn looks_like_http_scheme(raw: &str) -> bool {
    let t = raw.trim_start();
    t.len() >= 7
        && (t[..7].eq_ignore_ascii_case("http://")
            || (t.len() >= 8 && t[..8].eq_ignore_ascii_case("https://")))
}

fn normalize_key(key: &str) -> String {
    key.bytes()
        .filter(|b| b.is_ascii_alphanumeric())
        .map(|b| b.to_ascii_lowercase() as char)
        .collect()
}

fn is_explicit_url_key(key: &str) -> bool {
    matches!(
        normalize_key(key).as_str(),
        "url" | "fileurl" | "mediaurl" | "link"
    )
}

fn infer_media_kind_from_field_name(key: &str) -> Option<MediaKind> {
    let norm = normalize_key(key);
    if norm.is_empty() {
        return None;
    }
    if matches!(norm.as_str(), "pdf" | "pdfurl" | "pdflink" | "reportpdf")
        || norm.ends_with("pdfurl")
        || norm.ends_with("pdflink")
    {
        return Some(MediaKind::Pdf);
    }
    if matches!(
        norm.as_str(),
        "image"
            | "imageurl"
            | "imagelink"
            | "img"
            | "imgurl"
            | "photo"
            | "photourl"
            | "poster"
            | "posterurl"
    ) || norm.ends_with("imageurl")
        || norm.ends_with("imagelink")
    {
        return Some(MediaKind::Image);
    }
    if matches!(norm.as_str(), "video" | "videourl" | "videolink")
        || norm.ends_with("videourl")
        || norm.ends_with("videolink")
    {
        return Some(MediaKind::Video);
    }
    if matches!(
        norm.as_str(),
        "audio" | "audiourl" | "audiolink" | "voice" | "voiceurl"
    ) || norm.ends_with("audiourl")
    {
        return Some(MediaKind::Audio);
    }
    if matches!(
        norm.as_str(),
        "doc"
            | "docurl"
            | "doclink"
            | "document"
            | "documenturl"
            | "documentlink"
            | "attachment"
            | "attachmenturl"
            | "attachmentlink"
            | "brochure"
            | "brochureurl"
            | "certificateurl"
            | "receipturl"
            | "invoiceurl"
            | "reporturl"
            | "reportlink"
    ) || norm.ends_with("documenturl")
        || norm.ends_with("attachmenturl")
        || norm.ends_with("attachmentlink")
        || norm.ends_with("reporturl")
    {
        return Some(MediaKind::Document);
    }
    if matches!(
        norm.as_str(),
        "file"
            | "fileurl"
            | "filelink"
            | "media"
            | "mediaurl"
            | "medialink"
            | "mediaheader"
            | "mediaheaderlink"
    ) || norm.ends_with("fileurl")
        || norm.ends_with("mediaurl")
    {
        return Some(MediaKind::AnyFile);
    }
    None
}

fn infer_media_kind_from_url(raw: &str) -> Option<MediaKind> {
    let Ok(url) = Url::parse(raw.trim()) else {
        return None;
    };
    if !matches!(url.scheme(), "http" | "https") {
        return None;
    }
    if let Some(seg) = url.path_segments().and_then(|mut s| s.next_back()) {
        if let Some(kind) = infer_media_kind_from_filename(seg) {
            return Some(kind);
        }
    }
    for (k, v) in url.query_pairs() {
        let kn = normalize_key(&k);
        if matches!(kn.as_str(), "filename" | "file" | "name" | "doc") {
            if let Some(kind) = infer_media_kind_from_filename(&v) {
                return Some(kind);
            }
        }
    }
    None
}

fn infer_media_kind_from_filename(name: &str) -> Option<MediaKind> {
    let clean = name.trim().trim_end_matches(['"', '\'']);
    let (_, ext) = clean.rsplit_once('.')?;
    match ext.to_ascii_lowercase().as_str() {
        "pdf" => Some(MediaKind::Pdf),
        "jpg" | "jpeg" | "png" | "webp" | "gif" | "bmp" | "tif" | "tiff" | "heic" | "heif"
        | "avif" | "ico" | "svg" => Some(MediaKind::Image),
        "mp4" | "mov" | "m4v" | "3gp" | "3gpp" | "avi" | "mkv" | "webm" | "mpeg" | "mpg" => {
            Some(MediaKind::Video)
        }
        "mp3" | "ogg" | "opus" | "aac" | "amr" | "m4a" | "wav" | "flac" | "wma" => {
            Some(MediaKind::Audio)
        }
        "doc" | "docx" | "xls" | "xlsx" | "ppt" | "pptx" | "csv" | "txt" | "rtf" | "odt"
        | "ods" | "odp" | "zip" => Some(MediaKind::Document),
        _ => None,
    }
}

async fn probe_all_targets(
    targets: &[MediaCheckTarget],
    allow_loopback: bool,
) -> Result<(), MediaVerificationFailure> {
    if targets.len() == 1 {
        return probe_online_file(&targets[0], allow_loopback).await;
    }

    let mut set = JoinSet::new();
    let mut iter = targets.iter().cloned();
    for _ in 0..MEDIA_PROBE_MAX_CONCURRENCY {
        if let Some(target) = iter.next() {
            set.spawn(async move { probe_online_file(&target, allow_loopback).await });
        }
    }

    while let Some(res) = set.join_next().await {
        match res {
            Ok(Ok(())) => {
                if let Some(next_target) = iter.next() {
                    set.spawn(async move { probe_online_file(&next_target, allow_loopback).await });
                }
            }
            Ok(Err(failure)) => {
                set.abort_all();
                return Err(failure);
            }
            Err(_) => {
                set.abort_all();
                return Err(MediaVerificationFailure::new(
                    ApiError::MediaUrlUnavailable,
                    "media",
                    "probe task aborted unexpectedly",
                ));
            }
        }
    }
    Ok(())
}

async fn probe_online_file(
    target: &MediaCheckTarget,
    allow_loopback: bool,
) -> Result<(), MediaVerificationFailure> {
    let mut current_url = parse_media_url(&target.raw_url, &target.source)?;

    for hop in 0..=MEDIA_PROBE_MAX_REDIRECTS {
        let host_label = redacted_url_label(&current_url);
        let addrs = resolve_and_check_ssrf(&current_url, allow_loopback)
            .await
            .map_err(|_| {
                MediaVerificationFailure::new(
                    ApiError::MediaUrlInvalid,
                    &target.source,
                    &format!("{host_label} blocked by SSRF or DNS resolution failed"),
                )
            })?;

        let client = build_probe_client(&current_url, &addrs).map_err(|_| {
            MediaVerificationFailure::new(
                ApiError::MediaUrlUnavailable,
                &target.source,
                &format!("{host_label} HTTP client init failed"),
            )
        })?;

        let mut resp = send_probe_get(&client, &current_url, true)
            .await
            .map_err(|detail| {
                MediaVerificationFailure::new(
                    ApiError::MediaUrlUnavailable,
                    &target.source,
                    &format!("{host_label} {detail}"),
                )
            })?;

        if resp.status() == ReqwestStatus::RANGE_NOT_SATISFIABLE {
            let zero_len = resp
                .headers()
                .get(reqwest::header::CONTENT_RANGE)
                .and_then(|v| v.to_str().ok())
                .is_some_and(|s| s.trim().ends_with("/0"));
            if zero_len {
                return Err(MediaVerificationFailure::new(
                    ApiError::MediaUrlInvalidContent,
                    &target.source,
                    &format!("{host_label} returned empty 0-byte file"),
                ));
            }
            resp = send_probe_get(&client, &current_url, false)
                .await
                .map_err(|detail| {
                    MediaVerificationFailure::new(
                        ApiError::MediaUrlUnavailable,
                        &target.source,
                        &format!("{host_label} {detail}"),
                    )
                })?;
        }

        let status = resp.status();
        if status.is_redirection() {
            if hop == MEDIA_PROBE_MAX_REDIRECTS {
                return Err(MediaVerificationFailure::new(
                    ApiError::MediaUrlUnavailable,
                    &target.source,
                    &format!("{host_label} exceeded max redirects"),
                ));
            }
            let Some(loc) = resp
                .headers()
                .get(reqwest::header::LOCATION)
                .and_then(|v| v.to_str().ok())
            else {
                return Err(MediaVerificationFailure::new(
                    ApiError::MediaUrlUnavailable,
                    &target.source,
                    &format!("{host_label} redirect missing Location header"),
                ));
            };
            let next_url = current_url.join(loc.trim()).map_err(|_| {
                MediaVerificationFailure::new(
                    ApiError::MediaUrlInvalid,
                    &target.source,
                    "redirect Location URL is invalid",
                )
            })?;
            validate_media_url_parts(&next_url, &target.source)?;
            current_url = next_url;
            continue;
        }

        if matches!(status, ReqwestStatus::NOT_FOUND | ReqwestStatus::GONE) {
            return Err(MediaVerificationFailure::new(
                ApiError::MediaUrlNotFound,
                &target.source,
                &format!("{host_label} returned HTTP {}", status.as_u16()),
            ));
        }
        if matches!(
            status,
            ReqwestStatus::UNAUTHORIZED | ReqwestStatus::FORBIDDEN
        ) {
            return Err(MediaVerificationFailure::new(
                ApiError::MediaUrlForbidden,
                &target.source,
                &format!("{host_label} returned HTTP {}", status.as_u16()),
            ));
        }
        if !status.is_success() {
            return Err(MediaVerificationFailure::new(
                ApiError::MediaUrlUnavailable,
                &target.source,
                &format!("{host_label} returned HTTP {}", status.as_u16()),
            ));
        }

        let content_length = resp
            .headers()
            .get(reqwest::header::CONTENT_LENGTH)
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.trim().parse::<u64>().ok());
        if content_length == Some(0) {
            return Err(MediaVerificationFailure::new(
                ApiError::MediaUrlInvalidContent,
                &target.source,
                &format!("{host_label} returned Content-Length: 0"),
            ));
        }

        let content_type = resp
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned);

        let sample = read_sample_bytes(&mut resp).await.map_err(|detail| {
            MediaVerificationFailure::new(
                ApiError::MediaUrlUnavailable,
                &target.source,
                &format!("{host_label} {detail}"),
            )
        })?;
        drop(resp);

        return validate_probe_content(
            &target.source,
            &host_label,
            target.kind,
            content_type.as_deref(),
            &sample,
        );
    }

    Err(MediaVerificationFailure::new(
        ApiError::MediaUrlUnavailable,
        &target.source,
        "redirect loop exceeded",
    ))
}

fn parse_media_url(raw: &str, source: &str) -> Result<Url, MediaVerificationFailure> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.len() > 4096
        || trimmed.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return Err(MediaVerificationFailure::new(
            ApiError::MediaUrlInvalid,
            source,
            "file URL syntax is invalid",
        ));
    }
    let url = Url::parse(trimmed).map_err(|_| {
        MediaVerificationFailure::new(ApiError::MediaUrlInvalid, source, "invalid URL syntax")
    })?;
    validate_media_url_parts(&url, source)?;
    Ok(url)
}

fn validate_media_url_parts(url: &Url, source: &str) -> Result<(), MediaVerificationFailure> {
    if !matches!(url.scheme(), "http" | "https")
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err(MediaVerificationFailure::new(
            ApiError::MediaUrlInvalid,
            source,
            "disallowed file URL scheme, missing host, or embedded credentials",
        ));
    }
    Ok(())
}

fn redacted_url_label(url: &Url) -> String {
    let host = url.host_str().unwrap_or("unknown");
    let path = url.path();
    let short_path = if path.len() > 48 {
        format!("{}...", &path[..48])
    } else {
        path.to_owned()
    };
    format!("{host}{short_path}")
}

fn build_probe_client(
    url: &Url,
    addrs: &[std::net::SocketAddr],
) -> Result<reqwest::Client, reqwest::Error> {
    let host = url.host_str().unwrap_or_default();
    let normalized_host = host
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .unwrap_or(host);

    let mut builder = reqwest::Client::builder()
        .no_proxy()
        .redirect(Policy::none())
        .connect_timeout(MEDIA_PROBE_CONNECT_TIMEOUT);
    if normalized_host.parse::<IpAddr>().is_err() {
        builder = builder.resolve_to_addrs(normalized_host, addrs);
    }
    builder.build()
}

async fn send_probe_get(
    client: &reqwest::Client,
    url: &Url,
    with_range: bool,
) -> Result<reqwest::Response, &'static str> {
    let mut req = client
        .get(url.clone())
        .header(reqwest::header::ACCEPT, "*/*")
        .header(reqwest::header::USER_AGENT, "APIMAN-MediaCheck/1.0");
    if with_range {
        req = req.header(
            reqwest::header::RANGE,
            format!("bytes=0-{}", MEDIA_PROBE_SAMPLE_BYTES - 1),
        );
    }
    match timeout(MEDIA_PROBE_REQUEST_TIMEOUT, req.send()).await {
        Ok(Ok(resp)) => Ok(resp),
        Ok(Err(_)) => Err("connection or TLS request failed"),
        Err(_) => Err("request timed out"),
    }
}

async fn read_sample_bytes(resp: &mut reqwest::Response) -> Result<Vec<u8>, &'static str> {
    let mut buf = Vec::with_capacity(512);
    while buf.len() < MEDIA_PROBE_SAMPLE_BYTES {
        match timeout(MEDIA_PROBE_REQUEST_TIMEOUT, resp.chunk()).await {
            Ok(Ok(Some(chunk))) => {
                if chunk.is_empty() {
                    continue;
                }
                let take = (MEDIA_PROBE_SAMPLE_BYTES - buf.len()).min(chunk.len());
                buf.extend_from_slice(&chunk[..take]);
                if buf.len() >= 512 {
                    break;
                }
            }
            Ok(Ok(None)) => break,
            Ok(Err(_)) => return Err("failed while reading response body"),
            Err(_) => return Err("timed out while reading response body"),
        }
    }
    Ok(buf)
}

fn validate_probe_content(
    source: &str,
    host_label: &str,
    expected_kind: MediaKind,
    content_type: Option<&str>,
    sample: &[u8],
) -> Result<(), MediaVerificationFailure> {
    if sample.is_empty() {
        return Err(MediaVerificationFailure::new(
            ApiError::MediaUrlInvalidContent,
            source,
            &format!("{host_label} returned an empty response body"),
        ));
    }

    let mime = content_type
        .and_then(|ct| ct.split(';').next())
        .map(|s| s.trim().to_ascii_lowercase())
        .unwrap_or_default();

    if matches!(mime.as_str(), "text/html" | "application/xhtml+xml")
        || matches!(
            mime.as_str(),
            "application/json" | "application/problem+json"
        )
    {
        return Err(MediaVerificationFailure::new(
            ApiError::MediaUrlInvalidContent,
            source,
            &format!(
                "{host_label} returned {mime} instead of {}",
                expected_kind.label()
            ),
        ));
    }

    if looks_like_html_or_error_xml(sample) {
        return Err(MediaVerificationFailure::new(
            ApiError::MediaUrlInvalidContent,
            source,
            &format!(
                "{host_label} returned HTML/XML error content instead of {}",
                expected_kind.label()
            ),
        ));
    }

    match expected_kind {
        MediaKind::Pdf => {
            if mime.starts_with("image/")
                || mime.starts_with("video/")
                || mime.starts_with("audio/")
                || mime.starts_with("text/")
            {
                return Err(MediaVerificationFailure::new(
                    ApiError::MediaUrlInvalidContent,
                    source,
                    &format!("{host_label} returned unexpected Content-Type '{mime}' for pdf"),
                ));
            }
            let head_limit = sample.len().min(1024);
            if !sample[..head_limit].windows(5).any(|w| w == b"%PDF-") {
                return Err(MediaVerificationFailure::new(
                    ApiError::MediaUrlInvalidContent,
                    source,
                    &format!("{host_label} did not start with a valid %PDF- signature"),
                ));
            }
        }
        MediaKind::Image => {
            if mime.starts_with("video/")
                || mime.starts_with("audio/")
                || mime.starts_with("text/")
                || mime == "application/pdf"
            {
                return Err(MediaVerificationFailure::new(
                    ApiError::MediaUrlInvalidContent,
                    source,
                    &format!("{host_label} returned unexpected Content-Type '{mime}' for image"),
                ));
            }
            if (mime.is_empty()
                || mime == "application/octet-stream"
                || mime == "binary/octet-stream")
                && !looks_like_image_bytes(sample)
            {
                return Err(MediaVerificationFailure::new(
                    ApiError::MediaUrlInvalidContent,
                    source,
                    &format!("{host_label} body did not match a recognized image signature"),
                ));
            }
        }
        MediaKind::Video => {
            if mime.starts_with("image/")
                || mime.starts_with("audio/")
                || mime.starts_with("text/")
                || mime == "application/pdf"
            {
                return Err(MediaVerificationFailure::new(
                    ApiError::MediaUrlInvalidContent,
                    source,
                    &format!("{host_label} returned unexpected Content-Type '{mime}' for video"),
                ));
            }
        }
        MediaKind::Audio => {
            if mime.starts_with("image/")
                || mime.starts_with("video/")
                || mime.starts_with("text/")
                || mime == "application/pdf"
            {
                return Err(MediaVerificationFailure::new(
                    ApiError::MediaUrlInvalidContent,
                    source,
                    &format!("{host_label} returned unexpected Content-Type '{mime}' for audio"),
                ));
            }
        }
        MediaKind::Document => {
            if mime.starts_with("image/")
                || mime.starts_with("video/")
                || mime.starts_with("audio/")
            {
                return Err(MediaVerificationFailure::new(
                    ApiError::MediaUrlInvalidContent,
                    source,
                    &format!("{host_label} returned unexpected Content-Type '{mime}' for document"),
                ));
            }
            if mime == "application/pdf"
                && !sample[..sample.len().min(1024)]
                    .windows(5)
                    .any(|w| w == b"%PDF-")
            {
                return Err(MediaVerificationFailure::new(
                    ApiError::MediaUrlInvalidContent,
                    source,
                    &format!("{host_label} claimed application/pdf without a %PDF- signature"),
                ));
            }
        }
        MediaKind::AnyFile => {
            if mime == "application/pdf"
                && !sample[..sample.len().min(1024)]
                    .windows(5)
                    .any(|w| w == b"%PDF-")
            {
                return Err(MediaVerificationFailure::new(
                    ApiError::MediaUrlInvalidContent,
                    source,
                    &format!("{host_label} claimed application/pdf without a %PDF- signature"),
                ));
            }
        }
    }

    Ok(())
}

fn trim_bom_and_ws(bytes: &[u8]) -> &[u8] {
    let mut slice = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    while let Some((&b, rest)) = slice.split_first() {
        if b.is_ascii_whitespace() {
            slice = rest;
        } else {
            break;
        }
    }
    slice
}

fn starts_with_ascii_ci(haystack: &[u8], prefix: &[u8]) -> bool {
    haystack.len() >= prefix.len() && haystack[..prefix.len()].eq_ignore_ascii_case(prefix)
}

fn looks_like_html_or_error_xml(sample: &[u8]) -> bool {
    let trimmed = trim_bom_and_ws(sample);
    if starts_with_ascii_ci(trimmed, b"<!doctype html")
        || starts_with_ascii_ci(trimmed, b"<html")
        || starts_with_ascii_ci(trimmed, b"<head")
        || starts_with_ascii_ci(trimmed, b"<body")
    {
        return true;
    }
    if starts_with_ascii_ci(trimmed, b"<?xml")
        || starts_with_ascii_ci(trimmed, b"<error>")
        || starts_with_ascii_ci(trimmed, b"<error ")
    {
        let contains_error_tag = sample
            .windows(7)
            .any(|w| w.eq_ignore_ascii_case(b"<error>"))
            || sample
                .windows(12)
                .any(|w| w.eq_ignore_ascii_case(b"accessdenied"))
            || sample
                .windows(9)
                .any(|w| w.eq_ignore_ascii_case(b"nosuchkey"));
        if contains_error_tag {
            return true;
        }
    }
    false
}

fn looks_like_image_bytes(sample: &[u8]) -> bool {
    if sample.starts_with(&[0xFF, 0xD8, 0xFF]) // JPEG
        || sample.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]) // PNG
        || sample.starts_with(b"GIF87a")
        || sample.starts_with(b"GIF89a")
        || sample.starts_with(b"BM") // BMP
        || sample.starts_with(b"II*\0")
        || sample.starts_with(b"MM\0*")
        || sample.starts_with(&[0x00, 0x00, 0x01, 0x00])
    // ICO
    {
        return true;
    }
    if sample.len() >= 12 && sample.starts_with(b"RIFF") && &sample[8..12] == b"WEBP" {
        return true;
    }
    if sample.len() >= 12 && &sample[4..8] == b"ftyp" {
        return true;
    }
    let trimmed = trim_bom_and_ws(sample);
    starts_with_ascii_ci(trimmed, b"<svg") || starts_with_ascii_ci(trimmed, b"<?xml")
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{
        Router,
        body::Body,
        http::{
            HeaderMap as AxumHeaderMap, HeaderValue as AxumHeaderValue, StatusCode as AxumStatus,
            header,
        },
        routing::get,
    };
    use serde_json::json;

    #[test]
    fn parses_wati_template_header_catalog() {
        let payload = json!({
            "messageTemplates": [
                {
                    "elementName": "investigation",
                    "header": { "type": 4, "typeString": "document", "link": "{{3}}" }
                },
                {
                    "elementName": "promo_banner",
                    "header": { "type": 2, "headerTypeString": "image", "link": "{{1}}" }
                },
                {
                    "elementName": "welcome_text",
                    "header": { "type": 1, "typeString": "text", "link": null }
                },
                {
                    "elementName": "static_pdf",
                    "header": { "type": 4, "typeString": "document", "link": "" }
                }
            ]
        });
        let map = parse_wati_template_catalog(&payload);
        let inv = map.get("investigation").expect("investigation parsed");
        assert_eq!(inv.kind, MediaKind::Document);
        assert_eq!(inv.placeholders, vec!["3"]);

        let promo = map.get("promo_banner").expect("promo parsed");
        assert_eq!(promo.kind, MediaKind::Image);
        assert_eq!(promo.placeholders, vec!["1"]);

        assert!(!map.contains_key("welcome_text"));
        assert!(!map.contains_key("static_pdf"));
    }

    #[test]
    fn extracts_media_targets_without_touching_text_links() {
        let text_only_body = json!({
            "template_name": "incident_live",
            "parameters": [
                { "name": "1", "value": "Staff" },
                { "name": "2", "value": "https://inc.mapims.edu.in/login" }
            ]
        });
        let targets = extract_media_targets(
            WatiMediaScope::TemplateSend,
            &[],
            Some(&text_only_body),
            None,
        )
        .unwrap();
        assert!(
            targets.is_empty(),
            "plain webpage link must not trigger file check"
        );

        let inv_spec = TemplateMediaSpec {
            kind: MediaKind::Document,
            link_template: "{{3}}".into(),
            placeholders: vec!["3".into()],
        };
        let inv_body = json!({
            "template_name": "investigation",
            "parameters": [
                { "name": "1", "value": "Patient" },
                { "name": "2", "value": "Attached" },
                { "name": "3", "value": "https://ipreport.mapims.edu.in/api/public/doc/eyJ123" }
            ]
        });
        let targets = extract_media_targets(
            WatiMediaScope::TemplateSend,
            &[],
            Some(&inv_body),
            Some(&inv_spec),
        )
        .unwrap();
        assert_eq!(targets.len(), 1);
        assert_eq!(targets[0].kind, MediaKind::Document);

        let missing_param_body = json!({
            "template_name": "investigation",
            "parameters": [{ "name": "1", "value": "Patient" }]
        });
        let err = extract_media_targets(
            WatiMediaScope::TemplateSend,
            &[],
            Some(&missing_param_body),
            Some(&inv_spec),
        )
        .unwrap_err();
        assert_eq!(err.error.status_and_code().1, "INVALID_FILE_URL");
    }

    #[test]
    fn validates_pdf_image_and_soft_404_content() {
        assert!(
            validate_probe_content(
                "param '3'",
                "cdn.example/doc.pdf",
                MediaKind::Pdf,
                Some("application/pdf"),
                b"%PDF-1.4\n..."
            )
            .is_ok()
        );

        let html_err = validate_probe_content(
            "param '3'",
            "cdn.example/doc.pdf",
            MediaKind::Pdf,
            Some("text/html; charset=utf-8"),
            b"<html><body>Not Found</body></html>",
        )
        .unwrap_err();
        assert_eq!(
            html_err.error.status_and_code().1,
            "FILE_URL_INVALID_CONTENT"
        );

        let fake_pdf = validate_probe_content(
            "param '3'",
            "cdn.example/doc.pdf",
            MediaKind::Pdf,
            Some("application/pdf"),
            b"not really a pdf file",
        )
        .unwrap_err();
        assert_eq!(
            fake_pdf.error.status_and_code().1,
            "FILE_URL_INVALID_CONTENT"
        );

        assert!(
            validate_probe_content(
                "param '1'",
                "cdn.example/banner",
                MediaKind::Image,
                Some("application/octet-stream"),
                &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0x00]
            )
            .is_ok()
        );

        let bad_img = validate_probe_content(
            "param '1'",
            "cdn.example/banner.png",
            MediaKind::Image,
            Some("application/octet-stream"),
            b"plain text error",
        )
        .unwrap_err();
        assert_eq!(
            bad_img.error.status_and_code().1,
            "FILE_URL_INVALID_CONTENT"
        );
    }

    #[tokio::test]
    async fn probes_live_loopback_files_and_rejects_broken_urls() {
        let app = Router::new()
            .route(
                "/ok.pdf",
                get(|| async {
                    let mut h = AxumHeaderMap::new();
                    h.insert(
                        header::CONTENT_TYPE,
                        AxumHeaderValue::from_static("application/pdf"),
                    );
                    (AxumStatus::OK, h, Body::from("%PDF-1.7\n1 0 obj\n"))
                }),
            )
            .route(
                "/missing.pdf",
                get(|| async { (AxumStatus::NOT_FOUND, "missing") }),
            )
            .route(
                "/forbidden.pdf",
                get(|| async { (AxumStatus::FORBIDDEN, "forbidden") }),
            )
            .route(
                "/soft404.png",
                get(|| async {
                    let mut h = AxumHeaderMap::new();
                    h.insert(
                        header::CONTENT_TYPE,
                        AxumHeaderValue::from_static("text/html"),
                    );
                    (
                        AxumStatus::OK,
                        h,
                        Body::from("<!DOCTYPE html><html>404</html>"),
                    )
                }),
            )
            .route(
                "/empty.mp4",
                get(|| async {
                    let mut h = AxumHeaderMap::new();
                    h.insert(
                        header::CONTENT_TYPE,
                        AxumHeaderValue::from_static("video/mp4"),
                    );
                    (AxumStatus::OK, h, Body::empty())
                }),
            )
            .route(
                "/redir.pdf",
                get(|| async {
                    let mut h = AxumHeaderMap::new();
                    h.insert(header::LOCATION, AxumHeaderValue::from_static("/ok.pdf"));
                    (AxumStatus::FOUND, h, Body::empty())
                }),
            )
            .route(
                "/ok.mp4",
                get(|| async {
                    let mut h = AxumHeaderMap::new();
                    h.insert(
                        header::CONTENT_TYPE,
                        AxumHeaderValue::from_static("video/mp4"),
                    );
                    (
                        AxumStatus::OK,
                        h,
                        Body::from(vec![0u8, 0, 0, 0x18, b'f', b't', b'y', b'p']),
                    )
                }),
            );

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let handle = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        let base = format!("http://{addr}");

        assert!(
            probe_online_file(
                &MediaCheckTarget {
                    source: "param '3'".into(),
                    raw_url: format!("{base}/ok.pdf"),
                    kind: MediaKind::Pdf,
                },
                true,
            )
            .await
            .is_ok()
        );

        assert!(
            probe_online_file(
                &MediaCheckTarget {
                    source: "param '3'".into(),
                    raw_url: format!("{base}/redir.pdf"),
                    kind: MediaKind::Pdf,
                },
                true,
            )
            .await
            .is_ok()
        );

        assert!(
            probe_online_file(
                &MediaCheckTarget {
                    source: "url".into(),
                    raw_url: format!("{base}/ok.mp4"),
                    kind: MediaKind::Video,
                },
                true,
            )
            .await
            .is_ok()
        );

        let err_404 = probe_online_file(
            &MediaCheckTarget {
                source: "param '3'".into(),
                raw_url: format!("{base}/missing.pdf"),
                kind: MediaKind::Pdf,
            },
            true,
        )
        .await
        .unwrap_err();
        assert_eq!(err_404.error.status_and_code().1, "FILE_URL_NOT_FOUND");

        let err_403 = probe_online_file(
            &MediaCheckTarget {
                source: "param '3'".into(),
                raw_url: format!("{base}/forbidden.pdf"),
                kind: MediaKind::Pdf,
            },
            true,
        )
        .await
        .unwrap_err();
        assert_eq!(err_403.error.status_and_code().1, "FILE_URL_FORBIDDEN");

        let err_html = probe_online_file(
            &MediaCheckTarget {
                source: "param '1'".into(),
                raw_url: format!("{base}/soft404.png"),
                kind: MediaKind::Image,
            },
            true,
        )
        .await
        .unwrap_err();
        assert_eq!(
            err_html.error.status_and_code().1,
            "FILE_URL_INVALID_CONTENT"
        );

        let err_empty = probe_online_file(
            &MediaCheckTarget {
                source: "url".into(),
                raw_url: format!("{base}/empty.mp4"),
                kind: MediaKind::Video,
            },
            true,
        )
        .await
        .unwrap_err();
        assert_eq!(
            err_empty.error.status_and_code().1,
            "FILE_URL_INVALID_CONTENT"
        );

        // SSRF check must reject localhost when allow_loopback = false.
        let err_ssrf = probe_online_file(
            &MediaCheckTarget {
                source: "param '3'".into(),
                raw_url: format!("{base}/ok.pdf"),
                kind: MediaKind::Pdf,
            },
            false,
        )
        .await
        .unwrap_err();
        assert_eq!(err_ssrf.error.status_and_code().1, "INVALID_FILE_URL");

        handle.abort();
    }

    #[test]
    fn validates_explicit_file_endpoints_and_interactive_headers() {
        let missing_url = extract_media_targets(
            WatiMediaScope::ExplicitFileByUrl,
            &[],
            Some(&json!({"target": "919962460782"})),
            None,
        )
        .unwrap_err();
        assert_eq!(missing_url.error.status_and_code().1, "INVALID_FILE_URL");

        let valid_url = extract_media_targets(
            WatiMediaScope::ExplicitFileByUrl,
            &[],
            Some(&json!({"target": "919962460782", "url": "https://cdn.example/report.pdf"})),
            None,
        )
        .unwrap();
        assert_eq!(valid_url.len(), 1);
        assert_eq!(valid_url[0].kind, MediaKind::Pdf);

        let cta_msg = json!({
            "header": { "type": "image", "link": "https://cdn.example/hero" },
            "body": "Visit portal",
            "action": { "url": "https://inc.mapims.edu.in/login" }
        });
        let cta_targets =
            extract_media_targets(WatiMediaScope::DirectMessage, &[], Some(&cta_msg), None)
                .unwrap();
        assert_eq!(cta_targets.len(), 1);
        assert_eq!(cta_targets[0].raw_url, "https://cdn.example/hero");
    }
}
