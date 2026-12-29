//! Employee referrals (flag `referrals.program`).
//!
//! Each team member has a personal referral code. A careers link with
//! `?ref=<code>` credits them when a new person applies through it, and
//! they can also upload a friend's resume (with the friend's agreement).
//! Someone already in the company's system doesn't count as a referral.
//! When the person is hired, a bonus (flag `referrals.bonus_amount`)
//! becomes due after `referrals.bonus_after_days`; an admin marks it paid.
//! The app records bonuses; it pays nothing itself.

use crate::auth::{CurrentUser, Role};
use crate::error::{ApiError, ApiResult};
use crate::intake::{self, Context, Outcome};
use crate::state::AppState;
use crate::audit;
use axum::extract::{Multipart, Path, State};
use axum::Json;
use serde_json::{json, Value};
use std::collections::HashMap;
use uuid::Uuid;

pub fn valid_code(c: &str) -> bool {
    c.len() >= 6 && c.len() <= 20 && c.chars().all(|c| c.is_ascii_alphanumeric())
}

async fn my_code(st: &AppState, me: &CurrentUser) -> ApiResult<String> {
    if let Some((c,)) = sqlx::query_as::<_, (String,)>("SELECT code FROM referral_codes WHERE user_id=$1").bind(me.id).fetch_optional(&st.pool).await? {
        return Ok(c);
    }
    let code: String = crate::mailoauth::random_text(9).chars().filter(|c| c.is_ascii_alphanumeric()).take(10).collect();
    let code = if code.len() >= 6 { code } else { Uuid::new_v4().simple().to_string()[..10].to_string() };
    sqlx::query("INSERT INTO referral_codes (user_id, org_id, code) VALUES ($1,$2,$3) ON CONFLICT (user_id) DO NOTHING")
        .bind(me.id).bind(me.org_id).bind(&code).execute(&st.pool).await?;
    let (c,): (String,) = sqlx::query_as("SELECT code FROM referral_codes WHERE user_id=$1").bind(me.id).fetch_one(&st.pool).await?;
    Ok(c)
}

fn rows_json(rows: &[(Uuid, String, Option<String>, Option<String>, String, i64, String, Option<chrono::NaiveDate>, Option<String>, chrono::DateTime<chrono::Utc>)]) -> Vec<Value> {
    rows.iter().map(|r| json!({
        "id": r.0, "candidate": r.1, "job": r.2, "stage": r.3, "how": r.4, "bonus_amount": r.5, "bonus_status": r.6,
        "bonus_due_on": r.7, "referred_by": r.8, "created_at": r.9,
    })).collect()
}

const ROWS_SQL: &str = "SELECT r.id, c.name, j.title, a.stage, r.how, r.bonus_amount, r.bonus_status, r.bonus_due_on, u.name, r.created_at
    FROM referrals r JOIN candidates c ON c.id=r.candidate_id LEFT JOIN jobs j ON j.id=r.job_id
    LEFT JOIN applications a ON a.candidate_id=r.candidate_id AND a.job_id=r.job_id LEFT JOIN users u ON u.id=r.referrer_id";

pub async fn mine(State(st): State<AppState>, me: CurrentUser) -> ApiResult<Json<Value>> {
    me.require(Role::Viewer)?;
    me.require_flag("referrals.program")?;
    let code = my_code(&st, &me).await?;
    let rows = sqlx::query_as(&format!("{ROWS_SQL} WHERE r.org_id=$1 AND r.referrer_id=$2 ORDER BY r.created_at DESC")).bind(me.org_id).bind(me.id).fetch_all(&st.pool).await?;
    let slug: (String,) = sqlx::query_as("SELECT slug FROM orgs WHERE id=$1").bind(me.org_id).fetch_one(&st.pool).await?;
    Ok(Json(json!({
        "code": code,
        "careers_link": format!("{}/careers/{}?ref={code}", st.settings.public_url.trim_end_matches('/'), slug.0),
        "bonus_amount": me.flags.int("referrals.bonus_amount", 0),
        "bonus_after_days": me.flags.int("referrals.bonus_after_days", 90),
        "referrals": rows_json(&rows),
    })))
}

