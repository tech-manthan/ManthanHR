//! Interview recordings and their playback.
//!
//! A recording comes from LiveKit Egress (the whole call, started and stopped
//! from the interview) or is uploaded by HR in pieces. Either way it is only
//! taken when the interview asked to record and every participant agreed.
//! The background worker turns it into adaptive HLS streams (see media.rs).
//!
//! Playback links are signed by this server, last two hours, and name one
//! recording of one company. Every request checks the signature, the time,
//! and that the recording belongs to the company in the link, so a link can
//! never be bent to play another company's recording.

use crate::auth::{CurrentUser, Role};
use crate::error::{ApiError, ApiResult};
use crate::media::{self, Rendition};
use crate::routes::interviews::{self, InterviewRow, ParticipantRow, P_COLS};
use crate::state::AppState;
use crate::{audit, flags, livekit, worker};
use axum::body::{Body, Bytes};
use axum::extract::{Path, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use chrono::{DateTime, Utc};
use serde_json::{json, Value};
use uuid::Uuid;

/// How long a playback link works.
pub const LINK_SECONDS: i64 = 2 * 60 * 60;

#[derive(sqlx::FromRow, Clone)]
pub struct RecordingRow {
    pub id: Uuid,
    pub org_id: Uuid,
    pub interview_id: Uuid,
    pub source: String,
    pub egress_id: Option<String>,
    pub source_key: String,
    pub status: String,
    pub duration_s: Option<f64>,
    pub renditions: Value,
    pub error: Option<String>,
    pub created_at: DateTime<Utc>,
}
const COLS: &str = "id, org_id, interview_id, source, egress_id, source_key, status, duration_s, renditions, error, created_at";

fn view(r: &RecordingRow) -> Value {
    json!({
        "id": r.id, "interview_id": r.interview_id, "source": r.source, "status": r.status,
        "duration_s": r.duration_s, "error": r.error, "created_at": r.created_at,
        "qualities": renditions(r).iter().map(|x| x.name.clone()).collect::<Vec<_>>(),
    })
}

fn renditions(r: &RecordingRow) -> Vec<Rendition> {
    serde_json::from_value(r.renditions.clone()).unwrap_or_default()
}

pub fn folder(org: Uuid, rec: Uuid) -> String {
    format!("{org}/recordings/{rec}")
}

async fn participants(st: &AppState, iv: Uuid) -> ApiResult<Vec<ParticipantRow>> {
    Ok(sqlx::query_as(&format!("SELECT {P_COLS} FROM interview_participants WHERE interview_id=$1")).bind(iv).fetch_all(&st.pool).await?)
}

/// The interview may be recorded only if it asked to and everyone agreed.
pub async fn check_consent(st: &AppState, iv: &InterviewRow) -> ApiResult<()> {
    if !iv.record {
        return Err(ApiError::bad_request("This interview isn't set to be recorded."));
    }
    let parts = participants(st, iv.id).await?;
    if !interviews::recording_allowed(iv, &parts) {
        return Err(ApiError::new(StatusCode::CONFLICT, "consent_missing", "Everyone in the interview has to agree before it can be recorded."));
    }
    Ok(())
}

async fn load(st: &AppState, org: Uuid, id: Uuid) -> ApiResult<RecordingRow> {
    sqlx::query_as::<_, RecordingRow>(&format!("SELECT {COLS} FROM recordings WHERE id=$1 AND org_id=$2"))
        .bind(id).bind(org).fetch_optional(&st.pool).await?.ok_or_else(|| ApiError::not_found("Recording"))
}

pub async fn list(State(st): State<AppState>, me: CurrentUser, Path(id): Path<Uuid>) -> ApiResult<Json<Vec<Value>>> {
    me.require_flag("interviews.recording")?;
    let iv = interviews::load(&st, &me, id).await?;
    let rows: Vec<RecordingRow> = sqlx::query_as(&format!("SELECT {COLS} FROM recordings WHERE interview_id=$1 AND org_id=$2 ORDER BY created_at"))
        .bind(iv.id).bind(me.org_id).fetch_all(&st.pool).await?;
    Ok(Json(rows.iter().map(view).collect()))
}

fn lk_down(e: anyhow::Error) -> ApiError {
    ApiError::new(StatusCode::SERVICE_UNAVAILABLE, "recording_unavailable", format!("Recording can't start right now: {e}"))
}

/// Start recording the call (the whole room, everyone in a grid).
pub async fn start(State(st): State<AppState>, me: CurrentUser, Path(id): Path<Uuid>) -> ApiResult<Json<Value>> {
    me.require(Role::Interviewer)?;
    me.require_flag("interviews.recording")?;
    let iv = interviews::load(&st, &me, id).await?;
    if iv.mode != "video" || iv.status != "scheduled" {
        return Err(ApiError::bad_request("Only a video interview that hasn't ended can be recorded."));
    }
    if st.settings.livekit_url.is_empty() {
        return Err(ApiError::new(StatusCode::SERVICE_UNAVAILABLE, "livekit_missing", "Video calls aren't set up on this server yet."));
    }
    check_consent(&st, &iv).await?;
    if let Some(r) = sqlx::query_as::<_, RecordingRow>(&format!("SELECT {COLS} FROM recordings WHERE interview_id=$1 AND status='recording'"))
        .bind(id).fetch_optional(&st.pool).await? {
        return Ok(Json(view(&r)));
    }
    let rec = Uuid::new_v4();
    let key = format!("{}/source.mp4", folder(me.org_id, rec));
    let egress = livekit::start_recording(&st.settings, &iv.room_name, &key).await.map_err(lk_down)?;
    let row: RecordingRow = sqlx::query_as(&format!(
        "INSERT INTO recordings (id, org_id, interview_id, source, egress_id, source_key, status, created_by)
         VALUES ($1,$2,$3,'livekit',$4,$5,'recording',$6) RETURNING {COLS}"
    )).bind(rec).bind(me.org_id).bind(id).bind(&egress).bind(&key).bind(me.id).fetch_one(&st.pool).await?;
    audit::log(&st.pool, me.org_id, Some(me.id), "recording.started", "interview", Some(id.to_string()), json!({ "recording_id": rec })).await?;
    Ok(Json(view(&row)))
}

pub async fn stop(State(st): State<AppState>, me: CurrentUser, Path(id): Path<Uuid>) -> ApiResult<Json<Value>> {
    me.require(Role::Interviewer)?;
    let iv = interviews::load(&st, &me, id).await?;
    let n = stop_all(&st, me.org_id, iv.id).await.map_err(lk_down)?;
    audit::log(&st.pool, me.org_id, Some(me.id), "recording.stopped", "interview", Some(id.to_string()), json!({})).await?;
    Ok(Json(json!({ "stopped": n })))
}

async fn stop_all(st: &AppState, org: Uuid, iv: Uuid) -> anyhow::Result<usize> {
    let ids: Vec<(String,)> = sqlx::query_as("SELECT egress_id FROM recordings WHERE interview_id=$1 AND org_id=$2 AND status='recording' AND egress_id IS NOT NULL")
        .bind(iv).bind(org).fetch_all(&st.pool).await?;
    for (e,) in &ids {
        livekit::stop_recording(&st.settings, e).await?;
    }
    Ok(ids.len())
}

/// Stop any running recording of an interview (someone withdrew consent).
pub async fn stop_for_interview(st: &AppState, org: Uuid, iv: Uuid) {
    if let Err(e) = stop_all(st, org, iv).await {
        tracing::warn!(interview = %iv, error = %e, "could not stop a recording after consent was withdrawn");
    }
}

/// A playback link for the recording, good for two hours.
pub async fn play(State(st): State<AppState>, me: CurrentUser, Path(id): Path<Uuid>) -> ApiResult<Json<Value>> {
    me.require_flag("interviews.recording")?;
    let r = load(&st, me.org_id, id).await?;
    // Only people who may see the interview may watch it.
    interviews::load(&st, &me, r.interview_id).await?;
    if r.status != "ready" {
        return Err(ApiError::new(StatusCode::CONFLICT, "not_ready", "This recording is still being prepared."));
    }
    let expires = Utc::now().timestamp() + LINK_SECONDS;
    let token = media::media_token(&st.secret_key, r.id, r.org_id, expires);
    let base = st.settings.media_base_url.trim_end_matches('/');
    audit::log(&st.pool, me.org_id, Some(me.id), "recording.played", "recording", Some(id.to_string()), json!({})).await?;
    Ok(Json(json!({
        "url": format!("{base}/api/v1/media/{token}/master.m3u8"),
        "expires_at": DateTime::<Utc>::from_timestamp(expires, 0),
        "duration_s": r.duration_s,
        "qualities": renditions(&r).iter().map(|x| x.name.clone()).collect::<Vec<_>>(),
    })))
}

pub async fn delete(State(st): State<AppState>, me: CurrentUser, Path(id): Path<Uuid>) -> ApiResult<Json<Value>> {
    me.require(Role::Admin)?;
    let r = load(&st, me.org_id, id).await?;
    if let Some(e) = &r.egress_id {
        if r.status == "recording" { let _ = livekit::stop_recording(&st.settings, e).await; }
    }
    sqlx::query("DELETE FROM recordings WHERE id=$1 AND org_id=$2").bind(id).bind(me.org_id).execute(&st.pool).await?;
    st.storage.delete_prefix(me.org_id, &folder(me.org_id, id)).await?;
    audit::log(&st.pool, me.org_id, Some(me.id), "recording.deleted", "recording", Some(id.to_string()), json!({})).await?;
    Ok(Json(json!({ "deleted": true })))
}

/// The recordings of a candidate's interviews (for erasing them).
pub async fn ids_for_candidate(st: &AppState, org: Uuid, candidate: Uuid) -> ApiResult<Vec<Uuid>> {
    let rows: Vec<(Uuid,)> = sqlx::query_as(
        "SELECT r.id FROM recordings r JOIN interviews i ON i.id=r.interview_id JOIN applications a ON a.id=i.application_id
         WHERE a.candidate_id=$1 AND r.org_id=$2",
    ).bind(candidate).bind(org).fetch_all(&st.pool).await?;
    Ok(rows.into_iter().map(|r| r.0).collect())
}

pub async fn ids_for_job(st: &AppState, org: Uuid, job: Uuid) -> ApiResult<Vec<Uuid>> {
    let rows: Vec<(Uuid,)> = sqlx::query_as(
        "SELECT r.id FROM recordings r JOIN interviews i ON i.id=r.interview_id JOIN applications a ON a.id=i.application_id
         WHERE a.job_id=$1 AND r.org_id=$2",
    ).bind(job).bind(org).fetch_all(&st.pool).await?;
    Ok(rows.into_iter().map(|r| r.0).collect())
}

/// Remove recordings' files after their rows are gone.
pub async fn delete_files(st: &AppState, org: Uuid, ids: &[Uuid]) {
    for id in ids {
        if let Err(e) = st.storage.delete_prefix(org, &folder(org, *id)).await {
            tracing::warn!(recording = %id, error = %e, "could not delete a recording's files");
        }
    }
}

// ---------- Playback: /api/v1/media/{token}/... ----------

enum MediaPath { Master, Index(String), Segment(String, String) }

fn parse_media_path(p: &str) -> Option<MediaPath> {
    if p == "master.m3u8" { return Some(MediaPath::Master); }
    let (r, file) = p.split_once('/')?;
    if !media::rendition_names().contains(&r) { return None; }
    if file == "index.m3u8" { return Some(MediaPath::Index(r.into())); }
    if media::is_segment_name(file) { return Some(MediaPath::Segment(r.into(), file.into())); }
    None
}

fn media_err(status: StatusCode, msg: &str) -> Response {
    (status, [(header::CACHE_CONTROL, "no-store")], msg.to_string()).into_response()
}

/// Anyone holding a current link may play: the link is the permission. The
/// address is fixed for the link's life, so a CDN may keep the pieces until
/// the link runs out, and no longer.
pub async fn media(State(st): State<AppState>, Path((token, path)): Path<(String, String)>) -> Response {
    let now = Utc::now().timestamp();
    let Some((rec, org, exp)) = media::check_token(&st.secret_key, &token, now) else {
        return media_err(StatusCode::FORBIDDEN, "This playback link has expired or isn't valid. Open the recording again.");
    };
    let Some(what) = parse_media_path(&path) else { return media_err(StatusCode::NOT_FOUND, "Not found"); };
    let r = match sqlx::query_as::<_, RecordingRow>(&format!("SELECT {COLS} FROM recordings WHERE id=$1 AND org_id=$2 AND status='ready'"))
        .bind(rec).bind(org).fetch_optional(&st.pool).await {
        Ok(Some(r)) => r,
        Ok(None) => return media_err(StatusCode::NOT_FOUND, "Not found"),
        Err(_) => return media_err(StatusCode::SERVICE_UNAVAILABLE, "Try again shortly"),
    };
    let rs = renditions(&r);
    let has = |name: &str| rs.iter().any(|x| x.name == name);
    let left = (exp - now).max(0);
    let playlist = |text: String| -> Response {
        Response::builder()
            .header(header::CONTENT_TYPE, "application/vnd.apple.mpegurl")
            .header(header::CACHE_CONTROL, format!("private, max-age={}", left.min(60)))
            .header("x-content-type-options", "nosniff")
            .body(Body::from(text)).unwrap()
    };
    match what {
        MediaPath::Master => playlist(media::master_playlist(&rs)),
        MediaPath::Index(name) => {
            if !has(&name) { return media_err(StatusCode::NOT_FOUND, "Not found"); }
            match st.storage.get(org, &format!("{}/hls/{name}/index.m3u8", folder(org, rec))).await {
                Ok(b) => playlist(String::from_utf8_lossy(&b).into_owned()),
                Err(_) => media_err(StatusCode::NOT_FOUND, "Not found"),
            }
        }
        MediaPath::Segment(name, file) => {
            if !has(&name) { return media_err(StatusCode::NOT_FOUND, "Not found"); }
            let key = format!("{}/hls/{name}/{file}", folder(org, rec));
            // S3-style storage: send the player straight to the bucket with a
            // ten-minute link, so the pieces never pass through this server.
            match st.storage.read_link(org, &key, 600) {
                Ok(Some(url)) => Response::builder().status(StatusCode::FOUND)
                    .header(header::LOCATION, url).header(header::CACHE_CONTROL, "private, max-age=300")
                    .body(Body::empty()).unwrap(),
                Ok(None) => match st.storage.stream(org, &key).await {
                    Ok(body) => Response::builder()
                        .header(header::CONTENT_TYPE, "video/mp2t")
                        .header(header::CACHE_CONTROL, format!("public, max-age={left}, immutable"))
                        .header("x-content-type-options", "nosniff")
                        .body(body).unwrap(),
                    Err(_) => media_err(StatusCode::NOT_FOUND, "Not found"),
                },
                Err(_) => media_err(StatusCode::NOT_FOUND, "Not found"),
            }
        }
    }
}

// ---------- LiveKit tells us a recording ended ----------

pub async fn webhook(State(st): State<AppState>, headers: HeaderMap, body: Bytes) -> ApiResult<Json<Value>> {
    let auth = headers.get(header::AUTHORIZATION).and_then(|v| v.to_str().ok()).unwrap_or("");
    livekit::verify_webhook(&st.settings.livekit_api_key, &st.settings.livekit_api_secret, auth, &body)
        .map_err(|_| ApiError::unauthorized())?;
    let v: Value = serde_json::from_slice(&body).map_err(|_| ApiError::bad_request("Not JSON."))?;
    let event = v["event"].as_str().unwrap_or("");
    if event == "egress_ended" || event == "egress_updated" {
        let info = if v["egressInfo"].is_object() { &v["egressInfo"] } else { &v["egress_info"] };
        if let Some(id) = info["egressId"].as_str().or(info["egress_id"].as_str()) {
            finish_egress(&st, id, info).await.map_err(|e| ApiError::new(StatusCode::SERVICE_UNAVAILABLE, "try_again", e.to_string()))?;
        }
    }
    Ok(Json(json!({ "ok": true })))
}

async fn finish_egress(st: &AppState, egress_id: &str, info: &Value) -> anyhow::Result<()> {
    let (done, failed, err) = livekit::egress_state(info);
    if !done { return Ok(()); }
    let Some(r) = sqlx::query_as::<_, RecordingRow>(&format!("SELECT {COLS} FROM recordings WHERE egress_id=$1 AND status='recording'"))
        .bind(egress_id).fetch_optional(&st.pool).await? else { return Ok(()) };
    let fail = |msg: String| async move {
        sqlx::query("UPDATE recordings SET status='failed', error=$2, updated_at=now() WHERE id=$1").bind(r.id).bind(msg).execute(&st.pool).await
    };
    if failed {
        fail(format!("The recording didn't finish: {err}")).await?;
        return Ok(());
    }
    match st.storage.size(r.org_id, &r.source_key).await {
        Ok(Some(n)) if n > 0 => {}
        _ => {
            fail("The recording file didn't arrive in storage. Check the Egress storage settings in the README.".into()).await?;
            return Ok(());
        }
    }
    sqlx::query("UPDATE recordings SET status='waiting', updated_at=now() WHERE id=$1 AND status='recording'").bind(r.id).execute(&st.pool).await?;
    worker::enqueue(st, Some(r.org_id), "transcode_recording", json!({ "recording_id": r.id })).await?;
    Ok(())
}

/// For servers without the webhook: ask LiveKit about running recordings.
pub async fn check_running(st: &AppState) -> anyhow::Result<()> {
    if st.settings.livekit_url.is_empty() { return Ok(()); }
    let rows: Vec<(String,)> = sqlx::query_as(
        "SELECT egress_id FROM recordings WHERE status='recording' AND egress_id IS NOT NULL AND updated_at < now() - interval '30 seconds' LIMIT 20",
    ).fetch_all(&st.pool).await?;
    for (e,) in rows {
        match livekit::recording_info(&st.settings, &e).await {
            Ok(Some(info)) => finish_egress(st, &e, &info).await?,
            Ok(None) => {}
            Err(err) => tracing::debug!(egress = %e, error = %err, "could not ask LiveKit about a recording"),
        }
    }
    sqlx::query("UPDATE recordings SET status='failed', error='The recording never finished.', updated_at=now() WHERE status='recording' AND created_at < now() - interval '12 hours'")
        .execute(&st.pool).await?;
    Ok(())
}

// ---------- In the background worker ----------

struct TempDir(std::path::PathBuf);
impl Drop for TempDir {
    fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.0); }
}

