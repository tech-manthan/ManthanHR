//! The candidate's own page (flag `candidates.self_service`): where their
//! applications stand, upcoming interviews, tests and offers waiting for
//! them, booking an interview time, sending a newer resume, and asking the
//! company to delete, export or correct their data.
//!
//! Each person gets a private link (`/me#<token>`) when they apply on the
//! careers page, or from HR. The app shows the link; it never emails it.

use crate::auth::{CurrentUser, Role};
use crate::error::{ApiError, ApiResult};
use crate::intake::{self, Context};
use crate::state::AppState;
use crate::{audit, flags};
use axum::extract::{Multipart, Path, State};
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

const LINK_DAYS: i32 = 180;

pub fn hash(t: &str) -> String { crate::mailoauth::hash(t) }

/// Make a self-service link for a candidate.
pub async fn new_link(st: &AppState, org: Uuid, candidate: Uuid) -> ApiResult<String> {
    let token = format!("hrc_{}", crate::mailoauth::random_text(32));
    sqlx::query("INSERT INTO candidate_links (id, org_id, candidate_id, token_hash, expires_at) VALUES ($1,$2,$3,$4, now() + make_interval(days => $5))")
        .bind(Uuid::new_v4()).bind(org).bind(candidate).bind(hash(&token)).bind(LINK_DAYS).execute(&st.pool).await?;
    Ok(format!("{}/me#{token}", st.settings.public_url.trim_end_matches('/')))
}

pub async fn link_for(State(st): State<AppState>, me: CurrentUser, Path(id): Path<Uuid>) -> ApiResult<Json<Value>> {
    me.require(Role::Recruiter)?;
    me.require_flag("candidates.self_service")?;
    let ok: Option<(Uuid,)> = sqlx::query_as("SELECT id FROM candidates WHERE id=$1 AND org_id=$2").bind(id).bind(me.org_id).fetch_optional(&st.pool).await?;
    if ok.is_none() { return Err(ApiError::not_found("Candidate")); }
    let link = new_link(&st, me.org_id, id).await?;
    audit::log(&st.pool, me.org_id, Some(me.id), "candidate.self_service_link", "candidate", Some(id.to_string()), json!({})).await?;
    Ok(Json(json!({ "link": link, "expires_in_days": LINK_DAYS })))
}

struct Who { org: Uuid, candidate: Uuid, plan: String }

async fn who(st: &AppState, ip: &str, token: &str) -> ApiResult<Who> {
    st.limits.hit(&format!("me:{ip}"), 120, std::time::Duration::from_secs(3600))?;
    if !token.starts_with("hrc_") || token.len() > 200 { return Err(ApiError::not_found("Page")); }
    let r: Option<(Uuid, Uuid, String)> = sqlx::query_as(
        "UPDATE candidate_links l SET last_used_at=now() FROM orgs o WHERE l.token_hash=$1 AND l.expires_at > now() AND o.id=l.org_id
         RETURNING l.org_id, l.candidate_id, o.plan")
        .bind(hash(token)).fetch_optional(&st.pool).await?;
    let (org, candidate, plan) = r.ok_or_else(|| ApiError::not_found("Page"))?;
    let f = flags::resolve(&st.pool, &st.flags, org, &plan, None).await?;
    if !f.on("candidates.self_service") { return Err(ApiError::not_found("Page")); }
    Ok(Who { org, candidate, plan })
}

/// What a stage means to the person, without the company's own words.
pub fn plain_status(stage: &str) -> &'static str {
    match stage.to_lowercase().as_str() {
        "new" => "Received",
        "shortlisted" | "contacted" => "Being reviewed",
        "interview" => "Interviewing",
        "offer" => "Offer stage",
        "hired" => "Hired",
        "rejected" => "Not going ahead",
        _ => "In progress",
    }
}

#[derive(Deserialize)]
pub struct TokenIn {
    pub token: String,
}

