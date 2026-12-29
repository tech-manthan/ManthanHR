//! Job boards.
//!
//! Three ways a job reaches people beyond the careers page:
//!
//! 1. **Feeds.** `/public/careers/{slug}/feed.xml` and `feed.json` list the
//!    open jobs in the XML layout most job boards and aggregators read, so
//!    a board can pick jobs up on its own. Each job carries an apply link
//!    with `?source=<board>`, so the app can tell which board a person came
//!    from.
//! 2. **Search engines.** The careers job page has schema.org `JobPosting`
//!    data, which is how jobs show up in Google's job search.
//! 3. **Posting through a board's partner API.** A company adds its board
//!    account (an endpoint and key from the board's own partner programme,
//!    or a webhook such as n8n that posts for it) and presses Post. The
//!    server sends the job, keeps the board's id for it, and takes the
//!    posting down when the job closes. Nothing is posted until someone
//!    presses Post, and nothing is scraped.

use crate::auth::{CurrentUser, Role};
use crate::error::{ApiError, ApiResult};
use crate::rows::{JobRow, OrgRow, JOB_COLS, ORG_COLS};
use crate::state::AppState;
use crate::{audit, crypto, flags, worker};
use anyhow::{anyhow, Context as _};
use axum::extract::{Path, State};
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

pub const BOARDS: &[(&str, &str)] = &[
    ("naukri", "Naukri"),
    ("indeed", "Indeed"),
    ("linkedin", "LinkedIn Jobs"),
    ("foundit", "foundit"),
    ("webhook", "Webhook (n8n, Zapier or your own)"),
];

/// A board name from `?source=` or a form, kept to plain letters so it
/// can be stored and shown safely.
pub fn clean_source(s: &str) -> Option<String> {
    let s = s.trim().to_lowercase();
    (!s.is_empty() && s.len() <= 30 && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')).then_some(s)
}

pub fn xml_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            // Characters XML 1.0 doesn't allow at all.
            c if (c as u32) < 0x20 && c != '\n' && c != '\t' && c != '\r' => {}
            c => out.push(c),
        }
    }
    out
}

fn schema_employment(t: &str) -> &'static str {
    let t = t.to_lowercase();
    if t.contains("part") { "PART_TIME" }
    else if t.contains("contract") || t.contains("freelance") { "CONTRACTOR" }
    else if t.contains("intern") { "INTERN" }
    else if t.contains("temp") { "TEMPORARY" }
    else { "FULL_TIME" }
}

pub fn apply_url(st: &AppState, slug: &str, job: Uuid, source: Option<&str>) -> String {
    let base = format!("{}/careers/{slug}/jobs/{job}", st.settings.public_url.trim_end_matches('/'));
    match source { Some(s) => format!("{base}?source={s}"), None => base }
}

/// schema.org JobPosting data for a careers job page.
pub fn json_ld(st: &AppState, org: &OrgRow, j: &JobRow) -> Value {
    let mut v = json!({
        "@context": "https://schema.org",
        "@type": "JobPosting",
        "title": j.title,
        "description": j.description,
        "datePosted": j.created_at.format("%Y-%m-%d").to_string(),
        "employmentType": schema_employment(&j.employment_type),
        "identifier": { "@type": "PropertyValue", "name": org.name, "value": j.id },
        "hiringOrganization": { "@type": "Organization", "name": org.name },
        "directApply": true,
        "url": apply_url(st, &org.slug, j.id, None),
    });
    if let Some(loc) = j.location.as_deref().map(str::trim).filter(|l| !l.is_empty()) {
        v["jobLocation"] = json!({ "@type": "Place", "address": { "@type": "PostalAddress", "addressLocality": loc, "addressCountry": "IN" } });
    }
    if j.remote {
        v["jobLocationType"] = json!("TELECOMMUTE");
        v["applicantLocationRequirements"] = json!({ "@type": "Country", "name": "India" });
    }
    v
}

async fn feed_jobs(st: &AppState, slug: &str) -> ApiResult<(OrgRow, Vec<JobRow>)> {
    let org: OrgRow = sqlx::query_as(&format!("SELECT {ORG_COLS} FROM orgs WHERE slug=$1"))
        .bind(slug).fetch_optional(&st.pool).await?.ok_or_else(|| ApiError::not_found("Job feed"))?;
    let f = flags::resolve(&st.pool, &st.flags, org.id, &org.plan, None).await?;
    if !f.on("intake.careers_page") || !f.on("jobs.feeds") {
        return Err(ApiError::not_found("Job feed"));
    }
    let jobs: Vec<JobRow> = sqlx::query_as(&format!(
        "SELECT {JOB_COLS} FROM jobs WHERE org_id=$1 AND status='open' AND on_careers_page ORDER BY created_at DESC LIMIT 500"))
        .bind(org.id).fetch_all(&st.pool).await?;
    Ok((org, jobs))
}

