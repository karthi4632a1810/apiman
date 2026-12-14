use crate::dragonfly::DragonflyConfig;
use anyhow::{Result, anyhow, bail, ensure};
use apiman_shared::crypto::{EnvelopeVault, derive_api_key_pepper, resolve_master_key};
use std::{env, fmt, sync::Arc, time::Duration};
use zeroize::Zeroizing;

#[derive(Clone)]
pub struct GatewayConfig {
    pub api_key_pepper: Zeroizing<[u8; 32]>,
    pub vault: Arc<EnvelopeVault>,
    pub allow_loopback_upstreams: bool,
    pub connect_timeout: Duration,
    pub upstream_header_timeout: Duration,
    pub stream_idle_timeout: Duration,
    pub max_stream_duration: Duration,
    pub max_request_body_bytes: usize,
    pub max_concurrent_requests: usize,
    pub max_concurrent_per_org: usize,
    pub dragonfly: Option<DragonflyConfig>,
}

// Never expose key pepper, vault KEK, or Dragonfly credentials in Debug output.
impl fmt::Debug for GatewayConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GatewayConfig")
            .field("api_key_pepper", &"<redacted>")
            .field("vault", &self.vault)
            .field("allow_loopback_upstreams", &self.allow_loopback_upstreams)
            .field("connect_timeout", &self.connect_timeout)
            .field("upstream_header_timeout", &self.upstream_header_timeout)
            .field("stream_idle_timeout", &self.stream_idle_timeout)
            .field("max_stream_duration", &self.max_stream_duration)
            .field("max_request_body_bytes", &self.max_request_body_bytes)
            .field("max_concurrent_requests", &self.max_concurrent_requests)
            .field("max_concurrent_per_org", &self.max_concurrent_per_org)
            .field("dragonfly", &self.dragonfly)
            .finish()
    }
}

