//! Interviews: schedule, invite people, collect consent, join a LiveKit room,
//! and gather scorecards.
//!
//! Rules that matter:
//! - Nothing is recorded or transcribed unless every participant agreed. A
//!   person who says no can still join; recording just stays off.
//! - An AI agent in the room introduces itself with its announce text, and
//!   people are told about it before they agree.
//! - The server never emails invites. It hands back the links and a calendar
//!   file for HR to send themselves.

use crate::audit;
use crate::auth::{CurrentUser, Role};
use crate::error::{ApiError, ApiResult};
use crate::flags;
use crate::livekit;
use crate::state::AppState;
use axum::extract::{Path, Query, State};
use axum::http::header;
use axum::response::IntoResponse;
use axum::Json;
use chrono::{DateTime, Duration, Utc};
use rand::RngCore;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use uuid::Uuid;

fn new_invite() -> (String, String) {
    let mut raw = [0u8; 24];
    rand::thread_rng().fill_bytes(&mut raw);
    let t = format!("hri_{}", hex::encode(raw));
    let h = hex::encode(Sha256::digest(t.as_bytes()));
    (t, h)
}

fn invite_hash(t: &str) -> String {
    hex::encode(Sha256::digest(t.as_bytes()))
}

fn invite_link(st: &AppState, token: &str) -> String {
    format!("{}/interview/{}", st.settings.public_url.trim_end_matches('/'), token)
}

#[derive(Serialize, sqlx::FromRow, Clone)]
pub struct InterviewRow {
    pub id: Uuid,
    pub application_id: Uuid,
    pub title: String,
    pub starts_at: DateTime<Utc>,
    pub duration_min: i32,
    pub mode: String,
    pub location: String,
    pub room_name: String,
    pub record: bool,
    pub transcribe: bool,
    pub agent_profile_id: Option<Uuid>,
    pub scorecard_template: Option<Uuid>,
    pub status: String,
    pub created_at: DateTime<Utc>,
}
pub(crate) const IV_COLS: &str = "id, application_id, title, starts_at, duration_min, mode, location, room_name, record, transcribe, agent_profile_id, scorecard_template, status, created_at";

#[derive(Serialize, sqlx::FromRow)]
pub struct ParticipantRow {
    pub id: Uuid,
    pub role: String,
    pub user_id: Option<Uuid>,
    pub name: String,
    pub email: Option<String>,
    pub consent: Option<bool>,
    pub consent_at: Option<DateTime<Utc>>,
    pub joined_at: Option<DateTime<Utc>>,
}
pub(crate) const P_COLS: &str = "id, role, user_id, name, email, consent, consent_at, joined_at";

#[derive(Deserialize)]
pub struct NewInterview {
    pub application_id: Uuid,
    pub title: Option<String>,
    pub starts_at: DateTime<Utc>,
    pub duration_min: Option<i32>,
    pub mode: Option<String>,
    pub location: Option<String>,
    #[serde(default)]
    pub record: bool,
    #[serde(default)]
    pub transcribe: bool,
    pub agent_profile_id: Option<Uuid>,
    pub scorecard_template_id: Option<Uuid>,
    /// Team members who will interview.
    #[serde(default)]
    pub interviewers: Vec<Uuid>,
    /// Team members who watch without scoring.
    #[serde(default)]
    pub observers: Vec<Uuid>,
}

