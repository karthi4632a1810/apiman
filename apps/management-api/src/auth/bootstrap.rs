use super::{
    audit::{AuditEntry, write_audit_tx},
    password::{MAX_PASSWORD_BYTES, hash_password_sync, validate_new_password},
};
use crate::database::{Database, DatabaseConfig};
use anyhow::{Context, Result, anyhow, bail, ensure};
use serde::Deserialize;
use serde_json::json;
use std::io::Read;
use tokio::time::{Duration, timeout};
use uuid::Uuid;
use zeroize::{Zeroize, Zeroizing};

const BOOTSTRAP_ADVISORY_LOCK_KEY: i64 = 4_706_319_544_235_720_705;
const MAX_STDIN_JSON_BYTES: usize = 4096;
const DB_OP_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct JsonBootstrapInput {
    organization_name: String,
    organization_slug: String,
    email: String,
    display_name: String,
    password: String,
}

pub struct BootstrapInput {
    pub organization_name: String,
    pub organization_slug: String,
    pub email: String,
    pub display_name: String,
    pub password: Zeroizing<String>,
}

impl BootstrapInput {
    pub fn validate(mut self) -> Result<Self> {
        self.organization_name = clean_name(&self.organization_name, "organization name")?;
        self.organization_slug = normalize_slug(&self.organization_slug)?;
        self.email = normalize_email(&self.email)?;
        self.display_name = clean_name(&self.display_name, "display name")?;
        validate_new_password(&self.password)?;
        Ok(self)
    }
}

pub fn parse_bootstrap_args<I, S>(args: I) -> Result<BootstrapInput>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let items: Vec<String> = args.into_iter().map(|s| s.as_ref().to_owned()).collect();
    let mut stdin_json = false;
    let mut password_stdin = false;
    let mut organization_name: Option<String> = None;
    let mut organization_slug: Option<String> = None;
    let mut email: Option<String> = None;
    let mut display_name: Option<String> = None;

    let mut idx = 0;
    while idx < items.len() {
        let arg = items[idx].as_str();
        if arg == "--password" || arg == "-p" || arg.starts_with("--password=") {
            bail!(
                "passing passwords in command arguments is forbidden; use --password-stdin or --stdin-json"
            );
        }
        match arg {
            "--stdin-json" => {
                stdin_json = true;
                idx += 1;
            }
            "--password-stdin" => {
                password_stdin = true;
                idx += 1;
            }
            "--organization-name" => {
                organization_name = Some(next_value(&items, &mut idx, "--organization-name")?);
            }
            "--organization-slug" => {
                organization_slug = Some(next_value(&items, &mut idx, "--organization-slug")?);
            }
            "--email" => {
                email = Some(next_value(&items, &mut idx, "--email")?);
            }
            "--display-name" => {
                display_name = Some(next_value(&items, &mut idx, "--display-name")?);
            }
            _ => bail!(
                "unknown bootstrap-admin flag; pass --stdin-json or explicit metadata flags with --password-stdin"
            ),
        }
    }

    if stdin_json {
        ensure!(
            !password_stdin
                && organization_name.is_none()
                && organization_slug.is_none()
                && email.is_none()
                && display_name.is_none(),
            "--stdin-json cannot be combined with other flags"
        );
        let raw = read_bounded_stdin(MAX_STDIN_JSON_BYTES)?;
        let mut parsed: JsonBootstrapInput = serde_json::from_str(&raw)
            .map_err(|_| anyhow!("invalid JSON payload on stdin for bootstrap-admin"))?;
        let password = Zeroizing::new(std::mem::take(&mut parsed.password));
        return BootstrapInput {
            organization_name: parsed.organization_name,
            organization_slug: parsed.organization_slug,
            email: parsed.email,
            display_name: parsed.display_name,
            password,
        }
        .validate();
    }

    ensure!(
        password_stdin,
        "bootstrap-admin requires --password-stdin or --stdin-json"
    );
    let organization_name =
        organization_name.ok_or_else(|| anyhow!("--organization-name is required"))?;
    let organization_slug =
        organization_slug.ok_or_else(|| anyhow!("--organization-slug is required"))?;
    let email = email.ok_or_else(|| anyhow!("--email is required"))?;
    let display_name = display_name.ok_or_else(|| anyhow!("--display-name is required"))?;

    let mut raw_password = read_bounded_stdin(MAX_PASSWORD_BYTES + 2)?;
    while raw_password.ends_with('\n') || raw_password.ends_with('\r') {
        raw_password.pop();
    }
    ensure!(
        !raw_password.contains('\n') && !raw_password.contains('\r'),
        "password input must be a single line"
    );
    let password = Zeroizing::new(raw_password);

    BootstrapInput {
        organization_name,
        organization_slug,
        email,
        display_name,
        password,
    }
    .validate()
}

