//! The agency portal: recruitment agencies put candidates forward for the
//! jobs a company shares with them.
//!
//! Agencies are not company users. They sign in with their own accounts
//! (tokens start `hra_`), see only the jobs shared with their agency, and
//! see only their own submissions and where each one stands. They never
//! see scores, notes, other candidates or other agencies.
//!
//! Ownership: the first agency to put a new person forward owns them for
//! the agency's ownership period (90 days by default). If the person is
//! already in the company's system, the agency is told only that, so fees
//! aren't argued over people the company already had.

use crate::auth::{self, CurrentUser, Role};
use crate::error::{ApiError, ApiResult};
use crate::intake::{self, Context, Outcome};
use crate::state::AppState;
use crate::{audit, flags};
use axum::extract::{FromRequestParts, Multipart, Path, State};
use axum::http::request::Parts;
use axum::Json;
use rand::RngCore;
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::HashMap;
use uuid::Uuid;

const SESSION_HOURS: i32 = 12;

fn new_token(prefix: &str) -> String {
    let mut raw = [0u8; 32];
    rand::thread_rng().fill_bytes(&mut raw);
    format!("{prefix}{}", hex::encode(raw))
}

/// A signed-in agency recruiter.
#[derive(Debug, Clone)]
pub struct AgencyUser {
    pub id: Uuid,
    pub org_id: Uuid,
    pub agency_id: Uuid,
    pub agency_name: String,
    pub name: String,
    pub email: String,
    pub token: String,
}

impl FromRequestParts<AppState> for AgencyUser {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, st: &AppState) -> Result<Self, Self::Rejection> {
        let h = parts.headers.get(axum::http::header::AUTHORIZATION).and_then(|h| h.to_str().ok()).unwrap_or("");
        let token = h.strip_prefix("Bearer ").map(str::trim).filter(|t| t.starts_with("hra_") && t.len() < 200)
            .ok_or_else(ApiError::unauthorized)?.to_string();
        let row: Option<(Uuid, Uuid, Uuid, String, String, String, String)> = sqlx::query_as(
            "SELECT u.id, u.org_id, a.id, a.name, u.name, u.email, o.plan FROM agency_sessions s
             JOIN agency_users u ON u.id = s.agency_user_id JOIN agencies a ON a.id = u.agency_id JOIN orgs o ON o.id = u.org_id
             WHERE s.token_hash = $1 AND s.expires_at > now() AND u.active AND a.active")
            .bind(auth::token_hash(&token)).fetch_optional(&st.pool).await?;
        let (id, org_id, agency_id, agency_name, name, email, plan) = row.ok_or_else(ApiError::unauthorized)?;
        let f = flags::resolve(&st.pool, &st.flags, org_id, &plan, None).await?;
        if !f.on("agency.portal") {
            return Err(ApiError::forbidden("This company has turned the agency portal off."));
        }
        Ok(AgencyUser { id, org_id, agency_id, agency_name, name, email, token })
    }
}

async fn new_agency_session(st: &AppState, user: Uuid, org: Uuid) -> ApiResult<String> {
    let token = new_token("hra_");
    sqlx::query("INSERT INTO agency_sessions (token_hash, agency_user_id, org_id, expires_at) VALUES ($1,$2,$3, now() + make_interval(hours => $4))")
        .bind(auth::token_hash(&token)).bind(user).bind(org).bind(SESSION_HOURS).execute(&st.pool).await?;
    Ok(token)
}

/// Every minute: drop finished agency sessions and unused invites.
pub async fn clear_stale(st: &AppState) -> anyhow::Result<()> {
    sqlx::query("DELETE FROM agency_sessions WHERE expires_at < now()").execute(&st.pool).await?;
    sqlx::query("UPDATE agency_users SET invite_hash=NULL WHERE invite_hash IS NOT NULL AND invite_expires < now()").execute(&st.pool).await?;
    Ok(())
}

// ---------- The company's side ----------

#[derive(sqlx::FromRow)]
struct AgencyRow {
    id: Uuid,
    name: String,
    contact_email: String,
    fee_terms: String,
    ownership_days: i32,
    active: bool,
    created_at: chrono::DateTime<chrono::Utc>,
}

