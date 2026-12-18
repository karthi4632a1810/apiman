use apiman_shared::http::RequestIds;
use serde_json::Value;
use sqlx::{PgPool, Postgres, Transaction};
use uuid::Uuid;

pub struct AuditEntry {
    pub organization_id: Option<Uuid>,
    pub actor_user_id: Option<Uuid>,
    pub action: &'static str,
    pub resource_type: &'static str,
    pub resource_id: Option<String>,
    pub request_id: String,
    pub correlation_id: String,
    pub metadata: Value,
    pub category: Option<String>,
    pub menu: Option<String>,
    pub service_slug: Option<String>,
    pub application_id: Option<Uuid>,
    pub application_name: Option<String>,
    pub tab_state: Option<String>,
    pub duration_seconds: Option<i64>,
}

#[derive(Default)]
pub struct AuditDimensions<'a> {
    pub category: Option<&'a str>,
    pub menu: Option<&'a str>,
    pub service_slug: Option<&'a str>,
    pub application_id: Option<Uuid>,
    pub application_name: Option<&'a str>,
    pub tab_state: Option<&'a str>,
    pub duration_seconds: Option<i64>,
}

impl AuditEntry {
    pub fn with_ids(
        ids: RequestIds,
        organization_id: Option<Uuid>,
        actor_user_id: Option<Uuid>,
        action: &'static str,
        resource_type: &'static str,
        resource_id: Option<String>,
        metadata: Value,
    ) -> Self {
        Self {
            organization_id,
            actor_user_id,
            action,
            resource_type,
            resource_id,
            request_id: ids.request_id.to_string(),
            correlation_id: ids.correlation_id.to_string(),
            metadata,
            category: None,
            menu: None,
            service_slug: None,
            application_id: None,
            application_name: None,
            tab_state: None,
            duration_seconds: None,
        }
    }

    pub fn with_dimensions(mut self, dims: AuditDimensions<'_>) -> Self {
        self.category = dims.category.map(str::to_owned);
        self.menu = dims.menu.map(str::to_owned);
        self.service_slug = dims.service_slug.map(str::to_owned);
        self.application_id = dims.application_id;
        self.application_name = dims.application_name.map(str::to_owned);
        self.tab_state = dims.tab_state.map(str::to_owned);
        self.duration_seconds = dims.duration_seconds;
        self
    }
}

pub async fn write_audit_tx(
    tx: &mut Transaction<'_, Postgres>,
    entry: &AuditEntry,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO audit_logs
            (organization_id, actor_user_id, action, resource_type, resource_id, request_id, correlation_id, metadata,
             category, menu, service_slug, application_id, application_name, tab_state, duration_seconds)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15)",
    )
    .bind(entry.organization_id)
    .bind(entry.actor_user_id)
    .bind(entry.action)
    .bind(entry.resource_type)
    .bind(entry.resource_id.as_deref())
    .bind(&entry.request_id)
    .bind(&entry.correlation_id)
    .bind(&entry.metadata)
    .bind(entry.category.as_deref())
    .bind(entry.menu.as_deref())
    .bind(entry.service_slug.as_deref())
    .bind(entry.application_id)
    .bind(entry.application_name.as_deref())
    .bind(entry.tab_state.as_deref())
    .bind(entry.duration_seconds)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

pub async fn write_audit_pool(pool: &PgPool, entry: &AuditEntry) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO audit_logs
            (organization_id, actor_user_id, action, resource_type, resource_id, request_id, correlation_id, metadata,
             category, menu, service_slug, application_id, application_name, tab_state, duration_seconds)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15)",
    )
    .bind(entry.organization_id)
    .bind(entry.actor_user_id)
    .bind(entry.action)
    .bind(entry.resource_type)
    .bind(entry.resource_id.as_deref())
    .bind(&entry.request_id)
    .bind(&entry.correlation_id)
    .bind(&entry.metadata)
    .bind(entry.category.as_deref())
    .bind(entry.menu.as_deref())
    .bind(entry.service_slug.as_deref())
    .bind(entry.application_id)
    .bind(entry.application_name.as_deref())
    .bind(entry.tab_state.as_deref())
    .bind(entry.duration_seconds)
    .execute(pool)
    .await?;
    Ok(())
}
