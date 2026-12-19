//! Large uploads, sent in 8 MB pieces that can be resent or resumed.
//!
//! 1. `POST /uploads` says what is coming (name, size, job). The server
//!    checks the limits and makes the storage key itself.
//! 2. `POST /uploads/{id}/links` hands out where each piece goes: a signed
//!    storage link that lasts 15 minutes and only takes exactly that many
//!    bytes (S3-style storage), or `PUT /uploads/{id}/parts/{n}` on this
//!    server (local disk). The app server never holds a whole file.
//! 3. `GET /uploads/{id}` shows which pieces arrived, so an app can resume
//!    after a dropped connection or a restart.
//! 4. `POST /uploads/{id}/complete` checks every piece and the total size,
//!    joins them, and queues the file for the background worker, which reads
//!    each resume in its own memory-capped process.

use crate::auth::{CurrentUser, Role};
use crate::error::{ApiError, ApiResult};
use crate::s3::PartInfo;
use crate::state::AppState;
use crate::storage::{MAX_PARTS, PART_SIZE};
use crate::{audit, intake, worker};
use axum::body::Body;
use axum::extract::{Path, Query, State};
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

/// Unfinished uploads a company may have at once, and their total size.
const MAX_OPEN: i64 = 20;
const MAX_OPEN_BYTES: i64 = 20 * 1024 * 1024 * 1024;
/// How long an unfinished upload is kept before it is cleared away.
const KEEP_HOURS: i64 = 24;

#[derive(sqlx::FromRow)]
pub struct UploadRow {
    pub id: Uuid,
    pub org_id: Uuid,
    pub user_id: Option<Uuid>,
    pub job_id: Option<Uuid>,
    pub interview_id: Option<Uuid>,
    pub filename: String,
    pub size_bytes: i64,
    pub part_size: i64,
    pub parts: i32,
    pub storage_key: String,
    pub storage_upload_id: String,
    pub backend: String,
    pub status: String,
    pub report: Option<Value>,
    pub error: Option<String>,
}

pub const COLS: &str = "id, org_id, user_id, job_id, interview_id, filename, size_bytes, part_size, parts, storage_key, storage_upload_id, backend, status, report, error";

pub fn is_recording_file(name: &str) -> bool {
    let n = name.to_lowercase();
    ["mp4", "m4a", "mov", "webm", "mkv", "mp3", "wav", "ogg"].iter().any(|e| n.ends_with(&format!(".{e}")))
}

pub fn is_zip(name: &str) -> bool {
    name.to_lowercase().ends_with(".zip")
}

/// Keep a file name readable and harmless: letters, digits and a few marks.
pub fn safe_name(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or("");
    let s: String = base.chars().filter(|c| c.is_alphanumeric() || " ._-()".contains(*c)).take(120).collect();
    let s = s.trim().trim_start_matches('.').to_string();
    if s.is_empty() { "file".into() } else { s }
}

/// What the last piece's size must be, and every other piece's.
pub fn expected_part_size(size: u64, part_size: u64, parts: u32, n: u32) -> Option<u64> {
    if n == 0 || n > parts { return None; }
    if n < parts { Some(part_size) } else { Some(size - part_size * (parts as u64 - 1)) }
}

async fn load(st: &AppState, me: &CurrentUser, id: Uuid) -> ApiResult<UploadRow> {
    sqlx::query_as::<_, UploadRow>(&format!("SELECT {COLS} FROM uploads WHERE id=$1 AND org_id=$2"))
        .bind(id).bind(me.org_id).fetch_optional(&st.pool).await?
        .ok_or_else(|| ApiError::not_found("Upload"))
}

fn view(u: &UploadRow, received: &[PartInfo]) -> Value {
    json!({
        "id": u.id, "job_id": u.job_id, "interview_id": u.interview_id, "filename": u.filename, "size": u.size_bytes,
        "part_size": u.part_size, "parts": u.parts, "status": u.status,
        "direct": u.backend == "s3",
        "received": received.iter().map(|p| p.number).collect::<Vec<_>>(),
        "report": u.report, "error": u.error,
    })
}

#[derive(Deserialize)]
pub struct NewUpload {
    /// Resumes for a job…
    pub job_id: Option<Uuid>,
    /// …or the recording of an interview.
    pub interview_id: Option<Uuid>,
    pub filename: String,
    pub size: u64,
}