/// The open jobs as an XML feed, in the layout most boards read.
pub async fn feed_xml(State(st): State<AppState>, Path(slug): Path<String>, q: axum::extract::Query<FeedQuery>) -> ApiResult<Response> {
    let (org, jobs) = feed_jobs(&st, &slug).await?;
    let source = q.source.as_deref().and_then(clean_source);
    let mut x = String::from("<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<source>\n");
    x.push_str(&format!("<publisher>{}</publisher>\n<publisherurl>{}</publisherurl>\n<lastBuildDate>{}</lastBuildDate>\n",
        xml_escape(&org.name), xml_escape(&format!("{}/careers/{}", st.settings.public_url.trim_end_matches('/'), org.slug)),
        chrono::Utc::now().to_rfc2822()));
    for j in &jobs {
        x.push_str("<job>\n");
        let field = |x: &mut String, k: &str, v: &str| x.push_str(&format!("<{k}>{}</{k}>\n", xml_escape(v)));
        field(&mut x, "title", &j.title);
        field(&mut x, "date", &j.created_at.to_rfc2822());
        field(&mut x, "referencenumber", &j.id.to_string());
        field(&mut x, "url", &apply_url(&st, &org.slug, j.id, source.as_deref()));
        field(&mut x, "company", &org.name);
        field(&mut x, "city", j.location.as_deref().unwrap_or(""));
        field(&mut x, "country", "IN");
        field(&mut x, "description", &j.description);
        field(&mut x, "jobtype", &j.employment_type);
        field(&mut x, "remotetype", if j.remote { "Fully remote" } else { "" });
        if let Some(y) = j.min_years { field(&mut x, "experience", &format!("{y}+ years")); }
        field(&mut x, "skills", &j.required_skills.join(", "));
        x.push_str("</job>\n");
    }
    x.push_str("</source>\n");
    Ok((StatusCode::OK, [(header::CONTENT_TYPE, "application/xml; charset=utf-8"), (header::CACHE_CONTROL, "public, max-age=900")], x).into_response())
}

#[derive(Deserialize)]
pub struct FeedQuery {
    pub source: Option<String>,
}

pub async fn feed_json(State(st): State<AppState>, Path(slug): Path<String>, q: axum::extract::Query<FeedQuery>) -> ApiResult<Response> {
    let (org, jobs) = feed_jobs(&st, &slug).await?;
    let source = q.source.as_deref().and_then(clean_source);
    let body = json!({
        "company": org.name,
        "jobs": jobs.iter().map(|j| json!({
            "id": j.id, "title": j.title, "description": j.description, "location": j.location, "remote": j.remote,
            "employment_type": j.employment_type, "min_years": j.min_years, "skills": j.required_skills,
            "posted_at": j.created_at, "apply_url": apply_url(&st, &org.slug, j.id, source.as_deref()),
            "schema_org": json_ld(&st, &org, j),
        })).collect::<Vec<_>>(),
    });
    Ok((StatusCode::OK, [(header::CACHE_CONTROL, "public, max-age=900")], Json(body)).into_response())
}

// ---------- Board accounts ----------

#[derive(sqlx::FromRow)]
struct BoardRow {
    id: Uuid,
    board: String,
    name: String,
    endpoint: String,
    api_key: Option<String>,
    enabled: bool,
    created_at: chrono::DateTime<chrono::Utc>,
}

fn board_json(b: &BoardRow) -> Value {
    json!({ "id": b.id, "board": b.board, "name": b.name, "endpoint": b.endpoint, "has_key": b.api_key.is_some(),
            "enabled": b.enabled, "created_at": b.created_at })
}

pub async fn list_boards(State(st): State<AppState>, me: CurrentUser) -> ApiResult<Json<Value>> {
    me.require(Role::Recruiter)?;
    let rows: Vec<BoardRow> = sqlx::query_as("SELECT id, board, name, endpoint, api_key, enabled, created_at FROM job_boards WHERE org_id=$1 ORDER BY created_at")
        .bind(me.org_id).fetch_all(&st.pool).await?;
    Ok(Json(json!({
        "multiposting": me.flags.on("jobs.multiposting"),
        "feeds": me.flags.on("jobs.feeds"),
        "kinds": BOARDS.iter().map(|(k, n)| json!({ "board": k, "name": n })).collect::<Vec<_>>(),
        "boards": rows.iter().map(board_json).collect::<Vec<_>>(),
    })))
}

