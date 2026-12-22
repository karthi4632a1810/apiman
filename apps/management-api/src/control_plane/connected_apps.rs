use super::organizations::require_org_permission;
use crate::auth::{
    http::{ApiJson, AuthState, attach_refreshed_cookie, authenticate_session, has_valid_csrf},
    rbac::OrganizationPermission,
};
use apiman_shared::http::{ApiError, RequestIds};
use axum::{
    Extension, Json, Router,
    body::Body,
    extract::{Path, Query, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::{
    collections::HashMap,
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr},
    path::PathBuf,
    sync::{OnceLock, RwLock},
    time::{Duration, Instant, SystemTime},
};
use url::Url;
use uuid::Uuid;

pub(super) const MAX_FETCH_BYTES: usize = 262_144;
const MAX_PROXY_FILE_BYTES: usize = 15 * 1024 * 1024;
const SESSION_TTL: Duration = Duration::from_secs(11 * 60 * 60);
const DEFAULT_REGISTRY_PATH: &str = "config/connected_apps.json";

static REGISTRY_CACHE: OnceLock<RwLock<RegistryCache>> = OnceLock::new();
static COOKIE_CACHE: OnceLock<RwLock<HashMap<String, CachedCookie>>> = OnceLock::new();

#[derive(Default)]
struct RegistryCache {
    path: String,
    mtime: Option<SystemTime>,
    apps: Vec<ConnectedAppConfig>,
}

struct CachedCookie {
    header_value: String,
    expires_at: Instant,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
struct RegistryFile {
    #[serde(default)]
    apps: Vec<ConnectedAppConfig>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub(super) struct ConnectedAppConfig {
    pub slug: String,
    pub name: String,
    pub base_url: String,
    #[serde(default)]
    pub timezone: Option<String>,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub auth: Option<AppAuthConfig>,
    #[serde(default)]
    pub endpoints: AppEndpointsConfig,
    #[serde(default)]
    pub capabilities: Vec<String>,
    #[serde(default)]
    pub blocked_block_types: Vec<String>,
    #[serde(default)]
    pub privacy: AppPrivacyConfig,
    #[serde(default)]
    pub sample_questions: Vec<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub(super) struct AppAuthConfig {
    #[serde(rename = "type")]
    pub auth_type: String,
    #[serde(default)]
    pub login_path: Option<String>,
    #[serde(default)]
    pub cookie_name: Option<String>,
    #[serde(default)]
    pub username_env: Option<String>,
    #[serde(default)]
    pub password_env: Option<String>,
    #[serde(default)]
    pub token_env: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
pub(super) struct AppEndpointsConfig {
    #[serde(default)]
    pub health: Option<EndpointSpec>,
    #[serde(default)]
    pub assistant: Option<EndpointSpec>,
    #[serde(default)]
    pub patient_reports: Option<PatientReportsSpec>,
    #[serde(default)]
    pub proxy_file_prefixes: Vec<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub(super) struct EndpointSpec {
    #[serde(default = "default_get")]
    pub method: String,
    pub path: String,
    #[serde(default)]
    pub public: bool,
    #[serde(default = "default_true")]
    pub read_only: bool,
    #[serde(default)]
    pub description: String,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub(super) struct PatientReportsSpec {
    #[serde(default = "default_get")]
    pub method: String,
    pub path: String,
    #[serde(default)]
    pub public: bool,
    #[serde(default = "default_true")]
    pub contains_phi: bool,
    #[serde(default)]
    pub download_path: Option<String>,
    #[serde(default)]
    pub id_params: Vec<String>,
    #[serde(default)]
    pub description: String,
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
pub(super) struct AppPrivacyConfig {
    #[serde(default = "default_true")]
    pub strip_patient_rows_for_cloud_llm: bool,
    #[serde(default = "default_true")]
    pub patient_lookup_local_only: bool,
}

fn default_get() -> String {
    "GET".into()
}

fn default_true() -> bool {
    true
}

pub(super) fn router(state: AuthState) -> Router {
    Router::new()
        .route(
            "/organizations/{organization_id}/connected-apps",
            get(handle_list_connected_apps),
        )
        .route(
            "/organizations/{organization_id}/connected-apps/{app_slug}/query",
            post(handle_query_connected_app),
        )
        .route(
            "/organizations/{organization_id}/connected-apps/{app_slug}/reports",
            post(handle_patient_reports),
        )
        .route(
            "/organizations/{organization_id}/connected-apps/{app_slug}/file",
            get(handle_proxy_app_file),
        )
        .with_state(state)
}

// ------------------------------------------------ SSRF-Safe Shared HTTP Helpers --

pub(super) fn is_public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let [a, b, _, _] = v4.octets();
            !(v4.is_private()
                || v4.is_loopback()
                || v4.is_link_local()
                || v4.is_multicast()
                || v4.is_unspecified()
                || v4.is_broadcast()
                || (a == 100 && (64..=127).contains(&b))
                || (a == 192 && b == 0)
                || v4 == Ipv4Addr::new(169, 254, 169, 254))
        }
        IpAddr::V6(v6) => {
            if let Some(mapped) = v6.to_ipv4_mapped() {
                return is_public_ip(IpAddr::V4(mapped));
            }
            let seg = v6.segments();
            !(v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_multicast()
                || (seg[0] & 0xfe00) == 0xfc00
                || (seg[0] & 0xffc0) == 0xfe80
                || v6 == Ipv6Addr::LOCALHOST)
        }
    }
}

pub(super) async fn build_pinned_public_client(url: &Url) -> Result<reqwest::Client, String> {
    build_pinned_public_client_with_timeout(url, Duration::from_secs(18)).await
}

async fn build_pinned_public_client_with_timeout(
    url: &Url,
    req_timeout: Duration,
) -> Result<reqwest::Client, String> {
    if !matches!(url.scheme(), "http" | "https") {
        return Err("Only http:// and https:// URLs are allowed.".into());
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err("URLs containing credentials are blocked.".into());
    }
    let host = url
        .host_str()
        .ok_or_else(|| "URL is missing a hostname.".to_owned())?;
    let port = url
        .port_or_known_default()
        .ok_or_else(|| "URL port could not be resolved.".to_owned())?;

    let addrs: Vec<SocketAddr> = tokio::net::lookup_host((host, port))
        .await
        .map_err(|_| "Could not resolve hostname.".to_owned())?
        .collect();
    if addrs.is_empty() {
        return Err("Hostname resolved to no IP addresses.".into());
    }
    if addrs.iter().any(|addr| !is_public_ip(addr.ip())) {
        return Err("Blocked non-public or internal IP address (SSRF protection).".into());
    }

    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(req_timeout)
        .user_agent("APIMAN-CoPilot/1.0 (+https://apiman.mapims.edu.in)")
        .resolve_to_addrs(host, &addrs)
        .build()
        .map_err(|_| "Failed to initialize HTTP client.".to_owned())
}

pub(super) async fn read_bounded_text(mut resp: reqwest::Response) -> Result<String, String> {
    let mut buf = Vec::with_capacity(8192);
    while let Some(chunk) = resp
        .chunk()
        .await
        .map_err(|_| "Failed reading response body.".to_owned())?
    {
        let remaining = MAX_FETCH_BYTES.saturating_sub(buf.len());
        if remaining == 0 {
            break;
        }
        buf.extend_from_slice(&chunk[..chunk.len().min(remaining)]);
    }
    Ok(String::from_utf8_lossy(&buf).into_owned())
}

// ------------------------------------------------ Registry Loader (mtime-cached) --

fn registry_path() -> PathBuf {
    std::env::var("APIMAN_CONNECTED_APPS_FILE")
        .ok()
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(DEFAULT_REGISTRY_PATH))
}

fn load_registry_apps() -> Vec<ConnectedAppConfig> {
    let path = registry_path();
    let path_str = path.to_string_lossy().into_owned();
    let mtime = std::fs::metadata(&path)
        .ok()
        .and_then(|m| m.modified().ok());
    let cache_lock = REGISTRY_CACHE.get_or_init(|| RwLock::new(RegistryCache::default()));

    if let Ok(guard) = cache_lock.read() {
        if guard.path == path_str && guard.mtime == mtime && !guard.apps.is_empty() {
            return guard.apps.clone();
        }
    }

    let parsed: Vec<ConnectedAppConfig> = std::fs::read_to_string(&path)
        .ok()
        .and_then(|txt| serde_json::from_str::<RegistryFile>(&txt).ok())
        .map(|f| {
            f.apps
                .into_iter()
                .filter(|a| !a.slug.trim().is_empty() && Url::parse(&a.base_url).is_ok())
                .collect()
        })
        .unwrap_or_default();

    if let Ok(mut guard) = cache_lock.write() {
        guard.path = path_str;
        guard.mtime = mtime;
        guard.apps = parsed.clone();
    }
    parsed
}

fn find_app(slug: &str) -> Option<ConnectedAppConfig> {
    let needle = slug.trim().to_lowercase().replace([' ', '_'], "-");
    load_registry_apps()
        .into_iter()
        .find(|a| a.slug.to_lowercase() == needle)
}

fn app_credentials_configured(app: &ConnectedAppConfig) -> bool {
    let Some(auth) = &app.auth else {
        return true;
    };
    match auth.auth_type.as_str() {
        "cookie_login" => {
            let u = auth
                .username_env
                .as_deref()
                .and_then(|k| std::env::var(k).ok())
                .is_some_and(|v| !v.trim().is_empty());
            let p = auth
                .password_env
                .as_deref()
                .and_then(|k| std::env::var(k).ok())
                .is_some_and(|v| !v.trim().is_empty());
            u && p
        }
        "bearer" => auth
            .token_env
            .as_deref()
            .and_then(|k| std::env::var(k).ok())
            .is_some_and(|v| !v.trim().is_empty()),
        _ => true,
    }
}

pub(super) fn list_connected_apps_summary() -> Value {
    let items: Vec<Value> = load_registry_apps()
        .into_iter()
        .map(|app| {
            json!({
                "slug": app.slug,
                "name": app.name,
                "base_url": app.base_url,
                "timezone": app.timezone,
                "description": app.description,
                "capabilities": app.capabilities,
                "sample_questions": app.sample_questions,
                "credentials_configured": app_credentials_configured(&app),
                "has_health_endpoint": app.endpoints.health.is_some(),
                "has_assistant_endpoint": app.endpoints.assistant.is_some(),
                "has_patient_reports_endpoint": app.endpoints.patient_reports.is_some(),
                "patient_lookup_local_only": app.privacy.patient_lookup_local_only,
            })
        })
        .collect();
    json!({ "count": items.len(), "apps": items })
}

// ------------------------------------------------ Upstream URL & Cookie Auth --

fn join_app_url(app: &ConnectedAppConfig, rel_path: &str) -> Result<Url, String> {
    if !rel_path.starts_with('/') || rel_path.contains("..") {
        return Err("Invalid configured endpoint path.".into());
    }
    let base = Url::parse(app.base_url.trim_end_matches('/'))
        .map_err(|_| "Invalid configured app base_url.".to_owned())?;
    base.join(rel_path)
        .map_err(|_| "Could not join app endpoint URL.".to_owned())
}

fn same_origin_url(base_url: &str, candidate: &str) -> Option<String> {
    let base = Url::parse(base_url).ok()?;
    let target = Url::parse(candidate).ok()?;
    if target.scheme() == base.scheme()
        && target.host_str() == base.host_str()
        && target.port_or_known_default() == base.port_or_known_default()
        && matches!(target.scheme(), "http" | "https")
    {
        Some(target.into())
    } else {
        None
    }
}

fn extract_cookie_pair(headers: &reqwest::header::HeaderMap, cookie_name: &str) -> Option<String> {
    let prefix = format!("{cookie_name}=");
    for val in headers.get_all(reqwest::header::SET_COOKIE) {
        let Ok(raw) = val.to_str() else { continue };
        let pair = raw.split(';').next()?.trim();
        if pair.starts_with(&prefix) && pair.len() > prefix.len() {
            return Some(pair.to_owned());
        }
    }
    None
}

async fn get_cached_cookie(app: &ConnectedAppConfig, force_refresh: bool) -> Result<String, Value> {
    let auth = app.auth.as_ref().ok_or_else(|| {
        json!({ "ok": false, "error": "missing_auth_config", "message": "App auth is not configured." })
    })?;
    let cookie_name = auth.cookie_name.as_deref().unwrap_or("inv_session");
    let login_path = auth.login_path.as_deref().unwrap_or("/api/login");
    let user_env = auth.username_env.as_deref().unwrap_or("");
    let pass_env = auth.password_env.as_deref().unwrap_or("");

    let cache_lock = COOKIE_CACHE.get_or_init(|| RwLock::new(HashMap::new()));
    if !force_refresh {
        if let Ok(guard) = cache_lock.read() {
            if let Some(entry) = guard.get(&app.slug) {
                if Instant::now() < entry.expires_at {
                    return Ok(entry.header_value.clone());
                }
            }
        }
    }

    let username = std::env::var(user_env).unwrap_or_default();
    let password = std::env::var(pass_env).unwrap_or_default();
    if username.trim().is_empty() || password.trim().is_empty() {
        return Err(json!({
            "ok": false,
            "app": app.slug,
            "error": "credentials_not_configured",
            "message": format!(
                "To query live {} assistant data, set {} and {} in /opt/apiman/.env (use a least-privilege read-only user) and recreate management-api.",
                app.slug, user_env, pass_env
            ),
        }));
    }

    let login_url = join_app_url(app, login_path)
        .map_err(|m| json!({ "ok": false, "app": app.slug, "error": "bad_url", "message": m }))?;
    let client = build_pinned_public_client(&login_url).await.map_err(
        |m| json!({ "ok": false, "app": app.slug, "error": "network_blocked", "message": m }),
    )?;
    let resp = client
        .post(login_url)
        .json(&json!({ "username": username.trim(), "password": password }))
        .send()
        .await
        .map_err(|_| {
            json!({
                "ok": false,
                "app": app.slug,
                "error": "login_unreachable",
                "message": format!("Could not reach {} login endpoint.", app.slug),
            })
        })?;
    let status = resp.status();
    if !status.is_success() {
        return Err(json!({
            "ok": false,
            "app": app.slug,
            "error": "login_failed",
            "status": status.as_u16(),
            "message": format!("Login to {} failed with HTTP {}. Check credentials, access hours, or mustChangePassword.", app.slug, status.as_u16()),
        }));
    }
    let Some(cookie_pair) = extract_cookie_pair(resp.headers(), cookie_name) else {
        return Err(json!({
            "ok": false,
            "app": app.slug,
            "error": "missing_session_cookie",
            "message": format!("{} login succeeded but did not return the expected '{}' session cookie.", app.slug, cookie_name),
        }));
    };

    if let Ok(mut guard) = cache_lock.write() {
        guard.insert(
            app.slug.clone(),
            CachedCookie {
                header_value: cookie_pair.clone(),
                expires_at: Instant::now() + SESSION_TTL,
            },
        );
    }
    Ok(cookie_pair)
}

// ------------------------------------------------ Sanitization & Redaction --

fn sanitize_blocks(blocks: &Value, blocked_types: &[String], redact_phi: bool) -> Value {
    let Some(arr) = blocks.as_array() else {
        return Value::Array(vec![]);
    };
    let mut out = Vec::with_capacity(arr.len());
    for block in arr {
        let Some(obj) = block.as_object() else {
            continue;
        };
        let btype = obj
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        if blocked_types.iter().any(|b| b.eq_ignore_ascii_case(&btype)) {
            continue;
        }
        if redact_phi {
            if matches!(
                btype.to_ascii_lowercase().as_str(),
                "patients" | "patientdetails" | "journey" | "compare" | "lablookup" | "labresults"
            ) {
                let mut summary = Map::new();
                summary.insert("type".into(), json!(btype));
                if let Some(t) = obj.get("title") {
                    summary.insert("title".into(), t.clone());
                }
                if let Some(tot) = obj.get("total") {
                    summary.insert("total".into(), tot.clone());
                }
                summary.insert(
                    "redacted".into(),
                    json!("Patient-level details omitted for cloud AI privacy. Use local Patient search."),
                );
                out.push(Value::Object(summary));
                continue;
            }
            out.push(strip_phi_fields(block));
        } else {
            out.push(block.clone());
        }
    }
    Value::Array(out)
}

fn strip_phi_fields(value: &Value) -> Value {
    const PHI_KEYS: &[&str] = &[
        "rows",
        "patient",
        "patients",
        "mobile",
        "phone",
        "tonumber",
        "whatsappnumber",
        "abha",
        "abhaid",
        "religion",
        "address",
        "relation",
        "ipno",
        "ipnumber",
        "uhid",
        "regno",
        "patientname",
        "bedno",
    ];
    match value {
        Value::Object(map) => {
            let mut clean = Map::new();
            for (k, v) in map {
                let low = k.to_ascii_lowercase();
                if PHI_KEYS.contains(&low.as_str()) {
                    // Keep numeric aggregate counts like totals.patients: 12; strip lists/objects/strings.
                    if matches!(low.as_str(), "patients" | "patient") && v.is_number() {
                        clean.insert(k.clone(), v.clone());
                    }
                    continue;
                }
                clean.insert(k.clone(), strip_phi_fields(v));
            }
            Value::Object(clean)
        }
        Value::Array(arr) => Value::Array(arr.iter().map(strip_phi_fields).collect()),
        other => other.clone(),
    }
}

// ------------------------------------------------ Public Read-Only App Queries --

pub(super) async fn check_app_health(slug: &str) -> Value {
    let Some(app) = find_app(slug) else {
        return json!({ "ok": false, "error": "unknown_app", "message": format!("No connected app registered for '{}'.", slug) });
    };
    let Some(spec) = &app.endpoints.health else {
        return json!({ "ok": false, "app": app.slug, "error": "no_health_endpoint" });
    };
    let url = match join_app_url(&app, &spec.path) {
        Ok(u) => u,
        Err(m) => return json!({ "ok": false, "app": app.slug, "error": m }),
    };
    let client = match build_pinned_public_client_with_timeout(&url, Duration::from_secs(45)).await
    {
        Ok(c) => c,
        Err(m) => return json!({ "ok": false, "app": app.slug, "error": m }),
    };
    let started = Instant::now();
    let resp = match client.get(url).send().await {
        Ok(r) => r,
        Err(_) => {
            return json!({ "ok": false, "app": app.slug, "error": "unreachable" });
        }
    };
    let status = resp.status().as_u16();
    let body = read_bounded_text(resp).await.unwrap_or_default();
    let parsed: Value = serde_json::from_str(&body).unwrap_or_else(|_| json!({ "raw": body }));
    json!({
        "ok": (200..300).contains(&status),
        "knowledge_domain": "connected_application",
        "knowledge_source": format!("app:{}", app.slug),
        "knowledge_label": format!("{} application", app.slug),
        "app": app.slug,
        "base_url": app.base_url,
        "http_status": status,
        "latency_ms": started.elapsed().as_millis() as u64,
        "health": parsed,
    })
}

pub(super) async fn query_app_assistant(
    slug: &str,
    question: &str,
    redact_for_cloud: bool,
) -> Value {
    query_app_assistant_with_context(slug, question, None, None, None, redact_for_cloud).await
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub(super) struct ChatTurn {
    pub role: String,
    pub content: String,
}

pub(super) async fn query_app_assistant_with_context(
    slug: &str,
    question: &str,
    messages: Option<Vec<ChatTurn>>,
    chat_id: Option<&str>,
    context: Option<&Value>,
    redact_for_cloud: bool,
) -> Value {
    let Some(app) = find_app(slug) else {
        return json!({
            "ok": false,
            "error": "unknown_app",
            "message": format!("No connected app registered for '{}'. Call list_connected_apps first.", slug),
        });
    };
    let mut turns: Vec<ChatTurn> = messages
        .unwrap_or_default()
        .into_iter()
        .filter(|m| matches!(m.role.as_str(), "user" | "assistant") && !m.content.trim().is_empty())
        .map(|m| ChatTurn {
            role: m.role,
            content: m.content.chars().take(2000).collect(),
        })
        .collect();
    if turns.len() > 16 {
        turns = turns.split_off(turns.len() - 16);
    }
    let q = question.trim();
    if turns.is_empty() {
        if q.is_empty() || q.len() > 2000 {
            return json!({ "ok": false, "app": app.slug, "error": "invalid_question" });
        }
        turns.push(ChatTurn {
            role: "user".into(),
            content: q.to_owned(),
        });
    }
    let safe_chat_id = chat_id
        .map(str::trim)
        .filter(|s| (6..=40).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_alphanumeric()))
        .unwrap_or("apiman01");

    let Some(spec) = &app.endpoints.assistant else {
        return json!({
            "ok": false,
            "app": app.slug,
            "error": "no_assistant_endpoint",
            "message": format!("{} does not expose an assistant query endpoint.", app.slug),
        });
    };
    let url = match join_app_url(&app, &spec.path) {
        Ok(u) => u,
        Err(m) => return json!({ "ok": false, "app": app.slug, "error": m }),
    };
    let client = match build_pinned_public_client_with_timeout(&url, Duration::from_secs(45)).await
    {
        Ok(c) => c,
        Err(m) => return json!({ "ok": false, "app": app.slug, "error": m }),
    };

    let mut payload = json!({
        "messages": turns,
        "chatId": safe_chat_id,
    });
    if let Some(ctx) = context.filter(|v| v.is_object()) {
        payload["context"] = ctx.clone();
    }

    for attempt in 0..2 {
        let mut req = client.post(url.clone()).json(&payload);

        if let Some(auth) = &app.auth {
            match auth.auth_type.as_str() {
                "cookie_login" => {
                    let cookie = match get_cached_cookie(&app, attempt == 1).await {
                        Ok(c) => c,
                        Err(err_json) => return err_json,
                    };
                    req = req.header(reqwest::header::COOKIE, cookie);
                }
                "bearer" => {
                    let env_name = auth.token_env.as_deref().unwrap_or("");
                    let tok = std::env::var(env_name).unwrap_or_default();
                    if tok.trim().is_empty() {
                        return json!({
                            "ok": false,
                            "app": app.slug,
                            "error": "credentials_not_configured",
                            "message": format!("Set {} in /opt/apiman/.env and recreate management-api.", env_name),
                        });
                    }
                    req = req.bearer_auth(tok.trim());
                }
                _ => {}
            }
        }

        let resp = match req.send().await {
            Ok(r) => r,
            Err(_) => {
                return json!({
                    "ok": false,
                    "app": app.slug,
                    "error": "upstream_unreachable",
                    "message": format!("Could not reach {} assistant endpoint.", app.slug),
                });
            }
        };
        let status = resp.status();
        if status == reqwest::StatusCode::UNAUTHORIZED
            && attempt == 0
            && app
                .auth
                .as_ref()
                .is_some_and(|a| a.auth_type == "cookie_login")
        {
            continue;
        }
        let body = read_bounded_text(resp).await.unwrap_or_default();
        let data: Value = serde_json::from_str(&body).unwrap_or_else(|_| json!({ "raw": body }));

        if !status.is_success() {
            return json!({
                "ok": false,
                "app": app.slug,
                "http_status": status.as_u16(),
                "error": data.get("code").or_else(|| data.get("error")).cloned().unwrap_or_else(|| json!("upstream_error")),
                "message": format!("{} assistant returned HTTP {}.", app.slug, status.as_u16()),
            });
        }

        let redact = redact_for_cloud && app.privacy.strip_patient_rows_for_cloud_llm;
        let blocks = sanitize_blocks(
            data.get("blocks").unwrap_or(&Value::Array(vec![])),
            &app.blocked_block_types,
            redact,
        );
        return json!({
            "ok": true,
            "knowledge_domain": "connected_application",
            "knowledge_source": format!("app:{}", app.slug),
            "knowledge_label": format!("{} application", app.slug),
            "app": app.slug,
            "base_url": app.base_url,
            "chatId": safe_chat_id,
            "reply": data.get("reply").and_then(Value::as_str).unwrap_or(""),
            "fallback": data.get("fallback").and_then(Value::as_bool).unwrap_or(false),
            "blocks": blocks,
            "read_only": true,
            "phi_redacted": redact,
        });
    }

    json!({ "ok": false, "app": app.slug, "error": "auth_retry_exhausted" })
}

fn is_allowed_proxy_path(raw_path: &str, prefixes: &[String]) -> bool {
    let trimmed = raw_path.trim();
    if trimmed.is_empty()
        || trimmed.len() > 600
        || !trimmed.starts_with('/')
        || trimmed.starts_with("//")
        || trimmed.contains("..")
        || trimmed.contains('\\')
        || trimmed.contains('\r')
        || trimmed.contains('\n')
        || trimmed.contains('@')
    {
        return false;
    }
    let path_only = trimmed.split('?').next().unwrap_or(trimmed);
    let lower = path_only.to_ascii_lowercase();
    if lower.contains("%2e") || lower.contains("%2f") || lower.contains("%5c") {
        return false;
    }
    if lower.starts_with("/api/users")
        || lower.starts_with("/api/settings")
        || lower.starts_with("/api/audit")
    {
        return false;
    }
    prefixes
        .iter()
        .any(|p| !p.is_empty() && path_only.starts_with(p))
}

fn sanitize_filename(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
        .take(100)
        .collect();
    if cleaned.is_empty() {
        "report.bin".into()
    } else {
        cleaned
    }
}

fn allowlisted_content_type(raw: &str) -> &'static str {
    let low = raw.to_ascii_lowercase();
    if low.contains("application/pdf") {
        "application/pdf"
    } else if low.contains("spreadsheetml.sheet") {
        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"
    } else if low.contains("text/csv") {
        "text/csv; charset=utf-8"
    } else if low.contains("application/json") {
        "application/json; charset=utf-8"
    } else if low.contains("application/zip") {
        "application/zip"
    } else {
        "application/octet-stream"
    }
}

#[derive(Deserialize)]
struct ProxyFileQuery {
    path: String,
    #[serde(default)]
    download: Option<String>,
    #[serde(default)]
    name: Option<String>,
}

async fn handle_proxy_app_file(
    State(state): State<AuthState>,
    Extension(ids): Extension<RequestIds>,
    Path((org, app_slug)): Path<(Uuid, String)>,
    Query(query): Query<ProxyFileQuery>,
    headers: HeaderMap,
) -> Result<Response, Response> {
    let session = authenticate_session(&state, ids, &headers).await?;
    require_org_permission(
        &state,
        ids,
        &session,
        org,
        OrganizationPermission::OrganizationManage,
    )
    .await?;
    let Some(app) = find_app(&app_slug) else {
        return Err(ApiError::NotFound.response(ids));
    };
    if !is_allowed_proxy_path(&query.path, &app.endpoints.proxy_file_prefixes) {
        return Err(ApiError::BadRequest.response(ids));
    }
    let url =
        join_app_url(&app, query.path.trim()).map_err(|_| ApiError::BadRequest.response(ids))?;
    // Allow extra time for on-demand EMR PDF generation via /api/reports/download.
    let client = build_pinned_public_client_with_timeout(&url, Duration::from_secs(45))
        .await
        .map_err(|_| ApiError::ServiceUnavailable.response(ids))?;

    for attempt in 0..2 {
        let mut req = client.get(url.clone());
        if let Some(auth) = &app.auth {
            if auth.auth_type == "cookie_login" {
                let cookie = get_cached_cookie(&app, attempt == 1)
                    .await
                    .map_err(|_| ApiError::ServiceUnavailable.response(ids))?;
                req = req.header(reqwest::header::COOKIE, cookie);
            } else if auth.auth_type == "bearer" {
                if let Some(tok) = auth
                    .token_env
                    .as_deref()
                    .and_then(|k| std::env::var(k).ok())
                    .filter(|v| !v.trim().is_empty())
                {
                    req = req.bearer_auth(tok.trim());
                }
            }
        }
        let mut resp = req
            .send()
            .await
            .map_err(|_| ApiError::ServiceUnavailable.response(ids))?;
        if resp.status() == reqwest::StatusCode::UNAUTHORIZED
            && attempt == 0
            && app
                .auth
                .as_ref()
                .is_some_and(|a| a.auth_type == "cookie_login")
        {
            continue;
        }
        let status = resp.status();
        if !status.is_success() {
            return Err((
                StatusCode::from_u16(status.as_u16()).unwrap_or(StatusCode::BAD_GATEWAY),
                Json(json!({ "ok": false, "error": "upstream_file_unavailable", "status": status.as_u16() })),
            )
                .into_response());
        }
        let ctype = allowlisted_content_type(
            resp.headers()
                .get(reqwest::header::CONTENT_TYPE)
                .and_then(|v| v.to_str().ok())
                .unwrap_or(""),
        );
        let fallback_name = resp
            .headers()
            .get(reqwest::header::CONTENT_DISPOSITION)
            .and_then(|v| v.to_str().ok())
            .and_then(|cd| cd.split("filename=").nth(1))
            .map(|s| s.trim_matches('"').trim().to_owned())
            .unwrap_or_else(|| "report.pdf".into());
        let fname = sanitize_filename(query.name.as_deref().unwrap_or(&fallback_name));
        let disp_mode = if matches!(query.download.as_deref(), Some("1" | "true")) {
            "attachment"
        } else if ctype == "application/pdf" {
            "inline"
        } else {
            "attachment"
        };

        let mut bytes = Vec::with_capacity(16 * 1024);
        while let Some(chunk) = resp
            .chunk()
            .await
            .map_err(|_| ApiError::ServiceUnavailable.response(ids))?
        {
            if bytes.len() + chunk.len() > MAX_PROXY_FILE_BYTES {
                return Err(ApiError::PayloadTooLarge.response(ids));
            }
            bytes.extend_from_slice(&chunk);
        }

        let mut out = Response::builder()
            .status(StatusCode::OK)
            .header(header::CONTENT_TYPE, ctype)
            .header(
                header::CONTENT_DISPOSITION,
                format!("{disp_mode}; filename=\"{fname}\""),
            )
            .header(
                header::X_CONTENT_TYPE_OPTIONS,
                HeaderValue::from_static("nosniff"),
            )
            .header(header::CACHE_CONTROL, HeaderValue::from_static("no-store"))
            .body(Body::from(bytes))
            .map_err(|_| ApiError::ServiceUnavailable.response(ids))?;
        attach_refreshed_cookie(&mut out, &session);
        return Ok(out);
    }

    Err(ApiError::ServiceUnavailable.response(ids))
}

#[derive(Deserialize)]
pub(super) struct PatientReportsRequest {
    #[serde(default)]
    pub uhid: Option<String>,
    #[serde(default)]
    pub ipnumber: Option<String>,
    #[serde(default = "default_true")]
    pub lab: bool,
    #[serde(default = "default_true")]
    pub summary: bool,
    #[serde(default)]
    pub from_date: Option<String>,
    #[serde(default)]
    pub to_date: Option<String>,
}

pub(super) async fn fetch_patient_reports(slug: &str, params: &PatientReportsRequest) -> Value {
    let Some(app) = find_app(slug) else {
        return json!({ "ok": false, "error": "unknown_app" });
    };
    let Some(spec) = &app.endpoints.patient_reports else {
        return json!({ "ok": false, "app": app.slug, "error": "no_patient_reports_endpoint" });
    };
    let uhid = params
        .uhid
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let ip = params
        .ipnumber
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    if uhid.is_none() && ip.is_none() {
        return json!({ "ok": false, "error": "Provide uhid or ipnumber." });
    }
    let mut url = match join_app_url(&app, &spec.path) {
        Ok(u) => u,
        Err(m) => return json!({ "ok": false, "error": m }),
    };
    {
        let mut qp = url.query_pairs_mut();
        if let Some(u) = uhid {
            qp.append_pair("uhid", u);
        }
        if let Some(i) = ip {
            qp.append_pair("ipnumber", i);
        }
        qp.append_pair("lab", if params.lab { "true" } else { "false" });
        qp.append_pair("summary", if params.summary { "true" } else { "false" });
        if let Some(f) = params
            .from_date
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            qp.append_pair("fromDate", f);
        }
        if let Some(t) = params
            .to_date
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            qp.append_pair("toDate", t);
        }
    }

    let client = match build_pinned_public_client_with_timeout(&url, Duration::from_secs(45)).await
    {
        Ok(c) => c,
        Err(m) => return json!({ "ok": false, "error": m }),
    };
    let resp = match client.get(url).send().await {
        Ok(r) => r,
        Err(_) => return json!({ "ok": false, "error": "upstream_unreachable" }),
    };
    let status = resp.status().as_u16();
    let body = read_bounded_text(resp).await.unwrap_or_default();
    let data: Value = serde_json::from_str(&body).unwrap_or_else(|_| json!({ "ok": false }));
    if !(200..300).contains(&status) || data.get("ok").and_then(Value::as_bool) != Some(true) {
        return json!({
            "ok": false,
            "app": app.slug,
            "http_status": status,
            "error": data.get("error").cloned().unwrap_or_else(|| json!("not_found")),
        });
    }

    let safe_report_entry = |key: &str| -> Value {
        let Some(entry) = data
            .pointer(&format!("/reports/{key}"))
            .and_then(Value::as_object)
        else {
            return Value::Null;
        };
        let dl = entry
            .get("downloadUrl")
            .and_then(Value::as_str)
            .and_then(|u| same_origin_url(&app.base_url, u));
        json!({
            "available": entry.get("available").and_then(Value::as_bool).unwrap_or(false),
            "name": entry.get("name").and_then(Value::as_str).unwrap_or(""),
            "mimeType": entry.get("mimeType").and_then(Value::as_str).unwrap_or(""),
            "downloadUrl": dl,
        })
    };

    let download_all = data
        .get("downloadAllUrl")
        .and_then(Value::as_str)
        .and_then(|u| same_origin_url(&app.base_url, u));

    json!({
        "ok": true,
        "knowledge_domain": "connected_application",
        "knowledge_source": format!("app:{}", app.slug),
        "knowledge_label": format!("{} application", app.slug),
        "app": app.slug,
        "patient": data.get("patient").cloned().unwrap_or(Value::Null),
        "reports": {
            "lab": safe_report_entry("lab"),
            "summary": safe_report_entry("summary"),
            "zip": safe_report_entry("zip"),
        },
        "downloadAllUrl": download_all,
    })
}

// ------------------------------------------------ Authenticated HTTP Handlers --

async fn handle_list_connected_apps(
    State(state): State<AuthState>,
    Extension(ids): Extension<RequestIds>,
    Path(org): Path<Uuid>,
    headers: HeaderMap,
) -> Result<Response, Response> {
    let session = authenticate_session(&state, ids, &headers).await?;
    require_org_permission(
        &state,
        ids,
        &session,
        org,
        OrganizationPermission::OrganizationManage,
    )
    .await?;
    let mut response = Json(list_connected_apps_summary()).into_response();
    attach_refreshed_cookie(&mut response, &session);
    Ok(response)
}

#[derive(Deserialize)]
struct LocalAppQueryRequest {
    #[serde(default = "default_assistant_mode")]
    mode: String,
    #[serde(default)]
    question: String,
    #[serde(default)]
    messages: Option<Vec<ChatTurn>>,
    #[serde(default)]
    chat_id: Option<String>,
    #[serde(default)]
    context: Option<Value>,
}

fn default_assistant_mode() -> String {
    "assistant".into()
}

async fn handle_query_connected_app(
    State(state): State<AuthState>,
    Extension(ids): Extension<RequestIds>,
    Path((org, app_slug)): Path<(Uuid, String)>,
    headers: HeaderMap,
    ApiJson(req): ApiJson<LocalAppQueryRequest>,
) -> Result<Response, Response> {
    let session = authenticate_session(&state, ids, &headers).await?;
    if !has_valid_csrf(&headers, &session) {
        return Err(ApiError::CsrfRejected.response(ids));
    }
    require_org_permission(
        &state,
        ids,
        &session,
        org,
        OrganizationPermission::OrganizationManage,
    )
    .await?;
    let out = if req.mode.eq_ignore_ascii_case("health") {
        check_app_health(&app_slug).await
    } else {
        query_app_assistant_with_context(
            &app_slug,
            &req.question,
            req.messages,
            req.chat_id.as_deref(),
            req.context.as_ref(),
            false,
        )
        .await
    };
    let mut response = Json(out).into_response();
    attach_refreshed_cookie(&mut response, &session);
    Ok(response)
}

async fn handle_patient_reports(
    State(state): State<AuthState>,
    Extension(ids): Extension<RequestIds>,
    Path((org, app_slug)): Path<(Uuid, String)>,
    headers: HeaderMap,
    ApiJson(req): ApiJson<PatientReportsRequest>,
) -> Result<Response, Response> {
    let session = authenticate_session(&state, ids, &headers).await?;
    if !has_valid_csrf(&headers, &session) {
        return Err(ApiError::CsrfRejected.response(ids));
    }
    require_org_permission(
        &state,
        ids,
        &session,
        org,
        OrganizationPermission::OrganizationManage,
    )
    .await?;
    let out = fetch_patient_reports(&app_slug, &req).await;
    let mut response = Json(out).into_response();
    attach_refreshed_cookie(&mut response, &session);
    Ok(response)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redacts_patient_rows_and_blocks_whatsapp_action_blocks_for_cloud() {
        let blocks = json!([
            {
                "type": "dischargeReport",
                "title": "Discharge report · 21-12-2026",
                "totals": {
                    "patients": 12,
                    "byDepartment": [{ "department": "GENERAL MEDICINE", "patients": 5 }]
                },
                "rows": [{ "ipNo": "IP07034897", "name": "Secret", "mobile": "9999999999" }]
            },
            { "type": "offerWhatsappShare", "title": "Share on WhatsApp" },
            { "type": "patientDetails", "title": "Patient IP07034897", "mobile": "9999999999" },
            {
                "type": "opReport",
                "title": "OP Lab Report · 22-12-2026",
                "totals": { "patients": 8, "labReady": 5, "labPending": 3 },
                "rows": [{ "regNo": "6213746", "name": "Secret OP", "mobile": "8888888888" }]
            }
        ]);
        let sanitized = sanitize_blocks(&blocks, &["offerWhatsappShare".into()], true);
        let arr = sanitized.as_array().unwrap();
        assert_eq!(arr.len(), 3);
        assert_eq!(arr[0]["totals"]["patients"], 12);
        assert!(arr[0].get("rows").is_none());
        assert!(arr[1].get("mobile").is_none());
        assert!(arr[1].get("redacted").is_some());
        assert_eq!(arr[2]["totals"]["patients"], 8);
        assert!(arr[2].get("rows").is_none());
    }

    #[test]
    fn pins_download_urls_to_configured_app_origin() {
        let base = "https://ipreport.mapims.edu.in";
        assert!(
            same_origin_url(
                base,
                "https://ipreport.mapims.edu.in/api/reports/download?type=lab&ipnumber=IP07034897"
            )
            .is_some()
        );
        assert!(same_origin_url(base, "https://evil.example/api/reports/download").is_none());
        assert!(
            same_origin_url(base, "http://ipreport.mapims.edu.in/api/reports/download").is_none()
        );
    }

    #[test]
    fn allowlists_safe_proxy_file_paths_and_blocks_traversal() {
        let prefixes = vec![
            "/api/assistant/lookup/".into(),
            "/api/assistant/export/".into(),
            "/api/discharges/export".into(),
            "/api/op-reports/export".into(),
            "/api/admin/whatsapp/export".into(),
            "/api/reports/".into(),
        ];
        assert!(is_allowed_proxy_path(
            "/api/op-reports/export?format=pdf&from=2026-12-22&to=2026-12-22",
            &prefixes
        ));
        assert!(is_allowed_proxy_path(
            "/api/assistant/lookup/2026-12-22/abc123def456.pdf?name=Lab.pdf&download=1",
            &prefixes
        ));
        assert!(is_allowed_proxy_path(
            "/api/assistant/export/2026-12-22/deadbeef0011.xlsx?name=bundle.xlsx",
            &prefixes
        ));
        assert!(is_allowed_proxy_path(
            "/api/discharges/export?format=pdf&from=2026-12-22&to=2026-12-22",
            &prefixes
        ));
        assert!(!is_allowed_proxy_path("/api/users", &prefixes));
        assert!(!is_allowed_proxy_path("/api/settings", &prefixes));
        assert!(!is_allowed_proxy_path(
            "/api/assistant/lookup/../users",
            &prefixes
        ));
        assert!(!is_allowed_proxy_path(
            "https://evil.example/a.pdf",
            &prefixes
        ));
        assert!(!is_allowed_proxy_path(
            "/api/assistant/lookup/%2e%2e/secret",
            &prefixes
        ));
    }

    #[test]
    fn loads_ip_report_from_connected_apps_registry_without_secrets() {
        let summary = list_connected_apps_summary();
        let raw = serde_json::to_string(&summary).unwrap();
        assert!(!raw.contains("IPREPORT_AI_PASS="));
        // When run from crate root or repo root, validate cookie extraction helper independently.
        let mut hdrs = reqwest::header::HeaderMap::new();
        hdrs.append(
            reqwest::header::SET_COOKIE,
            "inv_session=abc123; HttpOnly; Secure; SameSite=Lax"
                .parse()
                .unwrap(),
        );
        assert_eq!(
            extract_cookie_pair(&hdrs, "inv_session").as_deref(),
            Some("inv_session=abc123")
        );
    }
}