pub async fn create(State(st): State<AppState>, me: CurrentUser, Json(b): Json<NewUpload>) -> ApiResult<Json<Value>> {
    me.require(Role::Recruiter)?;
    st.limits.hit(&format!("uploads:{}", me.id), 200, std::time::Duration::from_secs(60 * 60))?;
    let name = safe_name(&b.filename);
    if b.size == 0 {
        return Err(ApiError::bad_request("The file is empty."));
    }
    let id = Uuid::new_v4();
    let (key, limit_mb, what) = match (b.job_id, b.interview_id) {
        (Some(job), None) => {
            me.require_flag("intake.manual_upload")?;
            intake::load_job(&st, me.org_id, job).await?;
            let zip = is_zip(&name);
            if !zip && !hr_core::extract::is_resume_file(std::path::Path::new(&name)) {
                return Err(ApiError::bad_request("Send PDF, Word (.docx), RTF or text resumes, or a ZIP of them."));
            }
            let limit = if zip { me.flags.int("limits.max_bulk_upload_mb", 2048) } else { me.flags.int("limits.max_upload_mb", 20) };
            (format!("{}/incoming/{id}/file", me.org_id), limit, if zip { "ZIP" } else { "Resume" })
        }
        (None, Some(iv)) => {
            me.require_flag("interviews.recording")?;
            let iv = crate::routes::interviews::load(&st, &me, iv).await?;
            crate::routes::recordings::check_consent(&st, &iv).await?;
            if !is_recording_file(&name) {
                return Err(ApiError::bad_request("Send the recording as MP4, MOV, WebM, MKV, M4A, MP3, WAV or Ogg."));
            }
            (format!("{}/source", crate::routes::recordings::folder(me.org_id, id)), me.flags.int("limits.max_recording_mb", 4096), "Recording")
        }
        _ => return Err(ApiError::bad_request("Say which job the resumes are for, or which interview the recording is of.")),
    };
    let limit_mb = limit_mb.max(1) as u64;
    if b.size > limit_mb * 1024 * 1024 {
        return Err(ApiError::bad_request(format!("{what} files can be up to {limit_mb} MB on your plan.")));
    }
    let parts = b.size.div_ceil(PART_SIZE);
    if parts > MAX_PARTS {
        return Err(ApiError::bad_request("The file is too large."));
    }
    let (open, open_bytes): (i64, Option<i64>) = sqlx::query_as(
        "SELECT count(*), sum(size_bytes)::bigint FROM uploads WHERE org_id=$1 AND status='receiving' AND expires_at > now()",
    ).bind(me.org_id).fetch_one(&st.pool).await?;
    if open >= MAX_OPEN || open_bytes.unwrap_or(0) + b.size as i64 > MAX_OPEN_BYTES {
        return Err(ApiError::bad_request("Too many uploads are still unfinished. Finish or cancel some first."));
    }
    let storage_id = st.storage.start_upload(me.org_id, &key).await.map_err(|e| ApiError::new(axum::http::StatusCode::SERVICE_UNAVAILABLE, "storage_down", format!("File storage can't be reached right now ({e}).")))?;
    let row: UploadRow = sqlx::query_as(&format!(
        "INSERT INTO uploads (id, org_id, user_id, job_id, interview_id, filename, size_bytes, part_size, parts, storage_key, storage_upload_id, backend, status, expires_at)
         VALUES ($1,$2,$3,$4,$13,$5,$6,$7,$8,$9,$10,$11,'receiving', now() + make_interval(hours => $12)) RETURNING {COLS}"
    ))
    .bind(id).bind(me.org_id).bind(me.id).bind(b.job_id).bind(&name).bind(b.size as i64).bind(PART_SIZE as i64).bind(parts as i32)
    .bind(&key).bind(&storage_id).bind(st.storage.kind()).bind(KEEP_HOURS as i32).bind(b.interview_id)
    .fetch_one(&st.pool).await?;
    audit::log(&st.pool, me.org_id, Some(me.id), "upload.started", "upload", Some(id.to_string()), json!({ "filename": name, "size": b.size })).await?;
    Ok(Json(view(&row, &[])))
}

