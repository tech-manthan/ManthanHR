//! Applicants sent in by other tools with an intake key: Google Forms (a
//! small Apps Script on form submit), Microsoft Forms (Power Automate),
//! Typeform and Jotform webhooks, n8n, or any system that can POST JSON.
//! Everything goes through the same parse, duplicate and consent steps as
//! the careers page.

use crate::audit;
use crate::auth::{CurrentUser, Role};
use crate::error::{ApiError, ApiResult};
use crate::flags;
use crate::intake::{self, Context, Outcome};
use crate::routes::intake::{map_columns, row_to_input};
use crate::state::AppState;
use axum::extract::{Path, State};
use axum::http::HeaderMap;
use axum::Json;
use base64::Engine;
use rand::RngCore;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use uuid::Uuid;

fn hash_key(k: &str) -> String {
    hex::encode(Sha256::digest(k.as_bytes()))
}

#[derive(Deserialize)]
pub struct NewKey {
    pub name: String,
    pub job_id: Option<Uuid>,
    /// A label for where these applicants come from, such as google_forms.
    pub source: Option<String>,
}

#[derive(Serialize, sqlx::FromRow)]
pub struct KeyRow {
    pub id: Uuid,
    pub name: String,
    pub key_prefix: String,
    pub job_id: Option<Uuid>,
    pub source_label: String,
    pub created_at: chrono::DateTime<chrono::Utc>,
    pub last_used_at: Option<chrono::DateTime<chrono::Utc>>,
    pub revoked_at: Option<chrono::DateTime<chrono::Utc>>,
}

fn clean_source(s: Option<String>) -> String {
    let s: String = s.unwrap_or_else(|| "form".into()).to_lowercase().chars().filter(|c| c.is_ascii_alphanumeric() || *c == '_').take(30).collect();
    if s.is_empty() { "form".into() } else { s }
}

pub async fn create_key(State(st): State<AppState>, me: CurrentUser, Json(b): Json<NewKey>) -> ApiResult<Json<Value>> {
    me.require(Role::Admin)?;
    me.require_flag("intake.api")?;
    if b.name.trim().is_empty() {
        return Err(ApiError::bad_request("Give the key a name, such as \"Google Form for interns\"."));
    }
    if let Some(j) = b.job_id { intake::load_job(&st, me.org_id, j).await?; }
    let mut raw = [0u8; 24];
    rand::thread_rng().fill_bytes(&mut raw);
    let key = format!("hrk_{}", hex::encode(raw));
    let id = Uuid::new_v4();
    let source = clean_source(b.source);
    sqlx::query("INSERT INTO intake_keys (id, org_id, name, key_hash, key_prefix, job_id, source_label, created_by) VALUES ($1,$2,$3,$4,$5,$6,$7,$8)")
        .bind(id).bind(me.org_id).bind(b.name.trim()).bind(hash_key(&key)).bind(&key[..12]).bind(b.job_id).bind(&source).bind(me.id)
        .execute(&st.pool).await?;
    audit::log(&st.pool, me.org_id, Some(me.id), "intake_key.created", "intake_key", Some(id.to_string()), json!({ "name": b.name, "source": source })).await?;
    let url = format!("{}/api/v1/public/intake", st.settings.public_url.trim_end_matches('/'));
    // The key is shown once. Only its hash is stored.
    Ok(Json(json!({ "id": id, "key": key, "url": url, "source": source })))
}

pub async fn list_keys(State(st): State<AppState>, me: CurrentUser) -> ApiResult<Json<Vec<KeyRow>>> {
    me.require(Role::Admin)?;
    Ok(Json(sqlx::query_as("SELECT id, name, key_prefix, job_id, source_label, created_at, last_used_at, revoked_at FROM intake_keys WHERE org_id=$1 ORDER BY created_at DESC")
        .bind(me.org_id).fetch_all(&st.pool).await?))
}