pub async fn create(State(st): State<AppState>, me: CurrentUser, Json(b): Json<NewInterview>) -> ApiResult<Json<Value>> {
    me.require(Role::Recruiter)?;
    me.require_flag("interviews.scheduling")?;
    let mode = b.mode.clone().unwrap_or_else(|| "video".into());
    if !["video", "phone", "in_person"].contains(&mode.as_str()) {
        return Err(ApiError::bad_request("Mode must be video, phone or in_person."));
    }
    if mode == "video" {
        me.require_flag("interviews.live")?;
    }
    if (b.record || b.transcribe) && !me.flags.on("interviews.recording") {
        return Err(ApiError::feature_off("interviews.recording"));
    }
    if b.agent_profile_id.is_some() {
        me.require_flag("ai.agents")?;
        if mode != "video" {
            return Err(ApiError::bad_request("An AI agent can only join video interviews."));
        }
    }
    let duration = b.duration_min.unwrap_or(45);
    if !(5..=480).contains(&duration) {
        return Err(ApiError::bad_request("Length must be between 5 and 480 minutes."));
    }
    if b.starts_at < Utc::now() - Duration::minutes(5) {
        return Err(ApiError::bad_request("The interview time is in the past."));
    }
    let (cand_name, cand_email, job_title): (String, Option<String>, String) = sqlx::query_as(
        "SELECT c.name, c.email, j.title FROM applications a JOIN candidates c ON c.id=a.candidate_id JOIN jobs j ON j.id=a.job_id
         WHERE a.id=$1 AND a.org_id=$2",
    ).bind(b.application_id).bind(me.org_id).fetch_one(&st.pool).await?;
    if let Some(a) = b.agent_profile_id {
        let ok: Option<(bool,)> = sqlx::query_as("SELECT enabled FROM agent_profiles WHERE id=$1 AND org_id=$2").bind(a).bind(me.org_id).fetch_optional(&st.pool).await?;
        if ok.map(|(e,)| !e).unwrap_or(true) { return Err(ApiError::not_found("Active agent")); }
    }
    if let Some(t) = b.scorecard_template_id {
        sqlx::query_as::<_, (Uuid,)>("SELECT id FROM scorecard_templates WHERE id=$1 AND org_id=$2").bind(t).bind(me.org_id).fetch_one(&st.pool).await?;
    }

    // Team members must belong to this company and be able to interview.
    let mut team: Vec<(Uuid, String, String, &str)> = vec![(me.id, me.name.clone(), me.email.clone(), "host")];
    for (ids, role) in [(&b.interviewers, "interviewer"), (&b.observers, "observer")] {
        for uid in ids {
            if *uid == me.id || team.iter().any(|t| t.0 == *uid) { continue; }
            let (name, email, urole, active): (String, String, String, bool) = sqlx::query_as("SELECT name, email, role, active FROM users WHERE id=$1 AND org_id=$2")
                .bind(uid).bind(me.org_id).fetch_one(&st.pool).await.map_err(|_| ApiError::bad_request("One of the people picked isn't on your team."))?;
            if !active || Role::parse(&urole).map(|r| r < Role::Interviewer).unwrap_or(true) {
                return Err(ApiError::bad_request(format!("{name} can't take part in interviews. Give them the interviewer role first.")));
            }
            team.push((*uid, name, email, role));
        }
    }

    let id = Uuid::new_v4();
    let title = b.title.clone().filter(|t| !t.trim().is_empty()).unwrap_or_else(|| format!("{job_title} interview with {cand_name}"));
    let mut tx = st.pool.begin().await?;
    let iv: InterviewRow = sqlx::query_as(&format!(
        "INSERT INTO interviews (id, org_id, application_id, title, starts_at, duration_min, mode, location, room_name, record, transcribe, agent_profile_id, scorecard_template, created_by)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14) RETURNING {IV_COLS}"
    ))
    .bind(id).bind(me.org_id).bind(b.application_id).bind(title.trim()).bind(b.starts_at).bind(duration).bind(&mode)
    .bind(b.location.clone().unwrap_or_default()).bind(format!("iv-{}", id.simple())).bind(b.record).bind(b.transcribe)
    .bind(b.agent_profile_id).bind(b.scorecard_template_id).bind(me.id)
    .fetch_one(&mut *tx).await?;

    let mut links = vec![];
    let mut people: Vec<(Option<Uuid>, String, Option<String>, &str)> = team.into_iter().map(|(u, n, e, r)| (Some(u), n, Some(e), r)).collect();
    people.push((None, cand_name.clone(), cand_email.clone(), "candidate"));
    for (uid, name, email, role) in people {
        let (tok, hash) = new_invite();
        let pid = Uuid::new_v4();
        sqlx::query("INSERT INTO interview_participants (id, org_id, interview_id, role, user_id, name, email, invite_hash) VALUES ($1,$2,$3,$4,$5,$6,$7,$8)")
            .bind(pid).bind(me.org_id).bind(id).bind(role).bind(uid).bind(&name).bind(&email).bind(hash)
            .execute(&mut *tx).await?;
        links.push(json!({ "participant_id": pid, "name": name, "email": email, "role": role, "link": invite_link(&st, &tok) }));
    }
    sqlx::query("UPDATE applications SET stage='Interview', updated_at=now() WHERE id=$1 AND org_id=$2 AND stage IN ('New','Shortlisted','Contacted')")
        .bind(b.application_id).bind(me.org_id).execute(&mut *tx).await?;
    audit::log(&mut *tx, me.org_id, Some(me.id), "interview.scheduled", "interview", Some(id.to_string()),
        json!({ "application_id": b.application_id, "starts_at": b.starts_at, "mode": mode, "record": b.record, "transcribe": b.transcribe })).await?;
    tx.commit().await?;
    Ok(Json(json!({
        "interview": iv,
        "invites": links,
        "note": "Nothing has been sent. Share each person's link yourself, or download the calendar file.",
    })))
}

