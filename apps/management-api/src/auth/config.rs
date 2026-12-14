use anyhow::{Result, anyhow, bail, ensure};
use apiman_shared::crypto::EnvelopeVault;
use hmac::{Hmac, Mac};
use sha2::Sha256;
use std::{collections::HashSet, env, fmt, sync::Arc};
use url::Url;
use zeroize::Zeroizing;

const PLACEHOLDER_MASTER_KEY: &str = "replace_with_a_random_32_byte_or_longer_secret";
const DEV_FALLBACK_MASTER_KEY: &str = "apiman-dev-only-master-key-do-not-use-in-production";
const API_KEY_PEPPER_CONTEXT: &[u8] = b"apiman:api-key-pepper:v1";

type HmacSha256 = Hmac<Sha256>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CookieSameSite {
    Lax,
    Strict,
}

impl CookieSameSite {
    pub fn as_header_value(self) -> &'static str {
        match self {
            Self::Lax => "Lax",
            Self::Strict => "Strict",
        }
    }
}

#[derive(Clone)]
pub struct AuthConfig {
    pub allowed_origins: HashSet<String>,
    pub cookie_secure: bool,
    pub cookie_same_site: CookieSameSite,
    pub session_idle_secs: i64,
    pub session_absolute_secs: i64,
    pub session_renew_interval_secs: i64,
    pub login_max_attempts: u32,
    pub login_window_secs: u64,
    pub login_lockout_secs: u64,
    pub api_key_pepper: Zeroizing<[u8; 32]>,
    pub vault: Arc<EnvelopeVault>,
    pub allow_loopback_upstreams: bool,
}

// Never expose api_key_pepper or vault KEK in Debug output.
impl fmt::Debug for AuthConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AuthConfig")
            .field("allowed_origins", &self.allowed_origins)
            .field("cookie_secure", &self.cookie_secure)
            .field("cookie_same_site", &self.cookie_same_site)
            .field("session_idle_secs", &self.session_idle_secs)
            .field("session_absolute_secs", &self.session_absolute_secs)
            .field(
                "session_renew_interval_secs",
                &self.session_renew_interval_secs,
            )
            .field("login_max_attempts", &self.login_max_attempts)
            .field("login_window_secs", &self.login_window_secs)
            .field("login_lockout_secs", &self.login_lockout_secs)
            .field("api_key_pepper", &"<redacted>")
            .field("vault", &self.vault)
            .field("allow_loopback_upstreams", &self.allow_loopback_upstreams)
            .finish()
    }
}

impl AuthConfig {
    pub fn from_env(environment: &str) -> Result<Self> {
        let is_production = environment.eq_ignore_ascii_case("production")
            || environment.eq_ignore_ascii_case("prod");

        let allowed_origins_raw = optional_var("MANAGEMENT_ALLOWED_ORIGINS")?;
        let cookie_secure_raw = optional_var("MANAGEMENT_COOKIE_SECURE")?;
        let cookie_samesite = apiman_shared::env_or_default("MANAGEMENT_COOKIE_SAMESITE", "lax")?;
        let idle_secs = apiman_shared::env_or_default("MANAGEMENT_SESSION_IDLE_SECS", "28800")?;
        let absolute_secs =
            apiman_shared::env_or_default("MANAGEMENT_SESSION_ABSOLUTE_SECS", "86400")?;
        let renew_secs =
            apiman_shared::env_or_default("MANAGEMENT_SESSION_RENEW_INTERVAL_SECS", "300")?;
        let max_attempts = apiman_shared::env_or_default("MANAGEMENT_LOGIN_MAX_ATTEMPTS", "5")?;
        let window_secs = apiman_shared::env_or_default("MANAGEMENT_LOGIN_WINDOW_SECS", "300")?;
        let lockout_secs = apiman_shared::env_or_default("MANAGEMENT_LOGIN_LOCKOUT_SECS", "60")?;
        let master_key_raw = optional_var("APIMAN_MASTER_KEY")?.map(Zeroizing::new);
        let key_version = apiman_shared::env_or_default("APIMAN_MASTER_KEY_VERSION", "v1")?;
        let allow_loopback_raw = optional_var("MANAGEMENT_ALLOW_LOOPBACK_UPSTREAMS")?;

        Self::parse_full(
            is_production,
            allowed_origins_raw.as_deref(),
            cookie_secure_raw.as_deref(),
            &cookie_samesite,
            &idle_secs,
            &absolute_secs,
            &renew_secs,
            &max_attempts,
            &window_secs,
            &lockout_secs,
            master_key_raw.as_deref().map(|s| s.as_str()),
            &key_version,
            allow_loopback_raw.as_deref(),
        )
    }

