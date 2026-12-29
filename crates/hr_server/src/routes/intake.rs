use crate::auth::{CurrentUser, Role};
use crate::crypto;
use crate::error::{ApiError, ApiResult};
use crate::intake::{self, Context, Report};
use crate::state::AppState;
use crate::worker;
use axum::extract::{Multipart, Path, Query, State};
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};
use std::io::{Cursor, Read};
use uuid::Uuid;

const ZIP_MAX_ENTRIES: usize = 500;
const ZIP_MAX_TOTAL: u64 = 300 * 1024 * 1024;

fn context(me: &CurrentUser, job_id: Option<Uuid>, source: &str) -> Context {
    Context {
        org_id: me.org_id,
        user_id: Some(me.id),
        job_id,
        source: source.into(),
        source_id: None,
        auto_merge: me.flags.on("dedupe.auto_merge"),
        webhook: me.flags.on("integrations.webhook").then(|| me.flags.str("integrations.webhook_url")),
        consent_text: None,
    }
}

async fn read_files(mut mp: Multipart, max_bytes: usize) -> ApiResult<Vec<(String, Vec<u8>)>> {
    let mut out = vec![];
    while let Some(field) = mp.next_field().await.map_err(|e| ApiError::bad_request(format!("Upload failed: {e}")))? {
        let Some(name) = field.file_name().map(|s| s.to_string()) else { continue };
        let bytes = field.bytes().await.map_err(|e| ApiError::bad_request(format!("Upload failed: {e}")))?;
        if bytes.len() > max_bytes {
            return Err(ApiError::bad_request(format!("{name} is larger than the {} MB limit.", max_bytes / 1024 / 1024)));
        }
        let base = name.rsplit(['/', '\\']).next().unwrap_or(&name).to_string();
        out.push((base, bytes.to_vec()));
    }
    Ok(out)
}

/// Unpack resume files from a ZIP, with limits so a hostile archive can't
/// fill the server. The sizes written in a ZIP can lie, so the limit counts
/// the bytes actually unpacked.
pub fn unzip_resumes(bytes: &[u8]) -> Result<Vec<(String, Vec<u8>)>, String> {
    unzip_resumes_limited(bytes, ZIP_MAX_TOTAL)
}

pub fn unzip_resumes_limited(bytes: &[u8], max_total: u64) -> Result<Vec<(String, Vec<u8>)>, String> {
    let mut z = zip::ZipArchive::new(Cursor::new(bytes)).map_err(|e| format!("Not a readable ZIP: {e}"))?;
    if z.len() > ZIP_MAX_ENTRIES {
        return Err(format!("The ZIP has more than {ZIP_MAX_ENTRIES} files. Split it into smaller ones."));
    }
    let too_big = || format!("The ZIP unpacks to more than {} MB.", max_total / 1024 / 1024);
    let mut total = 0u64;
    let mut out = vec![];
    for i in 0..z.len() {
        let mut f = z.by_index(i).map_err(|e| e.to_string())?;
        if f.is_dir() || f.is_symlink() { continue; }
        let full = f.name().map_err(|e| e.to_string())?.to_string();
        let name = full.rsplit(['/', '\\']).next().unwrap_or("").to_string();
        if name.starts_with('.') || name.starts_with("__") || !hr_core::extract::is_document_resume(std::path::Path::new(&name)) {
            continue;
        }
        if total.saturating_add(f.size()) > max_total {
            return Err(too_big());
        }
        let left = max_total - total;
        let mut buf = Vec::with_capacity(f.size().min(left).min(64 * 1024 * 1024) as usize);
        // Read one byte past what is left, to notice an entry that is bigger than it says.
        f.by_ref().take(left + 1).read_to_end(&mut buf).map_err(|e| e.to_string())?;
        total += buf.len() as u64;
        if total > max_total {
            return Err(too_big());
        }
        out.push((name, buf));
    }
    Ok(out)
}

