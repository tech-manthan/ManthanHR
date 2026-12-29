//! The careers page built from blocks (headings, text, lists, numbers,
//! quotes, a video link and where the job list goes), and extra questions
//! on the apply form, for the whole company or one job. No code: the web
//! app draws each block as plain text, so nothing a company types can run
//! as a script on the page. Flag `careers.builder`.

use crate::auth::{CurrentUser, Role};
use crate::error::{ApiError, ApiResult};
use crate::state::AppState;
use crate::audit;
use axum::extract::{Path, State};
use axum::Json;
use serde_json::{json, Value};
use uuid::Uuid;

const MAX_BLOCKS: usize = 30;
const MAX_QUESTIONS: usize = 10;

fn text(v: &Value, key: &str, max: usize, need: bool) -> Result<String, String> {
    let s = v[key].as_str().unwrap_or("").trim().to_string();
    if need && s.is_empty() { return Err(format!("A block is missing its {key}.")); }
    if s.chars().count() > max { return Err(format!("Keep each {key} under {max} characters.")); }
    Ok(s)
}

fn video_ok(u: &str) -> bool {
    let Ok(url) = url::Url::parse(u) else { return false };
    url.scheme() == "https" && matches!(url.host_str(), Some("www.youtube.com" | "youtube.com" | "youtu.be" | "vimeo.com" | "player.vimeo.com"))
}

/// Checks a page and returns it in the stored shape.
pub fn clean_blocks(raw: &Value) -> Result<Vec<Value>, String> {
    let list = raw.as_array().ok_or("Blocks must be a list.")?;
    if list.len() > MAX_BLOCKS { return Err(format!("A page can have up to {MAX_BLOCKS} blocks.")); }
    let mut out = vec![];
    let mut jobs = 0;
    for b in list {
        let kind = b["type"].as_str().unwrap_or("");
        out.push(match kind {
            "heading" => json!({ "type": kind, "text": text(b, "text", 120, true)? }),
            "text" => json!({ "type": kind, "text": text(b, "text", 3000, true)? }),
            "quote" => json!({ "type": kind, "text": text(b, "text", 600, true)?, "by": text(b, "by", 120, false)? }),
            "list" => {
                let items: Vec<String> = b["items"].as_array().map(|a| a.iter().filter_map(|x| x.as_str()).map(|x| x.trim().chars().take(200).collect::<String>()).filter(|x| !x.is_empty()).take(20).collect()).unwrap_or_default();
                if items.is_empty() { return Err("A list needs at least one line.".into()); }
                json!({ "type": kind, "title": text(b, "title", 120, false)?, "items": items })
            }
            "stats" => {
                let items: Vec<Value> = b["items"].as_array().map(|a| a.iter().take(6).map(|x| json!({
                    "value": x["value"].as_str().unwrap_or("").trim().chars().take(20).collect::<String>(),
                    "label": x["label"].as_str().unwrap_or("").trim().chars().take(60).collect::<String>(),
                })).filter(|x| x["value"] != "").collect()).unwrap_or_default();
                if items.is_empty() { return Err("A numbers block needs at least one number.".into()); }
                json!({ "type": kind, "items": items })
            }
            "video" => {
                let u = text(b, "url", 300, true)?;
                if !video_ok(&u) { return Err("Videos can be YouTube or Vimeo links that start with https://.".into()); }
                json!({ "type": kind, "url": u, "title": text(b, "title", 120, false)? })
            }
            "jobs" => { jobs += 1; json!({ "type": kind, "title": text(b, "title", 120, false)? }) }
            _ => return Err(format!("Unknown block type '{}'.", kind.chars().take(30).collect::<String>())),
        });
    }
    if jobs > 1 { return Err("The list of jobs can be on the page once.".into()); }
    Ok(out)
}