fn next_value(items: &[String], idx: &mut usize, flag: &str) -> Result<String> {
    let Some(val) = items.get(*idx + 1) else {
        bail!("{flag} requires a value");
    };
    *idx += 2;
    Ok(val.clone())
}

fn read_bounded_stdin(limit: usize) -> Result<String> {
    let mut buf = Vec::with_capacity(256);
    let mut handle = std::io::stdin().take((limit + 1) as u64);
    handle
        .read_to_end(&mut buf)
        .context("failed to read stdin")?;
    if buf.len() > limit {
        buf.zeroize();
        bail!("stdin input exceeds maximum allowed size");
    }
    let text = String::from_utf8(buf).map_err(|err| {
        err.into_bytes().zeroize();
        anyhow!("stdin input must be valid UTF-8")
    })?;
    Ok(text)
}

pub fn clean_name(raw: &str, field: &str) -> Result<String> {
    let trimmed = raw.trim();
    let chars = trimmed.chars().count();
    ensure!(
        (1..=120).contains(&chars) && !trimmed.chars().any(char::is_control),
        "{field} must be 1 to 120 characters without control characters"
    );
    Ok(trimmed.to_owned())
}

pub fn normalize_slug(raw: &str) -> Result<String> {
    let slug = raw.trim().to_ascii_lowercase();
    let valid = (2..=64).contains(&slug.len())
        && slug
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && !slug.starts_with('-')
        && !slug.ends_with('-')
        && !slug.contains("--");
    ensure!(
        valid,
        "organization slug must be 2 to 64 lowercase alphanumeric or single-hyphen characters"
    );
    Ok(slug)
}

pub fn normalize_email(raw: &str) -> Result<String> {
    let email = raw.trim().to_ascii_lowercase();
    ensure!(
        (3..=254).contains(&email.len())
            && !email.chars().any(|c| c.is_control() || c.is_whitespace()),
        "email address is invalid"
    );
    let Some((local, domain)) = email.split_once('@') else {
        bail!("email address is invalid");
    };
    ensure!(
        !local.is_empty()
            && !domain.is_empty()
            && !domain.contains('@')
            && domain.contains('.')
            && !domain.starts_with('.')
            && !domain.ends_with('.'),
        "email address is invalid"
    );
    Ok(email)
}

pub struct BootstrapOutcome {
    pub organization_id: Uuid,
    pub user_id: Uuid,
    pub operation_id: Uuid,
}

#[tokio::main]
pub async fn run_cli(environment: String, args: impl Iterator<Item = String>) -> Result<()> {
    let config = DatabaseConfig::from_env(&environment)?;
    let input = parse_bootstrap_args(args)?;
    let db = Database::start(config).await?;
    let outcome = execute_bootstrap(&db, input).await;
    let _ = db.close().await;
    let outcome = outcome?;
    tracing::info!(
        service = "management-api",
        operation_id = %outcome.operation_id,
        organization_id = %outcome.organization_id,
        user_id = %outcome.user_id,
        "initial administrator bootstrapped"
    );
    Ok(())
}