    #[cfg(test)]
    #[allow(clippy::too_many_arguments)]
    pub fn parse(
        is_production: bool,
        allowed_origins_raw: Option<&str>,
        cookie_secure_raw: Option<&str>,
        cookie_samesite: &str,
        idle_secs: &str,
        absolute_secs: &str,
        renew_secs: &str,
        max_attempts: &str,
        window_secs: &str,
        lockout_secs: &str,
    ) -> Result<Self> {
        let test_master = if is_production {
            Some("test-production-master-key-at-least-32-bytes")
        } else {
            None
        };
        Self::parse_full(
            is_production,
            allowed_origins_raw,
            cookie_secure_raw,
            cookie_samesite,
            idle_secs,
            absolute_secs,
            renew_secs,
            max_attempts,
            window_secs,
            lockout_secs,
            test_master,
            "v1",
            None,
        )
    }

    #[cfg(test)]
    #[allow(clippy::too_many_arguments)]
    pub fn parse_with_master_key(
        is_production: bool,
        allowed_origins_raw: Option<&str>,
        cookie_secure_raw: Option<&str>,
        cookie_samesite: &str,
        idle_secs: &str,
        absolute_secs: &str,
        renew_secs: &str,
        max_attempts: &str,
        window_secs: &str,
        lockout_secs: &str,
        master_key_raw: Option<&str>,
    ) -> Result<Self> {
        Self::parse_full(
            is_production,
            allowed_origins_raw,
            cookie_secure_raw,
            cookie_samesite,
            idle_secs,
            absolute_secs,
            renew_secs,
            max_attempts,
            window_secs,
            lockout_secs,
            master_key_raw,
            "v1",
            None,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn parse_full(
        is_production: bool,
        allowed_origins_raw: Option<&str>,
        cookie_secure_raw: Option<&str>,
        cookie_samesite: &str,
        idle_secs: &str,
        absolute_secs: &str,
        renew_secs: &str,
        max_attempts: &str,
        window_secs: &str,
        lockout_secs: &str,
        master_key_raw: Option<&str>,
        key_version: &str,
        allow_loopback_raw: Option<&str>,
    ) -> Result<Self> {
        let allowed_origins = match allowed_origins_raw {
            Some(raw) if !raw.trim().is_empty() => parse_origins(raw, is_production)?,
            _ if is_production => {
                bail!("MANAGEMENT_ALLOWED_ORIGINS must be configured in production")
            }
            _ => parse_origins("http://localhost:1008,http://127.0.0.1:1008", false)?,
        };

        let cookie_secure = match cookie_secure_raw.map(str::trim) {
            None | Some("") => is_production,
            Some("true") => true,
            Some("false") => {
                ensure!(
                    !is_production,
                    "MANAGEMENT_COOKIE_SECURE cannot be false in production"
                );
                false
            }
            Some(_) => bail!("MANAGEMENT_COOKIE_SECURE must be true or false"),
        };

        let cookie_same_site = match cookie_samesite.trim().to_ascii_lowercase().as_str() {
            "lax" => CookieSameSite::Lax,
            "strict" => CookieSameSite::Strict,
            _ => bail!("MANAGEMENT_COOKIE_SAMESITE must be lax or strict"),
        };

        let session_idle_secs = parse_bounded_i64(
            idle_secs,
            5,
            604_800,
            "MANAGEMENT_SESSION_IDLE_SECS must be between 5 and 604800",
        )?;
        let session_absolute_secs = parse_bounded_i64(
            absolute_secs,
            5,
            2_592_000,
            "MANAGEMENT_SESSION_ABSOLUTE_SECS must be between 5 and 2592000",
        )?;
        ensure!(
            session_absolute_secs >= session_idle_secs,
            "MANAGEMENT_SESSION_ABSOLUTE_SECS must be >= MANAGEMENT_SESSION_IDLE_SECS"
        );
        let session_renew_interval_secs = parse_bounded_i64(
            renew_secs,
            1,
            86_400,
            "MANAGEMENT_SESSION_RENEW_INTERVAL_SECS must be between 1 and 86400",
        )?;
        let login_max_attempts = parse_bounded_u32(
            max_attempts,
            1,
            100,
            "MANAGEMENT_LOGIN_MAX_ATTEMPTS must be between 1 and 100",
        )?;
        let login_window_secs = parse_bounded_u64(
            window_secs,
            5,
            86_400,
            "MANAGEMENT_LOGIN_WINDOW_SECS must be between 5 and 86400",
        )?;
        let login_lockout_secs = parse_bounded_u64(
            lockout_secs,
            1,
            86_400,
            "MANAGEMENT_LOGIN_LOCKOUT_SECS must be between 1 and 86400",
        )?;

        let (api_key_pepper, master_material) = derive_key_material(master_key_raw, is_production)?;
        let vault = Arc::new(EnvelopeVault::new(&master_material, key_version.trim())?);
        let allow_loopback_upstreams = match allow_loopback_raw.map(str::trim) {
            None | Some("") | Some("false") => false,
            Some("true") => {
                ensure!(
                    !is_production,
                    "MANAGEMENT_ALLOW_LOOPBACK_UPSTREAMS cannot be true in production"
                );
                true
            }
            Some(_) => bail!("MANAGEMENT_ALLOW_LOOPBACK_UPSTREAMS must be true or false"),
        };

        Ok(Self {
            allowed_origins,
            cookie_secure,
            cookie_same_site,
            session_idle_secs,
            session_absolute_secs,
            session_renew_interval_secs,
            login_max_attempts,
            login_window_secs,
            login_lockout_secs,
            api_key_pepper,
            vault,
            allow_loopback_upstreams,
        })
    }

    pub fn is_origin_allowed(&self, origin: &str) -> bool {
        self.allowed_origins.contains(origin)
    }
}

fn derive_key_material(
    master_key_raw: Option<&str>,
    is_production: bool,
) -> Result<(Zeroizing<[u8; 32]>, Zeroizing<String>)> {
    let trimmed = master_key_raw.map(str::trim).filter(|s| !s.is_empty());
    let key_material = match trimmed {
        Some(value) => {
            ensure!(
                !value.chars().any(char::is_control),
                "APIMAN_MASTER_KEY must not contain control characters"
            );
            ensure!(
                value.len() >= 32,
                "APIMAN_MASTER_KEY must be at least 32 bytes"
            );
            if is_production {
                ensure!(
                    value != PLACEHOLDER_MASTER_KEY,
                    "APIMAN_MASTER_KEY must not use the example placeholder in production"
                );
            }
            value
        }
        None => {
            ensure!(
                !is_production,
                "APIMAN_MASTER_KEY must be configured in production"
            );
            DEV_FALLBACK_MASTER_KEY
        }
    };

    let mut mac = HmacSha256::new_from_slice(key_material.as_bytes())
        .map_err(|_| anyhow!("APIMAN_MASTER_KEY could not initialize HMAC"))?;
    mac.update(API_KEY_PEPPER_CONTEXT);
    let digest = mac.finalize().into_bytes();
    let mut pepper = Zeroizing::new([0u8; 32]);
    pepper.copy_from_slice(&digest);
    Ok((pepper, Zeroizing::new(key_material.to_owned())))
}

fn optional_var(key: &str) -> Result<Option<String>> {
    match env::var(key) {
        Ok(value) => Ok(Some(value)),
        Err(env::VarError::NotPresent) => Ok(None),
        Err(env::VarError::NotUnicode(_)) => bail!("{key} must be valid UTF-8"),
    }
}

fn parse_origins(raw: &str, require_https: bool) -> Result<HashSet<String>> {
    let mut origins = HashSet::new();
    for entry in raw.split(',') {
        let trimmed = entry.trim();
        ensure!(
            !trimmed.is_empty() && !trimmed.contains('*'),
            "MANAGEMENT_ALLOWED_ORIGINS entries must be exact origins without wildcards"
        );
        let url = Url::parse(trimmed)
            .map_err(|_| anyhow!("MANAGEMENT_ALLOWED_ORIGINS contains an invalid origin URL"))?;
        ensure!(
            matches!(url.scheme(), "http" | "https")
                && url.host_str().is_some()
                && url.username().is_empty()
                && url.password().is_none()
                && url.path() == "/"
                && !trimmed.ends_with('/')
                && url.query().is_none()
                && url.fragment().is_none(),
            "MANAGEMENT_ALLOWED_ORIGINS entries must be exact scheme://host[:port] origins"
        );
        if require_https {
            ensure!(
                url.scheme() == "https",
                "production MANAGEMENT_ALLOWED_ORIGINS entries must use https"
            );
        }
        origins.insert(url.origin().ascii_serialization());
    }
    ensure!(
        !origins.is_empty(),
        "MANAGEMENT_ALLOWED_ORIGINS must contain at least one origin"
    );
    Ok(origins)
}

fn parse_bounded_i64(raw: &str, min: i64, max: i64, message: &str) -> Result<i64> {
    raw.trim()
        .parse::<i64>()
        .ok()
        .filter(|value| (min..=max).contains(value))
        .ok_or_else(|| anyhow!("{message}"))
}

fn parse_bounded_u32(raw: &str, min: u32, max: u32, message: &str) -> Result<u32> {
    raw.trim()
        .parse::<u32>()
        .ok()
        .filter(|value| (min..=max).contains(value))
        .ok_or_else(|| anyhow!("{message}"))
}

fn parse_bounded_u64(raw: &str, min: u64, max: u64, message: &str) -> Result<u64> {
    raw.trim()
        .parse::<u64>()
        .ok()
        .filter(|value| (min..=max).contains(value))
        .ok_or_else(|| anyhow!("{message}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_origins_cookie_flags_and_bounds() {
        let dev = AuthConfig::parse(
            false, None, None, "lax", "28800", "86400", "300", "5", "300", "60",
        )
        .unwrap();
        assert!(!dev.cookie_secure);
        assert!(dev.is_origin_allowed("http://localhost:1008"));
        assert!(dev.is_origin_allowed("http://127.0.0.1:1008"));
        assert!(!dev.is_origin_allowed("https://evil.example"));
        assert!(!format!("{dev:?}").contains("0, 0"));

        assert!(
            AuthConfig::parse(
                true, None, None, "lax", "28800", "86400", "300", "5", "300", "60",
            )
            .is_err()
        );
        assert!(
            AuthConfig::parse(
                true,
                Some("http://apiman.example.com"),
                Some("true"),
                "lax",
                "28800",
                "86400",
                "300",
                "5",
                "300",
                "60",
            )
            .is_err()
        );
        assert!(
            AuthConfig::parse(
                true,
                Some("https://apiman.example.com"),
                Some("false"),
                "lax",
                "28800",
                "86400",
                "300",
                "5",
                "300",
                "60",
            )
            .is_err()
        );
        assert!(
            AuthConfig::parse(
                false,
                Some("https://*.example.com"),
                None,
                "lax",
                "28800",
                "86400",
                "300",
                "5",
                "300",
                "60",
            )
            .is_err()
        );
        assert!(
            AuthConfig::parse(
                false,
                Some("http://localhost:1008/path"),
                None,
                "lax",
                "28800",
                "86400",
                "300",
                "5",
                "300",
                "60",
            )
            .is_err()
        );
        assert!(
            AuthConfig::parse(
                false, None, None, "none", "28800", "86400", "300", "5", "300", "60",
            )
            .is_err()
        );
        assert!(
            AuthConfig::parse(
                false, None, None, "strict", "100", "50", "300", "5", "300", "60",
            )
            .is_err()
        );

        let prod = AuthConfig::parse(
            true,
            Some("https://apiman.example.com"),
            None,
            "strict",
            "28800",
            "86400",
            "300",
            "5",
            "300",
            "60",
        )
        .unwrap();
        assert!(prod.cookie_secure);
        assert_eq!(prod.cookie_same_site, CookieSameSite::Strict);
        assert!(prod.is_origin_allowed("https://apiman.example.com"));
    }

    #[test]
    fn validates_master_key_for_api_key_pepper() {
        for bad in [None, Some("too-short"), Some(PLACEHOLDER_MASTER_KEY)] {
            assert!(
                AuthConfig::parse_with_master_key(
                    true,
                    Some("https://apiman.example.com"),
                    Some("true"),
                    "lax",
                    "28800",
                    "86400",
                    "300",
                    "5",
                    "300",
                    "60",
                    bad,
                )
                .is_err()
            );
        }

        let dev_a = AuthConfig::parse_with_master_key(
            false,
            None,
            None,
            "lax",
            "28800",
            "86400",
            "300",
            "5",
            "300",
            "60",
            Some("custom-dev-master-key-with-at-least-32-bytes"),
        )
        .unwrap();
        let dev_b = AuthConfig::parse_with_master_key(
            false, None, None, "lax", "28800", "86400", "300", "5", "300", "60", None,
        )
        .unwrap();
        assert_ne!(dev_a.api_key_pepper.as_ref(), dev_b.api_key_pepper.as_ref());
        assert!(!format!("{dev_a:?}").contains("custom-dev-master-key"));

        assert!(
            AuthConfig::parse_full(
                true,
                Some("https://apiman.example.com"),
                Some("true"),
                "lax",
                "28800",
                "86400",
                "300",
                "5",
                "300",
                "60",
                Some("test-production-master-key-at-least-32-bytes"),
                "v1",
                Some("true"),
            )
            .is_err()
        );
    }
}