pub async fn all(State(st): State<AppState>, me: CurrentUser) -> ApiResult<Json<Value>> {
    me.require(Role::Admin)?;
    let rows = sqlx::query_as(&format!("{ROWS_SQL} WHERE r.org_id=$1 ORDER BY r.created_at DESC LIMIT 1000")).bind(me.org_id).fetch_all(&st.pool).await?;
    Ok(Json(json!({ "referrals": rows_json(&rows) })))
}

/// Mark a bonus paid (the money is paid outside the app) or not due.
pub async fn set_bonus(State(st): State<AppState>, me: CurrentUser, Path((id, to)): Path<(Uuid, String)>) -> ApiResult<Json<Value>> {
    me.require(Role::Admin)?;
    let (to, from): (&str, &[&str]) = match to.as_str() {
        "paid" => ("paid", &["due", "waiting"]),
        "not-due" => ("not_due", &["due", "waiting", "none"]),
        _ => return Err(ApiError::not_found("Action")),
    };
    let from: Vec<String> = from.iter().map(|s| s.to_string()).collect();
    let r = sqlx::query("UPDATE referrals SET bonus_status=$3, paid_at=CASE WHEN $3='paid' THEN now() END WHERE id=$1 AND org_id=$2 AND bonus_status = ANY($4)")
        .bind(id).bind(me.org_id).bind(to).bind(&from).execute(&st.pool).await?;
    if r.rows_affected() == 0 { return Err(ApiError::conflict("That referral's bonus can't change that way.")); }
    audit::log(&st.pool, me.org_id, Some(me.id), &format!("referral.bonus_{to}"), "referral", Some(id.to_string()), json!({})).await?;
    Ok(Json(json!({ "ok": true })))
}

/// A careers-page application came through someone's referral link.
pub async fn credit_link(st: &AppState, org: Uuid, code: &str, candidate: Uuid, job: Uuid, outcome: Outcome) -> ApiResult<()> {
    if !valid_code(code) || outcome != Outcome::Added { return Ok(()); }
    let who: Option<(Uuid,)> = sqlx::query_as("SELECT r.user_id FROM referral_codes r JOIN users u ON u.id=r.user_id WHERE r.code=$1 AND r.org_id=$2 AND u.active")
        .bind(code).bind(org).fetch_optional(&st.pool).await?;
    let Some((uid,)) = who else { return Ok(()) };
    sqlx::query("INSERT INTO referrals (id, org_id, referrer_id, candidate_id, job_id, how) VALUES ($1,$2,$3,$4,$5,'link') ON CONFLICT DO NOTHING")
        .bind(Uuid::new_v4()).bind(org).bind(uid).bind(candidate).bind(job).execute(&st.pool).await?;
    Ok(())
}