pub async fn get(State(st): State<AppState>, me: CurrentUser, Path(id): Path<Uuid>) -> ApiResult<Json<Value>> {
    me.require(Role::Recruiter)?;
    let u = load(&st, &me, id).await?;
    let received = if u.status == "receiving" {
        st.storage.parts(me.org_id, &u.storage_key, &u.storage_upload_id).await.unwrap_or_default()
    } else { vec![] };
    Ok(Json(view(&u, &received)))
}

#[derive(Deserialize)]
pub struct ListQuery {
    pub job_id: Option<Uuid>,
}

pub async fn list(State(st): State<AppState>, me: CurrentUser, Query(q): Query<ListQuery>) -> ApiResult<Json<Vec<Value>>> {
    me.require(Role::Recruiter)?;
    let rows: Vec<UploadRow> = sqlx::query_as(&format!(
        "SELECT {COLS} FROM uploads WHERE org_id=$1 AND ($2::uuid IS NULL OR job_id=$2) ORDER BY created_at DESC LIMIT 50"
    )).bind(me.org_id).bind(q.job_id).fetch_all(&st.pool).await?;
    Ok(Json(rows.iter().map(|u| view(u, &[])).collect()))
}

#[derive(Deserialize)]
pub struct LinksReq {
    pub parts: Vec<u32>,
}

pub async fn links(State(st): State<AppState>, me: CurrentUser, Path(id): Path<Uuid>, Json(b): Json<LinksReq>) -> ApiResult<Json<Value>> {
    me.require(Role::Recruiter)?;
    let u = load(&st, &me, id).await?;
    if u.status != "receiving" {
        return Err(ApiError::bad_request("This upload is no longer taking pieces."));
    }
    if b.parts.is_empty() || b.parts.len() > 100 {
        return Err(ApiError::bad_request("Ask for 1 to 100 pieces at a time."));
    }
    let mut out = vec![];
    for n in b.parts {
        let len = expected_part_size(u.size_bytes as u64, u.part_size as u64, u.parts as u32, n)
            .ok_or_else(|| ApiError::bad_request(format!("There is no piece {n}.")))?;
        let link = st.storage.part_link(me.org_id, &u.storage_key, &u.storage_upload_id, n, len).map_err(|e| ApiError::bad_request(e.to_string()))?;
        out.push(match link {
            // Straight to storage. The link carries its own permission; send no sign-in with it.
            Some(url) => json!({ "number": n, "size": len, "url": url, "send_token": false }),
            None => json!({ "number": n, "size": len, "url": format!("/api/v1/uploads/{id}/parts/{n}"), "send_token": true }),
        });
    }
    Ok(Json(json!({ "parts": out, "expires_in": 15 * 60 })))
}

/// Local disk only: one piece, streamed to disk as it arrives.
pub async fn put_part(State(st): State<AppState>, me: CurrentUser, Path((id, n)): Path<(Uuid, u32)>, body: Body) -> ApiResult<Json<Value>> {
    me.require(Role::Recruiter)?;
    let u = load(&st, &me, id).await?;
    if u.status != "receiving" {
        return Err(ApiError::bad_request("This upload is no longer taking pieces."));
    }
    if u.backend != "local" || st.storage.kind() != "local" {
        return Err(ApiError::bad_request("On this server pieces go straight to storage. Ask for links first."));
    }
    let len = expected_part_size(u.size_bytes as u64, u.part_size as u64, u.parts as u32, n)
        .ok_or_else(|| ApiError::bad_request(format!("There is no piece {n}.")))?;
    let got = st.storage.write_part(me.org_id, &u.storage_key, n, len, body).await.map_err(|e| ApiError::bad_request(e.to_string()))?;
    Ok(Json(json!({ "number": n, "size": got })))
}

