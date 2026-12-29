//! The one path every application takes, whatever source it came from:
//! store the file, read the text, parse it, merge duplicates, score it
//! against the job, record consent, and log what happened.

use crate::audit;
use crate::error::ApiResult;
use crate::rows::{CandidateRow, JobRow, CANDIDATE_COLS, JOB_COLS};
use crate::state::AppState;
use crate::worker;
use hr_core::dedupe::{match_keys, merge_into};
use hr_core::CandidateInput;
use serde::Serialize;
use serde_json::json;
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Outcome {
    Added,
    Merged,
    Skipped,
    Failed,
}

impl Outcome {
    fn as_str(self) -> &'static str {
        match self {
            Outcome::Added => "added",
            Outcome::Merged => "merged",
            Outcome::Skipped => "skipped",
            Outcome::Failed => "failed",
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct ItemResult {
    pub item: String,
    pub outcome: Outcome,
    pub message: String,
    pub candidate_id: Option<Uuid>,
    pub score: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct Report {
    pub added: usize,
    pub merged: usize,
    pub skipped: usize,
    pub failed: usize,
    pub items: Vec<ItemResult>,
}

impl Report {
    pub fn push(&mut self, r: ItemResult) {
        match r.outcome {
            Outcome::Added => self.added += 1,
            Outcome::Merged => self.merged += 1,
            Outcome::Skipped => self.skipped += 1,
            Outcome::Failed => self.failed += 1,
        }
        self.items.push(r);
    }
}

pub struct StoredFile {
    pub filename: String,
    pub content_type: String,
    pub bytes: Vec<u8>,
}

pub struct Context {
    pub org_id: Uuid,
    pub user_id: Option<Uuid>,
    pub job_id: Option<Uuid>,
    pub source: String,
    pub source_id: Option<Uuid>,
    pub auto_merge: bool,
    pub webhook: Option<String>,
    /// Consent wording shown to the person, when they gave it themselves.
    pub consent_text: Option<String>,
}

pub fn content_type_for(name: &str) -> &'static str {
    match name.rsplit('.').next().map(|e| e.to_ascii_lowercase()).as_deref() {
        Some("pdf") => "application/pdf",
        Some("docx") => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        Some("rtf") => "application/rtf",
        Some("md") | Some("txt") => "text/plain",
        _ => "application/octet-stream",
    }
}

/// Read a resume file's text off the async runtime (PDF parsing can be slow).
/// Only a few files are read at once, and each gets a time limit, so a flood
/// of slow files can't tie up every worker thread.
static READERS: std::sync::LazyLock<tokio::sync::Semaphore> = std::sync::LazyLock::new(|| {
    tokio::sync::Semaphore::new(std::thread::available_parallelism().map(|n| n.get()).unwrap_or(2).clamp(2, 8))
});
pub const READ_TIME_LIMIT: std::time::Duration = std::time::Duration::from_secs(45);

pub async fn extract_text(st: &AppState, filename: &str, bytes: Vec<u8>) -> anyhow::Result<String> {
    let ext = filename.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    let _turn = READERS.acquire().await?;
    // A photo of a resume goes straight to text recognition.
    if crate::ocr::is_image(&ext) {
        return crate::ocr::read(st, &ext, &bytes).await;
    }
    // A PDF that is only pictures of pages has almost no text in it.
    let scan_copy = (ext == "pdf" && st.settings.ocr).then(|| bytes.clone());
    let text = extract_plain(st, &ext, bytes).await;
    if let Some(b) = scan_copy {
        // A picture-only PDF either gives almost no text or none at all.
        if text.as_ref().map(|t| crate::ocr::looks_scanned(t)).unwrap_or(true) {
            if let Ok(t) = crate::ocr::read(st, "pdf", &b).await { return Ok(t); }
        }
    }
    text
}

async fn extract_plain(st: &AppState, ext: &str, bytes: Vec<u8>) -> anyhow::Result<String> {
    let ext = ext.to_string();
    if let Some(program) = &st.settings.parse_program {
        // Plain text needs no reader of its own.
        if !matches!(ext.as_str(), "txt" | "md" | "") {
            let text = crate::sandbox::read_in_child(program, &ext, bytes, st.settings.parse_memory_mb, st.settings.parse_seconds).await?;
            return Ok(text);
        }
    }
    let job = tokio::task::spawn_blocking(move || hr_core::extract::extract_bytes(&bytes, &ext));
    match tokio::time::timeout(READ_TIME_LIMIT, job).await {
        Ok(r) => r?,
        Err(_) => anyhow::bail!("reading this file took too long; try saving it again as a simpler PDF"),
    }
}

/// Parse resume text into a candidate, using the company's extra skills.
pub fn parse(text: &str, source: &str, source_ref: &str) -> CandidateInput {
    hr_core::parse::parse_resume(text, source, source_ref, &[])
}

pub async fn load_job(st: &AppState, org_id: Uuid, job_id: Uuid) -> ApiResult<JobRow> {
    Ok(sqlx::query_as::<_, JobRow>(&format!("SELECT {JOB_COLS} FROM jobs WHERE id = $1 AND org_id = $2"))
        .bind(job_id)
        .bind(org_id)
        .fetch_one(&st.pool)
        .await?)
}

/// Store one person: merge with an existing record if it is the same person,
/// attach the file, and add or rescore their application for the job.
pub async fn ingest(st: &AppState, cx: &Context, item: &str, mut input: CandidateInput, file: Option<StoredFile>) -> ApiResult<ItemResult> {
    // Fields from outside (forms, sheets, resumes) end up in mail links,
    // calendar files and the AI's notes, so keep each one plain.
    input.email = input.email.as_deref().and_then(hr_core::parse::clean_email);
    input.name = hr_core::parse::clean_line(&input.name, 120);
    if input.name.is_empty() { input.name = "Unknown".into(); }
    input.phone = input.phone.as_deref().map(|p| p.chars().filter(|c| c.is_ascii_digit() || "+-() ".contains(*c)).take(30).collect::<String>()).filter(|p| !p.trim().is_empty());
    input.location = input.location.as_deref().map(|l| hr_core::parse::clean_line(l, 120)).filter(|l| !l.is_empty());
    // Links are shown as clickable links in the apps, so keep only web links.
    input.profile_url = input.profile_url.as_deref().and_then(hr_core::parse::safe_link);
    input.links = input.links.iter().filter_map(|l| hr_core::parse::safe_link(l)).collect();
    let (email_norm, phone_norm) = match_keys(input.email.as_deref(), input.phone.as_deref());
    if email_norm.is_none() && phone_norm.is_none() && input.resume_text.trim().len() < 30 {
        let r = ItemResult { item: item.into(), outcome: Outcome::Skipped, message: "No email, phone or readable resume text.".into(), candidate_id: None, score: None };
        write_log(st, cx, &r).await?;
        return Ok(r);
    }

    let job = match cx.job_id {
        Some(j) => Some(load_job(st, cx.org_id, j).await?),
        None => None,
    };

    let mut tx = st.pool.begin().await?;
    let existing: Option<CandidateRow> = if cx.auto_merge && (email_norm.is_some() || phone_norm.is_some()) {
        sqlx::query_as(&format!(
            "SELECT {CANDIDATE_COLS} FROM candidates
             WHERE org_id = $1 AND ((email_norm IS NOT NULL AND email_norm = $2) OR (phone_norm IS NOT NULL AND phone_norm = $3))
             ORDER BY created_at LIMIT 1 FOR UPDATE"
        ))
        .bind(cx.org_id)
        .bind(&email_norm)
        .bind(&phone_norm)
        .fetch_optional(&mut *tx)
        .await?
    } else {
        None
    };

    let consent_now = input.consent && cx.consent_text.is_some();
    let (cand_id, outcome, core) = match existing {
        Some(row) => {
            let mut c = row.to_core();
            merge_into(&mut c, &input);
            let (en, pn) = match_keys(c.email.as_deref(), c.phone.as_deref());
            sqlx::query(
                "UPDATE candidates SET name=$1, email=$2, email_norm=$3, phone=$4, phone_norm=$5, location=$6,
                   years_experience=$7, skills=$8, resume_text=$9, profile_url=$10, links=$11, open_to_work=$12,
                   consent = consent OR $13, consent_at = CASE WHEN $13 THEN now() ELSE consent_at END,
                   consent_text = CASE WHEN $13 THEN $14 ELSE consent_text END, updated_at=now()
                 WHERE id=$15 AND org_id=$16",
            )
            .bind(&c.name).bind(&c.email).bind(&en).bind(&c.phone).bind(&pn).bind(&c.location)
            .bind(c.years_experience).bind(&c.skills).bind(&c.resume_text).bind(&c.profile_url).bind(&c.links)
            .bind(c.open_to_work).bind(consent_now).bind(&cx.consent_text).bind(row.id).bind(cx.org_id)
            .execute(&mut *tx)
            .await?;
            (row.id, Outcome::Merged, c)
        }
        None => {
            let id = Uuid::new_v4();
            sqlx::query(
                "INSERT INTO candidates (id, org_id, name, email, email_norm, phone, phone_norm, location, years_experience,
                   skills, resume_text, profile_url, links, open_to_work, consent, consent_at, consent_text, source)
                 VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15, CASE WHEN $15 THEN now() END, $16, $17)",
            )
            .bind(id).bind(cx.org_id).bind(&input.name).bind(&input.email).bind(&email_norm).bind(&input.phone)
            .bind(&phone_norm).bind(&input.location).bind(input.years_experience).bind(&input.skills)
            .bind(&input.resume_text).bind(&input.profile_url).bind(&input.links).bind(input.open_to_work)
            .bind(consent_now).bind(if consent_now { cx.consent_text.clone() } else { None }).bind(&cx.source)
            .execute(&mut *tx)
            .await?;
            let core = hr_core::Candidate {
                id: id.to_string(), name: input.name.clone(), email: input.email.clone(), phone: input.phone.clone(),
                location: input.location.clone(), years_experience: input.years_experience, skills: input.skills.clone(),
                resume_text: input.resume_text.clone(), profile_url: input.profile_url.clone(), links: input.links.clone(),
                open_to_work: input.open_to_work, consent: consent_now, source: cx.source.clone(), ..Default::default()
            };
            (id, Outcome::Added, core)
        }
    };

