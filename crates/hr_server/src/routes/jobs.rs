use crate::audit;
use crate::auth::{CurrentUser, Role};
use crate::error::{ApiError, ApiResult};
use crate::rows::{JobRow, CANDIDATE_COLS, JOB_COLS};
use crate::state::AppState;
use axum::extract::{Path, Query, State};
use axum::Json;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use uuid::Uuid;

#[derive(Serialize)]
pub struct JobSummary {
    #[serde(flatten)]
    pub job: JobRow,
    pub applicants: i64,
    pub by_stage: Value,
}

pub async fn list(State(st): State<AppState>, me: CurrentUser) -> ApiResult<Json<Vec<JobSummary>>> {
    let jobs: Vec<JobRow> = sqlx::query_as(&format!("SELECT {JOB_COLS} FROM jobs WHERE org_id=$1 ORDER BY created_at DESC")).bind(me.org_id).fetch_all(&st.pool).await?;
    let counts: Vec<(Uuid, String, i64)> = sqlx::query_as("SELECT job_id, stage, count(*) FROM applications WHERE org_id=$1 GROUP BY job_id, stage")
        .bind(me.org_id).fetch_all(&st.pool).await?;
    Ok(Json(jobs.into_iter().map(|j| {
        let mut by = serde_json::Map::new();
        let mut total = 0;
        for (jid, stage, n) in &counts {
            if *jid == j.id { by.insert(stage.clone(), json!(n)); total += n; }
        }
        JobSummary { job: j, applicants: total, by_stage: Value::Object(by) }
    }).collect()))
}

#[derive(Deserialize)]
pub struct JobInput {
    pub title: String,
    pub description: String,
    pub required_skills: Option<Vec<String>>,
    pub nice_skills: Option<Vec<String>>,
    pub min_years: Option<f64>,
    pub location: Option<String>,
    pub remote: Option<bool>,
    pub employment_type: Option<String>,
    pub status: Option<String>,
    pub on_careers_page: Option<bool>,
}

fn clean_skills(v: Vec<String>) -> Vec<String> {
    let mut out: Vec<String> = v.into_iter().map(|s| s.trim().to_lowercase()).filter(|s| !s.is_empty() && s.len() <= 60).collect();
    out.sort();
    out.dedup();
    out
}

/// Read a JD without saving it, so the screen can show what was found.
pub async fn parse_preview(me: CurrentUser, Json(b): Json<JobInput>) -> ApiResult<Json<hr_core::Job>> {
    me.require(Role::Recruiter)?;
    Ok(Json(hr_core::parse::parse_jd(&b.title, &b.description, &[])))
}

pub async fn create(State(st): State<AppState>, me: CurrentUser, Json(b): Json<JobInput>) -> ApiResult<Json<JobRow>> {
    me.require(Role::Recruiter)?;
    if b.title.trim().is_empty() || b.description.trim().len() < 20 {
        return Err(ApiError::bad_request("A job needs a title and a description of at least a few lines."));
    }
    let mut tx = st.pool.begin().await?;
    super::lock_org(&mut tx, me.org_id).await?;
    let (open,): (i64,) = sqlx::query_as("SELECT count(*) FROM jobs WHERE org_id=$1 AND status <> 'closed'").bind(me.org_id).fetch_one(&mut *tx).await?;
    let max = me.flags.int("limits.max_jobs", 1000);
    if open >= max {
        return Err(ApiError::limit(format!("Your plan allows {max} open jobs. Close one or move to a bigger plan.")));
    }
    let parsed = hr_core::parse::parse_jd(&b.title, &b.description, &[]);
    let mut status = b.status.unwrap_or_else(|| "open".into());
    // With job approvals on, a new job starts as a draft until it is approved.
    if me.flags.on("approvals.jobs") && status == "open" { status = "draft".into(); }
    if !["draft", "open", "closed"].contains(&status.as_str()) {
        return Err(ApiError::bad_request("Status must be draft, open or closed."));
    }
    let id = Uuid::new_v4();
    let job: JobRow = sqlx::query_as(&format!(
        "INSERT INTO jobs (id, org_id, title, description, required_skills, nice_skills, min_years, location, remote, employment_type, status, on_careers_page, created_by)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13) RETURNING {JOB_COLS}"
    ))
    .bind(id).bind(me.org_id).bind(b.title.trim()).bind(b.description.trim())
    .bind(clean_skills(b.required_skills.unwrap_or(parsed.required_skills)))
    .bind(clean_skills(b.nice_skills.unwrap_or(parsed.nice_skills)))
    .bind(b.min_years.or(parsed.min_years))
    .bind(b.location.or(parsed.location).filter(|s| !s.trim().is_empty()))
    .bind(b.remote.unwrap_or(parsed.remote))
    .bind(b.employment_type.unwrap_or_else(|| "Full-time".into()))
    .bind(&status)
    .bind(b.on_careers_page.unwrap_or(true))
    .bind(me.id)
    .fetch_one(&mut *tx)
    .await?;
    tx.commit().await?;
    audit::log(&st.pool, me.org_id, Some(me.id), "job.created", "job", Some(id.to_string()), json!({ "title": job.title })).await?;
    Ok(Json(job))
}