/// Upload resumes (PDF, Word, text, or a ZIP of them) for a job.
pub async fn upload(State(st): State<AppState>, me: CurrentUser, Path(job_id): Path<Uuid>, mp: Multipart) -> ApiResult<Json<Report>> {
    me.require(Role::Recruiter)?;
    me.require_flag("intake.manual_upload")?;
    let _ = intake::load_job(&st, me.org_id, job_id).await?;
    let max = me.flags.int("limits.max_upload_mb", 20).max(1) as usize * 1024 * 1024;
    let files = read_files(mp, max.max(ZIP_MAX_TOTAL as usize / 3)).await?;
    if files.is_empty() {
        return Err(ApiError::bad_request("No files were attached."));
    }
    let cx = context(&me, Some(job_id), "upload");
    let mut report = Report::default();
    for (name, bytes) in files {
        if name.to_lowercase().ends_with(".zip") {
            match unzip_resumes(&bytes) {
                Ok(inner) => {
                    for (n, b) in inner {
                        report.push(intake::ingest_file(&st, &cx, &n, b, None).await?);
                    }
                }
                Err(e) => report.push(intake::failed(&st, &cx, &name, e).await?),
            }
        } else if bytes.len() > max {
            report.push(intake::failed(&st, &cx, &name, "Larger than the upload limit.").await?);
        } else if hr_core::extract::is_resume_file(std::path::Path::new(&name)) {
            report.push(intake::ingest_file(&st, &cx, &name, bytes, None).await?);
        } else {
            report.push(intake::failed(&st, &cx, &name, "Only PDF, Word (.docx), RTF, text or ZIP files can be read.").await?);
        }
    }
    Ok(Json(report))
}

#[derive(Debug, Default, Clone, serde::Serialize)]
pub struct ColumnMap {
    pub name: Option<usize>,
    pub first_name: Option<usize>,
    pub last_name: Option<usize>,
    pub email: Option<usize>,
    pub phone: Option<usize>,
    pub location: Option<usize>,
    pub experience: Option<usize>,
    pub skills: Option<usize>,
    pub profile: Option<usize>,
    pub summary: Option<usize>,
}

/// Guess which column is which from the header row of a Naukri, LinkedIn,
/// Indeed or home-made export.
pub fn map_columns(headers: &[String]) -> ColumnMap {
    let mut m = ColumnMap::default();
    for (i, h) in headers.iter().enumerate() {
        let h = h.trim().to_lowercase();
        let has = |w: &[&str]| w.iter().any(|x| h.contains(x));
        if m.email.is_none() && has(&["email", "e-mail", "mail id"]) { m.email = Some(i); }
        else if m.phone.is_none() && has(&["phone", "mobile", "contact no", "contact number", "cell"]) { m.phone = Some(i); }
        else if m.first_name.is_none() && has(&["first name", "firstname", "given name"]) { m.first_name = Some(i); }
        else if m.last_name.is_none() && has(&["last name", "lastname", "surname", "family name"]) { m.last_name = Some(i); }
        else if m.name.is_none() && (h == "name" || has(&["full name", "candidate name", "applicant name", "candidate"])) { m.name = Some(i); }
        else if m.location.is_none() && has(&["location", "city", "current location"]) { m.location = Some(i); }
        else if m.experience.is_none() && has(&["experience", "exp", "work ex"]) { m.experience = Some(i); }
        else if m.skills.is_none() && has(&["skill"]) { m.skills = Some(i); }
        else if m.profile.is_none() && has(&["linkedin", "profile url", "profile link", "url", "github"]) { m.profile = Some(i); }
        else if m.summary.is_none() && has(&["summary", "headline", "designation", "current title", "title", "resume"]) { m.summary = Some(i); }
    }
    m
}