    sqlx::query("INSERT INTO candidate_sources (id, org_id, candidate_id, source, source_ref) VALUES ($1,$2,$3,$4,$5)")
        .bind(Uuid::new_v4()).bind(cx.org_id).bind(cand_id).bind(&cx.source).bind(&input.source_ref)
        .execute(&mut *tx)
        .await?;

    if let Some(f) = file {
        let key = st.storage.put(cx.org_id, &f.bytes).await?;
        sqlx::query("INSERT INTO candidate_files (id, org_id, candidate_id, filename, content_type, storage_key, size_bytes) VALUES ($1,$2,$3,$4,$5,$6,$7)")
            .bind(Uuid::new_v4()).bind(cx.org_id).bind(cand_id).bind(&f.filename).bind(&f.content_type).bind(&key)
            .bind(f.bytes.len() as i64)
            .execute(&mut *tx)
            .await?;
    }

    let mut score = None;
    if let Some(job) = &job {
        let s = hr_core::scoring::score(&job.to_core(), &core);
        sqlx::query(
            "INSERT INTO applications (id, org_id, job_id, candidate_id, score, score_detail) VALUES ($1,$2,$3,$4,$5,$6)
             ON CONFLICT (job_id, candidate_id) DO UPDATE SET score = EXCLUDED.score, score_detail = EXCLUDED.score_detail, updated_at = now()",
        )
        .bind(Uuid::new_v4()).bind(cx.org_id).bind(job.id).bind(cand_id).bind(s.score).bind(json!(s))
        .execute(&mut *tx)
        .await?;
        score = Some(s.score);
    }