pub async fn list(State(st): State<AppState>, me: CurrentUser) -> ApiResult<Json<Value>> {
    me.require(Role::Recruiter)?;
    let rows: Vec<AgencyRow> = sqlx::query_as("SELECT id, name, contact_email, fee_terms, ownership_days, active, created_at FROM agencies WHERE org_id=$1 ORDER BY name")
        .bind(me.org_id).fetch_all(&st.pool).await?;
    let users: Vec<(Uuid, Uuid, String, String, bool, bool)> = sqlx::query_as(
        "SELECT agency_id, id, email, name, active, password_hash IS NOT NULL FROM agency_users WHERE org_id=$1 ORDER BY name")
        .bind(me.org_id).fetch_all(&st.pool).await?;
    let jobs: Vec<(Uuid, Uuid)> = sqlx::query_as("SELECT agency_id, job_id FROM agency_jobs WHERE org_id=$1").bind(me.org_id).fetch_all(&st.pool).await?;
    let counts: Vec<(Uuid, i64)> = sqlx::query_as("SELECT agency_id, count(*) FROM agency_claims WHERE org_id=$1 GROUP BY agency_id").bind(me.org_id).fetch_all(&st.pool).await?;
    let counts: HashMap<Uuid, i64> = counts.into_iter().collect();
    Ok(Json(json!({
        "feature_on": me.flags.on("agency.portal"),
        "agencies": rows.iter().map(|a| json!({
            "id": a.id, "name": a.name, "contact_email": a.contact_email, "fee_terms": a.fee_terms,
            "ownership_days": a.ownership_days, "active": a.active, "created_at": a.created_at,
            "submissions": counts.get(&a.id).copied().unwrap_or(0),
            "job_ids": jobs.iter().filter(|j| j.0 == a.id).map(|j| j.1).collect::<Vec<_>>(),
            "users": users.iter().filter(|u| u.0 == a.id).map(|u| json!({ "id": u.1, "email": u.2, "name": u.3, "active": u.4, "joined": u.5 })).collect::<Vec<_>>(),
        })).collect::<Vec<_>>(),
    })))
}

#[derive(Deserialize)]
pub struct AgencyIn {
    pub name: Option<String>,
    pub contact_email: Option<String>,
    pub fee_terms: Option<String>,
    pub ownership_days: Option<i32>,
    pub active: Option<bool>,
}

fn text(v: Option<String>, max: usize) -> Option<String> {
    v.map(|s| s.trim().chars().take(max).collect())
}

pub async fn create(State(st): State<AppState>, me: CurrentUser, Json(b): Json<AgencyIn>) -> ApiResult<Json<Value>> {
    me.require(Role::Admin)?;
    me.require_flag("agency.portal")?;
    let name = text(b.name, 120).filter(|n| !n.is_empty()).ok_or_else(|| ApiError::bad_request("Give the agency a name."))?;
    let email = text(b.contact_email, 200).unwrap_or_default().to_lowercase();
    if !email.is_empty() && !crate::routes::auth::valid_email(&email) { return Err(ApiError::bad_request("That email address doesn't look right.")); }
    let days = b.ownership_days.unwrap_or(90);
    if !(0..=730).contains(&days) { return Err(ApiError::bad_request("Ownership lasts 0 to 730 days.")); }
    let id = Uuid::new_v4();
    sqlx::query("INSERT INTO agencies (id, org_id, name, contact_email, fee_terms, ownership_days) VALUES ($1,$2,$3,$4,$5,$6)")
        .bind(id).bind(me.org_id).bind(&name).bind(&email).bind(text(b.fee_terms, 2000).unwrap_or_default()).bind(days)
        .execute(&st.pool).await?;
    audit::log(&st.pool, me.org_id, Some(me.id), "agency.added", "agency", Some(id.to_string()), json!({ "name": name })).await?;
    Ok(Json(json!({ "id": id })))
}