impl GatewayConfig {
    pub fn from_env(environment: &str) -> Result<Self> {
        let is_production = environment.eq_ignore_ascii_case("production")
            || environment.eq_ignore_ascii_case("prod");

        let master_key_raw = optional_var("APIMAN_MASTER_KEY")?.map(Zeroizing::new);
        let key_version = apiman_shared::env_or_default("APIMAN_MASTER_KEY_VERSION", "v1")?;
        let allow_loopback_raw = optional_var("GATEWAY_ALLOW_LOOPBACK_UPSTREAMS")?;
        let connect_timeout_ms =
            apiman_shared::env_or_default("GATEWAY_CONNECT_TIMEOUT_MS", "5000")?;
        let header_timeout_ms =
            apiman_shared::env_or_default("GATEWAY_UPSTREAM_HEADER_TIMEOUT_MS", "30000")?;
        let stream_idle_timeout_ms =
            apiman_shared::env_or_default("GATEWAY_STREAM_IDLE_TIMEOUT_MS", "30000")?;
        let max_stream_duration_ms =
            apiman_shared::env_or_default("GATEWAY_MAX_STREAM_DURATION_MS", "300000")?;
        let max_request_body_bytes =
            apiman_shared::env_or_default("GATEWAY_MAX_REQUEST_BODY_BYTES", "10485760")?;
        let max_concurrent_requests =
            apiman_shared::env_or_default("GATEWAY_MAX_CONCURRENT_REQUESTS", "256")?;
        let max_concurrent_per_org =
            apiman_shared::env_or_default("GATEWAY_MAX_CONCURRENT_PER_ORG", "64")?;
        let dragonfly_url = optional_var("DRAGONFLY_URL")?.map(Zeroizing::new);
        let dragonfly_timeout_ms = apiman_shared::env_or_default("DRAGONFLY_TIMEOUT_MS", "500")?;

        let mut cfg = Self::parse_full(
            is_production,
            master_key_raw.as_deref().map(|s| s.as_str()),
            &key_version,
            allow_loopback_raw.as_deref(),
            &connect_timeout_ms,
            &header_timeout_ms,
            &stream_idle_timeout_ms,
            &max_stream_duration_ms,
            &max_request_body_bytes,
            &max_concurrent_requests,
            &max_concurrent_per_org,
        )?;

        if let Some(raw_df) = dragonfly_url
            .as_deref()
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
        {
            cfg.dragonfly = Some(DragonflyConfig::parse(raw_df, &dragonfly_timeout_ms)?);
        }

        Ok(cfg)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn parse_full(
        is_production: bool,
        master_key_raw: Option<&str>,
        key_version: &str,
        allow_loopback_raw: Option<&str>,
        connect_timeout_ms: &str,
        header_timeout_ms: &str,
        stream_idle_timeout_ms: &str,
        max_stream_duration_ms: &str,
        max_request_body_bytes: &str,
        max_concurrent_requests: &str,
        max_concurrent_per_org: &str,
    ) -> Result<Self> {
        let master_material = resolve_master_key(master_key_raw, is_production)?;
        let api_key_pepper = derive_api_key_pepper(&master_material)?;
        let vault = Arc::new(EnvelopeVault::new(&master_material, key_version.trim())?);

        let allow_loopback_upstreams = match allow_loopback_raw.map(str::trim) {
            None | Some("") | Some("false") => false,
            Some("true") => {
                ensure!(
                    !is_production,
                    "GATEWAY_ALLOW_LOOPBACK_UPSTREAMS cannot be true in production"
                );
                true
            }
            Some(_) => bail!("GATEWAY_ALLOW_LOOPBACK_UPSTREAMS must be true or false"),
        };

        let connect_timeout = Duration::from_millis(parse_bounded_u64(
            connect_timeout_ms,
            100,
            30_000,
            "GATEWAY_CONNECT_TIMEOUT_MS must be between 100 and 30000",
        )?);
        let upstream_header_timeout = Duration::from_millis(parse_bounded_u64(
            header_timeout_ms,
            200,
            300_000,
            "GATEWAY_UPSTREAM_HEADER_TIMEOUT_MS must be between 200 and 300000",
        )?);
        let stream_idle_timeout = Duration::from_millis(parse_bounded_u64(
            stream_idle_timeout_ms,
            200,
            300_000,
            "GATEWAY_STREAM_IDLE_TIMEOUT_MS must be between 200 and 300000",
        )?);
        let max_stream_duration = Duration::from_millis(parse_bounded_u64(
            max_stream_duration_ms,
            500,
            3_600_000,
            "GATEWAY_MAX_STREAM_DURATION_MS must be between 500 and 3600000",
        )?);
        let max_request_body_bytes = parse_bounded_usize(
            max_request_body_bytes,
            1024,
            52_428_800,
            "GATEWAY_MAX_REQUEST_BODY_BYTES must be between 1024 and 52428800",
        )?;
        let max_concurrent_requests = parse_bounded_usize(
            max_concurrent_requests,
            1,
            10_000,
            "GATEWAY_MAX_CONCURRENT_REQUESTS must be between 1 and 10000",
        )?;
        let max_concurrent_per_org = parse_bounded_usize(
            max_concurrent_per_org,
            1,
            10_000,
            "GATEWAY_MAX_CONCURRENT_PER_ORG must be between 1 and 10000",
        )?;
        ensure!(
            max_concurrent_per_org <= max_concurrent_requests,
            "GATEWAY_MAX_CONCURRENT_PER_ORG must be <= GATEWAY_MAX_CONCURRENT_REQUESTS"
        );

        Ok(Self {
            api_key_pepper,
            vault,
            allow_loopback_upstreams,
            connect_timeout,
            upstream_header_timeout,
            stream_idle_timeout,
            max_stream_duration,
            max_request_body_bytes,
            max_concurrent_requests,
            max_concurrent_per_org,
            dragonfly: None,
        })
    }
}

fn optional_var(key: &str) -> Result<Option<String>> {
    match env::var(key) {
        Ok(value) => Ok(Some(value)),
        Err(env::VarError::NotPresent) => Ok(None),
        Err(env::VarError::NotUnicode(_)) => bail!("{key} must be valid UTF-8"),
    }
}

fn parse_bounded_u64(raw: &str, min: u64, max: u64, msg: &str) -> Result<u64> {
    raw.trim()
        .parse::<u64>()
        .ok()
        .filter(|value| (min..=max).contains(value))
        .ok_or_else(|| anyhow!("{msg}"))
}

fn parse_bounded_usize(raw: &str, min: usize, max: usize, msg: &str) -> Result<usize> {
    raw.trim()
        .parse::<usize>()
        .ok()
        .filter(|value| (min..=max).contains(value))
        .ok_or_else(|| anyhow!("{msg}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use apiman_shared::crypto::PLACEHOLDER_MASTER_KEY;

    #[test]
    fn parses_defaults_and_enforces_production_and_bounds() {
        let dev = GatewayConfig::parse_full(
            false, None, "v1", None, "5000", "30000", "30000", "300000", "10485760", "256", "64",
        )
        .unwrap();
        assert!(!dev.allow_loopback_upstreams);
        assert_eq!(dev.max_request_body_bytes, 10_485_760);
        assert_eq!(dev.max_concurrent_requests, 256);
        assert_eq!(dev.max_concurrent_per_org, 64);
        assert!(!format!("{dev:?}").contains("apiman-dev-only-master-key"));

        assert!(
            GatewayConfig::parse_full(
                true,
                Some("prod-master-key-at-least-32-bytes-long"),
                "v1",
                Some("true"),
                "5000",
                "30000",
                "30000",
                "300000",
                "10485760",
                "256",
                "64",
            )
            .is_err()
        );

        assert!(
            GatewayConfig::parse_full(
                true,
                Some(PLACEHOLDER_MASTER_KEY),
                "v1",
                Some("false"),
                "5000",
                "30000",
                "30000",
                "300000",
                "10485760",
                "256",
                "64",
            )
            .is_err()
        );

        assert!(
            GatewayConfig::parse_full(
                false, None, "v1", None, "5000", "30000", "30000", "300000", "10485760", "10",
                "20",
            )
            .is_err()
        );
    }
}