/// A team member uploads a friend's resume for a job.
pub async fn refer(State(st): State<AppState>, me: CurrentUser, mut mp: Multipart) -> ApiResult<Json<Value>> {
    me.require(Role::Viewer)?;
    me.require_flag("referrals.program")?;
    st.limits.hit(&format!("refer:{}", me.id), 50, std::time::Duration::from_secs(24 * 3600))?;
    let max = me.flags.int("limits.max_upload_mb", 20).max(1) as usize * 1024 * 1024;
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
    let job: Uuid = get("job_id").and_then(|j| j.parse().ok()).ok_or_else(|| ApiError::bad_request("Pick the job."))?;
    let j = intake::load_job(&st, me.org_id, job).await?;
    if j.status != "open" { return Err(ApiError::bad_request("That job isn't open.")); }
    let name = get("name").ok_or_else(|| ApiError::bad_request("Add your friend's name."))?;
    let email = get("email").map(|e| e.to_lowercase());
    if let Some(e) = &email { if !crate::routes::auth::valid_email(e) { return Err(ApiError::bad_request("That email address doesn't look right.")); } }
    let phone = get("phone");
    if get("candidate_agreed").as_deref() != Some("true") { return Err(ApiError::bad_request("Confirm that your friend agreed to be referred.")); }
    let (en, pn) = hr_core::dedupe::match_keys(email.as_deref(), phone.as_deref());
    if en.is_none() && pn.is_none() { return Err(ApiError::bad_request("Add your friend's email or phone.")); }
    let (fname, bytes) = file.ok_or_else(|| ApiError::bad_request("Attach the resume."))?;
    if !hr_core::extract::is_resume_file(std::path::Path::new(&fname)) { return Err(ApiError::bad_request("Attach the resume as a PDF, Word (.docx), RTF or text file.")); }
    let known: Option<(Uuid,)> = sqlx::query_as("SELECT id FROM candidates WHERE org_id=$1 AND ((email_norm IS NOT NULL AND email_norm=$2) OR (phone_norm IS NOT NULL AND phone_norm=$3)) LIMIT 1")
        .bind(me.org_id).bind(&en).bind(&pn).fetch_optional(&st.pool).await?;
    if known.is_some() {
        return Ok(Json(json!({ "status": "already_known", "message": "This person is already in the company's system, so it doesn't count as a referral." })));
    }
    let org_name: (String,) = sqlx::query_as("SELECT name FROM orgs WHERE id=$1").bind(me.org_id).fetch_one(&st.pool).await?;
    let cx = Context {
        org_id: me.org_id, user_id: Some(me.id), job_id: Some(job), source: "referral".into(), source_id: None, auto_merge: true,
        webhook: me.flags.on("integrations.webhook").then(|| me.flags.str("integrations.webhook_url")),
        consent_text: Some(format!("Referred by {}, who confirmed the person agreed to share their resume with {}.", me.name, org_name.0)),
    };
    let extra = hr_core::CandidateInput { name, email, phone, consent: true, source_ref: format!("referral:{}", me.id), ..Default::default() };
    let r = intake::ingest_file(&st, &cx, &fname, bytes, Some(extra)).await?;
    match (r.outcome, r.candidate_id) {
        (Outcome::Added, Some(cid)) => {
            sqlx::query("INSERT INTO referrals (id, org_id, referrer_id, candidate_id, job_id, how) VALUES ($1,$2,$3,$4,$5,'upload') ON CONFLICT DO NOTHING")
                .bind(Uuid::new_v4()).bind(me.org_id).bind(me.id).bind(cid).bind(job).execute(&st.pool).await?;
            audit::log(&st.pool, me.org_id, Some(me.id), "referral.added", "candidate", Some(cid.to_string()), json!({ "job_id": job })).await?;
            Ok(Json(json!({ "status": "referred", "message": "Thanks. Your referral is in." })))
        }
        (Outcome::Merged, _) => Ok(Json(json!({ "status": "already_known", "message": "This person is already in the company's system, so it doesn't count as a referral." }))),
        _ => Err(ApiError::bad_request("We couldn't read that resume. Please try a PDF or Word file.")),
    }
}

/// After a stage change: start the bonus clock on a hire, or stop it if
/// the person is moved out of Hired.
pub async fn on_stage(st: &AppState, me: &CurrentUser, candidate: Uuid, job: Uuid, to: &str) -> ApiResult<()> {
    if to.eq_ignore_ascii_case("hired") {
        let days = me.flags.int("referrals.bonus_after_days", 90).clamp(0, 730);
        let amount = me.flags.int("referrals.bonus_amount", 0).max(0);
        sqlx::query("UPDATE referrals SET hired_at=now(), bonus_amount=$4, bonus_status=CASE WHEN $4 > 0 THEN 'waiting' ELSE 'none' END,
                     bonus_due_on=(now() + make_interval(days => $5::int))::date WHERE org_id=$1 AND candidate_id=$2 AND job_id=$3 AND bonus_status IN ('none','waiting')")
            .bind(me.org_id).bind(candidate).bind(job).bind(amount).bind(days as i32).execute(&st.pool).await?;
    } else {
        sqlx::query("UPDATE referrals SET bonus_status='none', bonus_due_on=NULL WHERE org_id=$1 AND candidate_id=$2 AND job_id=$3 AND bonus_status='waiting'")
            .bind(me.org_id).bind(candidate).bind(job).execute(&st.pool).await?;
    }
    Ok(())
}

/// Every minute: bonuses whose waiting time is over become due.
pub async fn schedule(st: &AppState) -> anyhow::Result<()> {
    sqlx::query("UPDATE referrals SET bonus_status='due' WHERE bonus_status='waiting' AND bonus_due_on <= now()::date").execute(&st.pool).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn codes_are_plain() {
        assert!(super::valid_code("abc123XYZ"));
        assert!(!super::valid_code("ab"));
        assert!(!super::valid_code("abc123'--"));
    }
}