#[derive(Deserialize)]
pub struct ListQuery {
    pub from: Option<DateTime<Utc>>,
    pub to: Option<DateTime<Utc>>,
    pub application_id: Option<Uuid>,
}

pub async fn list(State(st): State<AppState>, me: CurrentUser, Query(q): Query<ListQuery>) -> ApiResult<Json<Vec<InterviewRow>>> {
    me.require_flag("interviews.scheduling")?;
    let from = q.from.unwrap_or_else(|| Utc::now() - Duration::days(30));
    let to = q.to.unwrap_or_else(|| Utc::now() + Duration::days(90));
    // Interviewers see only interviews they are part of.
    let only_mine = me.role < Role::Recruiter;
    Ok(Json(sqlx::query_as(&format!(
        "SELECT {IV_COLS} FROM interviews i WHERE org_id=$1 AND starts_at BETWEEN $2 AND $3
           AND ($4::uuid IS NULL OR application_id=$4)
           AND (NOT $5 OR EXISTS (SELECT 1 FROM interview_participants p WHERE p.interview_id=i.id AND p.user_id=$6))
         ORDER BY starts_at"
    )).bind(me.org_id).bind(from).bind(to).bind(q.application_id).bind(only_mine).bind(me.id).fetch_all(&st.pool).await?))
}

pub(crate) async fn load(st: &AppState, me: &CurrentUser, id: Uuid) -> ApiResult<InterviewRow> {
    let iv: InterviewRow = sqlx::query_as(&format!("SELECT {IV_COLS} FROM interviews WHERE id=$1 AND org_id=$2")).bind(id).bind(me.org_id).fetch_one(&st.pool).await?;
    if me.role < Role::Recruiter {
        let part: Option<(Uuid,)> = sqlx::query_as("SELECT id FROM interview_participants WHERE interview_id=$1 AND user_id=$2").bind(id).bind(me.id).fetch_optional(&st.pool).await?;
        if part.is_none() { return Err(ApiError::not_found("Interview")); }
    }
    Ok(iv)
}

pub(crate) fn recording_allowed(iv: &InterviewRow, parts: &[ParticipantRow]) -> bool {
    (iv.record || iv.transcribe) && !parts.is_empty() && parts.iter().all(|p| p.consent == Some(true))
}

pub async fn get(State(st): State<AppState>, me: CurrentUser, Path(id): Path<Uuid>) -> ApiResult<Json<Value>> {
    let iv = load(&st, &me, id).await?;
    let parts: Vec<ParticipantRow> = sqlx::query_as(&format!("SELECT {P_COLS} FROM interview_participants WHERE interview_id=$1 ORDER BY role, name")).bind(id).fetch_all(&st.pool).await?;
    let allowed = recording_allowed(&iv, &parts);
    Ok(Json(json!({ "interview": iv, "participants": parts, "recording_allowed": allowed })))
}

#[derive(Deserialize)]
pub struct InterviewPatch {
    pub starts_at: Option<DateTime<Utc>>,
    pub duration_min: Option<i32>,
    pub location: Option<String>,
    pub status: Option<String>,
}