pub fn row_to_input(m: &ColumnMap, row: &[String], rowno: usize) -> hr_core::CandidateInput {
    let get = |c: Option<usize>| c.and_then(|i| row.get(i)).map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
    let name = get(m.name).or_else(|| {
        let n = [get(m.first_name), get(m.last_name)].into_iter().flatten().collect::<Vec<_>>().join(" ");
        (!n.is_empty()).then_some(n)
    });
    let skills_text = get(m.skills).unwrap_or_default();
    let summary = get(m.summary).unwrap_or_default();
    let all_text = row.iter().map(|s| s.trim()).filter(|s| !s.is_empty()).collect::<Vec<_>>().join("\n");
    let mut skills: Vec<String> = hr_core::skills::find_skills(&format!("{skills_text}\n{summary}"), &[]).into_iter().collect();
    skills.sort();
    let email = get(m.email).and_then(|e| hr_core::parse::find_emails(&e).into_iter().next());
    hr_core::CandidateInput {
        name: name.unwrap_or_else(|| email.clone().map(|e| e.split('@').next().unwrap_or("").to_string()).unwrap_or_else(|| "Unknown".into())),
        email,
        phone: get(m.phone),
        location: get(m.location).map(|l| hr_core::parse::title_case(l.split(',').next().unwrap_or(&l).trim())),
        years_experience: get(m.experience).and_then(|e| hr_core::parse::parse_experience_value(&e)),
        skills,
        resume_text: all_text.clone(),
        profile_url: get(m.profile).filter(|u| u.starts_with("http")),
        links: vec![],
        open_to_work: hr_core::parse::is_open_to_work(&all_text),
        consent: false,
        source: "csv".into(),
        source_ref: format!("row {rowno}"),
    }
}

/// Read rows from CSV or an Excel sheet.
/// Limits for a spreadsheet of applicants.
pub const TABLE_MAX_UNPACKED: u64 = 100 * 1024 * 1024;
pub const TABLE_MAX_ROWS: usize = 50_000;
pub const TABLE_MAX_COLS: usize = 200;

/// Reads every part of a ZIP-based file and fails if it unpacks to more than `max` bytes.
fn unpacked_size_ok(bytes: &[u8], max: u64) -> Result<(), String> {
    let mut z = zip::ZipArchive::new(Cursor::new(bytes)).map_err(|e| format!("Could not open the Excel file: {e}"))?;
    let mut left = max;
    for i in 0..z.len() {
        let mut f = z.by_index(i).map_err(|e| format!("Could not open the Excel file: {e}"))?;
        let n = std::io::copy(&mut (&mut f).take(left + 1), &mut std::io::sink()).map_err(|e| format!("Could not open the Excel file: {e}"))?;
        if n > left { return Err(format!("The Excel file unpacks to more than {} MB.", max / 1024 / 1024)); }
        left -= n;
    }
    Ok(())
}

pub fn read_table(name: &str, bytes: &[u8]) -> Result<Vec<Vec<String>>, String> {
    let lower = name.to_lowercase();
    if lower.ends_with(".xlsx") || lower.ends_with(".xls") {
        use calamine::{Data, Reader, Xlsx};
        // An .xlsx is a ZIP of XML. Measure what it really unpacks to first,
        // then read cell by cell, so a tiny file that claims a sheet of
        // millions of empty cells can't eat the server's memory.
        unpacked_size_ok(bytes, TABLE_MAX_UNPACKED)?;
        let mut wb: Xlsx<_> = Xlsx::new(Cursor::new(bytes.to_vec())).map_err(|e| format!("Could not open the Excel file: {e}"))?;
        let sheet = wb.sheet_names().first().cloned().ok_or("The Excel file has no sheets.")?;
        let mut cells = wb.worksheet_cells_reader(&sheet).map_err(|e| e.to_string())?;
        let mut got: Vec<(usize, usize, String)> = vec![];
        while let Some(c) = cells.next_cell().map_err(|e| e.to_string())? {
            let (r, col) = (c.get_position().0 as usize, c.get_position().1 as usize);
            let v = Data::from(c.get_value().clone()).to_string();
            if v.is_empty() { continue; }
            if r >= TABLE_MAX_ROWS { return Err(format!("The sheet has more than {TABLE_MAX_ROWS} rows. Split it into smaller files.")); }
            if col >= TABLE_MAX_COLS { continue; }
            got.push((r, col, v));
        }
        let (r0, c0) = (got.iter().map(|g| g.0).min().unwrap_or(0), got.iter().map(|g| g.1).min().unwrap_or(0));
        let height = got.iter().map(|g| g.0 - r0 + 1).max().unwrap_or(0);
        let width = got.iter().map(|g| g.1 - c0 + 1).max().unwrap_or(0);
        let mut out = vec![vec![String::new(); width]; height];
        for (r, c, v) in got { out[r - r0][c - c0] = v; }
        Ok(out)
    } else {
        let text = String::from_utf8_lossy(bytes);
        let text = text.trim_start_matches('\u{feff}');
        let mut rdr = csv::ReaderBuilder::new().has_headers(false).flexible(true).from_reader(text.as_bytes());
        let mut out = vec![];
        for r in rdr.records() {
            let r = r.map_err(|e| format!("CSV problem: {e}"))?;
            out.push(r.iter().map(String::from).collect());
        }
        Ok(out)
    }
}