pub async fn complete(State(st): State<AppState>, me: CurrentUser, Path(id): Path<Uuid>) -> ApiResult<Json<Value>> {
    me.require(Role::Recruiter)?;
    let mut tx = st.pool.begin().await?;
    // One finish at a time for an upload, so a double click queues it once.
    let u: UploadRow = sqlx::query_as(&format!("SELECT {COLS} FROM uploads WHERE id=$1 AND org_id=$2 FOR UPDATE"))
        .bind(id).bind(me.org_id).fetch_optional(&mut *tx).await?.ok_or_else(|| ApiError::not_found("Upload"))?;
    if u.status != "receiving" {
        return Ok(Json(view(&u, &[])));
    }
    if let Some(iv) = u.interview_id {
        // Consent is checked again: someone may have changed their answer.
        let iv = crate::routes::interviews::load(&st, &me, iv).await?;
        if let Err(e) = crate::routes::recordings::check_consent(&st, &iv).await {
            let _ = st.storage.cancel_upload(me.org_id, &u.storage_key, &u.storage_upload_id).await;
            sqlx::query("UPDATE uploads SET status='cancelled', error=$2, updated_at=now() WHERE id=$1").bind(id).bind(&e.message).execute(&mut *tx).await?;
            tx.commit().await?;
            return Err(e);
        }
    }
    let parts = st.storage.parts(me.org_id, &u.storage_key, &u.storage_upload_id).await
        .map_err(|e| ApiError::new(axum::http::StatusCode::SERVICE_UNAVAILABLE, "storage_down", e.to_string()))?;
    let numbers: Vec<u32> = parts.iter().map(|p| p.number).collect();
    let want: Vec<u32> = (1..=u.parts as u32).collect();
    if numbers != want {
        let missing: Vec<String> = want.iter().filter(|n| !numbers.contains(n)).take(20).map(|n| n.to_string()).collect();
        return Err(ApiError::bad_request(format!("Some pieces haven't arrived yet: {}.", missing.join(", "))));
    }
    for p in &parts {
        let len = expected_part_size(u.size_bytes as u64, u.part_size as u64, u.parts as u32, p.number).unwrap_or(0);
        if p.size != len {
            // A piece that doesn't match what was promised: throw the upload away.
            let _ = st.storage.cancel_upload(me.org_id, &u.storage_key, &u.storage_upload_id).await;
            sqlx::query("UPDATE uploads SET status='failed', error=$2, updated_at=now() WHERE id=$1").bind(id).bind("A piece had the wrong size.").execute(&mut *tx).await?;
            tx.commit().await?;
            return Err(ApiError::bad_request(format!("Piece {} has the wrong size, so the upload was cancelled. Please send the file again.", p.number)));
        }
    }
    st.storage.finish_upload(me.org_id, &u.storage_key, &u.storage_upload_id, &parts).await
        .map_err(|e| ApiError::new(axum::http::StatusCode::SERVICE_UNAVAILABLE, "storage_down", e.to_string()))?;
    if let Some(iv) = u.interview_id {
        sqlx::query("INSERT INTO recordings (id, org_id, interview_id, source, source_key, status, created_by) VALUES ($1,$2,$3,'upload',$4,'waiting',$5)")
            .bind(u.id).bind(me.org_id).bind(iv).bind(&u.storage_key).bind(me.id).execute(&mut *tx).await?;
        let row: UploadRow = sqlx::query_as(&format!("UPDATE uploads SET status='done', updated_at=now() WHERE id=$1 RETURNING {COLS}"))
            .bind(id).fetch_one(&mut *tx).await?;
        tx.commit().await?;
        worker::enqueue(&st, Some(me.org_id), "transcode_recording", json!({ "recording_id": id })).await?;
        audit::log(&st.pool, me.org_id, Some(me.id), "recording.uploaded", "interview", Some(iv.to_string()), json!({ "recording_id": id })).await?;
        let mut v = view(&row, &[]);
        v["recording_id"] = json!(id);
        return Ok(Json(v));
    }
    let row: UploadRow = sqlx::query_as(&format!("UPDATE uploads SET status='queued', updated_at=now() WHERE id=$1 RETURNING {COLS}"))
        .bind(id).fetch_one(&mut *tx).await?;
    tx.commit().await?;
    worker::enqueue(&st, Some(me.org_id), "process_upload", json!({ "upload_id": id })).await?;
    Ok(Json(view(&row, &[])))
}

pub async fn cancel(State(st): State<AppState>, me: CurrentUser, Path(id): Path<Uuid>) -> ApiResult<Json<Value>> {
    me.require(Role::Recruiter)?;
    let u = load(&st, &me, id).await?;
    if u.status == "receiving" {
        let _ = st.storage.cancel_upload(me.org_id, &u.storage_key, &u.storage_upload_id).await;
        sqlx::query("UPDATE uploads SET status='cancelled', updated_at=now() WHERE id=$1 AND status='receiving'").bind(id).execute(&st.pool).await?;
    }
    Ok(Json(json!({ "cancelled": u.status == "receiving" })))
}

