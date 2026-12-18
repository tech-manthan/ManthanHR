use crate::audit;
use crate::auth::{CurrentUser, Role};
use crate::error::{ApiError, ApiResult};
use crate::state::AppState;
use axum::extract::{Path, State};
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::HashMap;

/// Every flag with its value for this company, where that value comes
/// from, and whether an admin here may change it.
pub async fn list(State(st): State<AppState>, me: CurrentUser) -> ApiResult<Json<Vec<Value>>> {
    me.require(Role::Admin)?;
    let resolved = crate::flags::resolve(&st.pool, &st.flags, me.org_id, &me.plan, None).await?;
    let own: Vec<(String, Value)> = sqlx::query_as("SELECT key, value FROM flag_values WHERE scope='org' AND scope_id=$1")
        .bind(me.org_id.to_string())
        .fetch_all(&st.pool)
        .await?;
    let own: HashMap<String, Value> = own.into_iter().collect();
    Ok(Json(st.flags.defs.iter().map(|(k, d)| json!({
        "key": k,
        "kind": d.kind,
        "description": d.description,
        "default": d.default,
        "value": resolved.values.get(k),
        "source": resolved.sources.get(k),
        "company_value": own.get(k),
        "editable": d.admin_editable,
    })).collect()))
}

#[derive(Deserialize)]
pub struct SetFlag {
    pub value: Value,
}

pub async fn set(State(st): State<AppState>, me: CurrentUser, Path(key): Path<String>, Json(b): Json<SetFlag>) -> ApiResult<Json<Value>> {
    me.require(Role::Admin)?;
    let def = st.flags.defs.get(&key).ok_or_else(|| ApiError::not_found("Setting"))?;
    if !def.admin_editable {
        return Err(ApiError::forbidden("This setting comes with your plan and can't be changed here."));
    }
    st.flags.check_value(&key, &b.value).map_err(|e| ApiError::bad_request(e.to_string()))?;
    if key == "integrations.webhook_url" {
        let u = b.value.as_str().unwrap_or("");
        if !u.is_empty() {
            let (host, port) = crate::net::url_host(u).map_err(|e| ApiError::bad_request(format!("Webhook address: {e}.")))?;
            crate::net::check_host(&host, port, st.settings.allow_private_network)
                .await
                .map_err(|e| ApiError::bad_request(format!("Webhook address: {e}.")))?;
        }
    }
    if key == "pipeline.stages" {
        let stages: Vec<&str> = b.value.as_array().map(|a| a.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
        if stages.len() < 2 || stages.len() > 15 || stages.iter().any(|s| s.trim().is_empty() || s.len() > 40) || stages[0] != "New" {
            return Err(ApiError::bad_request("Stages need 2 to 15 names, starting with New."));
        }
    }
    let mut tx = st.pool.begin().await?;
    let old: Option<(Value,)> = sqlx::query_as("SELECT value FROM flag_values WHERE scope='org' AND scope_id=$1 AND key=$2")
        .bind(me.org_id.to_string()).bind(&key).fetch_optional(&mut *tx).await?;
    sqlx::query(
        "INSERT INTO flag_values (scope, scope_id, key, value, updated_by) VALUES ('org', $1, $2, $3, $4)
         ON CONFLICT (scope, scope_id, key) DO UPDATE SET value = EXCLUDED.value, updated_by = EXCLUDED.updated_by, updated_at = now()",
    )
    .bind(me.org_id.to_string()).bind(&key).bind(&b.value).bind(me.id)
    .execute(&mut *tx).await?;
    audit::log(&mut *tx, me.org_id, Some(me.id), "flag.set", "flag", Some(key.clone()), json!({ "from": old.map(|o| o.0), "to": b.value })).await?;
    tx.commit().await?;
    Ok(Json(json!({ "key": key, "value": b.value })))
}

pub async fn clear(State(st): State<AppState>, me: CurrentUser, Path(key): Path<String>) -> ApiResult<Json<Value>> {
    me.require(Role::Admin)?;
    if !st.flags.defs.get(&key).map(|d| d.admin_editable).unwrap_or(false) {
        return Err(ApiError::forbidden("This setting can't be changed here."));
    }
    sqlx::query("DELETE FROM flag_values WHERE scope='org' AND scope_id=$1 AND key=$2").bind(me.org_id.to_string()).bind(&key).execute(&st.pool).await?;
    audit::log(&st.pool, me.org_id, Some(me.id), "flag.cleared", "flag", Some(key.clone()), json!({})).await?;
    Ok(Json(json!({ "key": key, "cleared": true })))
}
