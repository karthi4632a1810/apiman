use anyhow::{Context, Result};

#[derive(Clone, Debug)]
pub struct RuntimeConfig {
    pub host: String,
    pub port: u16,
    pub environment: String,
}

impl RuntimeConfig {
    pub fn from_env(host_key: &str, port_key: &str) -> Result<Self> {
        let _ = dotenvy::dotenv();
        let host = std::env::var(host_key).unwrap_or_else(|_| "0.0.0.0".to_owned());
        let port = std::env::var(port_key)
            .unwrap_or_else(|_| "8080".to_owned())
            .parse::<u16>()
            .with_context(|| format!("{port_key} must be a valid TCP port"))?;
        let environment = std::env::var("APIMAN_ENV").unwrap_or_else(|_| "development".to_owned());

        Ok(Self {
            host,
            port,
            environment,
        })
    }

    pub fn socket_addr(&self) -> String {
        format!("{}:{}", self.host, self.port)
    }
}

pub fn init_tracing() {
    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info"));
    tracing_subscriber::fmt().with_env_filter(filter).init();
}
