//! Links to HR systems (flag `integrations.hris`): Keka, Zoho People,
//! Darwinbox, or a webhook adapter.
//!
//! When someone is moved to Hired, the server sends their details (and
//! the accepted offer's joining date and pay, if there is one) to the HR
//! system so their employee record starts there. "Sync" brings the
//! system's departments and managers back, for the job form. Each of
//! these systems needs the company's own API access; ManthanHR speaks one
//! JSON format and a small adapter (an n8n workflow is enough) turns it
//! into the system's own API.

use crate::auth::{CurrentUser, Role};
use crate::error::{ApiError, ApiResult};
use crate::state::AppState;
use crate::{audit, crypto, worker};
use anyhow::{anyhow, Context as _};
use axum::extract::State;
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

pub async fn get(State(st): State<AppState>, me: CurrentUser) -> ApiResult<Json<Value>> {
    me.require(Role::Admin)?;
    let c: Option<(String, String, Option<chrono::DateTime<chrono::Utc>>)> = sqlx::query_as("SELECT provider, endpoint, last_sync_at FROM hris_connections WHERE org_id=$1")
        .bind(me.org_id).fetch_optional(&st.pool).await?;
    let pushes: Vec<(String, i64)> = sqlx::query_as("SELECT status, count(*) FROM hris_pushes WHERE org_id=$1 GROUP BY status").bind(me.org_id).fetch_all(&st.pool).await?;
    Ok(Json(json!({ "feature_on": me.flags.on("integrations.hris"), "connected": c.is_some(), "provider": c.as_ref().map(|c| c.0.clone()),
        "endpoint": c.as_ref().map(|c| c.1.clone()), "last_sync_at": c.and_then(|c| c.2),
        "sent": pushes.iter().map(|p| json!({ "status": p.0, "count": p.1 })).collect::<Vec<_>>() })))
}

#[derive(Deserialize)]
pub struct ConnIn {
    pub provider: String,
    pub endpoint: String,
    pub api_key: Option<String>,
}

