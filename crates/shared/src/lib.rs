use anyhow::{Result, anyhow, bail, ensure};
use std::{
    env,
    net::{IpAddr, SocketAddr},
};
use tracing_subscriber::{EnvFilter, filter::filter_fn, prelude::*};

#[cfg(feature = "crypto")]
pub mod crypto;
#[cfg(feature = "http")]
pub mod http;
#[cfg(feature = "ssrf")]
pub mod ssrf;
#[cfg(feature = "ssrf")]
pub mod wati;

/// Load the optional development file before starting any runtime threads.
pub fn load_environment() -> Result<()> {
    match dotenvy::dotenv() {
        Ok(_) => Ok(()),
        Err(error) if error.not_found() => Ok(()),
        // dotenv parse errors may contain an entire line, including a secret.
        Err(_) => bail!("could not read .env, check its syntax and permissions"),
    }
}

pub fn env_or_default(key: &str, fallback: &str) -> Result<String> {
    match env::var(key) {
        Ok(value) => Ok(value),
        Err(env::VarError::NotPresent) => Ok(fallback.to_owned()),
        Err(env::VarError::NotUnicode(_)) => bail!("{key} must be valid UTF-8"),
    }
}

#[derive(Clone, Debug)]
pub struct RuntimeConfig {
    pub address: SocketAddr,
    pub environment: String,
}

impl RuntimeConfig {
    pub fn from_env(host_key: &str, port_key: &str, default_port: u16) -> Result<Self> {
        let host = env_or_default(host_key, "0.0.0.0")?;
        let port = env_or_default(port_key, &default_port.to_string())?;
        let environment = env_or_default("APIMAN_ENV", "development")?;
        let ip = match host.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            Some(v6) => v6.parse().map(IpAddr::V6),
            None => host.parse::<IpAddr>(),
        }
        .map_err(|_| anyhow!("{host_key} must be an IP address"))?;
        let port = port
            .parse::<u16>()
            .ok()
            .filter(|&p| p != 0)
            .ok_or_else(|| anyhow!("{port_key} must be between 1 and 65535"))?;
        ensure!(
            !environment.is_empty()
                && environment.len() <= 64
                && environment
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b)),
            "APIMAN_ENV must be a short environment name"
        );
        Ok(Self {
            address: SocketAddr::new(ip, port),
            environment,
        })
    }
}

/// Only application events have a reviewed set of fields. Driver and protocol
/// traces can include connection details and raw request data, even on errors.
pub fn run(service: &'static str, start: impl FnOnce() -> Result<()>) -> std::process::ExitCode {
    let environment = load_environment();
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    tracing_subscriber::registry()
        .with(filter)
        .with(
            tracing_subscriber::fmt::layer()
                .json()
                .flatten_event(true)
                .with_span_list(false)
                .with_filter(filter_fn(|meta| meta.target().starts_with("apiman_"))),
        )
        .init();

    match environment.and_then(|_| start()) {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(error) => {
            // Service entry points return sanitized errors, never driver errors.
            tracing::error!(service, error = %error, "service stopped");
            std::process::ExitCode::FAILURE
        }
    }
}