pub async fn patch(State(st): State<AppState>, me: CurrentUser, Path(id): Path<Uuid>, Json(b): Json<InterviewPatch>) -> ApiResult<Json<InterviewRow>> {
    me.require(Role::Recruiter)?;
    let iv = load(&st, &me, id).await?;
    if let Some(s) = &b.status {
        if !["scheduled", "cancelled", "done"].contains(&s.as_str()) { return Err(ApiError::bad_request("Status must be scheduled, cancelled or done.")); }
    }
    if let Some(d) = b.duration_min { if !(5..=480).contains(&d) { return Err(ApiError::bad_request("Length must be between 5 and 480 minutes.")); } }
    let row: InterviewRow = sqlx::query_as(&format!(
        "UPDATE interviews SET starts_at=COALESCE($3, starts_at), duration_min=COALESCE($4, duration_min), location=COALESCE($5, location),
           status=COALESCE($6, status), updated_at=now() WHERE id=$1 AND org_id=$2 RETURNING {IV_COLS}"
    )).bind(id).bind(me.org_id).bind(b.starts_at).bind(b.duration_min).bind(b.location).bind(&b.status).fetch_one(&st.pool).await?;
    if b.starts_at.is_some() && b.starts_at != Some(iv.starts_at) {
        // A new time means fresh consent: people agree to a specific call.
        sqlx::query("UPDATE interview_participants SET consent=NULL, consent_at=NULL, consent_text=NULL WHERE interview_id=$1").bind(id).execute(&st.pool).await?;
    }
    audit::log(&st.pool, me.org_id, Some(me.id), "interview.updated", "interview", Some(id.to_string()), json!({ "status": b.status, "starts_at": b.starts_at })).await?;
    if matches!(b.status.as_deref(), Some("cancelled" | "done")) && row.mode == "video" && !st.settings.livekit_url.is_empty() {
        // Close the call for anyone still in it.
        if let Err(e) = livekit::end_room(&st.settings, &row.room_name).await {
            tracing::warn!(error = %e, room = %row.room_name, "could not end the LiveKit room");
        }
    }
    Ok(Json(row))
}

/// Make a fresh link for one participant (the old one stops working).
pub async fn new_link(State(st): State<AppState>, me: CurrentUser, Path((id, pid)): Path<(Uuid, Uuid)>) -> ApiResult<Json<Value>> {
    me.require(Role::Recruiter)?;
    load(&st, &me, id).await?;
    let (tok, hash) = new_invite();
    let r = sqlx::query("UPDATE interview_participants SET invite_hash=$3 WHERE id=$1 AND interview_id=$2").bind(pid).bind(id).bind(hash).execute(&st.pool).await?;
    if r.rows_affected() == 0 { return Err(ApiError::not_found("Participant")); }
    // Whoever was in the call with the old link is taken out.
    let iv = load(&st, &me, id).await?;
    if iv.mode == "video" && !st.settings.livekit_url.is_empty() {
        if let Err(e) = livekit::remove_participant(&st.settings, &iv.room_name, &pid.to_string()).await {
            tracing::warn!(error = %e, "could not remove the participant from the LiveKit room");
        }
    }
    audit::log(&st.pool, me.org_id, Some(me.id), "interview.link_reissued", "interview", Some(id.to_string()), json!({ "participant_id": pid })).await?;
    Ok(Json(json!({ "link": invite_link(&st, &tok) })))
}

fn ics_escape(s: &str) -> String {
    // Control characters (a lone \r included) could start a new calendar line.
    let s: String = s.chars().map(|c| if c == '\n' { '\n' } else if c.is_control() { ' ' } else { c }).collect();
    s.replace('\\', "\\\\").replace(';', "\\;").replace(',', "\\,").replace('\n', "\\n")
}

#[cfg(test)]
mod ics_tests {
    #[test]
    fn calendar_text_can_not_add_lines() {
        let e = super::ics_escape("Call\r\nATTENDEE:mailto:spy@x.com\rORGANIZER:x");
        assert!(!e.contains('\r') && !e.contains('\n'), "{e:?}");
        assert!(e.contains("\\nATTENDEE"));
    }
}