/// Encode a recording into its streams and store them.
pub async fn process(st: &AppState, id: Uuid) -> anyhow::Result<()> {
    let r: RecordingRow = sqlx::query_as(&format!("UPDATE recordings SET status='processing', updated_at=now() WHERE id=$1 AND status='waiting' RETURNING {COLS}"))
        .bind(id).fetch_optional(&st.pool).await?
        .ok_or_else(|| anyhow::anyhow!("recording {id} is not waiting to be encoded"))?;
    match encode(st, &r).await {
        Ok((duration, rs)) => {
            sqlx::query("UPDATE recordings SET status='ready', duration_s=$2, renditions=$3, error=NULL, updated_at=now() WHERE id=$1")
                .bind(id).bind(duration).bind(serde_json::to_value(&rs)?).execute(&st.pool).await?;
        }
        Err(e) => {
            let _ = st.storage.delete_prefix(r.org_id, &format!("{}/hls", folder(r.org_id, r.id))).await;
            sqlx::query("UPDATE recordings SET status='failed', error=$2, updated_at=now() WHERE id=$1").bind(id).bind(e.to_string()).execute(&st.pool).await?;
        }
    }
    Ok(())
}

async fn encode(st: &AppState, r: &RecordingRow) -> anyhow::Result<(f64, Vec<Rendition>)> {
    let l = media::Limits::from_settings(&st.settings)?;
    let (plan,): (String,) = sqlx::query_as("SELECT plan FROM orgs WHERE id=$1").bind(r.org_id).fetch_one(&st.pool).await?;
    let f = flags::resolve(&st.pool, &st.flags, r.org_id, &plan, None).await?;
    let cap = f.int("limits.max_recording_mb", 4096).max(1) as u64 * 1024 * 1024;
    let dir = st.settings.data_dir.join("tmp").join(format!("rec-{}", r.id));
    let _ = tokio::fs::remove_dir_all(&dir).await;
    tokio::fs::create_dir_all(dir.join("out")).await?;
    let _guard = TempDir(dir.clone());
    let input = dir.join("source");
    st.storage.copy_to_file(r.org_id, &r.source_key, &input, cap).await
        .map_err(|e| anyhow::anyhow!("the recording couldn't be fetched from storage ({e})"))?;
    let p = media::probe(&l, &input).await?;
    let max = st.settings.max_recording_minutes.max(1) as f64 * 60.0;
    if p.duration > max {
        anyhow::bail!("the recording is longer than {} minutes", st.settings.max_recording_minutes);
    }
    let rs = media::plan(&p)?;
    media::transcode(&l, &input, &dir.join("out"), &p, &rs).await?;
    // Store every piece, eight at a time; each quality's playlist goes last,
    // so a playlist never names a piece that isn't stored yet.
    let base = format!("{}/hls", folder(r.org_id, r.id));
    for x in &rs {
        let src = dir.join("out").join(&x.name);
        let mut names = vec![];
        let mut rd = tokio::fs::read_dir(&src).await?;
        while let Some(e) = rd.next_entry().await? {
            let n = e.file_name().to_string_lossy().into_owned();
            if media::is_segment_name(&n) { names.push(n); }
        }
        let sem = std::sync::Arc::new(tokio::sync::Semaphore::new(8));
        let mut set = tokio::task::JoinSet::new();
        for n in names {
            let (st2, sem, path, key, org) = (st.storage.clone(), sem.clone(), src.join(&n), format!("{base}/{}/{n}", x.name), r.org_id);
            set.spawn(async move {
                let _p = sem.acquire_owned().await?;
                st2.put_at(org, &key, tokio::fs::read(&path).await?).await
            });
        }
        while let Some(done) = set.join_next().await { done??; }
        st.storage.put_at(r.org_id, &format!("{base}/{}/index.m3u8", x.name), tokio::fs::read(src.join("index.m3u8")).await?).await?;
    }
    Ok((p.duration, rs))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_known_stream_files_are_served() {
        assert!(matches!(parse_media_path("master.m3u8"), Some(MediaPath::Master)));
        assert!(matches!(parse_media_path("720p/index.m3u8"), Some(MediaPath::Index(_))));
        assert!(matches!(parse_media_path("audio/c0000_0001.ts"), Some(MediaPath::Segment(..))));
        for bad in ["../source.mp4", "720p/../../source.mp4", "source.mp4", "4k/index.m3u8", "720p/source.mp4", "720p/c0000_0001.ts/x", "%2e%2e/x", ""] {
            assert!(parse_media_path(bad).is_none(), "{bad}");
        }
    }
}
