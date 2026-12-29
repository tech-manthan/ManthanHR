//! The public careers page: no sign-in. Shows a company's open jobs and
//! takes applications, with the applicant's consent recorded.

use crate::error::{ApiError, ApiResult};
use crate::flags;
use crate::intake::{self, Context};
use crate::rows::{JobRow, OrgRow, JOB_COLS, ORG_COLS};
use crate::routes::auth::valid_email;
use crate::state::AppState;
use axum::extract::{Multipart, Path, State};
use axum::Json;
use serde_json::{json, Value};
use std::collections::HashMap;
use uuid::Uuid;

async fn org_by_slug(st: &AppState, slug: &str) -> ApiResult<(OrgRow, flags::Resolved)> {
    let org: OrgRow = sqlx::query_as(&format!("SELECT {ORG_COLS} FROM orgs WHERE slug=$1"))
        .bind(slug).fetch_optional(&st.pool).await?.ok_or_else(|| ApiError::not_found("Careers page"))?;
    let f = flags::resolve(&st.pool, &st.flags, org.id, &org.plan, None).await?;
    if !f.on("intake.careers_page") {
        return Err(ApiError::not_found("Careers page"));
    }
    Ok((org, f))
}

/// The company as its careers page shows it, with its own logo and
/// without the ManthanHR name when its plan allows white-label.
async fn company_json(st: &AppState, org: &OrgRow, f: &flags::Resolved) -> ApiResult<Value> {
    let (logo, hide): (Option<String>, bool) = sqlx::query_as("SELECT logo_key, hide_powered_by FROM orgs WHERE id=$1").bind(org.id).fetch_one(&st.pool).await?;
    let wl = f.on("branding.white_label");
    Ok(json!({
        "name": org.name, "about": org.about, "brand_color": org.brand_color, "slug": org.slug,
        "logo_url": (wl && logo.is_some()).then(|| format!("/api/v1/public/logo/{}", org.slug)),
        "hide_powered_by": wl && hide,
        "languages": f.list("careers.languages").into_iter().filter(|l| matches!(l.as_str(), "en" | "hi")).collect::<Vec<_>>(),
    }))
}

fn public_job(j: &JobRow) -> Value {
    json!({
        "id": j.id, "title": j.title, "description": j.description, "location": j.location, "remote": j.remote,
        "employment_type": j.employment_type, "min_years": j.min_years, "skills": j.required_skills, "posted_at": j.created_at,
    })
}

async fn open_jobs(st: &AppState, org_id: Uuid) -> ApiResult<Vec<JobRow>> {
    Ok(sqlx::query_as(&format!("SELECT {JOB_COLS} FROM jobs WHERE org_id=$1 AND status='open' AND on_careers_page ORDER BY created_at DESC"))
        .bind(org_id).fetch_all(&st.pool).await?)
}

pub async fn careers(State(st): State<AppState>, Path(slug): Path<String>) -> ApiResult<Json<Value>> {
    let (org, f) = org_by_slug(&st, &slug).await?;
    let jobs = open_jobs(&st, org.id).await?;
    let (page,): (Value,) = sqlx::query_as("SELECT careers_page FROM orgs WHERE id=$1").bind(org.id).fetch_one(&st.pool).await?;
    Ok(Json(json!({
        "company": company_json(&st, &org, &f).await?,
        "jobs": jobs.iter().map(public_job).collect::<Vec<_>>(),
        "blocks": if f.on("careers.builder") { page["blocks"].clone() } else { json!([]) },
    })))
}

pub async fn careers_job(State(st): State<AppState>, Path((slug, job_id)): Path<(String, Uuid)>) -> ApiResult<Json<Value>> {
    let (org, f) = org_by_slug(&st, &slug).await?;
    let job = open_jobs(&st, org.id).await?.into_iter().find(|j| j.id == job_id).ok_or_else(|| ApiError::not_found("Job"))?;
    Ok(Json(json!({
        "company": company_json(&st, &org, &f).await?,
        "job": public_job(&job),
        "schema_org": super::boards::json_ld(&st, &org, &job),
        "questions": if f.on("careers.builder") { json!(super::careers_page::questions_for(&st, org.id, job.id).await?) } else { json!([]) },
        "whatsapp": crate::flags::resolve(&st.pool, &st.flags, org.id, &org.plan, None).await?.on("outreach.whatsapp"),
        "consent_text": org.consent_text,
        "privacy_email": org.privacy_email,
    })))
}

