//! Talent pool emails. When a job opens, HR sees past applicants who fit it
//! and agreed to be kept on file, picks some, and gets one drafted email
//! each. HR sends them from their own mailbox and marks them sent: the app
//! never sends them itself. People who said not to be contacted about other
//! jobs, or were emailed recently, are left out. Flag `talent.campaigns`.

use crate::auth::{CurrentUser, Role};
use crate::error::{ApiError, ApiResult};
use crate::rows::{CandidateRow, JobRow, CANDIDATE_COLS, JOB_COLS};
use crate::state::AppState;
use crate::audit;
use axum::extract::{Path, Query, State};
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

use super::outreach::{pct, render};

pub const STARTER_SUBJECT: &str = "A new {{job_title}} role at {{company}}";
pub const STARTER_BODY: &str = "Hi {{first_name}},\n\nYou applied to {{company}} before, and we've just opened a {{job_title}} role that looks like a good fit for your {{matched_skills}} experience.\n\nYou can read about it and apply here: {{job_link}}\n\nIf you'd rather not hear about other roles, just reply and say so.\n\n{{my_name}}";

async fn job(st: &AppState, me: &CurrentUser, id: Uuid) -> ApiResult<JobRow> {
    sqlx::query_as(&format!("SELECT {JOB_COLS} FROM jobs WHERE id=$1 AND org_id=$2")).bind(id).bind(me.org_id).fetch_optional(&st.pool).await?
        .ok_or_else(|| ApiError::not_found("Job"))
}

/// Past applicants who can be emailed about this job, best fit first.
async fn pool(st: &AppState, me: &CurrentUser, j: &JobRow) -> ApiResult<Vec<(f64, CandidateRow, hr_core::models::ScoreResult)>> {
    let gap = me.flags.int("talent.campaign_gap_days", 30).clamp(0, 365) as i32;
    let people: Vec<CandidateRow> = sqlx::query_as(&format!(
        "SELECT {CANDIDATE_COLS} FROM candidates c WHERE org_id=$1 AND consent AND NOT no_other_jobs AND email IS NOT NULL AND email <> ''
           AND NOT EXISTS (SELECT 1 FROM applications a WHERE a.candidate_id=c.id AND a.job_id=$2)
           AND NOT EXISTS (SELECT 1 FROM applications a WHERE a.candidate_id=c.id AND a.stage='Hired')
           AND NOT EXISTS (SELECT 1 FROM campaign_people p WHERE p.candidate_id=c.id AND p.status='sent' AND p.sent_at > now() - make_interval(days => $3))
         ORDER BY updated_at DESC LIMIT 3000"
    )).bind(me.org_id).bind(j.id).bind(gap).fetch_all(&st.pool).await?;
    let core = j.to_core();
    let mut out: Vec<(f64, CandidateRow, hr_core::models::ScoreResult)> = people.into_iter().map(|c| {
        let s = hr_core::scoring::score(&core, &c.to_core());
        (s.score, c, s)
    }).collect();
    out.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
    Ok(out)
}

#[derive(Deserialize)]
pub struct PoolQuery { pub min_score: Option<f64>, pub limit: Option<usize> }

pub async fn talent_pool(State(st): State<AppState>, me: CurrentUser, Path(id): Path<Uuid>, Query(q): Query<PoolQuery>) -> ApiResult<Json<Value>> {
    me.require(Role::Recruiter)?;
    me.require_flag("talent.campaigns")?;
    let j = job(&st, &me, id).await?;
    let min = q.min_score.unwrap_or(50.0);
    let rows = pool(&st, &me, &j).await?;
    let people: Vec<Value> = rows.iter().filter(|r| r.0 >= min).take(q.limit.unwrap_or(50).clamp(1, 200)).map(|(score, c, s)| json!({
        "candidate_id": c.id, "name": c.name, "location": c.location, "skills": c.skills, "score": score, "reasons": s.reasons.iter().take(3).collect::<Vec<_>>(),
    })).collect();
    Ok(Json(json!({ "job": j.title, "people": people, "starter": { "subject": STARTER_SUBJECT, "body": STARTER_BODY } })))
}

#[derive(Deserialize)]
pub struct NewCampaign { pub candidate_ids: Vec<Uuid>, pub subject: String, pub body: String }