pub async fn execute_bootstrap(db: &Database, input: BootstrapInput) -> Result<BootstrapOutcome> {
    let input = input.validate()?;
    let password = input.password;
    let password_hash = tokio::task::spawn_blocking(move || hash_password_sync(password))
        .await
        .map_err(|_| anyhow!("password hashing task failed"))??;

    let operation_id = Uuid::new_v4();
    let mut tx = timeout(DB_OP_TIMEOUT, db.pool().begin())
        .await
        .map_err(|_| anyhow!("database transaction start timed out"))?
        .map_err(|_| anyhow!("failed to start bootstrap transaction"))?;

    timeout(
        DB_OP_TIMEOUT,
        sqlx::query("SELECT pg_advisory_xact_lock($1)")
            .bind(BOOTSTRAP_ADVISORY_LOCK_KEY)
            .execute(&mut *tx),
    )
    .await
    .map_err(|_| anyhow!("bootstrap lock timed out"))?
    .map_err(|_| anyhow!("failed to acquire bootstrap lock"))?;

    let already_initialized: bool = timeout(
        DB_OP_TIMEOUT,
        sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM system_bootstrap) OR EXISTS (SELECT 1 FROM users)",
        )
        .fetch_one(&mut *tx),
    )
    .await
    .map_err(|_| anyhow!("bootstrap state check timed out"))?
    .map_err(|_| anyhow!("failed to verify bootstrap state"))?;

    ensure!(
        !already_initialized,
        "APIMAN is already initialized; bootstrap cannot run again"
    );

    let organization_id: Uuid = timeout(
        DB_OP_TIMEOUT,
        sqlx::query_scalar(
            "INSERT INTO organizations (name, slug, status)
             VALUES ($1, $2, 'active')
             RETURNING id",
        )
        .bind(&input.organization_name)
        .bind(&input.organization_slug)
        .fetch_one(&mut *tx),
    )
    .await
    .map_err(|_| anyhow!("organization creation timed out"))?
    .map_err(|error| {
        if error.as_database_error().and_then(|e| e.code()).as_deref() == Some("23505") {
            anyhow!("organization slug already exists")
        } else {
            anyhow!("failed to create initial organization")
        }
    })?;

    let user_id: Uuid = timeout(
        DB_OP_TIMEOUT,
        sqlx::query_scalar(
            "INSERT INTO users (email, display_name, password_hash, status, platform_role, password_updated_at)
             VALUES ($1, $2, $3, 'active', 'super_admin', now())
             RETURNING id",
        )
        .bind(&input.email)
        .bind(&input.display_name)
        .bind(&password_hash)
        .fetch_one(&mut *tx),
    )
    .await
    .map_err(|_| anyhow!("initial administrator creation timed out"))?
    .map_err(|_| anyhow!("failed to create initial administrator"))?;

    timeout(
        DB_OP_TIMEOUT,
        sqlx::query(
            "INSERT INTO organization_memberships (organization_id, user_id, role, status)
             VALUES ($1, $2, 'owner', 'active')",
        )
        .bind(organization_id)
        .bind(user_id)
        .execute(&mut *tx),
    )
    .await
    .map_err(|_| anyhow!("membership creation timed out"))?
    .map_err(|_| anyhow!("failed to create owner membership"))?;

    timeout(
        DB_OP_TIMEOUT,
        sqlx::query(
            "INSERT INTO system_bootstrap (initial_organization_id, initial_admin_user_id)
             VALUES ($1, $2)",
        )
        .bind(organization_id)
        .bind(user_id)
        .execute(&mut *tx),
    )
    .await
    .map_err(|_| anyhow!("bootstrap marker creation timed out"))?
    .map_err(|_| anyhow!("APIMAN is already initialized; bootstrap cannot run again"))?;

    let audit = AuditEntry {
        organization_id: Some(organization_id),
        actor_user_id: Some(user_id),
        action: "auth.bootstrap",
        resource_type: "system_bootstrap",
        resource_id: Some(user_id.to_string()),
        request_id: operation_id.to_string(),
        correlation_id: operation_id.to_string(),
        metadata: json!({
            "platform_role": "super_admin",
            "organization_role": "owner",
            "organization_slug": input.organization_slug,
        }),
        category: Some("auth".to_owned()),
        menu: None,
        service_slug: None,
        application_id: None,
        application_name: None,
        tab_state: None,
        duration_seconds: None,
    };
    timeout(DB_OP_TIMEOUT, write_audit_tx(&mut tx, &audit))
        .await
        .map_err(|_| anyhow!("bootstrap audit write timed out"))?
        .map_err(|_| anyhow!("failed to write bootstrap audit entry"))?;

    timeout(DB_OP_TIMEOUT, tx.commit())
        .await
        .map_err(|_| anyhow!("bootstrap commit timed out"))?
        .map_err(|_| anyhow!("failed to commit bootstrap transaction"))?;

    Ok(BootstrapOutcome {
        organization_id,
        user_id,
        operation_id,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_cli_password_arguments_and_bad_inputs() {
        let err = parse_bootstrap_args([
            "--organization-name",
            "Org",
            "--organization-slug",
            "org",
            "--email",
            "admin@example.com",
            "--display-name",
            "Admin",
            "--password",
            "super-secret-password",
        ])
        .err()
        .unwrap();
        assert!(err.to_string().contains("forbidden"));

        assert!(normalize_slug("Bad Slug").is_err());
        assert!(normalize_slug("-bad").is_err());
        assert!(normalize_slug("good-org-1").is_ok());

        assert!(normalize_email("invalid").is_err());
        assert!(normalize_email("Admin@Example.COM").unwrap() == "admin@example.com");

        assert!(validate_new_password("short").is_err());
        assert!(validate_new_password("            ").is_err());
        assert!(validate_new_password("correct-horse-battery").is_ok());
    }
}