pub async fn apply(State(st): State<AppState>, ip: crate::limit::ClientIp, Path((slug, job_id)): Path<(String, Uuid)>, mut mp: Multipart) -> ApiResult<Json<Value>> {
    st.limits.hit(&format!("apply:{}", ip.0), 20, std::time::Duration::from_secs(60 * 60))?;
    let (org, f) = org_by_slug(&st, &slug).await?;
    let _job = open_jobs(&st, org.id).await?.into_iter().find(|j| j.id == job_id).ok_or_else(|| ApiError::not_found("Job"))?;
    let max = f.int("limits.max_upload_mb", 20).max(1) as usize * 1024 * 1024;

    let mut fields: HashMap<String, String> = HashMap::new();
    let mut file: Option<(String, Vec<u8>)> = None;
    while let Some(field) = mp.next_field().await.map_err(|e| ApiError::bad_request(format!("Upload failed: {e}")))? {
        let name = field.name().unwrap_or("").to_string();
        if let Some(fname) = field.file_name().map(String::from) {
            let bytes = field.bytes().await.map_err(|e| ApiError::bad_request(format!("Upload failed: {e}")))?;
            if bytes.len() > max {
                return Err(ApiError::bad_request(format!("Your resume is larger than {} MB.", max / 1024 / 1024)));
            }
            if name == "resume" { file = Some((fname, bytes.to_vec())); }
        } else {
            let v = field.text().await.map_err(|e| ApiError::bad_request(e.to_string()))?;
            if fields.len() >= 60 { return Err(ApiError::bad_request("Too many form fields.")); }
            fields.insert(name.chars().take(40).collect(), v.chars().take(2000).collect());
        }
    }
    // A hidden field people never see; bots tend to fill it in.
    if fields.get("website").map(|v| !v.trim().is_empty()).unwrap_or(false) {
        return Ok(Json(json!({ "ok": true })));
    }
    let get = |k: &str| fields.get(k).map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
    let name = get("name").ok_or_else(|| ApiError::bad_request("Please enter your name."))?;
    let email = get("email").map(|e| e.to_lowercase()).ok_or_else(|| ApiError::bad_request("Please enter your email."))?;
    if !valid_email(&email) {
        return Err(ApiError::bad_request("That email address doesn't look right."));
    }
    if get("consent").as_deref() != Some("true") {
        return Err(ApiError::bad_request("Please agree to the privacy notice so the company can consider your application."));
    }
    let answers = if f.on("careers.builder") {
        let qs = super::careers_page::questions_for(&st, org.id, job_id).await?;
        super::careers_page::read_answers(&qs, |k| get(k)).map_err(ApiError::bad_request)?
    } else { vec![] };
    let (fname, bytes) = file.ok_or_else(|| ApiError::bad_request("Please attach your resume."))?;
    if !hr_core::extract::is_resume_file(std::path::Path::new(&fname)) {
        return Err(ApiError::bad_request("Attach your resume as a PDF, Word (.docx), RTF or text file."));
    }
    // Which job board sent the person, from the feed's ?source= link.
    let source = match get("source").as_deref().and_then(super::boards::clean_source) {
        Some(s) if s != "careers" && s != "careers_page" => format!("job_board:{s}"),
        _ => "careers_page".into(),
    };
    let whatsapp_ok = get("whatsapp_opt_in").as_deref() == Some("true") && f.on("outreach.whatsapp");
    let cx = Context {
        org_id: org.id,
        user_id: None,
        job_id: Some(job_id),
        source,
        source_id: None,
        auto_merge: f.on("dedupe.auto_merge"),
        webhook: f.on("integrations.webhook").then(|| f.str("integrations.webhook_url")),
        consent_text: Some(org.consent_text.clone()),
    };
    let extra = hr_core::CandidateInput {
        name,
        email: Some(email),
        phone: get("phone"),
        location: get("location"),
        profile_url: get("profile_url").filter(|u| u.starts_with("https://") || u.starts_with("http://")),
        consent: true,
        ..Default::default()
    };
    let r = intake::ingest_file(&st, &cx, &fname, bytes, Some(extra)).await?;
    if r.outcome == intake::Outcome::Failed {
        return Err(ApiError::bad_request("We couldn't read your resume file. Please try a PDF or Word file."));
    }
    if let (false, Some(cid)) = (answers.is_empty(), r.candidate_id) {
        sqlx::query("UPDATE applications SET answers=$1 WHERE job_id=$2 AND candidate_id=$3 AND org_id=$4")
            .bind(json!(answers)).bind(job_id).bind(cid).bind(org.id).execute(&st.pool).await?;
    }
    if let (Some(code), Some(cid), true) = (get("ref"), r.candidate_id, f.on("referrals.program")) {
        super::referrals::credit_link(&st, org.id, &code, cid, job_id, r.outcome).await?;
    }
    if let (true, Some(cid)) = (whatsapp_ok, r.candidate_id) {
        sqlx::query("UPDATE candidates SET whatsapp_opt_in=true, whatsapp_opt_in_at=now(), whatsapp_opt_in_how='ticked the box on the careers page' WHERE id=$1 AND org_id=$2")
            .bind(cid).bind(org.id).execute(&st.pool).await?;
    }
    // The person's own page, where they can follow this application.
    let status_link = match (f.on("candidates.self_service"), r.candidate_id) {
        (true, Some(cid)) => Some(super::selfservice::new_link(&st, org.id, cid).await?),
        _ => None,
    };
    Ok(Json(json!({ "ok": true, "message": format!("Thanks for applying to {}. The team will be in touch.", org.name), "status_link": status_link })))
}
