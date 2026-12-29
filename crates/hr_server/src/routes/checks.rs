//! Reference and background checks.
//!
//! References (flag `checks.references`): once the candidate has named a
//! referee and agreed, HR makes a private link for the referee and sends it
//! on. The referee agrees to share their answers, then answers the
//! company's questions, or declines.
//!
//! Background checks (flag `checks.background`): with the candidate's
//! written consent recorded, HR asks a verification partner (AuthBridge,
//! SpringVerify, IDfy, or an adapter) for the checks picked. The partner's
//! signed callback sets the result. ManthanHR stores only the partner's
//! status, a short summary and the report link.

use crate::auth::{CurrentUser, Role};
use crate::error::{ApiError, ApiResult};
use crate::state::AppState;
use crate::{audit, crypto};
use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::HeaderMap;
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Map, Value};
use uuid::Uuid;

async fn app_exists(st: &AppState, org: Uuid, app: Uuid) -> ApiResult<(String, Option<String>, Option<String>, String)> {
    sqlx::query_as("SELECT c.name, c.email, c.phone, j.title FROM applications a JOIN candidates c ON c.id=a.candidate_id JOIN jobs j ON j.id=a.job_id WHERE a.id=$1 AND a.org_id=$2")
        .bind(app).bind(org).fetch_optional(&st.pool).await?.ok_or_else(|| ApiError::not_found("Application"))
}

// ---------- References ----------

#[derive(Deserialize)]
pub struct RefIn {
    pub referee_name: String,
    pub referee_email: Option<String>,
    pub relationship: Option<String>,
    /// HR confirms the candidate named this referee and agreed to the check.
    pub candidate_agreed: bool,
}