pub async fn get(State(st): State<AppState>, me: CurrentUser, Path(id): Path<Uuid>) -> ApiResult<Json<JobRow>> {
    Ok(Json(crate::intake::load_job(&st, me.org_id, id).await?))
}

#[derive(Deserialize)]
pub struct JobPatch {
    pub title: Option<String>,
    pub description: Option<String>,
    pub required_skills: Option<Vec<String>>,
    pub nice_skills: Option<Vec<String>>,
    pub min_years: Option<Option<f64>>,
    pub location: Option<Option<String>>,
    pub remote: Option<bool>,
    pub employment_type: Option<String>,
    pub status: Option<String>,
    pub on_careers_page: Option<bool>,
    /// For the hand-over to an HR system.
    pub department: Option<Option<String>>,
    pub hiring_manager: Option<Option<String>>,
}

pub async fn patch(State(st): State<AppState>, me: CurrentUser, Path(id): Path<Uuid>, Json(p): Json<JobPatch>) -> ApiResult<Json<JobRow>> {
    me.require(Role::Recruiter)?;
    let cur = crate::intake::load_job(&st, me.org_id, id).await?;
    if let Some(s) = &p.status {
        if !["draft", "open", "closed"].contains(&s.as_str()) {
            return Err(ApiError::bad_request("Status must be draft, open or closed."));
        }
    }
    if me.flags.on("approvals.jobs") && cur.status != "open" && p.status.as_deref() == Some("open")
        && !super::approvals::approved(&st, me.org_id, "job", id).await? {
        return Err(ApiError::forbidden("This job needs its approvals before it opens. Ask for approval on the job."));
    }
    let mut tx = st.pool.begin().await?;
    let reopening = cur.status == "closed" && p.status.as_deref().map(|s| s != "closed").unwrap_or(false);
    if reopening {
        // Reopening counts against the plan's open-job limit like a new job.
        super::lock_org(&mut tx, me.org_id).await?;
        let (open,): (i64,) = sqlx::query_as("SELECT count(*) FROM jobs WHERE org_id=$1 AND status <> 'closed'").bind(me.org_id).fetch_one(&mut *tx).await?;
        let max = me.flags.int("limits.max_jobs", 1000);
        if open >= max {
            return Err(ApiError::limit(format!("Your plan allows {max} open jobs. Close one or move to a bigger plan.")));
        }
    }
    let scoring_changed = p.description.is_some() || p.required_skills.is_some() || p.nice_skills.is_some()
        || p.min_years.is_some() || p.location.is_some() || p.remote.is_some();
    let job: JobRow = sqlx::query_as(&format!(
        "UPDATE jobs SET title=$3, description=$4, required_skills=$5, nice_skills=$6, min_years=$7, location=$8, remote=$9,
           employment_type=$10, status=$11, on_careers_page=$12, updated_at=now()
         WHERE id=$1 AND org_id=$2 RETURNING {JOB_COLS}"
    ))
    .bind(id).bind(me.org_id)
    .bind(p.title.unwrap_or(cur.title.clone()))
    .bind(p.description.unwrap_or(cur.description.clone()))
    .bind(p.required_skills.map(clean_skills).unwrap_or(cur.required_skills.clone()))
    .bind(p.nice_skills.map(clean_skills).unwrap_or(cur.nice_skills.clone()))
    .bind(p.min_years.unwrap_or(cur.min_years))
    .bind(p.location.unwrap_or(cur.location.clone()))
    .bind(p.remote.unwrap_or(cur.remote))
    .bind(p.employment_type.unwrap_or(cur.employment_type.clone()))
    .bind(p.status.unwrap_or(cur.status.clone()))
    .bind(p.on_careers_page.unwrap_or(cur.on_careers_page))
    .fetch_one(&mut *tx)
    .await?;
    for (col, v) in [("department", &p.department), ("hiring_manager", &p.hiring_manager)] {
        if let Some(v) = v {
            let v = v.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(|s| s.chars().take(200).collect::<String>());
            sqlx::query(&format!("UPDATE jobs SET {col}=$3 WHERE id=$1 AND org_id=$2")).bind(id).bind(me.org_id).bind(v).execute(&mut *tx).await?;
        }
    }
    tx.commit().await?;
    audit::log(&st.pool, me.org_id, Some(me.id), "job.updated", "job", Some(id.to_string()), json!({ "rescored": scoring_changed })).await?;
    if scoring_changed {
        rescore_job(&st, &job).await?;
    }
    Ok(Json(job))
}