pub async fn import_table(State(st): State<AppState>, me: CurrentUser, Path(job_id): Path<Uuid>, mp: Multipart) -> ApiResult<Json<Value>> {
    me.require(Role::Recruiter)?;
    me.require_flag("intake.csv_import")?;
    let _ = intake::load_job(&st, me.org_id, job_id).await?;
    let files = read_files(mp, 50 * 1024 * 1024).await?;
    let (name, bytes) = files.into_iter().next().ok_or_else(|| ApiError::bad_request("Attach a CSV or Excel file."))?;
    let rows = read_table(&name, &bytes).map_err(ApiError::bad_request)?;
    let Some((head, body)) = rows.split_first() else { return Err(ApiError::bad_request("The file is empty.")) };
    let map = map_columns(head);
    if map.email.is_none() && map.phone.is_none() {
        return Err(ApiError::bad_request("Couldn't find an email or phone column. Check the first row has column names."));
    }
    if body.len() > 20_000 {
        return Err(ApiError::bad_request("Import at most 20,000 rows at a time."));
    }
    let cx = context(&me, Some(job_id), "csv");
    let mut report = Report::default();
    for (i, r) in body.iter().enumerate() {
        if r.iter().all(|c| c.trim().is_empty()) { continue; }
        let input = row_to_input(&map, r, i + 2);
        let label = format!("{name} row {}", i + 2);
        // A row with no way to reach the person, and nothing to match
        // duplicates on, isn't worth adding.
        let blank = |v: &Option<String>| v.as_deref().map(str::trim).unwrap_or("").is_empty();
        if blank(&input.email) && blank(&input.phone) {
            let item = intake::ItemResult { item: label.clone(), outcome: intake::Outcome::Skipped, message: "No email or phone on this row.".into(), candidate_id: None, score: None };
            intake::write_log(&st, &cx, &item).await?;
            report.push(item);
            continue;
        }
        report.push(intake::ingest(&st, &cx, &label, input, None).await?);
    }
    Ok(Json(json!({ "columns": map, "report": report })))
}

#[derive(Deserialize)]
pub struct NewImap {
    pub name: String,
    pub host: String,
    pub port: Option<u16>,
    pub username: String,
    pub password: String,
    pub mailbox: Option<String>,
    pub job_id: Option<Uuid>,
}

pub async fn create_imap(State(st): State<AppState>, me: CurrentUser, Json(b): Json<NewImap>) -> ApiResult<Json<Value>> {
    me.require(Role::Admin)?;
    me.require_flag("intake.imap")?;
    if b.host.trim().is_empty() || b.username.trim().is_empty() || b.password.is_empty() {
        return Err(ApiError::bad_request("Inbox host, username and app password are needed."));
    }
    crate::net::check_host(b.host.trim(), b.port.unwrap_or(993), st.settings.allow_private_network)
        .await
        .map_err(|e| ApiError::bad_request(format!("Inbox host: {e}.")))?;
    if let Some(j) = b.job_id { intake::load_job(&st, me.org_id, j).await?; }
    let cfg = json!({
        "host": b.host.trim(), "port": b.port.unwrap_or(993), "username": b.username.trim(),
        "password": crypto::encrypt(&st.secret_key, &b.password)?, "mailbox": b.mailbox.unwrap_or_else(|| "INBOX".into()),
    });
    let id = Uuid::new_v4();
    sqlx::query("INSERT INTO intake_sources (id, org_id, kind, name, config, job_id) VALUES ($1,$2,'imap',$3,$4,$5)")
        .bind(id).bind(me.org_id).bind(b.name.trim()).bind(&cfg).bind(b.job_id).execute(&st.pool).await?;
    crate::audit::log(&st.pool, me.org_id, Some(me.id), "intake_source.created", "intake_source", Some(id.to_string()), json!({ "kind": "imap", "host": b.host })).await?;
    Ok(Json(json!({ "id": id })))
}

