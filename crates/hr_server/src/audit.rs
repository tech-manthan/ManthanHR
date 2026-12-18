use serde_json::Value;
use sqlx::PgExecutor;
use uuid::Uuid;

/// Write one line to the company's change history.
pub async fn log<'e>(
    db: impl PgExecutor<'e>,
    org_id: Uuid,
    user_id: Option<Uuid>,
    action: &str,
    entity: &str,
    entity_id: Option<String>,
    detail: Value,
) -> Result<(), sqlx::Error> {
    sqlx::query("INSERT INTO audit_log (id, org_id, user_id, action, entity, entity_id, detail) VALUES ($1,$2,$3,$4,$5,$6,$7)")
        .bind(Uuid::new_v4())
        .bind(org_id)
        .bind(user_id)
        .bind(action)
        .bind(entity)
        .bind(entity_id)
        .bind(detail)
        .execute(db)
        .await?;
    Ok(())
}