pub async fn revoke_key(State(st): State<AppState>, me: CurrentUser, Path(id): Path<Uuid>) -> ApiResult<Json<Value>> {
    me.require(Role::Admin)?;
    let r = sqlx::query("UPDATE intake_keys SET revoked_at = now() WHERE id=$1 AND org_id=$2 AND revoked_at IS NULL").bind(id).bind(me.org_id).execute(&st.pool).await?;
    if r.rows_affected() == 0 { return Err(ApiError::not_found("Active key")); }
    audit::log(&st.pool, me.org_id, Some(me.id), "intake_key.revoked", "intake_key", Some(id.to_string()), json!({})).await?;
    Ok(Json(json!({ "revoked": true })))
}

#[derive(Deserialize, Default)]
pub struct ResumeFile {
    pub filename: String,
    pub content_base64: String,
}

#[derive(Deserialize, Default)]
#[serde(default)]
pub struct Submission {
    pub job_id: Option<Uuid>,
    pub source: Option<String>,
    pub name: Option<String>,
    pub email: Option<String>,
    pub phone: Option<String>,
    pub location: Option<String>,
    pub skills: Option<Value>,
    pub experience: Option<Value>,
    pub profile_url: Option<String>,
    pub resume_text: Option<String>,
    /// Form answers as { "question": "answer" } or [{ "question", "answer" }].
    pub answers: Option<Value>,
    pub resume: Option<ResumeFile>,
    /// The person agreed to the company's privacy notice in the form.
    pub consent: Option<Value>,
    /// The wording they agreed to, if the form shows its own.
    pub consent_text: Option<String>,
    /// The form's own id for this response, so a resend isn't counted twice.
    pub response_id: Option<String>,
}

fn truthy(v: &Value) -> bool {
    match v {
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_i64() == Some(1),
        Value::String(s) => {
            let s = s.trim().to_lowercase();
            ["true", "yes", "y", "1", "i agree", "agree", "agreed", "accept", "i accept", "on"].contains(&s.as_str()) || s.starts_with("i agree") || s.starts_with("yes")
        }
        Value::Array(a) => a.iter().any(truthy),
        _ => false,
    }
}