/// A calendar file HR can attach to their own invite email.
pub async fn ics(State(st): State<AppState>, me: CurrentUser, Path(id): Path<Uuid>) -> ApiResult<impl IntoResponse> {
    let iv = load(&st, &me, id).await?;
    let fmt = |t: DateTime<Utc>| t.format("%Y%m%dT%H%M%SZ").to_string();
    let end = iv.starts_at + Duration::minutes(iv.duration_min as i64);
    let where_ = match iv.mode.as_str() { "video" => "Video call (personal link sent separately)".to_string(), "phone" => "Phone call".into(), _ => iv.location.clone() };
    let body = format!(
        "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//HR Candidate Finder//EN\r\nMETHOD:PUBLISH\r\nBEGIN:VEVENT\r\nUID:{}@hr-candidate-finder\r\nDTSTAMP:{}\r\nDTSTART:{}\r\nDTEND:{}\r\nSUMMARY:{}\r\nLOCATION:{}\r\nSTATUS:{}\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n",
        iv.id, fmt(Utc::now()), fmt(iv.starts_at), fmt(end), ics_escape(&iv.title), ics_escape(&where_),
        if iv.status == "cancelled" { "CANCELLED" } else { "CONFIRMED" },
    );
    Ok(([(header::CONTENT_TYPE, "text/calendar; charset=utf-8"), (header::CONTENT_DISPOSITION, "attachment; filename=\"interview.ics\"")], body))
}

// ---------- The participant's side, reached by their invite link ----------

struct Invite {
    pid: Uuid,
    org_id: Uuid,
    name: String,
    role: String,
    consent: Option<bool>,
    iv: InterviewRow,
}

async fn by_invite(st: &AppState, token: &str) -> ApiResult<Invite> {
    let row: Option<(Uuid, Uuid, Uuid, String, String, Option<bool>)> = sqlx::query_as(
        "SELECT id, org_id, interview_id, name, role, consent FROM interview_participants WHERE invite_hash=$1",
    ).bind(invite_hash(token)).fetch_optional(&st.pool).await?;
    let (pid, org_id, iid, name, role, consent) = row.ok_or_else(|| ApiError::not_found("Interview invite"))?;
    let iv: InterviewRow = sqlx::query_as(&format!("SELECT {IV_COLS} FROM interviews WHERE id=$1")).bind(iid).fetch_one(&st.pool).await?;
    Ok(Invite { pid, org_id, name, role, consent, iv })
}

async fn consent_wording(st: &AppState, inv: &Invite) -> ApiResult<(String, Option<Value>)> {
    let (plan, company): (String, String) = sqlx::query_as("SELECT plan, name FROM orgs WHERE id=$1").bind(inv.org_id).fetch_one(&st.pool).await?;
    let f = flags::resolve(&st.pool, &st.flags, inv.org_id, &plan, None).await?;
    let mut text = f.str("interviews.recording_consent_text");
    let agent = match inv.iv.agent_profile_id {
        Some(a) => sqlx::query_as::<_, (String, String)>("SELECT name, announce_text FROM agent_profiles WHERE id=$1").bind(a).fetch_optional(&st.pool).await?
            .map(|(n, t)| json!({ "name": n, "announce_text": t })),
        None => None,
    };
    if let Some(a) = &agent {
        text = format!("{text} The AI note-taker \"{}\" will be in the call for {company}.", a["name"].as_str().unwrap_or("assistant"));
    }
    Ok((text, agent))
}

pub async fn public_info(State(st): State<AppState>, Path(token): Path<String>) -> ApiResult<Json<Value>> {
    let inv = by_invite(&st, &token).await?;
    let company: (String,) = sqlx::query_as("SELECT name FROM orgs WHERE id=$1").bind(inv.org_id).fetch_one(&st.pool).await?;
    let (text, agent) = consent_wording(&st, &inv).await?;
    let asks = inv.iv.record || inv.iv.transcribe || agent.is_some();
    Ok(Json(json!({
        "title": inv.iv.title, "company": company.0, "starts_at": inv.iv.starts_at, "duration_min": inv.iv.duration_min,
        "mode": inv.iv.mode, "location": inv.iv.location, "status": inv.iv.status,
        "you": { "name": inv.name, "role": inv.role },
        "record": inv.iv.record, "transcribe": inv.iv.transcribe, "agent": agent,
        "consent_needed": asks, "consent_text": if asks { Some(text) } else { None }, "your_consent": inv.consent,
    })))
}

#[derive(Deserialize)]
pub struct ConsentAnswer {
    pub agree: bool,
}