pub async fn ask_reference(State(st): State<AppState>, me: CurrentUser, Path(app): Path<Uuid>, Json(b): Json<RefIn>) -> ApiResult<Json<Value>> {
    me.require(Role::Recruiter)?;
    me.require_flag("checks.references")?;
    app_exists(&st, me.org_id, app).await?;
    if !b.candidate_agreed { return Err(ApiError::bad_request("Confirm the candidate named this referee and agreed to a reference check.")); }
    let name: String = b.referee_name.trim().chars().take(120).collect();
    if name.is_empty() { return Err(ApiError::bad_request("Add the referee's name.")); }
    let email = b.referee_email.unwrap_or_default().trim().to_lowercase();
    if !email.is_empty() && !crate::routes::auth::valid_email(&email) { return Err(ApiError::bad_request("That email address doesn't look right.")); }
    let questions = me.flags.list("checks.reference_questions");
    let token = format!("hrr_{}", crate::mailoauth::random_text(32));
    let id = Uuid::new_v4();
    sqlx::query("INSERT INTO reference_requests (id, org_id, application_id, referee_name, referee_email, relationship, token_hash, expires_at, questions, created_by)
                 VALUES ($1,$2,$3,$4,$5,$6,$7, now() + interval '14 days', $8, $9)")
        .bind(id).bind(me.org_id).bind(app).bind(&name).bind(&email).bind(b.relationship.unwrap_or_default().chars().take(120).collect::<String>())
        .bind(crate::mailoauth::hash(&token)).bind(json!(questions)).bind(me.id).execute(&st.pool).await?;
    audit::log(&st.pool, me.org_id, Some(me.id), "reference.requested", "application", Some(app.to_string()), json!({ "referee": name })).await?;
    Ok(Json(json!({ "id": id, "link": format!("{}/reference#{token}", st.settings.public_url.trim_end_matches('/')), "expires_in_days": 14 })))
}

pub async fn list(State(st): State<AppState>, me: CurrentUser, Path(app): Path<Uuid>) -> ApiResult<Json<Value>> {
    me.require(Role::Recruiter)?;
    app_exists(&st, me.org_id, app).await?;
    let refs: Vec<(Uuid, String, String, String, String, Value, Value, Option<chrono::DateTime<chrono::Utc>>)> = sqlx::query_as(
        "SELECT id, referee_name, referee_email, relationship, status, questions, answers, answered_at FROM reference_requests WHERE application_id=$1 AND org_id=$2 ORDER BY created_at")
        .bind(app).bind(me.org_id).fetch_all(&st.pool).await?;
    let bgv: Vec<(Uuid, Vec<String>, String, String, Option<String>, chrono::DateTime<chrono::Utc>)> = sqlx::query_as(
        "SELECT id, checks, status, summary, report_url, updated_at FROM background_checks WHERE application_id=$1 AND org_id=$2 ORDER BY created_at DESC")
        .bind(app).bind(me.org_id).fetch_all(&st.pool).await?;
    Ok(Json(json!({
        "references_on": me.flags.on("checks.references"),
        "background_on": me.flags.on("checks.background"),
        "references": refs.iter().map(|r| json!({ "id": r.0, "name": r.1, "email": r.2, "relationship": r.3, "status": r.4, "questions": r.5, "answers": r.6, "answered_at": r.7 })).collect::<Vec<_>>(),
        "background": bgv.iter().map(|b| json!({ "id": b.0, "checks": b.1, "status": b.2, "summary": b.3, "report_url": b.4, "updated_at": b.5 })).collect::<Vec<_>>(),
    })))
}

async fn by_token(st: &AppState, ip: &str, token: &str) -> ApiResult<(Uuid, Uuid, String, Value, String, String, String)> {
    st.limits.hit(&format!("ref:{ip}"), 60, std::time::Duration::from_secs(3600))?;
    if !token.starts_with("hrr_") || token.len() > 200 { return Err(ApiError::not_found("Reference")); }
    sqlx::query_as("SELECT r.id, r.org_id, r.status, r.questions, c.name, j.title, o.name FROM reference_requests r JOIN applications a ON a.id=r.application_id
                    JOIN candidates c ON c.id=a.candidate_id JOIN jobs j ON j.id=a.job_id JOIN orgs o ON o.id=r.org_id
                    WHERE r.token_hash=$1 AND r.expires_at > now()")
        .bind(crate::mailoauth::hash(token)).fetch_optional(&st.pool).await?.ok_or_else(|| ApiError::not_found("Reference"))
}

#[derive(Deserialize)]
pub struct TokenIn {
    pub token: String,
}

pub async fn public_reference(State(st): State<AppState>, ip: crate::limit::ClientIp, Json(b): Json<TokenIn>) -> ApiResult<Json<Value>> {
    let (_, _, status, qs, cand, job, company) = by_token(&st, &ip.0, &b.token).await?;
    Ok(Json(json!({ "candidate": cand, "job": job, "company": company, "status": status, "questions": qs })))
}

#[derive(Deserialize)]
pub struct Answer {
    pub token: String,
    pub decline: Option<bool>,
    /// The referee agrees to share these answers with the company.
    pub agree: Option<bool>,
    #[serde(default)]
    pub answers: Map<String, Value>,
}

pub async fn public_answer(State(st): State<AppState>, ip: crate::limit::ClientIp, Json(b): Json<Answer>) -> ApiResult<Json<Value>> {
    let (id, org, status, qs, ..) = by_token(&st, &ip.0, &b.token).await?;
    if status != "sent" { return Err(ApiError::conflict("This reference has already been answered.")); }
    if b.decline == Some(true) {
        sqlx::query("UPDATE reference_requests SET status='declined', answered_at=now() WHERE id=$1 AND status='sent'").bind(id).execute(&st.pool).await?;
        audit::log(&st.pool, org, None, "reference.declined", "reference", Some(id.to_string()), json!({})).await?;
        return Ok(Json(json!({ "ok": true })));
    }
    if b.agree != Some(true) { return Err(ApiError::bad_request("Tick the box to agree to share your answers with the company.")); }
    let questions: Vec<String> = serde_json::from_value(qs).unwrap_or_default();
    let mut answers = Map::new();
    for (i, q) in questions.iter().enumerate() {
        let a = b.answers.get(&i.to_string()).and_then(|v| v.as_str()).unwrap_or("").trim().chars().take(5000).collect::<String>();
        if !a.is_empty() { answers.insert(i.to_string(), json!({ "question": q, "answer": a })); }
    }
    if answers.is_empty() { return Err(ApiError::bad_request("Answer at least one question.")); }
    sqlx::query("UPDATE reference_requests SET status='answered', answers=$2, answered_at=now() WHERE id=$1 AND status='sent'")
        .bind(id).bind(Value::Object(answers)).execute(&st.pool).await?;
    audit::log(&st.pool, org, None, "reference.answered", "reference", Some(id.to_string()), json!({})).await?;
    Ok(Json(json!({ "ok": true })))
}

// ---------- Background checks ----------

pub const CHECKS: &[&str] = &["identity", "address", "employment", "education", "criminal", "credit", "drug"];

pub async fn get_bgv(State(st): State<AppState>, me: CurrentUser) -> ApiResult<Json<Value>> {
    me.require(Role::Admin)?;
    let c: Option<(String, String)> = sqlx::query_as("SELECT provider, endpoint FROM bgv_connections WHERE org_id=$1").bind(me.org_id).fetch_optional(&st.pool).await?;
    Ok(Json(json!({ "connected": c.is_some(), "provider": c.as_ref().map(|c| c.0.clone()), "endpoint": c.map(|c| c.1),
        "callback_url": format!("{}/api/v1/public/checks/callback", st.settings.public_url.trim_end_matches('/')), "checks": CHECKS })))
}

#[derive(Deserialize)]
pub struct BgvIn {
    pub provider: String,
    pub endpoint: String,
    pub api_key: Option<String>,
}

pub async fn put_bgv(State(st): State<AppState>, me: CurrentUser, Json(b): Json<BgvIn>) -> ApiResult<Json<Value>> {
    me.require(Role::Admin)?;
    me.require_flag("checks.background")?;
    if !["authbridge", "springverify", "idfy", "webhook"].contains(&b.provider.as_str()) { return Err(ApiError::bad_request("Pick AuthBridge, SpringVerify, IDfy or a webhook.")); }
    let endpoint = b.endpoint.trim().to_string();
    let u = url::Url::parse(&endpoint).map_err(|_| ApiError::bad_request("That isn't a web address."))?;
    if u.scheme() != "https" && !(st.settings.allow_private_network && u.scheme() == "http") { return Err(ApiError::bad_request("The address must start with https://.")); }
    let (host, port) = crate::net::url_host(&endpoint).map_err(|e| ApiError::bad_request(format!("Address: {e}.")))?;
    crate::net::check_host(&host, port, st.settings.allow_private_network).await.map_err(|e| ApiError::bad_request(format!("Address: {e}.")))?;
    let key = match b.api_key.as_deref().map(str::trim).filter(|k| !k.is_empty()) { Some(k) => Some(crypto::encrypt(&st.secret_key, k)?), None => None };
    let secret = crate::mailoauth::random_text(32);
    sqlx::query("INSERT INTO bgv_connections (id, org_id, provider, endpoint, api_key, webhook_secret) VALUES ($1,$2,$3,$4,$5,$6)
                 ON CONFLICT (org_id) DO UPDATE SET provider=EXCLUDED.provider, endpoint=EXCLUDED.endpoint, api_key=COALESCE(EXCLUDED.api_key, bgv_connections.api_key), webhook_secret=EXCLUDED.webhook_secret")
        .bind(Uuid::new_v4()).bind(me.org_id).bind(&b.provider).bind(&endpoint).bind(key).bind(crypto::encrypt(&st.secret_key, &secret)?).execute(&st.pool).await?;
    audit::log(&st.pool, me.org_id, Some(me.id), "bgv.connected", "bgv", None, json!({ "provider": b.provider })).await?;
    Ok(Json(json!({ "ok": true, "callback_secret": secret })))
}

#[derive(Deserialize)]
pub struct CheckIn {
    pub checks: Vec<String>,
    /// How the candidate gave written consent, in HR's words.
    pub consent_note: String,
}

pub async fn ask_background(State(st): State<AppState>, me: CurrentUser, Path(app): Path<Uuid>, Json(b): Json<CheckIn>) -> ApiResult<Json<Value>> {
    me.require(Role::Admin)?;
    me.require_flag("checks.background")?;
    let (name, email, phone, job) = app_exists(&st, me.org_id, app).await?;
    let note: String = b.consent_note.trim().chars().take(500).collect();
    if note.len() < 5 { return Err(ApiError::bad_request("Record how the candidate gave written consent to the check.")); }
    let mut checks: Vec<String> = b.checks.iter().map(|c| c.trim().to_lowercase()).filter(|c| CHECKS.contains(&c.as_str())).collect();
    checks.sort();
    checks.dedup();
    if checks.is_empty() { return Err(ApiError::bad_request(format!("Pick one or more checks: {}.", CHECKS.join(", ")))); }
    let conn: Option<(String, String, Option<String>)> = sqlx::query_as("SELECT provider, endpoint, api_key FROM bgv_connections WHERE org_id=$1").bind(me.org_id).fetch_optional(&st.pool).await?;
    let (provider, endpoint, key) = conn.ok_or_else(|| ApiError::bad_request("Connect a verification partner in Settings first."))?;
    st.limits.hit(&format!("bgv:{}", me.org_id), 100, std::time::Duration::from_secs(3600))?;
    let id = Uuid::new_v4();
    let body = json!({ "reference": id, "provider": provider, "checks": checks, "role": job,
        "candidate": { "name": name, "email": email, "phone": phone }, "consent": note,
        "callback_url": format!("{}/api/v1/public/checks/callback", st.settings.public_url.trim_end_matches('/')) });
    let mut req = st.http.post(&endpoint).timeout(std::time::Duration::from_secs(30)).json(&body);
    if let Some(k) = key { req = req.bearer_auth(crypto::decrypt(&st.secret_key, &k)?); }
    let resp = req.send().await.map_err(|_| ApiError::new(axum::http::StatusCode::BAD_GATEWAY, "bgv_failed", "Couldn't reach the verification partner."))?;
    if !resp.status().is_success() {
        return Err(ApiError::new(axum::http::StatusCode::BAD_GATEWAY, "bgv_failed", format!("The verification partner answered {}.", resp.status())));
    }
    let v: Value = resp.json().await.unwrap_or(json!({}));
    let ext = v["id"].as_str().map(|s| s.chars().take(200).collect::<String>());
    sqlx::query("INSERT INTO background_checks (id, org_id, application_id, checks, status, vendor_ref, consent_note, created_by) VALUES ($1,$2,$3,$4,'requested',$5,$6,$7)")
        .bind(id).bind(me.org_id).bind(app).bind(&checks).bind(&ext).bind(&note).bind(me.id).execute(&st.pool).await?;
    audit::log(&st.pool, me.org_id, Some(me.id), "bgv.requested", "application", Some(app.to_string()), json!({ "checks": checks })).await?;
    Ok(Json(json!({ "id": id, "status": "requested" })))
}

/// The partner (or its adapter) reports back:
/// `{"reference": "<check id>", "status": "in_progress" | "clear" | "needs_review" | "failed", "summary": "...", "report_url": "https://..."}`
/// with `X-Signature: sha256=<hmac of the body with the callback secret>`.
pub async fn callback(State(st): State<AppState>, headers: HeaderMap, body: Bytes) -> ApiResult<Json<Value>> {
    let sig = headers.get("x-signature").and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
    let v: Value = serde_json::from_slice(&body).map_err(|_| ApiError::bad_request("Not JSON."))?;
    let id: Uuid = v["reference"].as_str().and_then(|s| s.parse().ok()).ok_or_else(|| ApiError::bad_request("No reference."))?;
    let row: Option<(Uuid, String)> = sqlx::query_as("SELECT b.org_id, c.webhook_secret FROM background_checks b JOIN bgv_connections c ON c.org_id=b.org_id WHERE b.id=$1")
        .bind(id).fetch_optional(&st.pool).await?;
    let Some((org, secret)) = row else { return Err(ApiError::unauthorized()) };
    if !crate::routes::whatsapp::signature_ok(&crypto::decrypt(&st.secret_key, &secret)?, &sig, &body) { return Err(ApiError::unauthorized()); }
    let status = v["status"].as_str().filter(|s| ["in_progress", "clear", "needs_review", "failed"].contains(s)).ok_or_else(|| ApiError::bad_request("Odd status."))?;
    let summary: String = v["summary"].as_str().unwrap_or("").chars().take(2000).collect();
    let url = v["report_url"].as_str().filter(|u| u.starts_with("https://") && u.len() < 1000).map(String::from);
    sqlx::query("UPDATE background_checks SET status=$2, summary=$3, report_url=COALESCE($4, report_url), updated_at=now() WHERE id=$1")
        .bind(id).bind(status).bind(&summary).bind(url).execute(&st.pool).await?;
    audit::log(&st.pool, org, None, "bgv.updated", "background_check", Some(id.to_string()), json!({ "status": status })).await?;
    Ok(Json(json!({ "ok": true })))
}