#[derive(Deserialize)]
pub struct NewBoard {
    pub board: String,
    pub name: Option<String>,
    pub endpoint: String,
    pub api_key: Option<String>,
}

async fn check_endpoint(st: &AppState, url: &str) -> ApiResult<()> {
    let u = url::Url::parse(url).map_err(|_| ApiError::bad_request("The board's address isn't a valid web address."))?;
    if u.scheme() != "https" && !(st.settings.allow_private_network && u.scheme() == "http") {
        return Err(ApiError::bad_request("The board's address must start with https://."));
    }
    if !u.username().is_empty() || u.password().is_some() {
        return Err(ApiError::bad_request("Put the key in the key box, not in the address."));
    }
    let (host, port) = crate::net::url_host(url).map_err(|e| ApiError::bad_request(format!("Address: {e}.")))?;
    crate::net::check_host(&host, port, st.settings.allow_private_network).await.map_err(|e| ApiError::bad_request(format!("Address: {e}.")))?;
    Ok(())
}

pub async fn create_board(State(st): State<AppState>, me: CurrentUser, Json(b): Json<NewBoard>) -> ApiResult<Json<Value>> {
    me.require(Role::Admin)?;
    me.require_flag("jobs.multiposting")?;
    let Some((kind, label)) = BOARDS.iter().find(|(k, _)| *k == b.board) else {
        return Err(ApiError::bad_request("Pick one of the listed job boards."));
    };
    let endpoint = b.endpoint.trim().to_string();
    if endpoint.len() > 500 { return Err(ApiError::bad_request("That address is too long.")); }
    check_endpoint(&st, &endpoint).await?;
    let key = match b.api_key.as_deref().map(str::trim).filter(|k| !k.is_empty()) {
        Some(k) if k.len() > 4000 => return Err(ApiError::bad_request("That key is too long.")),
        Some(k) => Some(crypto::encrypt(&st.secret_key, k)?),
        None => None,
    };
    let name: String = b.name.as_deref().map(str::trim).filter(|n| !n.is_empty()).unwrap_or(label).chars().take(100).collect();
    let id = Uuid::new_v4();
    sqlx::query("INSERT INTO job_boards (id, org_id, board, name, endpoint, api_key) VALUES ($1,$2,$3,$4,$5,$6)")
        .bind(id).bind(me.org_id).bind(kind).bind(&name).bind(&endpoint).bind(&key).execute(&st.pool).await?;
    audit::log(&st.pool, me.org_id, Some(me.id), "job_board.added", "job_board", Some(id.to_string()), json!({ "board": kind, "name": name })).await?;
    Ok(Json(json!({ "id": id })))
}

pub async fn delete_board(State(st): State<AppState>, me: CurrentUser, Path(id): Path<Uuid>) -> ApiResult<Json<Value>> {
    me.require(Role::Admin)?;
    let r = sqlx::query("DELETE FROM job_boards WHERE id=$1 AND org_id=$2").bind(id).bind(me.org_id).execute(&st.pool).await?;
    if r.rows_affected() == 0 { return Err(ApiError::not_found("Job board")); }
    audit::log(&st.pool, me.org_id, Some(me.id), "job_board.removed", "job_board", Some(id.to_string()), json!({})).await?;
    Ok(Json(json!({ "ok": true })))
}

// ---------- Postings ----------