pub async fn public_consent(State(st): State<AppState>, Path(token): Path<String>, Json(b): Json<ConsentAnswer>) -> ApiResult<Json<Value>> {
    let inv = by_invite(&st, &token).await?;
    let (text, _) = consent_wording(&st, &inv).await?;
    sqlx::query("UPDATE interview_participants SET consent=$2, consent_at=now(), consent_text=$3 WHERE id=$1").bind(inv.pid).bind(b.agree).bind(&text).execute(&st.pool).await?;
    audit::log(&st.pool, inv.org_id, None, if b.agree { "interview.consent_given" } else { "interview.consent_refused" }, "interview", Some(inv.iv.id.to_string()),
        json!({ "participant_id": inv.pid, "role": inv.role })).await?;
    if !b.agree {
        // Someone said no: a recording that is running stops now.
        crate::routes::recordings::stop_for_interview(&st, inv.org_id, inv.iv.id).await;
    }
    Ok(Json(json!({ "consent": b.agree })))
}

pub async fn public_join(State(st): State<AppState>, Path(token): Path<String>) -> ApiResult<Json<Value>> {
    let inv = by_invite(&st, &token).await?;
    join_room(&st, &inv).await
}

async fn join_room(st: &AppState, inv: &Invite) -> ApiResult<Json<Value>> {
    let iv = &inv.iv;
    if iv.mode != "video" { return Err(ApiError::bad_request("This interview isn't a video call.")); }
    if iv.status != "scheduled" { return Err(ApiError::bad_request("This interview has been cancelled or has ended.")); }
    let now = Utc::now();
    let opens = iv.starts_at - Duration::minutes(15);
    let closes = iv.starts_at + Duration::minutes(iv.duration_min as i64 + 30);
    if now < opens { return Err(ApiError::bad_request("The call opens 15 minutes before the start time.")); }
    if now > closes { return Err(ApiError::bad_request("This call has ended.")); }
    let asks = iv.record || iv.transcribe || iv.agent_profile_id.is_some();
    if asks && inv.consent.is_none() {
        return Err(ApiError::new(axum::http::StatusCode::PRECONDITION_REQUIRED, "consent_needed", "Please answer the recording question before joining. You can say no and still join."));
    }
    if st.settings.livekit_url.is_empty() {
        return Err(ApiError::new(axum::http::StatusCode::SERVICE_UNAVAILABLE, "livekit_missing", "Video calls aren't set up on this server yet."));
    }
    // Short tickets: LiveKit renews them for people already in the call, so a
    // ticket that leaks, or belongs to a replaced link, soon stops working.
    let ttl = (closes - now).num_seconds().clamp(60, 10 * 60);
    livekit::open_room(&st.settings, &iv.room_name).await
        .map_err(|e| ApiError::new(axum::http::StatusCode::SERVICE_UNAVAILABLE, "livekit_down", format!("The video server can't be reached right now ({e}).")))?;
    let token = livekit::access_token(&st.settings.livekit_api_key, &st.settings.livekit_api_secret, &livekit::Grant {
        room: &iv.room_name,
        identity: &inv.pid.to_string(),
        name: &inv.name,
        metadata: json!({ "role": inv.role, "interview_id": iv.id }),
        can_publish: inv.role != "observer",
        ttl_secs: ttl,
        agent_name: iv.agent_profile_id.map(|_| livekit::AGENT_NAME),
    }).map_err(|e| ApiError::new(axum::http::StatusCode::SERVICE_UNAVAILABLE, "livekit_missing", e.to_string()))?;
    sqlx::query("UPDATE interview_participants SET joined_at = COALESCE(joined_at, now()) WHERE id=$1").bind(inv.pid).execute(&st.pool).await?;
    Ok(Json(json!({ "url": st.settings.livekit_url, "token": token, "room": iv.room_name })))
}

/// A team member joining from inside the app, without their link.
pub async fn join(State(st): State<AppState>, me: CurrentUser, Path(id): Path<Uuid>) -> ApiResult<Json<Value>> {
    let iv = load(&st, &me, id).await?;
    let (pid, name, role, consent): (Uuid, String, String, Option<bool>) = sqlx::query_as(
        "SELECT id, name, role, consent FROM interview_participants WHERE interview_id=$1 AND user_id=$2",
    ).bind(id).bind(me.id).fetch_optional(&st.pool).await?.ok_or_else(|| ApiError::forbidden("You aren't a participant in this interview."))?;
    join_room(&st, &Invite { pid, org_id: me.org_id, name, role, consent, iv }).await
}