// ---------- In the background worker ----------

fn read_err(e: ApiError) -> anyhow::Error {
    anyhow::anyhow!("{}", e.message)
}

/// Read a finished upload: one resume, or a ZIP of them, entry by entry.
pub async fn process(st: &AppState, upload_id: Uuid) -> anyhow::Result<()> {
    let u: UploadRow = sqlx::query_as(&format!("UPDATE uploads SET status='reading', updated_at=now() WHERE id=$1 AND status='queued' RETURNING {COLS}"))
        .bind(upload_id).fetch_optional(&st.pool).await?
        .ok_or_else(|| anyhow::anyhow!("upload {upload_id} is not waiting to be read"))?;
    let result = read_upload(st, &u).await;
    // The incoming copy isn't needed any more: each resume is kept on its own.
    let _ = st.storage.delete(u.org_id, &u.storage_key).await;
    match result {
        Ok(report) => {
            sqlx::query("UPDATE uploads SET status='done', report=$2, updated_at=now() WHERE id=$1").bind(u.id).bind(serde_json::to_value(&report)?).execute(&st.pool).await?;
        }
        Err(e) => {
            sqlx::query("UPDATE uploads SET status='failed', error=$2, updated_at=now() WHERE id=$1").bind(u.id).bind(e.to_string()).execute(&st.pool).await?;
        }
    }
    Ok(())
}

async fn read_upload(st: &AppState, u: &UploadRow) -> anyhow::Result<intake::Report> {
    let (plan,): (String,) = sqlx::query_as("SELECT plan FROM orgs WHERE id=$1").bind(u.org_id).fetch_one(&st.pool).await?;
    let f = crate::flags::resolve(&st.pool, &st.flags, u.org_id, &plan, u.user_id).await?;
    let cx = intake::Context {
        org_id: u.org_id,
        user_id: u.user_id,
        job_id: u.job_id,
        source: "upload".into(),
        source_id: None,
        auto_merge: f.on("dedupe.auto_merge"),
        webhook: f.on("integrations.webhook").then(|| f.str("integrations.webhook_url")),
        consent_text: None,
    };
    let per_file = f.int("limits.max_upload_mb", 20).max(1) as u64 * 1024 * 1024;
    let tmp_dir = st.settings.data_dir.join("tmp");
    tokio::fs::create_dir_all(&tmp_dir).await?;
    let tmp = tmp_dir.join(u.id.to_string());
    let got = st.storage.copy_to_file(u.org_id, &u.storage_key, &tmp, u.size_bytes as u64).await;
    let cleanup = scopeguard(tmp.clone());
    let got = got?;
    if got != u.size_bytes as u64 {
        anyhow::bail!("the stored file is {got} bytes, not the {} that were sent", u.size_bytes);
    }
    let mut report = intake::Report::default();
    if !is_zip(&u.filename) {
        let bytes = tokio::fs::read(&tmp).await?;
        report.push(intake::ingest_file(st, &cx, &u.filename, bytes, None).await.map_err(read_err)?);
        drop(cleanup);
        return Ok(report);
    }
    // A ZIP: a separate thread takes out one resume at a time, so memory
    // holds at most a couple of resumes however big the ZIP is.
    let (tx, mut rx) = tokio::sync::mpsc::channel::<Result<(String, Vec<u8>), String>>(2);
    let path = tmp.clone();
    let total_cap = (u.size_bytes as u64).saturating_mul(4).max(512 * 1024 * 1024);
    let reader = tokio::task::spawn_blocking(move || unzip_each(&path, per_file, total_cap, |item| tx.blocking_send(item).is_ok()));
    while let Some(item) = rx.recv().await {
        match item {
            Ok((name, bytes)) => report.push(intake::ingest_file(st, &cx, &name, bytes, None).await.map_err(read_err)?),
            Err(msg) => {
                report.push(intake::failed(st, &cx, &u.filename, msg).await.map_err(read_err)?);
            }
        }
    }
    reader.await?;
    drop(cleanup);
    Ok(report)
}

/// Limits for a ZIP read entry by entry.
pub const ZIP_MAX_ENTRIES: usize = 5000;