    audit::log(&mut *tx, cx.org_id, cx.user_id, &format!("candidate.{}", outcome.as_str()), "candidate", Some(cand_id.to_string()),
        json!({ "source": cx.source, "item": item, "job_id": cx.job_id })).await?;
    tx.commit().await?;

    let r = ItemResult {
        item: item.into(),
        outcome,
        message: match outcome { Outcome::Merged => "Matched an existing candidate and merged.".into(), _ => String::new() },
        candidate_id: Some(cand_id),
        score,
    };
    write_log(st, cx, &r).await?;
    if let Some(url) = &cx.webhook {
        worker::enqueue_webhook(st, cx.org_id, url, "candidate.applied", json!({
            "candidate_id": cand_id, "job_id": cx.job_id, "job_title": job.as_ref().map(|j| j.title.clone()),
            "source": cx.source, "outcome": outcome, "score": score,
            "name": core.name, "email": core.email, "phone": core.phone, "location": core.location,
            "years_experience": core.years_experience, "skills": core.skills, "profile_url": core.profile_url,
        })).await?;
    }
    Ok(r)
}

pub async fn failed(st: &AppState, cx: &Context, item: &str, message: impl Into<String>) -> ApiResult<ItemResult> {
    let r = ItemResult { item: item.into(), outcome: Outcome::Failed, message: message.into(), candidate_id: None, score: None };
    write_log(st, cx, &r).await?;
    Ok(r)
}

pub async fn write_log(st: &AppState, cx: &Context, r: &ItemResult) -> ApiResult<()> {
    sqlx::query("INSERT INTO intake_log (id, org_id, source, source_id, job_id, item, outcome, message, candidate_id) VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9)")
        .bind(Uuid::new_v4()).bind(cx.org_id).bind(&cx.source).bind(cx.source_id).bind(cx.job_id)
        .bind(&r.item).bind(r.outcome.as_str()).bind(&r.message).bind(r.candidate_id)
        .execute(&st.pool)
        .await?;
    Ok(())
}

/// Read a resume file and ingest it.
pub async fn ingest_file(st: &AppState, cx: &Context, filename: &str, bytes: Vec<u8>, extra: Option<CandidateInput>) -> ApiResult<ItemResult> {
    let text = match extract_text(st, filename, bytes.clone()).await {
        Ok(t) => t,
        Err(e) => return failed(st, cx, filename, format!("Could not read the file: {e}")).await,
    };
    let mut input = parse(&text, &cx.source, filename);
    if let Some(x) = extra {
        // Details the person typed in a form beat what we guessed from the file.
        if !x.name.trim().is_empty() { input.name = x.name; }
        if x.email.is_some() { input.email = x.email; }
        if x.phone.is_some() { input.phone = x.phone; }
        if x.location.is_some() { input.location = x.location; }
        if x.profile_url.is_some() { input.profile_url = x.profile_url; }
        if x.years_experience.is_some() { input.years_experience = x.years_experience; }
        for s in x.skills {
            if !input.skills.contains(&s) { input.skills.push(s); }
        }
        if !x.source_ref.is_empty() { input.source_ref = x.source_ref; }
        input.consent |= x.consent;
    }
    let file = StoredFile { filename: filename.to_string(), content_type: content_type_for(filename).into(), bytes };
    ingest(st, cx, filename, input, Some(file)).await
}