pub async fn my_consent(State(st): State<AppState>, me: CurrentUser, Path(id): Path<Uuid>, Json(b): Json<ConsentAnswer>) -> ApiResult<Json<Value>> {
    let iv = load(&st, &me, id).await?;
    let (pid, name, role): (Uuid, String, String) = sqlx::query_as("SELECT id, name, role FROM interview_participants WHERE interview_id=$1 AND user_id=$2")
        .bind(id).bind(me.id).fetch_optional(&st.pool).await?.ok_or_else(|| ApiError::forbidden("You aren't a participant in this interview."))?;
    let inv = Invite { pid, org_id: me.org_id, name, role, consent: None, iv };
    let (text, _) = consent_wording(&st, &inv).await?;
    sqlx::query("UPDATE interview_participants SET consent=$2, consent_at=now(), consent_text=$3 WHERE id=$1").bind(pid).bind(b.agree).bind(&text).execute(&st.pool).await?;
    audit::log(&st.pool, me.org_id, Some(me.id), if b.agree { "interview.consent_given" } else { "interview.consent_refused" }, "interview", Some(id.to_string()), json!({ "participant_id": pid })).await?;
    if !b.agree {
        crate::routes::recordings::stop_for_interview(&st, me.org_id, id).await;
    }
    Ok(Json(json!({ "consent": b.agree })))
}

// ---------- Scorecards ----------

#[derive(Deserialize, Serialize, Clone)]
pub struct Criterion {
    pub key: String,
    pub label: String,
    #[serde(default = "one")]
    pub weight: f64,
}
fn one() -> f64 { 1.0 }

#[derive(Deserialize)]
pub struct NewScorecardTemplate {
    pub name: String,
    pub criteria: Vec<Criterion>,
}

pub async fn create_scorecard_template(State(st): State<AppState>, me: CurrentUser, Json(b): Json<NewScorecardTemplate>) -> ApiResult<Json<Value>> {
    me.require(Role::Recruiter)?;
    if b.name.trim().is_empty() || b.criteria.is_empty() || b.criteria.len() > 20 {
        return Err(ApiError::bad_request("A scorecard needs a name and 1 to 20 things to rate."));
    }
    if b.criteria.iter().any(|c| c.key.trim().is_empty() || c.label.trim().is_empty() || !(0.0..=10.0).contains(&c.weight)) {
        return Err(ApiError::bad_request("Each item needs a key, a label and a weight from 0 to 10."));
    }
    let id = Uuid::new_v4();
    sqlx::query("INSERT INTO scorecard_templates (id, org_id, name, criteria) VALUES ($1,$2,$3,$4)").bind(id).bind(me.org_id).bind(b.name.trim()).bind(json!(b.criteria)).execute(&st.pool).await?;
    Ok(Json(json!({ "id": id, "name": b.name, "criteria": b.criteria })))
}

pub async fn list_scorecard_templates(State(st): State<AppState>, me: CurrentUser) -> ApiResult<Json<Vec<Value>>> {
    let rows: Vec<(Uuid, String, Value)> = sqlx::query_as("SELECT id, name, criteria FROM scorecard_templates WHERE org_id=$1 ORDER BY name").bind(me.org_id).fetch_all(&st.pool).await?;
    Ok(Json(rows.into_iter().map(|(id, n, c)| json!({ "id": id, "name": n, "criteria": c })).collect()))
}

#[derive(Deserialize)]
pub struct ScorecardInput {
    /// criterion key -> rating from 1 to 5
    #[serde(default)]
    pub ratings: std::collections::HashMap<String, f64>,
    pub recommendation: String,
    #[serde(default)]
    pub notes: String,
}