pub fn clean_questions(raw: &Value) -> Result<Vec<Value>, String> {
    let list = raw.as_array().ok_or("Questions must be a list.")?;
    if list.len() > MAX_QUESTIONS { return Err(format!("Add up to {MAX_QUESTIONS} questions.")); }
    let mut out = vec![];
    let mut ids = std::collections::HashSet::new();
    for q in list {
        let kind = q["kind"].as_str().unwrap_or("short");
        if !["short", "long", "yesno", "choice"].contains(&kind) { return Err("A question can be short, long, yesno or choice.".into()); }
        let label = text(q, "label", 200, true)?;
        let id: String = q["id"].as_str().unwrap_or("").chars().filter(|c| c.is_ascii_alphanumeric() || *c == '_').take(30).collect();
        let id = if id.is_empty() { format!("q{}", out.len() + 1) } else { id };
        if !ids.insert(id.clone()) { return Err("Two questions have the same id.".into()); }
        let options: Vec<String> = q["options"].as_array().map(|a| a.iter().filter_map(|x| x.as_str()).map(|x| x.trim().chars().take(100).collect::<String>()).filter(|x| !x.is_empty()).take(12).collect()).unwrap_or_default();
        if kind == "choice" && options.len() < 2 { return Err(format!("'{label}' needs at least two choices.")); }
        out.push(json!({ "id": id, "label": label, "kind": kind, "options": if kind == "choice" { json!(options) } else { json!([]) }, "required": q["required"].as_bool().unwrap_or(false) }));
    }
    Ok(out)
}

/// The answers to a form's questions from the apply form's fields `q_<id>`.
pub fn read_answers(questions: &[Value], get: impl Fn(&str) -> Option<String>) -> Result<Vec<Value>, String> {
    let mut out = vec![];
    for q in questions {
        let id = q["id"].as_str().unwrap_or("");
        let label = q["label"].as_str().unwrap_or("");
        let a = get(&format!("q_{id}")).map(|s| s.trim().chars().take(if q["kind"] == "long" { 2000 } else { 300 }).collect::<String>()).filter(|s| !s.is_empty());
        let a = match (q["kind"].as_str(), a) {
            (Some("yesno"), Some(v)) if v == "yes" || v == "no" => Some(v),
            (Some("yesno"), Some(_)) => return Err(format!("Answer '{label}' with yes or no.")),
            (Some("choice"), Some(v)) => {
                if !q["options"].as_array().map(|o| o.iter().any(|x| x.as_str() == Some(v.as_str()))).unwrap_or(false) { return Err(format!("Pick one of the choices for '{label}'.")); }
                Some(v)
            }
            (_, a) => a,
        };
        if a.is_none() && q["required"] == true { return Err(format!("Please answer '{label}'.")); }
        if let Some(a) = a { out.push(json!({ "id": id, "question": label, "answer": a })); }
    }
    Ok(out)
}

pub async fn questions_for(st: &AppState, org: Uuid, job: Uuid) -> ApiResult<Vec<Value>> {
    let (page, own): (Value, Option<Value>) = sqlx::query_as("SELECT o.careers_page, j.apply_questions FROM jobs j JOIN orgs o ON o.id=j.org_id WHERE j.id=$1 AND j.org_id=$2")
        .bind(job).bind(org).fetch_one(&st.pool).await?;
    Ok(own.unwrap_or_else(|| page["questions"].clone()).as_array().cloned().unwrap_or_default())
}

pub async fn get_page(State(st): State<AppState>, me: CurrentUser) -> ApiResult<Json<Value>> {
    me.require(Role::Recruiter)?;
    let (page,): (Value,) = sqlx::query_as("SELECT careers_page FROM orgs WHERE id=$1").bind(me.org_id).fetch_one(&st.pool).await?;
    Ok(Json(json!({ "feature_on": me.flags.on("careers.builder"), "blocks": page["blocks"], "questions": page["questions"] })))
}

