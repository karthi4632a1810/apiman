use anyhow::{Result, anyhow, ensure};
use sqlx::{
    ConnectOptions, PgPool,
    migrate::{MigrateError, Migrator},
    postgres::{PgConnectOptions, PgPoolOptions, PgSslMode},
};
use std::{env, sync::Arc, time::Duration};
use tokio::{sync::Semaphore, time::timeout};
use url::Url;

static MIGRATIONS: Migrator = sqlx::migrate!("../../database/migrations");
const READY_TIMEOUT: Duration = Duration::from_secs(2);

// PgConnectOptions contains credentials. Never derive Debug or serialize this type.
pub struct DatabaseConfig {
    options: PgConnectOptions,
    max_connections: u32,
}

impl DatabaseConfig {
    pub fn from_env(environment: &str) -> Result<Self> {
        let url = env::var("DATABASE_URL").map_err(|_| anyhow!("DATABASE_URL is required"))?;
        let limit = apiman_shared::env_or_default("MANAGEMENT_DB_MAX_CONNECTIONS", "10")?;
        Self::parse(&url, &limit, environment)
    }

    fn parse(raw: &str, limit: &str, environment: &str) -> Result<Self> {
        let max_connections = limit
            .parse::<u32>()
            .ok()
            .filter(|n| (1..=100).contains(n))
            .ok_or_else(|| anyhow!("MANAGEMENT_DB_MAX_CONNECTIONS must be between 1 and 100"))?;
        let invalid =
            || anyhow!("DATABASE_URL must be a PostgreSQL URL with user, host and database");
        let url = Url::parse(raw).map_err(|_| invalid())?;
        ensure!(
            matches!(url.scheme(), "postgres" | "postgresql")
                && !raw.chars().any(|c| c.is_control() || c.is_whitespace())
                && url.host_str().is_some()
                && !url.username().is_empty()
                && url.port() != Some(0)
                && url
                    .path()
                    .strip_prefix('/')
                    .is_some_and(|db| !db.is_empty() && !db.contains('/'))
                && url.fragment().is_none(),
            invalid()
        );
        // SQLx logs the values of unknown parameters. Reject them before parsing.
        for (key, value) in url.query_pairs() {
            ensure!(
                matches!(
                    key.as_ref(),
                    "sslmode" | "sslrootcert" | "sslkey" | "sslcert"
                ) && !value.is_empty(),
                "unsupported or empty DATABASE_URL option"
            );
        }
        let options = PgConnectOptions::from_url(&url)
            .map_err(|_| invalid())?
            .application_name("apiman-management-api")
            .options([("search_path", "public")])
            .disable_statement_logging();
        ensure!(
            options.get_socket().is_none() && options.get_port() != 0,
            invalid()
        );
        if environment.eq_ignore_ascii_case("production")
            || environment.eq_ignore_ascii_case("prod")
        {
            ensure!(
                matches!(options.get_ssl_mode(), PgSslMode::VerifyFull),
                "production DATABASE_URL requires sslmode=verify-full"
            );
        }
        Ok(Self {
            options,
            max_connections,
        })
    }
}

#[derive(Clone)]
pub struct Database {
    pool: PgPool,
    probes: Arc<Semaphore>,
}

impl Database {
    pub async fn start(config: DatabaseConfig) -> Result<Self> {
        let pool = PgPoolOptions::new()
            .max_connections(config.max_connections)
            .acquire_timeout(Duration::from_secs(5))
            .connect_with(config.options)
            .await
            .map_err(
                |error| match error.as_database_error().and_then(|e| e.code()).as_deref() {
                    Some("28P01" | "28000") => anyhow!("PostgreSQL authentication failed"),
                    Some("3D000") => anyhow!("PostgreSQL database does not exist"),
                    _ => anyhow!(
                        "PostgreSQL connection failed, check endpoint, TLS and availability"
                    ),
                },
            )?;

        // Keep the SQLx advisory lock and each migration's transaction enabled.
        timeout(Duration::from_secs(60), MIGRATIONS.run(&pool))
            .await
            .map_err(|_| anyhow!("PostgreSQL migration timed out"))?
            .map_err(migration_error)?;
        tracing::info!(service = "management-api", "PostgreSQL migrations verified");
        Ok(Self::new(pool))
    }

    fn new(pool: PgPool) -> Self {
        Self {
            pool,
            probes: Arc::new(Semaphore::new(2)),
        }
    }

    pub async fn ready(&self) -> bool {
        // Public probes must not queue unlimited work behind a stalled database.
        let Ok(_permit) = self.probes.try_acquire() else {
            return false;
        };
        let Some(latest) = MIGRATIONS
            .iter()
            .rfind(|m| !m.migration_type.is_down_migration())
        else {
            return false;
        };
        let probe = sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS (SELECT 1 FROM public._sqlx_migrations
             WHERE version = $1 AND success AND checksum = $2)",
        )
        .bind(latest.version)
        .bind(latest.checksum.as_ref())
        .fetch_one(&self.pool);
        matches!(timeout(READY_TIMEOUT, probe).await, Ok(Ok(true)))
    }

    pub fn pool(&self) -> &PgPool {
        &self.pool
    }

    pub async fn close(&self) -> Result<()> {
        timeout(Duration::from_secs(5), self.pool.close())
            .await
            .map_err(|_| anyhow!("PostgreSQL pool shutdown timed out"))
    }

    #[cfg(test)]
    pub async fn closed() -> Self {
        let pool = PgPoolOptions::new().connect_lazy_with(PgConnectOptions::new_without_pgpass());
        pool.close().await;
        Self::new(pool)
    }
}

fn migration_error(error: MigrateError) -> anyhow::Error {
    match error {
        MigrateError::VersionMismatch(version) => anyhow!("migration {version} checksum mismatch"),
        MigrateError::VersionMissing(version) => anyhow!("unknown applied migration {version}"),
        MigrateError::Dirty(version) => anyhow!("incomplete migration {version}"),
        MigrateError::ExecuteMigration(error, version) => {
            if version == 1
                && error.as_database_error().and_then(|e| e.code()).as_deref() == Some("42P07")
            {
                return anyhow!("existing schema lacks SQLx history, see docs/database/schema.md");
            }
            anyhow!(
                "migration {version} failed, check database permissions and schema prerequisites"
            )
        }
        _ => anyhow!("could not verify PostgreSQL migration history"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_postgres_options_without_echoing_input() {
        for raw in [
            "mysql://user:sentinel@host/db",
            "postgres://user:sentinel@host",
            "postgres://user:sentinel@host:0/db",
            "postgres://user:sentinel@host/db?host=localhost",
            "postgres://user@host/db?sslmode=sentinel",
            "postgres://user@host/db?unexpected=sentinel",
            "postgres://user@host/db#sentinel",
        ] {
            let error = DatabaseConfig::parse(raw, "10", "development")
                .err()
                .expect("invalid URL");
            assert!(!format!("{error:?}").contains("sentinel"));
        }
    }

    #[test]
    fn requires_verified_tls_in_production_and_bounds_pool_size() {
        let url = "postgresql://user:fixture@localhost/apiman?sslmode=disable";
        for limit in ["", "0", "101", "-1", "1.5"] {
            assert!(DatabaseConfig::parse(url, limit, "development").is_err());
        }
        assert_eq!(
            DatabaseConfig::parse(url, "1", "development")
                .unwrap()
                .max_connections,
            1
        );
        assert!(DatabaseConfig::parse(url, "10", "Production").is_err());
        assert!(
            DatabaseConfig::parse(&url.replace("disable", "verify-full"), "100", "prod").is_ok()
        );
    }
}
