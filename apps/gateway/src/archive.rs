// WATI archive is independent of JSON logging. No document contents go to tracing.
use crate::{analytics, proxy::GatewayState, wati_media::build_probe_client};
use anyhow::{Result, ensure};
use apiman_shared::{crypto::EnvelopeVault, ssrf::resolve_and_check_ssrf};
use axum::http::Uri;
use serde_json::{Value, json};
use sqlx::PgPool;
use std::{
    env,
    sync::{Arc, OnceLock},
    time::Duration,
};
use tokio::time::{sleep, timeout};
use url::Url;
use uuid::Uuid;

const MAX: usize = 16 * 1024 * 1024;
struct Settings {
    orgs: Vec<Uuid>,
    hosts: Vec<String>,
    vault: Arc<EnvelopeVault>,
    days: i32,
}
static SETTINGS: OnceLock<Settings> = OnceLock::new();
pub fn enabled(org: Uuid) -> bool {
    SETTINGS.get().is_some_and(|s| s.orgs.contains(&org))
}
#[derive(Clone)]
pub struct Input {
    name: String,
    phone: String,
    url: Option<String>,
    bytes: Option<Vec<u8>>,
}
impl std::fmt::Debug for Input {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("[private attachment]")
    }
}
fn env_list(name: &str) -> Vec<String> {
    env::var(name)
        .unwrap_or_default()
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect()
}
pub fn start(state: &GatewayState) {
    let orgs: Vec<Uuid> = env_list("APIMAN_WATI_ARCHIVE_ORGS")
        .iter()
        .filter_map(|id| id.parse().ok())
        .collect();
    if orgs.is_empty() {
        return;
    }
    let key = zeroize::Zeroizing::new(env::var("APIMAN_MASTER_KEY").unwrap_or_default());
    if key.trim().len() < 32
        || matches!(
            key.trim(),
            apiman_shared::crypto::PLACEHOLDER_MASTER_KEY
                | apiman_shared::crypto::DEV_FALLBACK_MASTER_KEY
        )
    {
        tracing::error!(
            service = "gateway",
            "WATI archive requires a configured master key"
        );
        return;
    }
    let days = env::var("APIMAN_WATI_RETENTION_DAYS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(90i32)
        .clamp(1, 3650);
    let _ = SETTINGS.set(Settings {
        orgs,
        hosts: env_list("APIMAN_WATI_FILE_HOSTS"),
        vault: state.config.vault.clone(),
        days,
    });
    let pool = state.db.pool().clone();
    let cfg = SETTINGS.get().unwrap();
    let history = env::var("APIMAN_WATI_BACKFILL_DAYS")
        .ok()
        .and_then(|s| s.parse::<i32>().ok())
        .unwrap_or(0)
        .clamp(0, days);
    if history > 0 {
        let db = pool.clone();
        tokio::spawn(async move {
            while backfill(&db, cfg, history).await.is_err() {
                tracing::warn!(
                    service = "gateway",
                    "WATI archive import unavailable, retrying"
                );
                sleep(Duration::from_secs(30)).await;
            }
        });
    }
    for stage in ["fetch", "extract"] {
        let db = pool.clone();
        tokio::spawn(async move {
            loop {
                match work(&db, cfg, stage).await {
                    Ok(true) => continue,
                    Ok(false) => sleep(Duration::from_secs(2)).await,
                    Err(_) => {
                        tracing::warn!(service = "gateway", "Archive queue unavailable");
                        sleep(Duration::from_secs(10)).await;
                    }
                }
            }
        });
    }
    tokio::spawn(async move {
        loop {
            if sqlx::query("DELETE FROM wati_documents d USING gateway_request_logs l WHERE d.log_id=l.id AND l.organization_id=ANY($1) AND l.created_at < now()-make_interval(days=>$2)").bind(&cfg.orgs).bind(cfg.days).execute(&pool).await.is_err(){tracing::warn!(service="gateway","WATI archive retention cleanup failed");}
            sleep(Duration::from_secs(3600)).await;
        }
    });
}

fn recipient(body: &Value) -> Option<String> {
    [
        "whatsappNumber",
        "whatsapp_number",
        "phone",
        "phoneNumber",
        "whatsappnumber",
        "waId",
    ]
    .iter()
    .find_map(|k| {
        body[*k]
            .as_str()
            .map(str::to_owned)
            .or_else(|| body[*k].as_u64().map(|v| v.to_string()))
    })
}
fn inputs(body: &Value, phone: String, urls: Vec<String>) -> Vec<Input> {
    let batch = ["receivers", "recipients", "items"]
        .iter()
        .find_map(|k| body[*k].as_array());
    urls.into_iter()
        .take(50)
        .filter_map(|raw| {
            let url = Url::parse(&raw).ok()?;
            let name: String = url
                .path_segments()?
                .next_back()
                .unwrap_or("attachment")
                .chars()
                .take(200)
                .collect();
            // Avoid treating opaque access tokens in extensionless paths as filenames.
            let name = if name.contains('.') && name.len() <= 140 {
                name
            } else {
                "attachment".into()
            };
            // Never infer a unique recipient from just the first record of a batch.
            let phone = if let Some(items) = batch {
                let mut matched = items.iter().filter(|item| contains_url(item, &raw));
                let first = matched.next();
                if matched.next().is_none() {
                    first.and_then(recipient).unwrap_or_default()
                } else {
                    String::new()
                }
            } else {
                phone.clone()
            };
            Some(Input {
                name,
                phone,
                url: Some(raw),
                bytes: None,
            })
        })
        .collect()
}
fn contains_url(value: &Value, url: &str) -> bool {
    match value {
        Value::String(s) => s == url,
        Value::Array(a) => a.iter().any(|v| contains_url(v, url)),
        Value::Object(m) => m.values().any(|v| contains_url(v, url)),
        _ => false,
    }
}
pub fn prepare(
    uri: &Uri,
    path: &str,
    ct: Option<&str>,
    bytes: &[u8],
    urls: Vec<String>,
) -> Vec<Input> {
    if urls.is_empty()
        && !ct.is_some_and(|t| t.to_ascii_lowercase().starts_with("multipart/form-data"))
    {
        return vec![];
    }
    let body: Value = serde_json::from_slice(bytes).unwrap_or_default();
    let phone = url::form_urlencoded::parse(uri.query().unwrap_or_default().as_bytes())
        .find(|(k, _)| k.eq_ignore_ascii_case("whatsappnumber") || k == "phone")
        .map(|(_, v)| v.into_owned())
        .or_else(|| recipient(&body))
        .or_else(|| {
            path.split('/')
                .next_back()
                .filter(|v| v.len() >= 7 && v.chars().all(|c| c.is_ascii_digit() || c == '+'))
                .map(str::to_owned)
        })
        .unwrap_or_default();
    let mut files = inputs(&body, phone.clone(), urls);
    if let Some((name, data)) = analytics::upload_part(ct, bytes) {
        files.push(Input {
            name: name.to_owned(),
            phone,
            url: None,
            bytes: Some(data.to_vec()),
        });
    }
    files
}

pub async fn enqueue(db: &PgPool, org: Uuid, log: Uuid, files: Vec<Input>, imported: bool) {
    let Some(cfg) = SETTINGS.get() else {
        return;
    };
    for (number, input) in files.into_iter().enumerate() {
        if save(db, cfg, org, log, number as i32, input, imported)
            .await
            .is_err()
        {
            tracing::warn!(service="gateway",%log,"Attachment archive insertion failed");
        }
    }
}
async fn save(
    db: &PgPool,
    cfg: &Settings,
    org: Uuid,
    log: Uuid,
    n: i32,
    input: Input,
    imported: bool,
) -> Result<()> {
    let id = Uuid::new_v4();
    let seal = |b: &[u8], part| cfg.vault.seal_document(b, org, log, id, part);
    let meta = seal(
        &serde_json::to_vec(&json!({"file":input.name,"phone":input.phone}))?,
        "meta",
    )?;
    let mut source = None;
    let mut original = None;
    let status = if let Some(raw) = input.url {
        if allowed(&raw, &cfg.hosts) {
            source = Some(seal(raw.as_bytes(), "url")?);
            "fetch"
        } else {
            "blocked"
        }
    } else if let Some(bytes) = input.bytes.filter(|b| !b.is_empty() && b.len() <= MAX) {
        original = Some(seal(&bytes, "file")?);
        "extract"
    } else {
        "unavailable"
    };
    sqlx::query("INSERT INTO wati_documents(id,log_id,ordinal,metadata,source,original,status,imported) VALUES($1,$2,$3,$4,$5,$6,$7,$8) ON CONFLICT(log_id,ordinal) DO NOTHING")
 .bind(id).bind(log).bind(n).bind(meta).bind(source).bind(original).bind(status).bind(imported).execute(db).await?;
    Ok(())
}
fn allowed(raw: &str, hosts: &[String]) -> bool {
    Url::parse(raw).is_ok_and(|u| {
        u.scheme() == "https"
            && u.username().is_empty()
            && u.password().is_none()
            && u.port().is_none()
            && u.host_str()
                .is_some_and(|h| hosts.iter().any(|v| h.eq_ignore_ascii_case(v)))
    })
}
async fn download(raw: &str, hosts: &[String]) -> Result<Vec<u8>> {
    ensure!(allowed(raw, hosts), "blocked source");
    let url = Url::parse(raw)?;
    let addresses = resolve_and_check_ssrf(&url, false)
        .await
        .map_err(|_| anyhow::anyhow!("blocked destination"))?;
    let client = build_probe_client(&url, &addresses)?;
    let mut response = client.get(url).send().await?;
    ensure!(
        response.status().as_u16() == 200 && response.content_length().unwrap_or(0) <= MAX as u64,
        "unavailable"
    );
    let mut bytes = vec![];
    while let Some(chunk) = response.chunk().await? {
        ensure!(bytes.len() + chunk.len() <= MAX, "too large");
        bytes.extend_from_slice(&chunk);
    }
    ensure!(
        !bytes.is_empty() && !bytes.starts_with(b"<!DOCTYPE html") && !bytes.starts_with(b"<html"),
        "invalid"
    );
    Ok(bytes)
}
async fn extract(bytes: Vec<u8>) -> Result<(String, Vec<u8>)> {
    let url = match (
        env::var("APIMAN_ENV").as_deref(),
        env::var("APIMAN_TEST_READER_PORT")
            .ok()
            .and_then(|v| v.parse::<u16>().ok()),
    ) {
        (Ok("test"), Some(port)) => format!("http://127.0.0.1:{port}"),
        _ => "http://document-reader:8090".to_owned(),
    };
    let response = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .build()?
        .post(url)
        .body(bytes)
        .send()
        .await?
        .error_for_status()?;
    ensure!(
        response.content_length().unwrap_or(u64::MAX) <= 1024 * 1024,
        "index too large"
    );
    let value: Value = response.json().await?;
    let status = value["status"].as_str().unwrap_or("unreadable");
    ensure!(
        matches!(status, "indexed" | "partial" | "unsupported" | "unreadable"),
        "bad status"
    );
    Ok((status.into(), serde_json::to_vec(&value["pages"])?))
}
async fn work(db: &PgPool, cfg: &Settings, stage: &str) -> Result<bool> {
    let job=sqlx::query_as::<_,(Uuid,Uuid,Uuid,i32,Vec<u8>)>(
 "WITH job AS (SELECT d.id,l.organization_id FROM wati_documents d JOIN gateway_request_logs l ON d.log_id=l.id
 WHERE d.status=$1 AND l.organization_id=ANY($2) AND next_attempt<=now() ORDER BY next_attempt LIMIT 1 FOR UPDATE OF d SKIP LOCKED)
 UPDATE wati_documents d SET next_attempt=now()+interval '3 minutes', attempts=attempts+1 FROM job WHERE job.id=d.id
 RETURNING d.id,d.log_id,job.organization_id,d.attempts,CASE WHEN d.status='fetch' THEN source ELSE original END")
 .bind(stage).bind(&cfg.orgs).fetch_optional(db).await?;
    let Some((id, log, org, attempts, encrypted)) = job else {
        return Ok(false);
    };
    let fetch = stage == "fetch";
    let attempt = async {
        let clear = cfg.vault.open_document(
            &encrypted,
            org,
            log,
            id,
            if fetch { "url" } else { "file" },
        )?;
        let (status, bytes) = if fetch {
            (
                "extract".into(),
                download(std::str::from_utf8(&clear)?, &cfg.hosts).await?,
            )
        } else {
            extract(clear.to_vec()).await?
        };
        let data =
            cfg.vault
                .seal_document(&bytes, org, log, id, if fetch { "file" } else { "pages" })?;
        Ok::<_, anyhow::Error>((status, data))
    };
    match timeout(Duration::from_secs(if fetch { 25 } else { 110 }), attempt).await {
        Ok(Ok((status, data))) => {
            sqlx::query("UPDATE wati_documents SET status=$2,source=NULL,original=CASE WHEN $3 THEN $4 ELSE original END,pages=CASE WHEN $3 THEN NULL ELSE $4 END,attempts=0,next_attempt=now() WHERE id=$1")
   .bind(id).bind(status).bind(fetch).bind(data).execute(db).await?;
        }
        _ => {
            let status = if attempts < 3 {
                stage
            } else if fetch {
                "unavailable"
            } else {
                "unreadable"
            };
            sqlx::query("UPDATE wati_documents SET status=$2,next_attempt=now()+interval '30 seconds',source=CASE WHEN $2='fetch' THEN source END WHERE id=$1").bind(id).bind(status).execute(db).await?;
        }
    }
    Ok(true)
}
fn legacy_links(value: &Value, urls: &mut Vec<String>) {
    if urls.len() >= 50 {
        return;
    }
    match value {
        Value::String(s) if s.starts_with("https://") && !urls.contains(s) => urls.push(s.clone()),
        Value::Array(values) => values.iter().for_each(|v| legacy_links(v, urls)),
        Value::Object(map) => map.values().for_each(|v| legacy_links(v, urls)),
        _ => (),
    }
}
async fn backfill(db: &PgPool, cfg: &Settings, days: i32) -> Result<()> {
    let mut cursor = Uuid::nil();
    loop {
        let rows=sqlx::query_as::<_,(Uuid,Uuid,String,Value)>("SELECT id,organization_id,route_path,exchange->'request' FROM gateway_request_logs l
 WHERE organization_id=ANY($1) AND id>$2 AND success AND provider_slug='wati' AND exchange->'request' IS NOT NULL
 AND created_at BETWEEN now()-make_interval(days=>$3) AND now()-interval '1 minute'
 AND NOT EXISTS (SELECT FROM wati_documents WHERE log_id=l.id) ORDER BY id LIMIT 100").bind(&cfg.orgs).bind(cursor).bind(days).fetch_all(db).await?;
        if rows.is_empty() {
            break;
        }
        for (log, org, path, req) in rows {
            cursor = log;
            if !analytics::is_wati_send_route(&path) {
                continue;
            }
            let mut urls = vec![];
            legacy_links(&req["body"], &mut urls);
            legacy_links(&req["query"], &mut urls);
            urls.retain(|u| allowed(u, &cfg.hosts));
            let phone = recipient(&req["query"])
                .or_else(|| recipient(&req["body"]))
                .or_else(|| req["target"].as_str().map(str::to_owned))
                .unwrap_or_default();
            enqueue(db, org, log, inputs(&req["body"], phone, urls), true).await;
        }
        sleep(Duration::from_millis(150)).await;
    }
    Ok(())
}

#[test]
fn restrict_attachment_hosts() {
    let hosts = ["reports.example.org".to_string()];
    assert!(allowed("https://reports.example.org/abc.pdf", &hosts));
    for url in [
        "https://reports.example.org.invalid/file",
        "http://reports.example.org/",
        "https://abc@reports.example.org/",
        "https://reports.example.org:8443/",
    ] {
        assert!(!allowed(url, &hosts));
    }
}

#[test]
fn template_archive_preserves_verified_source_but_not_url_as_filename() {
    let url = "https://example.org/doc/private/Report.pdf?signature=test";
    let req = "/api/v1/sendTemplateMessage?whatsappNumber=910000000000"
        .parse()
        .unwrap();
    let list = prepare(
        &req,
        "/api/v1/sendTemplateMessage",
        Some("application/json"),
        b"{}",
        vec![url.into()],
    );
    assert_eq!(list[0].phone, "910000000000");
    assert_eq!(list[0].name, "Report.pdf");
    assert_eq!(list[0].url.as_deref(), Some(url));
    assert_eq!(format!("{list:?}"), "[[private attachment]]");
}