pub async fn list_sources(State(st): State<AppState>, me: CurrentUser) -> ApiResult<Json<Vec<Value>>> {
    let rows: Vec<(Uuid, String, String, Value, Option<Uuid>, bool, Option<chrono::DateTime<chrono::Utc>>, Option<String>)> = sqlx::query_as(
        "SELECT id, kind, name, config, job_id, enabled, last_run_at, last_status FROM intake_sources WHERE org_id=$1 ORDER BY created_at",
    ).bind(me.org_id).fetch_all(&st.pool).await?;
    Ok(Json(rows.into_iter().map(|(id, kind, name, mut cfg, job, en, last, status)| {
        if let Some(o) = cfg.as_object_mut() { for k in ["password", "refresh_token", "access_token", "app_secret"] { o.remove(k); } }
        json!({ "id": id, "kind": kind, "name": name, "config": cfg, "job_id": job, "enabled": en, "last_run_at": last, "last_status": status })
    }).collect()))
}

#[derive(Deserialize)]
pub struct SourcePatch {
    pub enabled: Option<bool>,
    pub job_id: Option<Option<Uuid>>,
}

pub async fn patch_source(State(st): State<AppState>, me: CurrentUser, Path(id): Path<Uuid>, Json(p): Json<SourcePatch>) -> ApiResult<Json<Value>> {
    me.require(Role::Admin)?;
    if let Some(Some(j)) = p.job_id { intake::load_job(&st, me.org_id, j).await?; }
    let r = sqlx::query("UPDATE intake_sources SET enabled = coalesce($3, enabled), job_id = CASE WHEN $4 THEN $5 ELSE job_id END WHERE id=$1 AND org_id=$2")
        .bind(id).bind(me.org_id).bind(p.enabled).bind(p.job_id.is_some()).bind(p.job_id.flatten())
        .execute(&st.pool).await?;
    if r.rows_affected() == 0 { return Err(ApiError::not_found("Inbox")); }
    Ok(Json(json!({ "ok": true })))
}

pub async fn delete_source(State(st): State<AppState>, me: CurrentUser, Path(id): Path<Uuid>) -> ApiResult<Json<Value>> {
    me.require(Role::Admin)?;
    let gone: Option<(String, Value)> = sqlx::query_as("DELETE FROM intake_sources WHERE id=$1 AND org_id=$2 RETURNING kind, config").bind(id).bind(me.org_id).fetch_optional(&st.pool).await?;
    // A signed-in mailbox: ask Google to drop the app's access too.
    if let Some((kind, cfg)) = gone {
        if let (Some(p), Some(t)) = (crate::mailoauth::Provider::parse(&kind), cfg["refresh_token"].as_str()) {
            if let Ok(t) = crypto::decrypt(&st.secret_key, t) { crate::mailoauth::revoke(p, &st.settings, &t).await; }
        }
    }
    crate::audit::log(&st.pool, me.org_id, Some(me.id), "intake_source.deleted", "intake_source", Some(id.to_string()), json!({})).await?;
    Ok(Json(json!({ "deleted": true })))
}

pub async fn run_source(State(st): State<AppState>, me: CurrentUser, Path(id): Path<Uuid>) -> ApiResult<Json<Value>> {
    me.require(Role::Recruiter)?;
    let (kind,): (String,) = sqlx::query_as("SELECT kind FROM intake_sources WHERE id=$1 AND org_id=$2").bind(id).bind(me.org_id).fetch_one(&st.pool).await?;
    let job_kind = worker::poll_job_for(&kind);
    me.require_flag(if job_kind == "imap_poll" { "intake.imap" } else { "intake.mail_signin" })?;
    if kind == "whatsapp" { return Err(ApiError::bad_request("WhatsApp messages arrive by themselves; there is nothing to check.")); }
    let job = worker::enqueue(&st, Some(me.org_id), job_kind, json!({ "source_id": id })).await?;
    Ok(Json(json!({ "queued": job })))
}