pub async fn patch(State(st): State<AppState>, me: CurrentUser, Path(id): Path<Uuid>, Json(b): Json<AgencyIn>) -> ApiResult<Json<Value>> {
    me.require(Role::Admin)?;
    let cur: AgencyRow = sqlx::query_as("SELECT id, name, contact_email, fee_terms, ownership_days, active, created_at FROM agencies WHERE id=$1 AND org_id=$2")
        .bind(id).bind(me.org_id).fetch_optional(&st.pool).await?.ok_or_else(|| ApiError::not_found("Agency"))?;
    let days = b.ownership_days.unwrap_or(cur.ownership_days);
    if !(0..=730).contains(&days) { return Err(ApiError::bad_request("Ownership lasts 0 to 730 days.")); }
    let email = text(b.contact_email, 200).map(|e| e.to_lowercase()).unwrap_or(cur.contact_email);
    if !email.is_empty() && !crate::routes::auth::valid_email(&email) { return Err(ApiError::bad_request("That email address doesn't look right.")); }
    let active = b.active.unwrap_or(cur.active);
    sqlx::query("UPDATE agencies SET name=$3, contact_email=$4, fee_terms=$5, ownership_days=$6, active=$7 WHERE id=$1 AND org_id=$2")
        .bind(id).bind(me.org_id).bind(text(b.name, 120).filter(|n| !n.is_empty()).unwrap_or(cur.name)).bind(&email)
        .bind(text(b.fee_terms, 2000).unwrap_or(cur.fee_terms)).bind(days).bind(active).execute(&st.pool).await?;
    if !active {
        sqlx::query("DELETE FROM agency_sessions s USING agency_users u WHERE u.id=s.agency_user_id AND u.agency_id=$1").bind(id).execute(&st.pool).await?;
    }
    audit::log(&st.pool, me.org_id, Some(me.id), "agency.changed", "agency", Some(id.to_string()), json!({ "active": active })).await?;
    Ok(Json(json!({ "ok": true })))
}