/// Take resumes out of the ZIP at `path` one by one, counting the bytes that
/// really come out (a ZIP can lie about sizes). Stops at the first limit hit.
pub fn unzip_each(path: &std::path::Path, per_file: u64, total_cap: u64, mut send: impl FnMut(Result<(String, Vec<u8>), String>) -> bool) {
    use std::io::Read;
    let file = match std::fs::File::open(path) { Ok(f) => f, Err(e) => { send(Err(e.to_string())); return; } };
    let mut z = match zip::ZipArchive::new(std::io::BufReader::new(file)) {
        Ok(z) => z,
        Err(e) => { send(Err(format!("Not a readable ZIP: {e}"))); return; }
    };
    if z.len() > ZIP_MAX_ENTRIES {
        send(Err(format!("The ZIP has more than {ZIP_MAX_ENTRIES} files. Split it into smaller ones.")));
        return;
    }
    let mut total = 0u64;
    for i in 0..z.len() {
        let mut f = match z.by_index(i) { Ok(f) => f, Err(e) => { send(Err(e.to_string())); return; } };
        if f.is_dir() || f.is_symlink() { continue; }
        let Ok(full) = f.name().map(|s| s.to_string()) else { continue };
        let name = full.rsplit(['/', '\\']).next().unwrap_or("").to_string();
        if name.starts_with('.') || name.starts_with("__") || !hr_core::extract::is_resume_file(std::path::Path::new(&name)) {
            continue;
        }
        let mut buf = Vec::new();
        if let Err(e) = f.by_ref().take(per_file + 1).read_to_end(&mut buf) {
            if !send(Err(format!("{name}: {e}"))) { return; }
            continue;
        }
        if buf.len() as u64 > per_file {
            if !send(Err(format!("{name} is larger than the {} MB limit for one resume.", per_file / 1024 / 1024))) { return; }
            continue;
        }
        total += buf.len() as u64;
        if total > total_cap {
            send(Err(format!("The ZIP unpacks to more than {} MB.", total_cap / 1024 / 1024)));
            return;
        }
        if !send(Ok((name, buf))) { return; }
    }
}

/// Removes a temporary file when dropped, on every path out.
struct TempFile(std::path::PathBuf);
impl Drop for TempFile {
    fn drop(&mut self) { let _ = std::fs::remove_file(&self.0); }
}
fn scopeguard(p: std::path::PathBuf) -> TempFile { TempFile(p) }

/// Clear away uploads that were never finished.
pub async fn clear_stale(st: &AppState) -> anyhow::Result<()> {
    let rows: Vec<UploadRow> = sqlx::query_as(&format!(
        "UPDATE uploads SET status='cancelled', error='Not finished in time', updated_at=now()
         WHERE id IN (SELECT id FROM uploads WHERE status='receiving' AND expires_at < now() LIMIT 100) RETURNING {COLS}"
    )).fetch_all(&st.pool).await?;
    for u in rows {
        let _ = st.storage.cancel_upload(u.org_id, &u.storage_key, &u.storage_upload_id).await;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn piece_sizes_add_up() {
        let mb = 1024 * 1024;
        assert_eq!(expected_part_size(20 * mb, 8 * mb, 3, 1), Some(8 * mb));
        assert_eq!(expected_part_size(20 * mb, 8 * mb, 3, 3), Some(4 * mb));
        assert_eq!(expected_part_size(20 * mb, 8 * mb, 3, 4), None);
        assert_eq!(expected_part_size(20 * mb, 8 * mb, 3, 0), None);
        assert_eq!(expected_part_size(5, 8 * mb, 1, 1), Some(5));
    }

    #[test]
    fn recording_types() {
        assert!(is_recording_file("call.MP4") && is_recording_file("a.webm") && is_recording_file("x.m4a"));
        assert!(!is_recording_file("x.m3u8") && !is_recording_file("list.txt") && !is_recording_file("mp4"));
    }

    #[test]
    fn file_names_are_tamed() {
        assert_eq!(safe_name("../../etc/passwd.pdf"), "passwd.pdf");
        assert_eq!(safe_name("C:\\x\\cv.docx"), "cv.docx");
        assert_eq!(safe_name("<script>.pdf"), "script.pdf");
        assert_eq!(safe_name(".."), "file");
    }
}