#[derive(Deserialize)]
pub struct LogQuery {
    pub job_id: Option<Uuid>,
    pub limit: Option<i64>,
}

pub async fn log(State(st): State<AppState>, me: CurrentUser, Query(q): Query<LogQuery>) -> ApiResult<Json<Vec<Value>>> {
    let rows: Vec<(Uuid, String, Option<Uuid>, String, String, String, Option<Uuid>, chrono::DateTime<chrono::Utc>)> = sqlx::query_as(
        "SELECT id, source, job_id, item, outcome, message, candidate_id, at FROM intake_log
         WHERE org_id=$1 AND ($2::uuid IS NULL OR job_id=$2) ORDER BY at DESC LIMIT $3",
    ).bind(me.org_id).bind(q.job_id).bind(q.limit.unwrap_or(200).clamp(1, 1000)).fetch_all(&st.pool).await?;
    Ok(Json(rows.into_iter().map(|(id, s, j, item, o, m, c, at)| json!({ "id": id, "source": s, "job_id": j, "item": item, "outcome": o, "message": m, "candidate_id": c, "at": at })).collect()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_naukri_style_headers() {
        let h: Vec<String> = ["Candidate Name", "Email ID", "Mobile No.", "Current Location", "Total Experience", "Key Skills", "Resume Headline"].iter().map(|s| s.to_string()).collect();
        let m = map_columns(&h);
        assert_eq!((m.name, m.email, m.phone, m.location, m.experience, m.skills, m.summary), (Some(0), Some(1), Some(2), Some(3), Some(4), Some(5), Some(6)));
        let row: Vec<String> = ["Asha Rao", "asha@example.com", "9876543210", "Pune, Maharashtra", "5 Year(s) 6 Month(s)", "Rust, PostgreSQL, Docker", "Backend engineer"].iter().map(|s| s.to_string()).collect();
        let c = row_to_input(&m, &row, 2);
        assert_eq!(c.name, "Asha Rao");
        assert_eq!(c.location.as_deref(), Some("Pune"));
        assert_eq!(c.years_experience, Some(5.5));
        assert!(c.skills.contains(&"rust".to_string()) && c.skills.contains(&"docker".to_string()));
    }

    #[test]
    fn maps_linkedin_style_headers() {
        let h: Vec<String> = ["First Name", "Last Name", "Email Address", "Profile URL", "Headline"].iter().map(|s| s.to_string()).collect();
        let m = map_columns(&h);
        let row: Vec<String> = ["Ravi", "Kumar", "ravi@example.com", "https://www.linkedin.com/in/ravi", "React developer"].iter().map(|s| s.to_string()).collect();
        let c = row_to_input(&m, &row, 2);
        assert_eq!(c.name, "Ravi Kumar");
        assert_eq!(c.profile_url.as_deref(), Some("https://www.linkedin.com/in/ravi"));
        assert!(c.skills.contains(&"react".to_string()));
    }

    #[test]
    fn zip_bomb_is_refused_by_real_size() {
        // 5 entries of 1 MB of zeros each squeeze to a few KB; with a 3 MB
        // limit the unpacking must stop, whatever sizes the ZIP claims.
        let mut buf = Cursor::new(vec![]);
        {
            let mut w = zip::ZipWriter::new(&mut buf);
            let o = zip::write::SimpleFileOptions::default();
            for i in 0..5 {
                w.start_file(format!("r{i}.txt"), o).unwrap();
                std::io::Write::write_all(&mut w, &vec![b'0'; 1024 * 1024]).unwrap();
            }
            w.finish().unwrap();
        }
        assert!(buf.get_ref().len() < 100_000);
        let err = unzip_resumes_limited(buf.get_ref(), 3 * 1024 * 1024).unwrap_err();
        assert!(err.contains("more than 3 MB"), "{err}");
        assert_eq!(unzip_resumes_limited(buf.get_ref(), 6 * 1024 * 1024).unwrap().len(), 5);
    }

    #[test]
    fn zip_unpacks_only_resumes() {
        let mut buf = Cursor::new(vec![]);
        {
            let mut w = zip::ZipWriter::new(&mut buf);
            let o = zip::write::SimpleFileOptions::default();
            w.start_file("folder/a.txt", o).unwrap();
            std::io::Write::write_all(&mut w, b"Asha Rao resume").unwrap();
            w.start_file("photo.jpg", o).unwrap();
            std::io::Write::write_all(&mut w, b"x").unwrap();
            w.start_file("__MACOSX/._a.txt", o).unwrap();
            std::io::Write::write_all(&mut w, b"x").unwrap();
            w.finish().unwrap();
        }
        let got = unzip_resumes(buf.get_ref()).unwrap();
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].0, "a.txt");
    }
}