pub async fn submit_scorecard(State(st): State<AppState>, me: CurrentUser, Path(id): Path<Uuid>, Json(b): Json<ScorecardInput>) -> ApiResult<Json<Value>> {
    me.require(Role::Interviewer)?;
    let iv = load(&st, &me, id).await?;
    let role: Option<(String,)> = sqlx::query_as("SELECT role FROM interview_participants WHERE interview_id=$1 AND user_id=$2").bind(id).bind(me.id).fetch_optional(&st.pool).await?;
    if !matches!(role.as_ref().map(|r| r.0.as_str()), Some("host") | Some("interviewer")) {
        return Err(ApiError::forbidden("Only the interviewers on this interview can fill in a scorecard."));
    }
    if !["strong_yes", "yes", "no", "strong_no"].contains(&b.recommendation.as_str()) {
        return Err(ApiError::bad_request("Recommendation must be strong_yes, yes, no or strong_no."));
    }
    if b.ratings.values().any(|v| !(1.0..=5.0).contains(v)) {
        return Err(ApiError::bad_request("Ratings go from 1 to 5."));
    }
    let criteria: Vec<Criterion> = match iv.scorecard_template {
        Some(t) => {
            let (c,): (Value,) = sqlx::query_as("SELECT criteria FROM scorecard_templates WHERE id=$1").bind(t).fetch_one(&st.pool).await?;
            serde_json::from_value(c).unwrap_or_default()
        }
        None => vec![],
    };
    if let Some(c) = criteria.iter().find(|c| !b.ratings.contains_key(&c.key)) {
        return Err(ApiError::bad_request(format!("Please rate \"{}\".", c.label)));
    }
    let overall = if criteria.is_empty() {
        (!b.ratings.is_empty()).then(|| b.ratings.values().sum::<f64>() / b.ratings.len() as f64)
    } else {
        let w: f64 = criteria.iter().map(|c| c.weight).sum();
        (w > 0.0).then(|| criteria.iter().map(|c| c.weight * b.ratings[&c.key]).sum::<f64>() / w)
    };
    sqlx::query(
        "INSERT INTO scorecards (id, org_id, interview_id, user_id, ratings, overall, recommendation, notes) VALUES ($1,$2,$3,$4,$5,$6::numeric,$7,$8)
         ON CONFLICT (interview_id, user_id) DO UPDATE SET ratings=EXCLUDED.ratings, overall=EXCLUDED.overall, recommendation=EXCLUDED.recommendation, notes=EXCLUDED.notes, submitted_at=now()",
    ).bind(Uuid::new_v4()).bind(me.org_id).bind(id).bind(me.id).bind(json!(b.ratings)).bind(overall.map(|o| (o * 100.0).round() / 100.0)).bind(&b.recommendation).bind(&b.notes)
    .execute(&st.pool).await?;
    audit::log(&st.pool, me.org_id, Some(me.id), "scorecard.submitted", "interview", Some(id.to_string()), json!({ "recommendation": b.recommendation })).await?;
    Ok(Json(json!({ "overall": overall, "recommendation": b.recommendation })))
}

/// Interviewers see the others' scorecards only after handing in their own,
/// so nobody is swayed by what colleagues wrote. Recruiters see all.
pub async fn scorecards(State(st): State<AppState>, me: CurrentUser, Path(id): Path<Uuid>) -> ApiResult<Json<Value>> {
    load(&st, &me, id).await?;
    let rows: Vec<(Uuid, String, Value, Option<f64>, Option<String>, String, DateTime<Utc>)> = sqlx::query_as(
        "SELECT s.user_id, u.name, s.ratings, s.overall::float8, s.recommendation, s.notes, s.submitted_at FROM scorecards s JOIN users u ON u.id=s.user_id
         WHERE s.interview_id=$1 AND s.org_id=$2 ORDER BY s.submitted_at",
    ).bind(id).bind(me.org_id).fetch_all(&st.pool).await?;
    let mine_done = rows.iter().any(|r| r.0 == me.id);
    if me.role < Role::Recruiter && !mine_done {
        return Ok(Json(json!({ "hidden": true, "count": rows.len(), "message": "Hand in your own scorecard to see the others." })));
    }
    Ok(Json(json!({ "hidden": false, "scorecards": rows.into_iter().map(|(u, n, r, o, rec, notes, at)| json!({
        "user_id": u, "name": n, "ratings": r, "overall": o, "recommendation": rec, "notes": notes, "submitted_at": at
    })).collect::<Vec<_>>() })))
}