pub async fn page(State(st): State<AppState>, ip: crate::limit::ClientIp, Json(b): Json<TokenIn>) -> ApiResult<Json<Value>> {
    let w = who(&st, &ip.0, &b.token).await?;
    let (name, email): (String, Option<String>) = sqlx::query_as("SELECT name, email FROM candidates WHERE id=$1").bind(w.candidate).fetch_one(&st.pool).await?;
    let (company, color, privacy): (String, String, String) = sqlx::query_as("SELECT name, brand_color, privacy_email FROM orgs WHERE id=$1").bind(w.org).fetch_one(&st.pool).await?;
    let (no_other,): (bool,) = sqlx::query_as("SELECT no_other_jobs FROM candidates WHERE id=$1").bind(w.candidate).fetch_one(&st.pool).await?;
    let apps: Vec<(Uuid, String, String, chrono::DateTime<chrono::Utc>)> = sqlx::query_as(
        "SELECT a.id, j.title, a.stage, a.created_at FROM applications a JOIN jobs j ON j.id=a.job_id WHERE a.candidate_id=$1 AND a.org_id=$2 ORDER BY a.created_at DESC")
        .bind(w.candidate).bind(w.org).fetch_all(&st.pool).await?;
    let ivs: Vec<(Uuid, String, chrono::DateTime<chrono::Utc>, i32, String, String)> = sqlx::query_as(
        "SELECT i.id, i.title, i.starts_at, i.duration_min, i.mode, i.location FROM interviews i JOIN applications a ON a.id=i.application_id
         WHERE a.candidate_id=$1 AND i.org_id=$2 AND i.status='scheduled' AND i.starts_at > now() - interval '2 hours' ORDER BY i.starts_at")
        .bind(w.candidate).bind(w.org).fetch_all(&st.pool).await?;
    let bookings: Vec<(String, chrono::DateTime<chrono::Utc>)> = sqlx::query_as(
        "SELECT b.title, b.expires_at FROM booking_invites b JOIN applications a ON a.id=b.application_id
         WHERE a.candidate_id=$1 AND b.org_id=$2 AND b.status='open' AND b.expires_at > now()")
        .bind(w.candidate).bind(w.org).fetch_all(&st.pool).await?;
    let tests: Vec<(String, String, chrono::DateTime<chrono::Utc>)> = sqlx::query_as(
        "SELECT s.name, i.status, i.expires_at FROM assessment_invites i JOIN assessments s ON s.id=i.assessment_id JOIN applications a ON a.id=i.application_id
         WHERE a.candidate_id=$1 AND i.org_id=$2 AND i.status <> 'submitted' AND i.expires_at > now()")
        .bind(w.candidate).bind(w.org).fetch_all(&st.pool).await?;
    let requests: Vec<(String, String, String, chrono::DateTime<chrono::Utc>)> = sqlx::query_as(
        "SELECT kind, status, reply, created_at FROM data_requests WHERE candidate_id=$1 AND org_id=$2 ORDER BY created_at DESC LIMIT 20")
        .bind(w.candidate).bind(w.org).fetch_all(&st.pool).await?;
    let _ = w.plan;
    Ok(Json(json!({
        "name": name, "email": email, "company": company, "brand_color": color, "privacy_email": privacy, "other_jobs": !no_other,
        "applications": apps.iter().map(|a| json!({ "id": a.0, "job": a.1, "status": plain_status(&a.2), "applied_at": a.3 })).collect::<Vec<_>>(),
        "interviews": ivs.iter().map(|i| json!({ "id": i.0, "title": i.1, "starts_at": i.2, "duration_min": i.3, "mode": i.4, "location": i.5 })).collect::<Vec<_>>(),
        "booking_waiting": bookings.iter().map(|b| json!({ "title": b.0, "until": b.1 })).collect::<Vec<_>>(),
        "tests_waiting": tests.iter().map(|t| json!({ "name": t.0, "status": t.1, "until": t.2 })).collect::<Vec<_>>(),
        "requests": requests.iter().map(|r| json!({ "kind": r.0, "status": r.1, "reply": r.2, "at": r.3 })).collect::<Vec<_>>(),
    })))
}

#[derive(Deserialize)]
pub struct RequestIn {
    pub token: String,
    pub kind: String,
    pub note: Option<String>,
}

pub async fn ask(State(st): State<AppState>, ip: crate::limit::ClientIp, Json(b): Json<RequestIn>) -> ApiResult<Json<Value>> {
    let w = who(&st, &ip.0, &b.token).await?;
    if !["delete", "export", "correct", "reschedule", "other"].contains(&b.kind.as_str()) { return Err(ApiError::bad_request("Pick what you'd like.")); }
    let note: String = b.note.unwrap_or_default().trim().chars().take(2000).collect();
    if (b.kind == "correct" || b.kind == "reschedule" || b.kind == "other") && note.is_empty() { return Err(ApiError::bad_request("Say a little about what you'd like.")); }
    let (open,): (i64,) = sqlx::query_as("SELECT count(*) FROM data_requests WHERE candidate_id=$1 AND status='open'").bind(w.candidate).fetch_one(&st.pool).await?;
    if open >= 5 { return Err(ApiError::bad_request("You already have requests waiting. The company will answer them first.")); }
    let (name,): (String,) = sqlx::query_as("SELECT name FROM candidates WHERE id=$1").bind(w.candidate).fetch_one(&st.pool).await?;
    let id = Uuid::new_v4();
    sqlx::query("INSERT INTO data_requests (id, org_id, candidate_id, candidate_name, kind, note) VALUES ($1,$2,$3,$4,$5,$6)")
        .bind(id).bind(w.org).bind(w.candidate).bind(&name).bind(&b.kind).bind(&note).execute(&st.pool).await?;
    audit::log(&st.pool, w.org, None, "candidate.request", "candidate", Some(w.candidate.to_string()), json!({ "kind": b.kind })).await?;
    Ok(Json(json!({ "ok": true, "message": "Sent. The company will reply here." })))
}

#[derive(Deserialize)]
pub struct OtherJobs { pub token: String, pub ok: bool }

/// The person says whether the company may email them about other jobs.
pub async fn other_jobs(State(st): State<AppState>, ip: crate::limit::ClientIp, Json(b): Json<OtherJobs>) -> ApiResult<Json<Value>> {
    let w = who(&st, &ip.0, &b.token).await?;
    sqlx::query("UPDATE candidates SET no_other_jobs=$1, no_other_jobs_at=now() WHERE id=$2 AND org_id=$3").bind(!b.ok).bind(w.candidate).bind(w.org).execute(&st.pool).await?;
    audit::log(&st.pool, w.org, None, if b.ok { "candidate.other_jobs_ok" } else { "candidate.no_other_jobs" }, "candidate", Some(w.candidate.to_string()), json!({})).await?;
    Ok(Json(json!({ "ok": true, "other_jobs": b.ok })))
}

/// The person sends a newer resume. It's read and merged into their
/// profile, and their applications are scored again.
pub async fn new_resume(State(st): State<AppState>, ip: crate::limit::ClientIp, mut mp: Multipart) -> ApiResult<Json<Value>> {
    let mut token = String::new();
    let mut file: Option<(String, Vec<u8>)> = None;
    while let Some(field) = mp.next_field().await.map_err(|e| ApiError::bad_request(format!("Upload failed: {e}")))? {
        let name = field.name().unwrap_or("").to_string();
        if let Some(fname) = field.file_name().map(String::from) {
            let bytes = field.bytes().await.map_err(|e| ApiError::bad_request(format!("Upload failed: {e}")))?;
            if bytes.len() > 20 * 1024 * 1024 { return Err(ApiError::bad_request("Your resume is larger than 20 MB.")); }
            if name == "resume" { file = Some((fname, bytes.to_vec())); }
        } else if name == "token" {
            token = field.text().await.map_err(|e| ApiError::bad_request(e.to_string()))?.chars().take(200).collect();
        }
    }
    let w = who(&st, &ip.0, &token).await?;
    st.limits.hit(&format!("me-resume:{}", w.candidate), 10, std::time::Duration::from_secs(24 * 3600))?;
    let (fname, bytes) = file.ok_or_else(|| ApiError::bad_request("Attach your resume."))?;
    if !hr_core::extract::is_resume_file(std::path::Path::new(&fname)) { return Err(ApiError::bad_request("Attach your resume as a PDF, Word (.docx), RTF or text file.")); }
    let (name, email, phone): (String, Option<String>, Option<String>) = sqlx::query_as("SELECT name, email, phone FROM candidates WHERE id=$1").bind(w.candidate).fetch_one(&st.pool).await?;
    if email.is_none() && phone.is_none() { return Err(ApiError::bad_request("Please send your new resume to the company directly.")); }
    let cx = Context { org_id: w.org, user_id: None, job_id: None, source: "self_service".into(), source_id: None, auto_merge: true, webhook: None, consent_text: None };
    // Their own email and phone keep the file on their own profile.
    let extra = hr_core::CandidateInput { name, email: email.clone(), phone: phone.clone(), source_ref: "self_service".into(), ..Default::default() };
    let r = intake::ingest_file(&st, &cx, &fname, bytes, Some(extra)).await?;
    if r.candidate_id != Some(w.candidate) {
        return Err(ApiError::bad_request("We couldn't add that resume to your profile. Please ask the company."));
    }
    let jobs: Vec<crate::rows::JobRow> = sqlx::query_as(&format!("SELECT {} FROM jobs WHERE id IN (SELECT job_id FROM applications WHERE candidate_id=$1)", crate::rows::JOB_COLS))
        .bind(w.candidate).fetch_all(&st.pool).await?;
    for j in &jobs { crate::db::with_org(Some(w.org), super::jobs::rescore_job(&st, j)).await?; }
    Ok(Json(json!({ "ok": true, "message": "Thanks. Your profile now has your new resume." })))
}

// ---------- HR's side of the requests ----------

pub async fn list_requests(State(st): State<AppState>, me: CurrentUser) -> ApiResult<Json<Value>> {
    me.require(Role::Recruiter)?;
    let rows: Vec<(Uuid, Option<Uuid>, String, String, String, String, String, chrono::DateTime<chrono::Utc>)> = sqlx::query_as(
        "SELECT id, candidate_id, candidate_name, kind, note, status, reply, created_at FROM data_requests WHERE org_id=$1 ORDER BY status='open' DESC, created_at DESC LIMIT 500")
        .bind(me.org_id).fetch_all(&st.pool).await?;
    Ok(Json(json!({ "requests": rows.iter().map(|r| json!({ "id": r.0, "candidate_id": r.1, "name": r.2, "kind": r.3, "note": r.4, "status": r.5, "reply": r.6, "created_at": r.7 })).collect::<Vec<_>>() })))
}

#[derive(Deserialize)]
pub struct Close {
    pub status: String,
    pub reply: Option<String>,
}

pub async fn close_request(State(st): State<AppState>, me: CurrentUser, Path(id): Path<Uuid>, Json(b): Json<Close>) -> ApiResult<Json<Value>> {
    me.require(Role::Admin)?;
    if !["done", "refused"].contains(&b.status.as_str()) { return Err(ApiError::bad_request("Mark it done or refused.")); }
    let reply: String = b.reply.unwrap_or_default().trim().chars().take(2000).collect();
    if b.status == "refused" && reply.is_empty() { return Err(ApiError::bad_request("Say why, so the person knows.")); }
    let r = sqlx::query("UPDATE data_requests SET status=$3, reply=$4, closed_at=now(), closed_by=$5,
                         candidate_name = CASE WHEN kind='delete' AND $3='done' THEN '(deleted)' ELSE candidate_name END
                         WHERE id=$1 AND org_id=$2 AND status='open'")
        .bind(id).bind(me.org_id).bind(&b.status).bind(&reply).bind(me.id).execute(&st.pool).await?;
    if r.rows_affected() == 0 { return Err(ApiError::conflict("That request is already closed.")); }
    audit::log(&st.pool, me.org_id, Some(me.id), &format!("data_request.{}", b.status), "data_request", Some(id.to_string()), json!({})).await?;
    Ok(Json(json!({ "ok": true })))
}

/// Everything ManthanHR keeps about one person, for a data export request.
pub async fn export_person(State(st): State<AppState>, me: CurrentUser, Path(id): Path<Uuid>) -> ApiResult<Json<Value>> {
    me.require(Role::Admin)?;
    let c: Option<Value> = sqlx::query_scalar(
        "SELECT to_jsonb(c) - 'email_norm' - 'phone_norm' - 'notes' FROM candidates c WHERE id=$1 AND org_id=$2")
        .bind(id).bind(me.org_id).fetch_optional(&st.pool).await?;
    let c = c.ok_or_else(|| ApiError::not_found("Candidate"))?;
    let q = |sql: &'static str| sqlx::query_scalar::<_, Option<Value>>(sql).bind(id).bind(me.org_id);
    let apps = q("SELECT jsonb_agg(jsonb_build_object('job', j.title, 'stage', a.stage, 'applied_at', a.created_at, 'answers', a.answers)) FROM applications a JOIN jobs j ON j.id=a.job_id WHERE a.candidate_id=$1 AND a.org_id=$2").fetch_one(&st.pool).await?;
    let files = q("SELECT jsonb_agg(jsonb_build_object('filename', filename, 'added_at', created_at)) FROM candidate_files WHERE candidate_id=$1 AND org_id=$2").fetch_one(&st.pool).await?;
    let sources = q("SELECT jsonb_agg(jsonb_build_object('source', source, 'at', created_at)) FROM candidate_sources WHERE candidate_id=$1 AND org_id=$2").fetch_one(&st.pool).await?;
    let ivs = q("SELECT jsonb_agg(jsonb_build_object('title', i.title, 'starts_at', i.starts_at, 'mode', i.mode)) FROM interviews i JOIN applications a ON a.id=i.application_id WHERE a.candidate_id=$1 AND i.org_id=$2").fetch_one(&st.pool).await?;
    audit::log(&st.pool, me.org_id, Some(me.id), "candidate.exported", "candidate", Some(id.to_string()), json!({})).await?;
    Ok(Json(json!({ "profile": c, "applications": apps, "files": files, "sources": sources, "interviews": ivs,
        "note": "Interview notes and scorecards are the company's own assessments; ask the company if you need them." })))
}

// ---------- Booking an interview time ----------

#[derive(Deserialize)]
pub struct BookingIn {
    pub title: Option<String>,
    pub duration_min: Option<i32>,
    pub mode: Option<String>,
    pub location: Option<String>,
    #[serde(default)]
    pub interviewer_ids: Vec<Uuid>,
    pub slots: Vec<chrono::DateTime<chrono::Utc>>,
}

/// Offer the candidate some times; they pick one from a private link.
pub async fn offer_times(State(st): State<AppState>, me: CurrentUser, Path(app): Path<Uuid>, Json(b): Json<BookingIn>) -> ApiResult<Json<Value>> {
    me.require(Role::Recruiter)?;
    me.require_flag("interviews.self_booking")?;
    me.require_flag("interviews.scheduling")?;
    let r: Option<(String, String)> = sqlx::query_as("SELECT c.name, j.title FROM applications a JOIN candidates c ON c.id=a.candidate_id JOIN jobs j ON j.id=a.job_id WHERE a.id=$1 AND a.org_id=$2")
        .bind(app).bind(me.org_id).fetch_optional(&st.pool).await?;
    let (cand, job) = r.ok_or_else(|| ApiError::not_found("Application"))?;
    let duration = b.duration_min.unwrap_or(45);
    if !(5..=480).contains(&duration) { return Err(ApiError::bad_request("Length must be between 5 and 480 minutes.")); }
    let mode = b.mode.unwrap_or_else(|| "video".into());
    if !["video", "phone", "in_person"].contains(&mode.as_str()) { return Err(ApiError::bad_request("Mode must be video, phone or in_person.")); }
    if b.slots.is_empty() || b.slots.len() > 20 { return Err(ApiError::bad_request("Offer between 1 and 20 times.")); }
    let now = chrono::Utc::now();
    let mut slots = b.slots.clone();
    slots.sort();
    slots.dedup();
    if slots.iter().any(|s| *s < now + chrono::Duration::minutes(30) || *s > now + chrono::Duration::days(90)) {
        return Err(ApiError::bad_request("Times must be from 30 minutes to 90 days from now."));
    }
    // Interviewers are checked first, so nobody outside the company is looked up.
    for uid in &b.interviewer_ids {
        let ok: Option<(String, bool)> = sqlx::query_as("SELECT role, active FROM users WHERE id=$1 AND org_id=$2").bind(uid).bind(me.org_id).fetch_optional(&st.pool).await?;
        if !matches!(ok, Some((r, true)) if Role::parse(&r).map(|r| r >= Role::Interviewer).unwrap_or(false)) {
            return Err(ApiError::bad_request("Each interviewer must be on your team with the interviewer role or higher."));
        }
    }
    // Leave out times when the people taking part already have an interview.
    let mut team = b.interviewer_ids.clone();
    team.push(me.id);
    // And times their own calendars (when connected) show as busy.
    let cal = crate::routes::calendar::busy_blocks(&st, &me.flags, me.org_id, &team, slots[0], *slots.last().unwrap() + chrono::Duration::minutes(duration as i64)).await;
    let mut free = vec![];
    let mut calendar_busy = 0;
    for s in &slots {
        let end = *s + chrono::Duration::minutes(duration as i64);
        if crate::routes::calendar::clashes(&cal, *s, end) { calendar_busy += 1; continue; }
        let busy: Option<(i32,)> = sqlx::query_as(
            "SELECT 1 FROM interviews i JOIN interview_participants p ON p.interview_id=i.id
             WHERE i.org_id=$1 AND i.status='scheduled' AND p.user_id = ANY($2)
               AND i.starts_at < $4 AND i.starts_at + make_interval(mins => i.duration_min) > $3 LIMIT 1")
            .bind(me.org_id).bind(&team).bind(s).bind(end).fetch_optional(&st.pool).await?;
        if busy.is_none() { free.push(*s); }
    }
    if free.is_empty() {
        return Err(ApiError::bad_request(if calendar_busy > 0 { "Someone taking part is busy at each of those times, on their calendar or with another interview." } else { "Everyone taking part already has an interview at each of those times." }));
    }
    let token = format!("hrb_{}", crate::mailoauth::random_text(32));
    let id = Uuid::new_v4();
    let title = b.title.filter(|t| !t.trim().is_empty()).unwrap_or_else(|| format!("{job} interview with {cand}")).chars().take(200).collect::<String>();
    let mut tx = st.pool.begin().await?;
    sqlx::query("UPDATE booking_invites SET status='cancelled' WHERE application_id=$1 AND org_id=$2 AND status='open'").bind(app).bind(me.org_id).execute(&mut *tx).await?;
    sqlx::query("INSERT INTO booking_invites (id, org_id, application_id, title, duration_min, mode, location, interviewer_ids, token_hash, expires_at, created_by)
                 VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9, $10, $11)")
        .bind(id).bind(me.org_id).bind(app).bind(&title).bind(duration).bind(&mode).bind(b.location.unwrap_or_default().chars().take(300).collect::<String>())
        .bind(&b.interviewer_ids).bind(hash(&token)).bind(*free.last().unwrap()).bind(me.id).execute(&mut *tx).await?;
    for s in &free {
        sqlx::query("INSERT INTO booking_slots (id, org_id, invite_id, starts_at) VALUES ($1,$2,$3,$4)").bind(Uuid::new_v4()).bind(me.org_id).bind(id).bind(s).execute(&mut *tx).await?;
    }
    audit::log(&mut *tx, me.org_id, Some(me.id), "interview.times_offered", "application", Some(app.to_string()), json!({ "slots": free.len() })).await?;
    tx.commit().await?;
    Ok(Json(json!({ "link": format!("{}/book#{token}", st.settings.public_url.trim_end_matches('/')), "slots": free, "left_out": slots.len() - free.len(),
        "calendar_busy": calendar_busy, "calendars_unread": cal.unread.len() })))
}

async fn booking(st: &AppState, ip: &str, token: &str) -> ApiResult<(Uuid, Uuid, String, i32, String, String, Uuid, Vec<Uuid>, Uuid)> {
    st.limits.hit(&format!("book:{ip}"), 60, std::time::Duration::from_secs(3600))?;
    if !token.starts_with("hrb_") || token.len() > 200 { return Err(ApiError::not_found("Booking")); }
    let r: Option<(Uuid, Uuid, String, i32, String, String, Uuid, Vec<Uuid>, Uuid)> = sqlx::query_as(
        "SELECT id, org_id, title, duration_min, mode, location, application_id, interviewer_ids, created_by FROM booking_invites
         WHERE token_hash=$1 AND status='open' AND expires_at > now()")
        .bind(hash(token)).fetch_optional(&st.pool).await?;
    r.ok_or_else(|| ApiError::not_found("Booking"))
}

pub async fn booking_page(State(st): State<AppState>, ip: crate::limit::ClientIp, Json(b): Json<TokenIn>) -> ApiResult<Json<Value>> {
    let (id, org, title, dur, mode, loc, ..) = booking(&st, &ip.0, &b.token).await?;
    let slots: Vec<(Uuid, chrono::DateTime<chrono::Utc>)> = sqlx::query_as("SELECT id, starts_at FROM booking_slots WHERE invite_id=$1 AND starts_at > now() + interval '15 minutes' ORDER BY starts_at")
        .bind(id).fetch_all(&st.pool).await?;
    let (company,): (String,) = sqlx::query_as("SELECT name FROM orgs WHERE id=$1").bind(org).fetch_one(&st.pool).await?;
    Ok(Json(json!({ "company": company, "title": title, "duration_min": dur, "mode": mode, "location": loc,
        "slots": slots.iter().map(|s| json!({ "id": s.0, "starts_at": s.1 })).collect::<Vec<_>>() })))
}

#[derive(Deserialize)]
pub struct Pick {
    pub token: String,
    pub slot_id: Uuid,
}

/// The candidate picks a time: the interview is made as if the person who
/// offered the times had booked it, with all its usual consent steps.
pub async fn pick(State(st): State<AppState>, ip: crate::limit::ClientIp, Json(b): Json<Pick>) -> ApiResult<Json<Value>> {
    let (id, org, title, dur, mode, loc, app, interviewers, by) = booking(&st, &ip.0, &b.token).await?;
    let slot: Option<(chrono::DateTime<chrono::Utc>,)> = sqlx::query_as("SELECT starts_at FROM booking_slots WHERE id=$1 AND invite_id=$2 AND starts_at > now() + interval '15 minutes'")
        .bind(b.slot_id).bind(id).fetch_optional(&st.pool).await?;
    let (at,) = slot.ok_or_else(|| ApiError::bad_request("That time is no longer free. Pick another."))?;
    let host = crate::auth::as_user(&st, by).await?;
    // Calendars may have filled up since the times were offered.
    let mut team = interviewers.clone();
    team.push(by);
    let end = at + chrono::Duration::minutes(dur as i64);
    let cal = crate::routes::calendar::busy_blocks(&st, &host.flags, org, &team, at, end).await;
    if crate::routes::calendar::clashes(&cal, at, end) {
        sqlx::query("DELETE FROM booking_slots WHERE id=$1").bind(b.slot_id).execute(&st.pool).await?;
        return Err(ApiError::bad_request("That time is no longer free. Pick another."));
    }
    // Only one pick wins.
    let won = sqlx::query("UPDATE booking_invites SET status='booked' WHERE id=$1 AND status='open'").bind(id).execute(&st.pool).await?;
    if won.rows_affected() == 0 { return Err(ApiError::conflict("A time was already picked.")); }
    let made = crate::db::with_org(Some(org), super::interviews::create(State(st.clone()), host, Json(super::interviews::NewInterview {
        application_id: app, title: Some(title), starts_at: at, duration_min: Some(dur), mode: Some(mode), location: Some(loc),
        record: false, transcribe: false, agent_profile_id: None, scorecard_template_id: None, interviewers, observers: vec![],
    }))).await;
    let Json(v) = match made {
        Ok(v) => v,
        Err(e) => {
            sqlx::query("UPDATE booking_invites SET status='open' WHERE id=$1").bind(id).execute(&st.pool).await?;
            return Err(e);
        }
    };
    let iv: Option<Uuid> = v["id"].as_str().or(v["interview"]["id"].as_str()).and_then(|s| s.parse().ok());
    sqlx::query("UPDATE booking_invites SET interview_id=$2 WHERE id=$1").bind(id).bind(iv).execute(&st.pool).await?;
    let join = v["invites"].as_array().into_iter().flatten().find(|i| i["role"] == "candidate").and_then(|i| i["link"].as_str()).map(String::from);
    Ok(Json(json!({ "ok": true, "starts_at": at, "join_link": join })))
}

#[cfg(test)]
mod tests {
    #[test]
    fn people_see_plain_statuses() {
        assert_eq!(super::plain_status("Shortlisted"), "Being reviewed");
        assert_eq!(super::plain_status("Rejected"), "Not going ahead");
        assert_eq!(super::plain_status("Panel round 2"), "In progress");
    }
}