#[cfg(test)]
mod hostile_tables {
    use std::io::Write;

    fn xlsx(sheet: &str) -> Vec<u8> {
        let mut buf = std::io::Cursor::new(Vec::new());
        let mut z = zip::ZipWriter::new(&mut buf);
        let o: zip::write::SimpleFileOptions = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        let parts = [
            ("[Content_Types].xml", r#"<?xml version="1.0"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/></Types>"#.to_string()),
            ("_rels/.rels", r#"<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>"#.to_string()),
            ("xl/workbook.xml", r#"<?xml version="1.0"?><workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="Sheet1" sheetId="1" r:id="rId1"/></sheets></workbook>"#.to_string()),
            ("xl/_rels/workbook.xml.rels", r#"<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/></Relationships>"#.to_string()),
            ("xl/worksheets/sheet1.xml", format!(r#"<?xml version="1.0"?><worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData>{sheet}</sheetData></worksheet>"#)),
        ];
        for (n, b) in parts { z.start_file(n, o).unwrap(); z.write_all(b.as_bytes()).unwrap(); }
        z.finish().unwrap();
        buf.into_inner()
    }
    fn cell(r: &str, v: &str) -> String { format!(r#"<c r="{r}" t="inlineStr"><is><t>{v}</t></is></c>"#) }

    #[test]
    fn a_normal_sheet_reads_from_its_first_cell() {
        let s = format!(r#"<row r="2">{}{}</row><row r="3">{}{}</row>"#, cell("B2", "name"), cell("C2", "email"), cell("B3", "Ravi"), cell("C3", "ravi@example.com"));
        let rows = super::read_table("a.xlsx", &xlsx(&s)).unwrap();
        assert_eq!(rows, vec![vec!["name", "email"], vec!["Ravi", "ravi@example.com"]]);
    }

    #[test]
    fn a_tiny_file_claiming_a_huge_sheet_is_cheap() {
        // Two cells far apart used to make the reader build ~98 million empty cells.
        let s = format!(r#"<row r="1">{}</row><row r="6000">{}</row>"#, cell("A1", "name"), cell("XFD6000", "x"));
        let t = std::time::Instant::now();
        let rows = super::read_table("a.xlsx", &xlsx(&s)).unwrap();
        assert!(t.elapsed() < std::time::Duration::from_secs(1), "{:?}", t.elapsed());
        assert_eq!(rows.len(), 1, "far-away columns are dropped, the rest kept");
        let s = format!(r#"<row r="1">{}</row><row r="900000">{}</row>"#, cell("A1", "name"), cell("A900000", "x"));
        assert!(super::read_table("a.xlsx", &xlsx(&s)).unwrap_err().contains("more than"));
    }

    #[test]
    fn an_excel_zip_bomb_is_refused() {
        let big = cell("A1", &"A".repeat(120 * 1024 * 1024));
        let err = super::read_table("a.xlsx", &xlsx(&format!(r#"<row r="1">{big}</row>"#))).unwrap_err();
        assert!(err.contains("unpacks to more than"), "{err}");
    }
}
