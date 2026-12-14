use anyhow::{Result, anyhow, bail, ensure};
use std::{collections::HashSet, env};
use url::Url;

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

#[derive(Clone, Debug)]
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

        Self::parse(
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
        )
    }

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
        })
    }

    pub fn is_origin_allowed(&self, origin: &str) -> bool {
        self.allowed_origins.contains(origin)
    }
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
}