fn text_of(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Array(a) => a.iter().map(text_of).filter(|s| !s.is_empty()).collect::<Vec<_>>().join(", "),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

/// Flatten answers into (question, answer) pairs.
fn answer_pairs(v: &Value) -> Vec<(String, Value)> {
    match v {
        Value::Object(m) => m.iter().map(|(k, v)| (k.clone(), v.clone())).collect(),
        Value::Array(a) => a
            .iter()
            .filter_map(|x| {
                let q = x.get("question").or_else(|| x.get("title")).or_else(|| x.get("label")).and_then(Value::as_str)?;
                let ans = x.get("answer").or_else(|| x.get("value")).cloned().unwrap_or(Value::Null);
                Some((q.to_string(), ans))
            })
            .collect(),
        _ => vec![],
    }
}

/// Turn a submission into one candidate. Typed fields win over answers.
pub fn to_input(s: &Submission) -> (hr_core::CandidateInput, bool) {
    let pairs = s.answers.as_ref().map(answer_pairs).unwrap_or_default();
    let headers: Vec<String> = pairs.iter().map(|(q, _)| q.clone()).collect();
    let row: Vec<String> = pairs.iter().map(|(_, a)| text_of(a)).collect();
    let mut input = row_to_input(&map_columns(&headers), &row, 0);
    let mut consent = s.consent.as_ref().map(truthy).unwrap_or(false);
    for (q, a) in &pairs {
        let q = q.to_lowercase();
        if (q.contains("consent") || q.contains("privacy") || q.contains("agree")) && truthy(a) {
            consent = true;
        }
    }
    let set = |dst: &mut Option<String>, v: &Option<String>| {
        if let Some(x) = v.as_ref().map(|x| x.trim()).filter(|x| !x.is_empty()) { *dst = Some(x.to_string()); }
    };
    if let Some(n) = s.name.as_ref().map(|x| x.trim()).filter(|x| !x.is_empty()) { input.name = n.to_string(); }
    set(&mut input.email, &s.email.as_ref().map(|e| e.to_lowercase()));
    set(&mut input.phone, &s.phone);
    set(&mut input.location, &s.location);
    if let Some(u) = s.profile_url.as_ref().filter(|u| u.starts_with("https://") || u.starts_with("http://")) { input.profile_url = Some(u.clone()); }
    if let Some(sk) = &s.skills {
        let mut found: Vec<String> = hr_core::skills::find_skills(&text_of(sk), &[]).into_iter().collect();
        found.sort();
        if !found.is_empty() { input.skills = found; }
    }
    if let Some(e) = &s.experience {
        let t = text_of(e);
        if let Some(y) = t.parse::<f64>().ok().or_else(|| hr_core::parse::parse_experience_value(&t)) { input.years_experience = Some(y); }
    }
    if let Some(t) = s.resume_text.as_ref().filter(|t| !t.trim().is_empty()) {
        let parsed = hr_core::parse::parse_resume(t, "form", "", &[]);
        if input.skills.is_empty() { input.skills = parsed.skills; }
        if input.years_experience.is_none() { input.years_experience = parsed.years_experience; }
        input.resume_text = format!("{}\n\n{}", input.resume_text, t).trim().to_string();
    }
    if input.name == "Unknown" || input.name.trim().is_empty() {
        input.name = input.email.as_deref().and_then(|e| e.split('@').next()).unwrap_or("Unknown").to_string();
    }
    input.consent = consent;
    (input, consent)
}

pub async fn submit(State(st): State<AppState>, headers: HeaderMap, Json(b): Json<Submission>) -> ApiResult<Json<Value>> {
    let key = headers
        .get("x-intake-key")
        .and_then(|v| v.to_str().ok())
        .map(str::to_string)
        .or_else(|| headers.get("authorization").and_then(|v| v.to_str().ok()).and_then(|v| v.strip_prefix("Bearer ")).map(str::to_string))
        .ok_or_else(|| ApiError::new(axum::http::StatusCode::UNAUTHORIZED, "no_key", "Send the intake key in the X-Intake-Key header."))?;
    st.limits.hit(&format!("intake-key:{}", &hash_key(&key)[..16]), 600, std::time::Duration::from_secs(3600))?;
    let row: Option<(Uuid, Uuid, Option<Uuid>, String, String, String)> = sqlx::query_as(
        "SELECT k.id, k.org_id, k.job_id, k.source_label, o.plan, o.consent_text FROM intake_keys k JOIN orgs o ON o.id = k.org_id
         WHERE k.key_hash = $1 AND k.revoked_at IS NULL",
    ).bind(hash_key(&key)).fetch_optional(&st.pool).await?;
    let (key_id, org_id, key_job, key_source, plan, org_consent) =
        row.ok_or_else(|| ApiError::new(axum::http::StatusCode::UNAUTHORIZED, "bad_key", "This intake key is wrong or has been switched off."))?;
    let f = flags::resolve(&st.pool, &st.flags, org_id, &plan, None).await?;
    if !f.on("intake.api") {
        return Err(ApiError::feature_off("intake.api"));
    }
    sqlx::query("UPDATE intake_keys SET last_used_at = now() WHERE id=$1").bind(key_id).execute(&st.pool).await?;

    let job_id = b.job_id.or(key_job);
    if let Some(j) = job_id { intake::load_job(&st, org_id, j).await?; }
    let source = b.source.clone().map(Some).map(clean_source).unwrap_or(key_source);

    // A form that resends the same response doesn't create a second record.
    if let Some(rid) = b.response_id.as_ref().filter(|r| !r.trim().is_empty()) {
        let seen: Option<(Uuid,)> = sqlx::query_as("SELECT candidate_id FROM candidate_sources WHERE org_id=$1 AND source=$2 AND source_ref=$3 LIMIT 1")
            .bind(org_id).bind(&source).bind(format!("response {rid}")).fetch_optional(&st.pool).await?;
        if let Some((cid,)) = seen {
            return Ok(Json(json!({ "outcome": "skipped", "message": "This response was already received.", "candidate_id": cid })));
        }
    }

    let (mut input, consent) = to_input(&b);
    if !consent {
        return Err(ApiError::bad_request(
            "The applicant's consent is missing. Add a required consent question to the form (for example \"I agree to the privacy notice\") and send its answer as consent.",
        ));
    }
    input.source = source.clone();
    input.source_ref = b.response_id.as_ref().map(|r| format!("response {r}")).unwrap_or_else(|| "api".into());
    let cx = Context {
        org_id,
        user_id: None,
        job_id,
        source: source.clone(),
        source_id: Some(key_id),
        auto_merge: f.on("dedupe.auto_merge"),
        webhook: f.on("integrations.webhook").then(|| f.str("integrations.webhook_url")),
        consent_text: Some(b.consent_text.clone().filter(|t| t.trim().len() >= 10).unwrap_or(org_consent)),
    };
    let label = format!("{source} {}", input.email.clone().unwrap_or_else(|| input.name.clone()));
    let r = match &b.resume {
        Some(file) => {
            let max = f.int("limits.max_upload_mb", 20).max(1) as usize * 1024 * 1024;
            let bytes = base64::engine::general_purpose::STANDARD
                .decode(file.content_base64.trim())
                .map_err(|_| ApiError::bad_request("resume.content_base64 is not valid base64."))?;
            if bytes.len() > max {
                return Err(ApiError::bad_request(format!("The resume is larger than {} MB.", max / 1024 / 1024)));
            }
            let fname = file.filename.rsplit(['/', '\\']).next().unwrap_or("resume").to_string();
            if !hr_core::extract::is_resume_file(std::path::Path::new(&fname)) {
                return Err(ApiError::bad_request("The resume must be a PDF, Word (.docx), RTF or text file."));
            }
            let mut r = intake::ingest_file(&st, &cx, &fname, bytes, Some(input)).await?;
            if r.outcome == Outcome::Failed {
                return Err(ApiError::bad_request(r.message));
            }
            r.item = label;
            r
        }
        None => intake::ingest(&st, &cx, &label, input, None).await?,
    };
    if r.outcome == Outcome::Skipped {
        return Err(ApiError::bad_request("Send at least an email, a phone number or a resume."));
    }
    Ok(Json(json!({ "outcome": r.outcome, "candidate_id": r.candidate_id, "score": r.score })))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn google_forms_style_answers() {
        let s: Submission = serde_json::from_value(json!({
            "answers": {
                "Full name": "Anjali Gupta",
                "Email address": "Anjali@Example.com",
                "Mobile number": "9876543210",
                "Your key skills": ["Rust", "Docker"],
                "Total experience": "4 years",
                "I agree to the privacy notice": "Yes"
            }
        })).unwrap();
        let (i, consent) = to_input(&s);
        assert!(consent);
        assert_eq!(i.name, "Anjali Gupta");
        assert_eq!(i.email.as_deref(), Some("anjali@example.com"));
        assert_eq!(i.years_experience, Some(4.0));
        assert!(i.skills.contains(&"rust".to_string()), "{:?}", i.skills);
    }
    #[test]
    fn typed_fields_and_list_answers() {
        let s: Submission = serde_json::from_value(json!({
            "name": "Dev Patel", "email": "dev@example.com", "consent": true,
            "answers": [{ "question": "City", "answer": "Pune" }]
        })).unwrap();
        let (i, consent) = to_input(&s);
        assert!(consent);
        assert_eq!(i.name, "Dev Patel");
        assert_eq!(i.location.as_deref(), Some("Pune"));
    }
    #[test]
    fn no_consent_is_no_consent() {
        let s: Submission = serde_json::from_value(json!({ "email": "x@example.com", "consent": "no" })).unwrap();
        assert!(!to_input(&s).1);
    }
}