pub async fn list_postings(State(st): State<AppState>, me: CurrentUser, Path(job_id): Path<Uuid>) -> ApiResult<Json<Value>> {
    me.require(Role::Viewer)?;
    crate::intake::load_job(&st, me.org_id, job_id).await?;
    let rows: Vec<(Uuid, Uuid, String, String, String, Option<String>, Option<String>, chrono::DateTime<chrono::Utc>)> = sqlx::query_as(
        "SELECT p.id, p.board_id, b.name, b.board, p.status, p.url, p.error, p.updated_at FROM job_postings p JOIN job_boards b ON b.id=p.board_id
         WHERE p.org_id=$1 AND p.job_id=$2 ORDER BY b.name")
        .bind(me.org_id).bind(job_id).fetch_all(&st.pool).await?;
    let slug: (String,) = sqlx::query_as("SELECT slug FROM orgs WHERE id=$1").bind(me.org_id).fetch_one(&st.pool).await?;
    Ok(Json(json!({
        "postings": rows.iter().map(|r| json!({ "id": r.0, "board_id": r.1, "name": r.2, "board": r.3, "status": r.4,
            "url": r.5.as_deref().filter(|u| u.starts_with("https://")), "error": r.6, "updated_at": r.7 })).collect::<Vec<_>>(),
        "feed_url": me.flags.on("jobs.feeds").then(|| format!("{}/api/v1/public/careers/{}/feed.xml", st.settings.public_url.trim_end_matches('/'), slug.0)),
    })))
}

#[derive(Deserialize)]
pub struct PostTo {
    pub board_ids: Vec<Uuid>,
}

pub async fn post_job(State(st): State<AppState>, me: CurrentUser, Path(job_id): Path<Uuid>, Json(b): Json<PostTo>) -> ApiResult<Json<Value>> {
    me.require(Role::Recruiter)?;
    me.require_flag("jobs.multiposting")?;
    let job = crate::intake::load_job(&st, me.org_id, job_id).await?;
    if job.status != "open" {
        return Err(ApiError::bad_request("Open the job before posting it to job boards."));
    }
    if b.board_ids.is_empty() || b.board_ids.len() > 20 {
        return Err(ApiError::bad_request("Pick one or more job boards."));
    }
    st.limits.hit(&format!("board-post:{}", me.org_id), 200, std::time::Duration::from_secs(3600))?;
    let mut queued = 0;
    for bid in &b.board_ids {
        let ok: Option<(bool,)> = sqlx::query_as("SELECT enabled FROM job_boards WHERE id=$1 AND org_id=$2").bind(bid).bind(me.org_id).fetch_optional(&st.pool).await?;
        if ok.map(|o| o.0) != Some(true) { return Err(ApiError::not_found("Job board")); }
        let pid: (Uuid,) = sqlx::query_as(
            "INSERT INTO job_postings (id, org_id, job_id, board_id, status) VALUES ($1,$2,$3,$4,'queued')
             ON CONFLICT (job_id, board_id) DO UPDATE SET status='queued', error=NULL, updated_at=now() RETURNING id")
            .bind(Uuid::new_v4()).bind(me.org_id).bind(job_id).bind(bid).fetch_one(&st.pool).await?;
        worker::enqueue(&st, Some(me.org_id), "board_post", json!({ "posting_id": pid.0 })).await?;
        queued += 1;
    }
    audit::log(&st.pool, me.org_id, Some(me.id), "job.posted_to_boards", "job", Some(job_id.to_string()), json!({ "boards": b.board_ids })).await?;
    Ok(Json(json!({ "queued": queued })))
}

pub async fn take_down(State(st): State<AppState>, me: CurrentUser, Path((job_id, pid)): Path<(Uuid, Uuid)>) -> ApiResult<Json<Value>> {
    me.require(Role::Recruiter)?;
    let r = sqlx::query("UPDATE job_postings SET status='closing', updated_at=now() WHERE id=$1 AND job_id=$2 AND org_id=$3 AND status IN ('posted','queued','failed')")
        .bind(pid).bind(job_id).bind(me.org_id).execute(&st.pool).await?;
    if r.rows_affected() == 0 { return Err(ApiError::not_found("Posting")); }
    worker::enqueue(&st, Some(me.org_id), "board_post", json!({ "posting_id": pid })).await?;
    audit::log(&st.pool, me.org_id, Some(me.id), "job.board_posting_closed", "job", Some(job_id.to_string()), json!({ "posting_id": pid })).await?;
    Ok(Json(json!({ "ok": true })))
}

/// Every minute: take down postings of jobs that have closed.
pub async fn schedule(st: &AppState) -> anyhow::Result<()> {
    let rows: Vec<(Uuid, Uuid)> = sqlx::query_as(
        "UPDATE job_postings p SET status='closing', updated_at=now() FROM jobs j
         WHERE j.id=p.job_id AND j.status <> 'open' AND p.status='posted' RETURNING p.id, p.org_id")
        .fetch_all(&st.pool).await?;
    for (pid, org) in rows {
        worker::enqueue(st, Some(org), "board_post", json!({ "posting_id": pid })).await?;
    }
    Ok(())
}

/// The background job: send one posting, or its removal, to the board.
///
/// The board's endpoint takes a JSON body
/// `{"action": "post" | "close", "external_id"?, "job": {...}}` with the
/// key as a Bearer token, and answers `{"id": "...", "url": "..."}`. A
/// board whose partner API looks different is reached through a small
/// adapter, such as an n8n workflow on the webhook kind.
pub async fn run_posting(st: &AppState, posting_id: Uuid) -> anyhow::Result<()> {
    let row: Option<(Uuid, String, Option<String>, String, Option<String>, String, Uuid)> = sqlx::query_as(
        "SELECT p.org_id, p.status, p.external_id, b.endpoint, b.api_key, b.board, p.job_id
         FROM job_postings p JOIN job_boards b ON b.id=p.board_id WHERE p.id=$1")
        .bind(posting_id).fetch_optional(&st.pool).await?;
    let Some((org_id, status, external_id, endpoint, key, board, job_id)) = row else { return Ok(()) };
    let job: JobRow = sqlx::query_as(&format!("SELECT {JOB_COLS} FROM jobs WHERE id=$1")).bind(job_id).fetch_one(&st.pool).await?;
    let org: OrgRow = sqlx::query_as(&format!("SELECT {ORG_COLS} FROM orgs WHERE id=$1")).bind(org_id).fetch_one(&st.pool).await?;
    let closing = status == "closing";
    if !closing && status != "queued" && status != "failed" { return Ok(()); }
    let body = json!({
        "action": if closing { "close" } else { "post" },
        "external_id": external_id,
        "job": {
            "reference": job.id, "title": job.title, "description": job.description, "location": job.location,
            "remote": job.remote, "employment_type": job.employment_type, "min_years": job.min_years,
            "skills": job.required_skills, "company": org.name,
            "apply_url": apply_url(st, &org.slug, job.id, Some(&board)),
            "schema_org": json_ld(st, &org, &job),
        },
    });
    let mut req = st.http.post(&endpoint).timeout(std::time::Duration::from_secs(30)).json(&body);
    if let Some(k) = key {
        req = req.bearer_auth(crypto::decrypt(&st.secret_key, &k)?);
    }
    let outcome: anyhow::Result<Value> = async {
        let resp = req.send().await.context("could not reach the job board")?;
        let code = resp.status();
        let text = resp.text().await.unwrap_or_default();
        if !code.is_success() {
            return Err(anyhow!("the job board answered {code}: {}", text.chars().take(200).collect::<String>()));
        }
        Ok(serde_json::from_str(&text).unwrap_or(json!({})))
    }.await;
    match outcome {
        Ok(v) => {
            if closing {
                sqlx::query("UPDATE job_postings SET status='closed', error=NULL, updated_at=now() WHERE id=$1").bind(posting_id).execute(&st.pool).await?;
            } else {
                let ext = v["id"].as_str().or(v["external_id"].as_str()).map(|s| s.chars().take(200).collect::<String>());
                let url = v["url"].as_str().filter(|u| u.starts_with("https://") && u.len() < 1000).map(String::from);
                sqlx::query("UPDATE job_postings SET status='posted', external_id=$2, url=$3, error=NULL, updated_at=now() WHERE id=$1")
                    .bind(posting_id).bind(ext).bind(url).execute(&st.pool).await?;
            }
            Ok(())
        }
        Err(e) => {
            sqlx::query("UPDATE job_postings SET status=CASE WHEN status='closing' THEN 'closing' ELSE 'failed' END, error=$2, updated_at=now() WHERE id=$1")
                .bind(posting_id).bind(e.to_string()).execute(&st.pool).await?;
            Err(e)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn feeds_escape_what_they_carry() {
        assert_eq!(xml_escape("R&D <lead> \"x\" 'y'\u{1}"), "R&amp;D &lt;lead&gt; &quot;x&quot; &apos;y&apos;");
    }

    #[test]
    fn sources_are_plain_words() {
        assert_eq!(clean_source(" Naukri "), Some("naukri".into()));
        assert_eq!(clean_source("x\"><script>"), None);
        assert_eq!(clean_source(""), None);
        assert_eq!(clean_source(&"a".repeat(31)), None);
    }

    #[test]
    fn employment_types_map_to_schema_org() {
        assert_eq!(schema_employment("Full-time"), "FULL_TIME");
        assert_eq!(schema_employment("Part-time"), "PART_TIME");
        assert_eq!(schema_employment("Contract"), "CONTRACTOR");
        assert_eq!(schema_employment("Internship"), "INTERN");
    }
}