fn drafts_for(st: &AppState, me: &CurrentUser, company: &str, slug: &str, j: &JobRow, subject: &str, body: &str, people: &[(CandidateRow, hr_core::models::ScoreResult)]) -> Vec<Value> {
    let link = format!("{}/careers/{}/jobs/{}", st.settings.public_url.trim_end_matches('/'), slug, j.id);
    people.iter().map(|(c, s)| {
        let first = c.name.split_whitespace().next().unwrap_or(&c.name).to_string();
        let matched = if s.matched_required.is_empty() { "skills".to_string() } else { s.matched_required.iter().take(3).cloned().collect::<Vec<_>>().join(", ") };
        let vars = [
            ("candidate_name", c.name.clone()), ("first_name", first), ("job_title", j.title.clone()), ("company", company.to_string()),
            ("my_name", me.name.clone()), ("my_email", me.email.clone()), ("job_location", j.location.clone().unwrap_or_default()),
            ("matched_skills", matched), ("job_link", link.clone()),
        ];
        let (sub, _) = render(subject, &vars);
        let (text, _) = render(body, &vars);
        let email = c.email.clone().unwrap_or_default();
        json!({
            "candidate_id": c.id, "name": c.name, "email": email, "subject": sub, "body": text,
            "mailto": format!("mailto:{}?subject={}&body={}", pct(&email).replace("%40", "@"), pct(&sub), pct(&text)),
        })
    }).collect()
}

/// Draft one email each. Nothing is sent.
pub async fn create(State(st): State<AppState>, me: CurrentUser, Path(id): Path<Uuid>, Json(b): Json<NewCampaign>) -> ApiResult<Json<Value>> {
    me.require(Role::Recruiter)?;
    me.require_flag("talent.campaigns")?;
    let j = job(&st, &me, id).await?;
    if j.status != "open" { return Err(ApiError::bad_request("Open the job first, so people can apply from the email.")); }
    if b.candidate_ids.is_empty() || b.candidate_ids.len() > 200 { return Err(ApiError::bad_request("Pick between 1 and 200 people.")); }
    let subject: String = b.subject.trim().chars().take(200).collect();
    let body: String = b.body.trim().chars().take(5000).collect();
    if subject.is_empty() || body.is_empty() { return Err(ApiError::bad_request("Write a subject and a message.")); }
    st.limits.hit(&format!("campaign:{}", me.id), 30, std::time::Duration::from_secs(3600))?;
    // Only people still in the pool: checked again here, not taken on trust.
    let wanted: std::collections::HashSet<Uuid> = b.candidate_ids.iter().copied().collect();
    let chosen: Vec<(CandidateRow, hr_core::models::ScoreResult)> = pool(&st, &me, &j).await?.into_iter().filter(|r| wanted.contains(&r.1.id)).map(|r| (r.1, r.2)).collect();
    if chosen.is_empty() { return Err(ApiError::bad_request("None of those people can be emailed about this job.")); }
    let (company, slug): (String, String) = sqlx::query_as("SELECT name, slug FROM orgs WHERE id=$1").bind(me.org_id).fetch_one(&st.pool).await?;
    let cid = Uuid::new_v4();
    let mut tx = st.pool.begin().await?;
    sqlx::query("INSERT INTO campaigns (id, org_id, job_id, subject, body, created_by) VALUES ($1,$2,$3,$4,$5,$6)")
        .bind(cid).bind(me.org_id).bind(j.id).bind(&subject).bind(&body).bind(me.id).execute(&mut *tx).await?;
    for (c, _) in &chosen {
        sqlx::query("INSERT INTO campaign_people (campaign_id, org_id, candidate_id) VALUES ($1,$2,$3)").bind(cid).bind(me.org_id).bind(c.id).execute(&mut *tx).await?;
    }
    audit::log(&mut *tx, me.org_id, Some(me.id), "campaign.drafted", "job", Some(j.id.to_string()), json!({ "people": chosen.len() })).await?;
    tx.commit().await?;
    Ok(Json(json!({
        "id": cid, "left_out": wanted.len() - chosen.len(),
        "drafts": drafts_for(&st, &me, &company, &slug, &j, &subject, &body, &chosen),
    })))
}