pub async fn delete(State(st): State<AppState>, me: CurrentUser, Path(id): Path<Uuid>) -> ApiResult<Json<Value>> {
    me.require(Role::Admin)?;
    let recs = crate::routes::recordings::ids_for_job(&st, me.org_id, id).await?;
    let r = sqlx::query("DELETE FROM jobs WHERE id=$1 AND org_id=$2").bind(id).bind(me.org_id).execute(&st.pool).await?;
    if r.rows_affected() == 0 {
        return Err(ApiError::not_found("Job"));
    }
    crate::routes::recordings::delete_files(&st, me.org_id, &recs).await;
    audit::log(&st.pool, me.org_id, Some(me.id), "job.deleted", "job", Some(id.to_string()), json!({})).await?;
    Ok(Json(json!({ "deleted": true })))
}

/// Score every applicant for a job again (after the JD changes).
pub async fn rescore_job(st: &AppState, job: &JobRow) -> ApiResult<usize> {
    let rows: Vec<(Uuid, crate::rows::CandidateRow)> = {
        let cands: Vec<crate::rows::CandidateRow> = sqlx::query_as(&format!(
            "SELECT {} FROM candidates c WHERE c.org_id=$1 AND c.id IN (SELECT candidate_id FROM applications WHERE job_id=$2)",
            CANDIDATE_COLS.split(", ").map(|c| format!("c.{c}")).collect::<Vec<_>>().join(", ")
        ))
        .bind(job.org_id).bind(job.id).fetch_all(&st.pool).await?;
        cands.into_iter().map(|c| (c.id, c)).collect()
    };
    let core_job = job.to_core();
    for (cid, c) in &rows {
        let s = hr_core::scoring::score(&core_job, &c.to_core());
        sqlx::query("UPDATE applications SET score=$1, score_detail=$2, updated_at=now() WHERE job_id=$3 AND candidate_id=$4")
            .bind(s.score).bind(json!(s)).bind(job.id).bind(cid).execute(&st.pool).await?;
    }
    Ok(rows.len())
}

pub async fn rescore(State(st): State<AppState>, me: CurrentUser, Path(id): Path<Uuid>) -> ApiResult<Json<Value>> {
    me.require(Role::Recruiter)?;
    let job = crate::intake::load_job(&st, me.org_id, id).await?;
    let n = rescore_job(&st, &job).await?;
    Ok(Json(json!({ "rescored": n })))
}

#[derive(Deserialize)]
pub struct RankQuery {
    pub stage: Option<String>,
    pub min_score: Option<f64>,
    pub q: Option<String>,
}

#[derive(Serialize, sqlx::FromRow)]
pub struct RankedApp {
    pub application_id: Uuid,
    pub candidate_id: Uuid,
    pub stage: String,
    pub score: f64,
    pub score_detail: Value,
    pub name: String,
    pub email: Option<String>,
    pub phone: Option<String>,
    pub location: Option<String>,
    pub years_experience: Option<f64>,
    pub skills: Vec<String>,
    pub source: String,
    pub profile_url: Option<String>,
    pub open_to_work: bool,
    pub consent: bool,
    pub applied_at: chrono::DateTime<chrono::Utc>,
    #[sqlx(skip)]
    pub hidden: bool,
}

pub async fn ranked_for(st: &AppState, me: &CurrentUser, job_id: Uuid, q: &RankQuery) -> ApiResult<Vec<RankedApp>> {
    let _ = crate::intake::load_job(st, me.org_id, job_id).await?;
    let search = q.q.as_ref().map(|s| format!("%{}%", s.trim().to_lowercase()));
    let mut rows: Vec<RankedApp> = sqlx::query_as(
        "SELECT a.id AS application_id, c.id AS candidate_id, a.stage, a.score, a.score_detail, c.name, c.email, c.phone, c.location,
                c.years_experience, c.skills, c.source, c.profile_url, c.open_to_work, c.consent, a.created_at AS applied_at
         FROM applications a JOIN candidates c ON c.id = a.candidate_id
         WHERE a.org_id=$1 AND a.job_id=$2 AND ($3::text IS NULL OR a.stage=$3) AND ($4::float8 IS NULL OR a.score >= $4)
           AND ($5::text IS NULL OR lower(c.name) LIKE $5 OR lower(coalesce(c.email,'')) LIKE $5 OR array_to_string(c.skills,' ') LIKE $5)
         ORDER BY a.score DESC, a.created_at",
    )
    .bind(me.org_id).bind(job_id).bind(&q.stage).bind(q.min_score).bind(search)
    .fetch_all(&st.pool)
    .await?;
    if me.flags.on("screening.blind_mode") {
        for r in rows.iter_mut().filter(|r| r.stage == "New") {
            blind(r);
        }
    }
    Ok(rows)
}

/// Blind screening: hide who the person is until they are moved past New.
pub fn blind(r: &mut RankedApp) {
    r.name = format!("Candidate {}", &r.candidate_id.to_string()[..6].to_uppercase());
    r.email = None;
    r.phone = None;
    r.profile_url = None;
    r.hidden = true;
}

pub async fn applications(State(st): State<AppState>, me: CurrentUser, Path(id): Path<Uuid>, Query(q): Query<RankQuery>) -> ApiResult<Json<Vec<RankedApp>>> {
    Ok(Json(ranked_for(&st, &me, id, &q).await?))
}