pub async fn delete(State(st): State<AppState>, me: CurrentUser, Path(id): Path<Uuid>) -> ApiResult<Json<Value>> {
    me.require(Role::Admin)?;
    let r = sqlx::query("DELETE FROM agencies WHERE id=$1 AND org_id=$2").bind(id).bind(me.org_id).execute(&st.pool).await?;
    if r.rows_affected() == 0 { return Err(ApiError::not_found("Agency")); }
    audit::log(&st.pool, me.org_id, Some(me.id), "agency.removed", "agency", Some(id.to_string()), json!({})).await?;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
pub struct InviteIn {
    pub email: String,
    pub name: String,
}

/// Make an invite link for someone at the agency. The app shows it once;
/// whoever invites sends it on.
pub async fn invite(State(st): State<AppState>, me: CurrentUser, Path(id): Path<Uuid>, Json(b): Json<InviteIn>) -> ApiResult<Json<Value>> {
    me.require(Role::Admin)?;
    me.require_flag("agency.portal")?;
    let ok: Option<(Uuid,)> = sqlx::query_as("SELECT id FROM agencies WHERE id=$1 AND org_id=$2").bind(id).bind(me.org_id).fetch_optional(&st.pool).await?;
    if ok.is_none() { return Err(ApiError::not_found("Agency")); }
    let email = b.email.trim().to_lowercase();
    if !crate::routes::auth::valid_email(&email) { return Err(ApiError::bad_request("That email address doesn't look right.")); }
    let name: String = b.name.trim().chars().take(100).collect();
    if name.is_empty() { return Err(ApiError::bad_request("Add the person's name.")); }
    let token = new_token("hrai_");
    let uid = Uuid::new_v4();
    sqlx::query("INSERT INTO agency_users (id, org_id, agency_id, email, name, invite_hash, invite_expires) VALUES ($1,$2,$3,$4,$5,$6, now() + interval '7 days')")
        .bind(uid).bind(me.org_id).bind(id).bind(&email).bind(&name).bind(auth::token_hash(&token))
        .execute(&st.pool).await
        .map_err(|e| match &e {
            sqlx::Error::Database(d) if d.code().as_deref() == Some("23505") => ApiError::conflict("Someone with that email is already invited."),
            _ => e.into(),
        })?;
    let slug: (String,) = sqlx::query_as("SELECT slug FROM orgs WHERE id=$1").bind(me.org_id).fetch_one(&st.pool).await?;
    audit::log(&st.pool, me.org_id, Some(me.id), "agency.user_invited", "agency", Some(id.to_string()), json!({ "email": email })).await?;
    Ok(Json(json!({
        "id": uid,
        "invite_url": format!("{}/agency/join?company={}#{}", st.settings.public_url.trim_end_matches('/'), slug.0, token),
        "expires_in_days": 7,
    })))
}

pub async fn remove_user(State(st): State<AppState>, me: CurrentUser, Path((id, uid)): Path<(Uuid, Uuid)>) -> ApiResult<Json<Value>> {
    me.require(Role::Admin)?;
    let r = sqlx::query("UPDATE agency_users SET active=false, invite_hash=NULL WHERE id=$1 AND agency_id=$2 AND org_id=$3").bind(uid).bind(id).bind(me.org_id).execute(&st.pool).await?;
    if r.rows_affected() == 0 { return Err(ApiError::not_found("Agency user")); }
    sqlx::query("DELETE FROM agency_sessions WHERE agency_user_id=$1").bind(uid).execute(&st.pool).await?;
    audit::log(&st.pool, me.org_id, Some(me.id), "agency.user_removed", "agency", Some(id.to_string()), json!({ "user": uid })).await?;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
pub struct JobsIn {
    pub job_ids: Vec<Uuid>,
}

pub async fn set_jobs(State(st): State<AppState>, me: CurrentUser, Path(id): Path<Uuid>, Json(b): Json<JobsIn>) -> ApiResult<Json<Value>> {
    me.require(Role::Recruiter)?;
    me.require_flag("agency.portal")?;
    if b.job_ids.len() > 500 { return Err(ApiError::bad_request("Too many jobs at once.")); }
    let ok: Option<(Uuid,)> = sqlx::query_as("SELECT id FROM agencies WHERE id=$1 AND org_id=$2").bind(id).bind(me.org_id).fetch_optional(&st.pool).await?;
    if ok.is_none() { return Err(ApiError::not_found("Agency")); }
    let mut tx = st.pool.begin().await?;
    sqlx::query("DELETE FROM agency_jobs WHERE agency_id=$1 AND org_id=$2").bind(id).bind(me.org_id).execute(&mut *tx).await?;
    for j in &b.job_ids {
        let r = sqlx::query("INSERT INTO agency_jobs (agency_id, job_id, org_id) SELECT $1, id, org_id FROM jobs WHERE id=$2 AND org_id=$3 ON CONFLICT DO NOTHING")
            .bind(id).bind(j).bind(me.org_id).execute(&mut *tx).await?;
        if r.rows_affected() == 0 { return Err(ApiError::not_found("Job")); }
    }
    tx.commit().await?;
    audit::log(&st.pool, me.org_id, Some(me.id), "agency.jobs_shared", "agency", Some(id.to_string()), json!({ "jobs": b.job_ids })).await?;
    Ok(Json(json!({ "ok": true })))
}

pub async fn submissions(State(st): State<AppState>, me: CurrentUser, Path(id): Path<Uuid>) -> ApiResult<Json<Value>> {
    me.require(Role::Recruiter)?;
    let rows: Vec<(Uuid, String, Option<String>, Option<String>, Option<String>, chrono::DateTime<chrono::Utc>, chrono::DateTime<chrono::Utc>)> = sqlx::query_as(
        "SELECT c.id, c.name, j.title, a.stage, u.name, k.claimed_at, k.expires_at FROM agency_claims k
         JOIN candidates c ON c.id = k.candidate_id LEFT JOIN jobs j ON j.id = k.job_id
         LEFT JOIN applications a ON a.candidate_id = k.candidate_id AND a.job_id = k.job_id
         LEFT JOIN agency_users u ON u.id = k.submitted_by
         WHERE k.agency_id=$1 AND k.org_id=$2 ORDER BY k.claimed_at DESC LIMIT 1000")
        .bind(id).bind(me.org_id).fetch_all(&st.pool).await?;
    Ok(Json(json!({ "submissions": rows.iter().map(|r| json!({
        "candidate_id": r.0, "name": r.1, "job": r.2, "stage": r.3, "submitted_by": r.4, "claimed_at": r.5, "owned_until": r.6,
    })).collect::<Vec<_>>() })))
}

// ---------- The agency's side ----------

#[derive(Deserialize)]
pub struct JoinIn {
    pub token: String,
    pub password: String,
    pub name: Option<String>,
}

pub async fn join(State(st): State<AppState>, ip: crate::limit::ClientIp, Json(b): Json<JoinIn>) -> ApiResult<Json<Value>> {
    st.limits.hit(&format!("agency-join:{}", ip.0), 20, std::time::Duration::from_secs(3600))?;
    if !b.token.starts_with("hrai_") || b.token.len() > 200 { return Err(ApiError::bad_request("This invite link isn't valid.")); }
    auth::check_password_rules(&b.password)?;
    let row: Option<(Uuid, Uuid)> = sqlx::query_as(
        "SELECT id, org_id FROM agency_users WHERE invite_hash=$1 AND invite_expires > now() AND active")
        .bind(auth::token_hash(&b.token)).fetch_optional(&st.pool).await?;
    let (uid, org) = row.ok_or_else(|| ApiError::bad_request("This invite link has expired or was already used. Ask the company for a new one."))?;
    let hash = auth::hash_password(&b.password)?;
    let name = b.name.map(|n| n.trim().chars().take(100).collect::<String>()).filter(|n| !n.is_empty());
    sqlx::query("UPDATE agency_users SET password_hash=$2, invite_hash=NULL, invite_expires=NULL, name=COALESCE($3, name) WHERE id=$1")
        .bind(uid).bind(hash).bind(name).execute(&st.pool).await?;
    audit::log(&st.pool, org, None, "agency.user_joined", "agency_user", Some(uid.to_string()), json!({})).await?;
    Ok(Json(json!({ "token": new_agency_session(&st, uid, org).await? })))
}

#[derive(Deserialize)]
pub struct LoginIn {
    pub company: String,
    pub email: String,
    pub password: String,
}

pub async fn login(State(st): State<AppState>, ip: crate::limit::ClientIp, Json(b): Json<LoginIn>) -> ApiResult<Json<Value>> {
    let email = b.email.trim().to_lowercase();
    let company = b.company.trim().to_lowercase();
    let key = format!("agency-login:{company}:{email}");
    st.limits.hit(&key, 10, std::time::Duration::from_secs(15 * 60))?;
    st.limits.hit(&format!("agency-login-ip:{}", ip.0), 50, std::time::Duration::from_secs(15 * 60))?;
    let row: Option<(Uuid, Uuid, Option<String>)> = sqlx::query_as(
        "SELECT u.id, u.org_id, u.password_hash FROM agency_users u JOIN orgs o ON o.id = u.org_id JOIN agencies a ON a.id = u.agency_id
         WHERE o.slug=$1 AND u.email=$2 AND u.active AND a.active")
        .bind(&company).bind(&email).fetch_optional(&st.pool).await?;
    let bad = || ApiError::new(axum::http::StatusCode::UNAUTHORIZED, "bad_login", "Company, email or password is wrong.");
    let Some((uid, org, Some(hash))) = row else {
        let _ = auth::verify_password(&b.password, auth::dummy_hash());
        return Err(bad());
    };
    if !auth::verify_password(&b.password, &hash) { return Err(bad()); }
    st.limits.clear(&key);
    Ok(Json(json!({ "token": new_agency_session(&st, uid, org).await? })))
}

pub async fn logout(State(st): State<AppState>, a: AgencyUser) -> ApiResult<Json<Value>> {
    sqlx::query("DELETE FROM agency_sessions WHERE token_hash=$1").bind(auth::token_hash(&a.token)).execute(&st.pool).await?;
    Ok(Json(json!({ "ok": true })))
}

pub async fn me(State(st): State<AppState>, a: AgencyUser) -> ApiResult<Json<Value>> {
    let org: (String, String) = sqlx::query_as("SELECT name, brand_color FROM orgs WHERE id=$1").bind(a.org_id).fetch_one(&st.pool).await?;
    Ok(Json(json!({ "name": a.name, "email": a.email, "agency": a.agency_name, "company": org.0, "brand_color": org.1 })))
}

pub async fn my_jobs(State(st): State<AppState>, a: AgencyUser) -> ApiResult<Json<Value>> {
    let rows: Vec<(Uuid, String, String, Option<String>, bool, String, Option<f64>, Vec<String>)> = sqlx::query_as(
        "SELECT j.id, j.title, j.description, j.location, j.remote, j.employment_type, j.min_years, j.required_skills
         FROM agency_jobs aj JOIN jobs j ON j.id = aj.job_id WHERE aj.agency_id=$1 AND aj.org_id=$2 AND j.status='open' ORDER BY j.created_at DESC")
        .bind(a.agency_id).bind(a.org_id).fetch_all(&st.pool).await?;
    Ok(Json(json!({ "jobs": rows.iter().map(|r| json!({
        "id": r.0, "title": r.1, "description": r.2, "location": r.3, "remote": r.4, "employment_type": r.5, "min_years": r.6, "skills": r.7,
    })).collect::<Vec<_>>() })))
}

/// How far a submission has got, in words an agency may see.
fn agency_status(stage: Option<&str>) -> &'static str {
    match stage.unwrap_or("").to_lowercase().as_str() {
        "" | "new" => "Received",
        "shortlisted" | "contacted" => "Being reviewed",
        "interview" => "Interviewing",
        "offer" => "Offer",
        "hired" => "Hired",
        "rejected" | "withdrawn" => "Not going ahead",
        _ => "In progress",
    }
}

pub async fn my_submissions(State(st): State<AppState>, a: AgencyUser) -> ApiResult<Json<Value>> {
    let rows: Vec<(String, Option<String>, Option<String>, chrono::DateTime<chrono::Utc>, chrono::DateTime<chrono::Utc>)> = sqlx::query_as(
        "SELECT c.name, j.title, ap.stage, k.claimed_at, k.expires_at FROM agency_claims k
         JOIN candidates c ON c.id = k.candidate_id LEFT JOIN jobs j ON j.id = k.job_id
         LEFT JOIN applications ap ON ap.candidate_id = k.candidate_id AND ap.job_id = k.job_id
         WHERE k.agency_id=$1 AND k.org_id=$2 ORDER BY k.claimed_at DESC LIMIT 1000")
        .bind(a.agency_id).bind(a.org_id).fetch_all(&st.pool).await?;
    Ok(Json(json!({ "submissions": rows.iter().map(|r| json!({
        "name": r.0, "job": r.1, "status": agency_status(r.2.as_deref()), "submitted_at": r.3, "owned_until": r.4,
    })).collect::<Vec<_>>() })))
}

pub async fn submit(State(st): State<AppState>, a: AgencyUser, Path(job_id): Path<Uuid>, mut mp: Multipart) -> ApiResult<Json<Value>> {
    st.limits.hit(&format!("agency-submit:{}", a.id), 200, std::time::Duration::from_secs(24 * 3600))?;
    let shared: Option<(Uuid,)> = sqlx::query_as(
        "SELECT j.id FROM agency_jobs aj JOIN jobs j ON j.id=aj.job_id WHERE aj.agency_id=$1 AND aj.job_id=$2 AND aj.org_id=$3 AND j.status='open'")
        .bind(a.agency_id).bind(job_id).bind(a.org_id).fetch_optional(&st.pool).await?;
    if shared.is_none() { return Err(ApiError::not_found("Job")); }
    let (org_name, plan, days): (String, String, i32) = sqlx::query_as(
        "SELECT o.name, o.plan, g.ownership_days FROM orgs o JOIN agencies g ON g.org_id=o.id WHERE o.id=$1 AND g.id=$2")
        .bind(a.org_id).bind(a.agency_id).fetch_one(&st.pool).await?;
    let f = flags::resolve(&st.pool, &st.flags, a.org_id, &plan, None).await?;
    let max = f.int("limits.max_upload_mb", 20).max(1) as usize * 1024 * 1024;

    let mut fields: HashMap<String, String> = HashMap::new();
    let mut file: Option<(String, Vec<u8>)> = None;
    while let Some(field) = mp.next_field().await.map_err(|e| ApiError::bad_request(format!("Upload failed: {e}")))? {
        let name = field.name().unwrap_or("").to_string();
        if let Some(fname) = field.file_name().map(String::from) {
            let bytes = field.bytes().await.map_err(|e| ApiError::bad_request(format!("Upload failed: {e}")))?;
            if bytes.len() > max { return Err(ApiError::bad_request(format!("The resume is larger than {} MB.", max / 1024 / 1024))); }
            if name == "resume" { file = Some((fname, bytes.to_vec())); }
        } else {
            let v = field.text().await.map_err(|e| ApiError::bad_request(e.to_string()))?;
            fields.insert(name, v.chars().take(2000).collect());
        }
    }
    let get = |k: &str| fields.get(k).map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
    let name = get("name").ok_or_else(|| ApiError::bad_request("Add the candidate's name."))?;
    let email = get("email").map(|e| e.to_lowercase());
    if let Some(e) = &email {
        if !crate::routes::auth::valid_email(e) { return Err(ApiError::bad_request("That email address doesn't look right.")); }
    }
    let phone = get("phone");
    if get("candidate_agreed").as_deref() != Some("true") {
        return Err(ApiError::bad_request("Confirm that the candidate agreed to be put forward for this job."));
    }
    let (en, pn) = hr_core::dedupe::match_keys(email.as_deref(), phone.as_deref());
    if en.is_none() && pn.is_none() {
        return Err(ApiError::bad_request("Add the candidate's email or phone, so duplicates can be found."));
    }
    let (fname, bytes) = file.ok_or_else(|| ApiError::bad_request("Attach the candidate's resume."))?;
    if !hr_core::extract::is_resume_file(std::path::Path::new(&fname)) {
        return Err(ApiError::bad_request("Attach the resume as a PDF, Word (.docx), RTF or text file."));
    }

    // Already known to the company? Then the agency doesn't get ownership.
    let existing: Option<(Uuid,)> = sqlx::query_as(
        "SELECT id FROM candidates WHERE org_id=$1 AND ((email_norm IS NOT NULL AND email_norm=$2) OR (phone_norm IS NOT NULL AND phone_norm=$3)) LIMIT 1")
        .bind(a.org_id).bind(&en).bind(&pn).fetch_optional(&st.pool).await?;
    if let Some((cid,)) = existing {
        let mine: Option<(i32,)> = sqlx::query_as("SELECT 1 FROM agency_claims WHERE candidate_id=$1 AND agency_id=$2").bind(cid).bind(a.agency_id).fetch_optional(&st.pool).await?;
        audit::log(&st.pool, a.org_id, None, "agency.duplicate_submission", "candidate", Some(cid.to_string()),
            json!({ "agency_id": a.agency_id, "agency_user": a.id, "job_id": job_id })).await?;
        return Ok(Json(json!({
            "status": if mine.is_some() { "already_yours" } else { "already_known" },
            "message": if mine.is_some() { "You've already put this person forward." } else { "This person is already in the company's system, so this submission doesn't count as yours." },
        })));
    }

    let cx = Context {
        org_id: a.org_id, user_id: None, job_id: Some(job_id), source: "agency".into(), source_id: None,
        auto_merge: true,
        webhook: f.on("integrations.webhook").then(|| f.str("integrations.webhook_url")),
        consent_text: Some(format!("Put forward by {} ({}), who confirmed the person agreed to share their resume with {org_name} for this job.", a.agency_name, a.name)),
    };
    let extra = hr_core::CandidateInput {
        name, email, phone, consent: true,
        source_ref: format!("agency:{}", a.agency_id),
        ..Default::default()
    };
    let r = intake::ingest_file(&st, &cx, &fname, bytes, Some(extra)).await?;
    match (r.outcome, r.candidate_id) {
        (Outcome::Added, Some(cid)) => {
            sqlx::query("INSERT INTO agency_claims (candidate_id, agency_id, org_id, job_id, submitted_by, expires_at)
                         VALUES ($1,$2,$3,$4,$5, now() + make_interval(days => $6)) ON CONFLICT DO NOTHING")
                .bind(cid).bind(a.agency_id).bind(a.org_id).bind(job_id).bind(a.id).bind(days).execute(&st.pool).await?;
            sqlx::query("UPDATE applications SET agency_id=$3 WHERE candidate_id=$1 AND job_id=$2").bind(cid).bind(job_id).bind(a.agency_id).execute(&st.pool).await?;
            audit::log(&st.pool, a.org_id, None, "agency.submitted", "candidate", Some(cid.to_string()),
                json!({ "agency_id": a.agency_id, "agency_user": a.id, "job_id": job_id })).await?;
            Ok(Json(json!({ "status": "submitted", "message": format!("Sent to {org_name}. You own this candidate for {days} days.") })))
        }
        (Outcome::Merged, _) => Ok(Json(json!({ "status": "already_known", "message": "This person is already in the company's system, so this submission doesn't count as yours." }))),
        _ => Err(ApiError::bad_request("We couldn't read that resume file. Please try a PDF or Word file.")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn agencies_see_plain_statuses_only() {
        assert_eq!(agency_status(Some("new")), "Received");
        assert_eq!(agency_status(Some("Interview")), "Interviewing");
        assert_eq!(agency_status(Some("Shortlisted")), "Being reviewed");
        assert_eq!(agency_status(Some("Rejected")), "Not going ahead");
        assert_eq!(agency_status(None), "Received");
    }
}