pub async fn list(State(st): State<AppState>, me: CurrentUser, Path(id): Path<Uuid>) -> ApiResult<Json<Value>> {
    me.require(Role::Recruiter)?;
    let rows: Vec<(Uuid, String, chrono::DateTime<chrono::Utc>, i64, i64)> = sqlx::query_as(
        "SELECT c.id, c.subject, c.created_at, count(p.*), count(p.*) FILTER (WHERE p.status='sent')
         FROM campaigns c LEFT JOIN campaign_people p ON p.campaign_id=c.id WHERE c.org_id=$1 AND c.job_id=$2 GROUP BY c.id ORDER BY c.created_at DESC")
        .bind(me.org_id).bind(id).fetch_all(&st.pool).await?;
    Ok(Json(json!(rows.into_iter().map(|r| json!({ "id": r.0, "subject": r.1, "created_at": r.2, "people": r.3, "sent": r.4 })).collect::<Vec<_>>())))
}

/// The drafts again, with who has been marked sent.
pub async fn show(State(st): State<AppState>, me: CurrentUser, Path(id): Path<Uuid>) -> ApiResult<Json<Value>> {
    me.require(Role::Recruiter)?;
    let (job_id, subject, body): (Uuid, String, String) = sqlx::query_as("SELECT job_id, subject, body FROM campaigns WHERE id=$1 AND org_id=$2").bind(id).bind(me.org_id).fetch_optional(&st.pool).await?
        .ok_or_else(|| ApiError::not_found("Campaign"))?;
    let j = job(&st, &me, job_id).await?;
    let people: Vec<CandidateRow> = sqlx::query_as(&format!("SELECT {CANDIDATE_COLS} FROM candidates WHERE org_id=$1 AND id IN (SELECT candidate_id FROM campaign_people WHERE campaign_id=$2)"))
        .bind(me.org_id).bind(id).fetch_all(&st.pool).await?;
    let status: Vec<(Uuid, String)> = sqlx::query_as("SELECT candidate_id, status FROM campaign_people WHERE campaign_id=$1").bind(id).fetch_all(&st.pool).await?;
    let (company, slug): (String, String) = sqlx::query_as("SELECT name, slug FROM orgs WHERE id=$1").bind(me.org_id).fetch_one(&st.pool).await?;
    let core = j.to_core();
    let scored: Vec<(CandidateRow, hr_core::models::ScoreResult)> = people.into_iter().map(|c| { let s = hr_core::scoring::score(&core, &c.to_core()); (c, s) }).collect();
    let mut drafts = drafts_for(&st, &me, &company, &slug, &j, &subject, &body, &scored);
    for d in drafts.iter_mut() {
        let st_ = status.iter().find(|s| d["candidate_id"] == json!(s.0)).map(|s| s.1.clone()).unwrap_or_default();
        // Someone who has since asked not to be contacted isn't offered again.
        let opted_out = scored.iter().any(|(c, _)| json!(c.id) == d["candidate_id"] && c.no_other_jobs);
        d["status"] = json!(if opted_out && st_ == "drafted" { "skipped".to_string() } else { st_ });
        if opted_out { d["mailto"] = Value::Null; }
    }
    Ok(Json(json!({ "id": id, "job_id": job_id, "drafts": drafts })))
}

#[derive(Deserialize)]
pub struct Mark { pub status: String }

/// HR marks a draft as sent (they sent it themselves) or skipped.
pub async fn mark(State(st): State<AppState>, me: CurrentUser, Path((id, cand)): Path<(Uuid, Uuid)>, Json(b): Json<Mark>) -> ApiResult<Json<Value>> {
    me.require(Role::Recruiter)?;
    if !["sent", "skipped", "drafted"].contains(&b.status.as_str()) { return Err(ApiError::bad_request("Mark it sent, skipped or drafted.")); }
    let n = sqlx::query("UPDATE campaign_people SET status=$1, sent_at = CASE WHEN $1='sent' THEN now() ELSE NULL END, sent_by = CASE WHEN $1='sent' THEN $4 ELSE NULL END
                         WHERE campaign_id=$2 AND candidate_id=$3 AND org_id=$5")
        .bind(&b.status).bind(id).bind(cand).bind(me.id).bind(me.org_id).execute(&st.pool).await?.rows_affected();
    if n == 0 { return Err(ApiError::not_found("Draft")); }
    Ok(Json(json!({ "ok": true })))
}