pub async fn put(State(st): State<AppState>, me: CurrentUser, Json(b): Json<ConnIn>) -> ApiResult<Json<Value>> {
    me.require(Role::Admin)?;
    me.require_flag("integrations.hris")?;
    if !["keka", "zoho_people", "darwinbox", "webhook"].contains(&b.provider.as_str()) { return Err(ApiError::bad_request("Pick Keka, Zoho People, Darwinbox or a webhook.")); }
    let endpoint = b.endpoint.trim().to_string();
    let u = url::Url::parse(&endpoint).map_err(|_| ApiError::bad_request("That isn't a web address."))?;
    if u.scheme() != "https" && !(st.settings.allow_private_network && u.scheme() == "http") { return Err(ApiError::bad_request("The address must start with https://.")); }
    let (host, port) = crate::net::url_host(&endpoint).map_err(|e| ApiError::bad_request(format!("Address: {e}.")))?;
    crate::net::check_host(&host, port, st.settings.allow_private_network).await.map_err(|e| ApiError::bad_request(format!("Address: {e}.")))?;
    let key = match b.api_key.as_deref().map(str::trim).filter(|k| !k.is_empty()) { Some(k) => Some(crypto::encrypt(&st.secret_key, k)?), None => None };
    sqlx::query("INSERT INTO hris_connections (org_id, provider, endpoint, api_key) VALUES ($1,$2,$3,$4)
                 ON CONFLICT (org_id) DO UPDATE SET provider=EXCLUDED.provider, endpoint=EXCLUDED.endpoint, api_key=COALESCE(EXCLUDED.api_key, hris_connections.api_key)")
        .bind(me.org_id).bind(&b.provider).bind(&endpoint).bind(key).execute(&st.pool).await?;
    audit::log(&st.pool, me.org_id, Some(me.id), "hris.connected", "hris", None, json!({ "provider": b.provider })).await?;
    Ok(Json(json!({ "ok": true })))
}

pub async fn delete(State(st): State<AppState>, me: CurrentUser) -> ApiResult<Json<Value>> {
    me.require(Role::Admin)?;
    sqlx::query("DELETE FROM hris_connections WHERE org_id=$1").bind(me.org_id).execute(&st.pool).await?;
    Ok(Json(json!({ "ok": true })))
}

async fn call(st: &AppState, org: Uuid, body: &Value) -> anyhow::Result<Value> {
    let c: Option<(String, Option<String>, String)> = sqlx::query_as("SELECT endpoint, api_key, provider FROM hris_connections WHERE org_id=$1").bind(org).fetch_optional(&st.pool).await?;
    let (endpoint, key, provider) = c.ok_or_else(|| anyhow!("no HR system is connected"))?;
    let mut body = body.clone();
    body["provider"] = json!(provider);
    let mut req = st.http.post(&endpoint).timeout(std::time::Duration::from_secs(30)).json(&body);
    if let Some(k) = key { req = req.bearer_auth(crypto::decrypt(&st.secret_key, &k)?); }
    let r = req.send().await.context("could not reach the HR system")?;
    let code = r.status();
    let text = r.text().await.unwrap_or_default();
    if !code.is_success() { return Err(anyhow!("the HR system answered {code}: {}", text.chars().take(200).collect::<String>())); }
    Ok(serde_json::from_str(&text).unwrap_or(json!({})))
}

/// Bring departments and managers back from the HR system.
pub async fn sync(State(st): State<AppState>, me: CurrentUser) -> ApiResult<Json<Value>> {
    me.require(Role::Admin)?;
    me.require_flag("integrations.hris")?;
    st.limits.hit(&format!("hris-sync:{}", me.org_id), 20, std::time::Duration::from_secs(3600))?;
    let v = call(&st, me.org_id, &json!({ "action": "list_directory" })).await
        .map_err(|e| ApiError::new(axum::http::StatusCode::BAD_GATEWAY, "hris_failed", e.to_string()))?;
    let mut tx = st.pool.begin().await?;
    sqlx::query("DELETE FROM org_directory WHERE org_id=$1").bind(me.org_id).execute(&mut *tx).await?;
    let mut n = 0;
    for (kind, list) in [("department", &v["departments"]), ("manager", &v["managers"])] {
        for item in list.as_array().into_iter().flatten().take(2000) {
            let name: String = item["name"].as_str().or(item.as_str()).unwrap_or("").trim().chars().take(200).collect();
            if name.is_empty() { continue; }
            let email = item["email"].as_str().map(|e| e.trim().to_lowercase()).filter(|e| crate::routes::auth::valid_email(e));
            sqlx::query("INSERT INTO org_directory (id, org_id, kind, name, email) VALUES ($1,$2,$3,$4,$5) ON CONFLICT DO NOTHING")
                .bind(Uuid::new_v4()).bind(me.org_id).bind(kind).bind(&name).bind(email).execute(&mut *tx).await?;
            n += 1;
        }
    }
    sqlx::query("UPDATE hris_connections SET last_sync_at=now() WHERE org_id=$1").bind(me.org_id).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(Json(json!({ "ok": true, "items": n })))
}

pub async fn directory(State(st): State<AppState>, me: CurrentUser) -> ApiResult<Json<Value>> {
    me.require(Role::Recruiter)?;
    let rows: Vec<(String, String, Option<String>)> = sqlx::query_as("SELECT kind, name, email FROM org_directory WHERE org_id=$1 ORDER BY kind, name").bind(me.org_id).fetch_all(&st.pool).await?;
    Ok(Json(json!({
        "departments": rows.iter().filter(|r| r.0 == "department").map(|r| r.1.clone()).collect::<Vec<_>>(),
        "managers": rows.iter().filter(|r| r.0 == "manager").map(|r| json!({ "name": r.1, "email": r.2 })).collect::<Vec<_>>(),
    })))
}

/// After a move to Hired: queue the hand-over.
pub async fn on_stage(st: &AppState, me: &CurrentUser, app: Uuid, to: &str) -> ApiResult<()> {
    if !to.eq_ignore_ascii_case("hired") || !me.flags.on("integrations.hris") { return Ok(()); }
    let c: Option<(String,)> = sqlx::query_as("SELECT provider FROM hris_connections WHERE org_id=$1").bind(me.org_id).fetch_optional(&st.pool).await?;
    if c.is_none() { return Ok(()); }
    sqlx::query("INSERT INTO hris_pushes (application_id, org_id) VALUES ($1,$2) ON CONFLICT (application_id) DO UPDATE SET status='queued', error=NULL, updated_at=now()")
        .bind(app).bind(me.org_id).execute(&st.pool).await?;
    worker::enqueue(st, Some(me.org_id), "hris_push", json!({ "application_id": app })).await?;
    Ok(())
}

/// The background job: send one hired person to the HR system.
pub async fn push(st: &AppState, app: Uuid) -> anyhow::Result<()> {
    let r: Option<(Uuid, String, Option<String>, Option<String>, Option<String>, String, Option<String>, Option<String>, String)> = sqlx::query_as(
        "SELECT a.org_id, c.name, c.email, c.phone, c.location, j.title, j.department, j.hiring_manager, a.stage
         FROM applications a JOIN candidates c ON c.id=a.candidate_id JOIN jobs j ON j.id=a.job_id WHERE a.id=$1")
        .bind(app).fetch_optional(&st.pool).await?;
    let Some((org, name, email, phone, location, title, dept, manager, stage)) = r else { return Ok(()) };
    if !stage.eq_ignore_ascii_case("hired") { return Ok(()); }
    let offer: Option<(Value,)> = sqlx::query_as("SELECT fields FROM offers WHERE application_id=$1 AND status IN ('accepted','signed') ORDER BY updated_at DESC LIMIT 1")
        .bind(app).fetch_optional(&st.pool).await?;
    let f = offer.map(|o| o.0).unwrap_or(json!({}));
    let body = json!({
        "action": "create_employee", "reference": app,
        "person": { "name": name, "email": email, "phone": phone, "location": location },
        "job": { "title": title, "department": dept, "manager": manager },
        "offer": { "joining_date": f["joining_date"], "ctc": f["ctc"], "designation": f["designation"] },
    });
    match call(st, org, &body).await {
        Ok(v) => {
            let ext = v["id"].as_str().or(v["employee_id"].as_str()).map(|s| s.chars().take(200).collect::<String>());
            sqlx::query("UPDATE hris_pushes SET status='sent', external_id=$2, error=NULL, updated_at=now() WHERE application_id=$1").bind(app).bind(ext).execute(&st.pool).await?;
            audit::log(&st.pool, org, None, "hris.sent", "application", Some(app.to_string()), json!({})).await?;
            Ok(())
        }
        Err(e) => {
            sqlx::query("UPDATE hris_pushes SET status='failed', error=$2, updated_at=now() WHERE application_id=$1").bind(app).bind(e.to_string()).execute(&st.pool).await?;
            Err(e)
        }
    }
}
