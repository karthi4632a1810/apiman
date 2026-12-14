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
        }
    }
}

pub async fn write_audit_tx(
    tx: &mut Transaction<'_, Postgres>,
    entry: &AuditEntry,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO audit_logs
            (organization_id, actor_user_id, action, resource_type, resource_id, request_id, correlation_id, metadata)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
    )
    .bind(entry.organization_id)
    .bind(entry.actor_user_id)
    .bind(entry.action)
    .bind(entry.resource_type)
    .bind(entry.resource_id.as_deref())
    .bind(&entry.request_id)
    .bind(&entry.correlation_id)
    .bind(&entry.metadata)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

pub async fn write_audit_pool(pool: &PgPool, entry: &AuditEntry) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO audit_logs
            (organization_id, actor_user_id, action, resource_type, resource_id, request_id, correlation_id, metadata)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
    )
    .bind(entry.organization_id)
    .bind(entry.actor_user_id)
    .bind(entry.action)
    .bind(entry.resource_type)
    .bind(entry.resource_id.as_deref())
    .bind(&entry.request_id)
    .bind(&entry.correlation_id)
    .bind(&entry.metadata)
    .execute(pool)
    .await?;
    Ok(())
}