pub async fn put_page(State(st): State<AppState>, me: CurrentUser, Json(b): Json<Value>) -> ApiResult<Json<Value>> {
    me.require(Role::Admin)?;
    me.require_flag("careers.builder")?;
    let blocks = clean_blocks(&b["blocks"]).map_err(ApiError::bad_request)?;
    let questions = clean_questions(&b["questions"]).map_err(ApiError::bad_request)?;
    let page = json!({ "blocks": blocks, "questions": questions });
    let mut tx = st.pool.begin().await?;
    sqlx::query("UPDATE orgs SET careers_page=$1 WHERE id=$2").bind(&page).bind(me.org_id).execute(&mut *tx).await?;
    audit::log(&mut *tx, me.org_id, Some(me.id), "careers_page.updated", "org", Some(me.org_id.to_string()), json!({ "blocks": blocks.len(), "questions": questions.len() })).await?;
    tx.commit().await?;
    Ok(Json(page))
}

/// A job's own questions, or `null` to use the company's.
pub async fn put_job_questions(State(st): State<AppState>, me: CurrentUser, Path(job): Path<Uuid>, Json(b): Json<Value>) -> ApiResult<Json<Value>> {
    me.require(Role::Recruiter)?;
    me.require_flag("careers.builder")?;
    let q = if b["questions"].is_null() { None } else { Some(json!(clean_questions(&b["questions"]).map_err(ApiError::bad_request)?)) };
    let n = sqlx::query("UPDATE jobs SET apply_questions=$1 WHERE id=$2 AND org_id=$3").bind(&q).bind(job).bind(me.org_id).execute(&st.pool).await?.rows_affected();
    if n == 0 { return Err(ApiError::not_found("Job")); }
    Ok(Json(json!({ "questions": q, "uses_company_questions": q.is_none(), "effective": questions_for(&st, me.org_id, job).await? })))
}

pub async fn get_job_questions(State(st): State<AppState>, me: CurrentUser, Path(job): Path<Uuid>) -> ApiResult<Json<Value>> {
    let own: Option<(Option<Value>,)> = sqlx::query_as("SELECT apply_questions FROM jobs WHERE id=$1 AND org_id=$2").bind(job).bind(me.org_id).fetch_optional(&st.pool).await?;
    let (own,) = own.ok_or_else(|| ApiError::not_found("Job"))?;
    Ok(Json(json!({ "questions": own, "uses_company_questions": own.is_none(), "effective": questions_for(&st, me.org_id, job).await? })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_are_checked() {
        assert!(clean_blocks(&json!([{"type": "heading", "text": "Hi"}, {"type": "jobs"}])).is_ok());
        assert!(clean_blocks(&json!([{"type": "script", "text": "x"}])).is_err());
        assert!(clean_blocks(&json!([{"type": "video", "url": "javascript:alert(1)"}])).is_err());
        assert!(clean_blocks(&json!([{"type": "video", "url": "https://evil.com/youtube.com"}])).is_err());
        assert!(clean_blocks(&json!([{"type": "video", "url": "https://www.youtube.com/watch?v=x"}])).is_ok());
        assert!(clean_blocks(&json!([{"type": "jobs"}, {"type": "jobs"}])).is_err());
    }

    #[test]
    fn answers_follow_the_questions() {
        let q = clean_questions(&json!([{"id": "notice", "label": "Notice period", "kind": "choice", "options": ["Now", "30 days"], "required": true}, {"label": "Relocate?", "kind": "yesno"}])).unwrap();
        assert_eq!(q[1]["id"], "q2");
        assert!(read_answers(&q, |_| None).is_err());
        assert!(read_answers(&q, |k| (k == "q_notice").then(|| "60 days".into())).is_err());
        let a = read_answers(&q, |k| match k { "q_notice" => Some("Now".into()), "q_q2" => Some("yes".into()), _ => None }).unwrap();
        assert_eq!(a.len(), 2);
    }
}
