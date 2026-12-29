//! Tests and quizzes (flag `assessments.tests`).
//!
//! A test has questions of four kinds: one choice, several choices, a
//! short written answer, and a task done on another site (such as a
//! HackerRank or GitHub link the person pastes back). Choices are marked
//! by the server; written answers and links wait for HR to give points.
//! The person opens the test from a private link HR sends on; a time limit,
//! if set, starts when they press Start.

use crate::auth::{CurrentUser, Role};
use crate::error::{ApiError, ApiResult};
use crate::state::AppState;
use crate::audit;
use axum::extract::{Path, State};
use axum::Json;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use uuid::Uuid;

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Question {
    pub id: String,
    pub kind: String,
    pub text: String,
    #[serde(default)]
    pub options: Vec<String>,
    /// Right options, by position. Never sent to the person.
    #[serde(default)]
    pub answer: Vec<usize>,
    #[serde(default = "one")]
    pub points: f64,
}
fn one() -> f64 { 1.0 }

pub fn check_questions(qs: &[Question]) -> ApiResult<()> {
    if qs.is_empty() || qs.len() > 100 { return Err(ApiError::bad_request("A test has 1 to 100 questions.")); }
    let mut ids = std::collections::HashSet::new();
    for q in qs {
        if q.id.is_empty() || q.id.len() > 20 || !q.id.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') || !ids.insert(q.id.clone()) {
            return Err(ApiError::bad_request("Each question needs its own short id (letters and digits)."));
        }
        if q.text.trim().is_empty() || q.text.len() > 5000 { return Err(ApiError::bad_request("Each question needs its text.")); }
        if !(0.0..=100.0).contains(&q.points) { return Err(ApiError::bad_request("Points are 0 to 100 a question.")); }
        match q.kind.as_str() {
            "choice" | "multi" => {
                if q.options.len() < 2 || q.options.len() > 10 || q.options.iter().any(|o| o.trim().is_empty() || o.len() > 1000) {
                    return Err(ApiError::bad_request("A choice question has 2 to 10 options."));
                }
                if q.answer.is_empty() || q.answer.iter().any(|a| *a >= q.options.len()) || (q.kind == "choice" && q.answer.len() != 1) {
                    return Err(ApiError::bad_request("Mark the right answer for each choice question."));
                }
            }
            "short" | "link" => {}
            _ => return Err(ApiError::bad_request("Question kinds are choice, multi, short and link.")),
        }
    }
    Ok(())
}

/// Points for the choice questions; written answers and links get 0 until
/// HR gives points.
pub fn mark(qs: &[Question], answers: &Map<String, Value>) -> (Map<String, Value>, f64, f64) {
    let mut points = Map::new();
    let mut total = 0.0;
    let mut max = 0.0;
    for q in qs {
        max += q.points;
        let got = match q.kind.as_str() {
            "choice" | "multi" => {
                let mut picked: Vec<usize> = match &answers.get(&q.id) {
                    Some(Value::Number(n)) => n.as_u64().map(|n| vec![n as usize]).unwrap_or_default(),
                    Some(Value::Array(a)) => a.iter().filter_map(|v| v.as_u64().map(|n| n as usize)).collect(),
                    _ => vec![],
                };
                picked.sort();
                picked.dedup();
                let mut right = q.answer.clone();
                right.sort();
                Some(if picked == right { q.points } else { 0.0 })
            }
            _ => None,
        };
        if let Some(g) = got {
            total += g;
            points.insert(q.id.clone(), json!(g));
        }
    }
    (points, total, max)
}

fn public_questions(qs: &[Question]) -> Vec<Value> {
    qs.iter().map(|q| json!({ "id": q.id, "kind": q.kind, "text": q.text, "options": q.options, "points": q.points })).collect()
}

// ---------- Tests ----------

#[derive(Deserialize)]
pub struct TestIn {
    pub name: String,
    pub instructions: Option<String>,
    pub time_limit_min: Option<i32>,
    pub pass_percent: Option<i32>,
    pub questions: Vec<Question>,
    pub external_url: Option<String>,
}

pub async fn list(State(st): State<AppState>, me: CurrentUser) -> ApiResult<Json<Value>> {
    me.require(Role::Recruiter)?;
    let rows: Vec<(Uuid, String, String, Option<i32>, i32, Value, Option<String>)> = sqlx::query_as(
        "SELECT id, name, instructions, time_limit_min, pass_percent, questions, external_url FROM assessments WHERE org_id=$1 ORDER BY name")
        .bind(me.org_id).fetch_all(&st.pool).await?;
    Ok(Json(json!({ "feature_on": me.flags.on("assessments.tests"), "tests": rows.iter().map(|r| json!({
        "id": r.0, "name": r.1, "instructions": r.2, "time_limit_min": r.3, "pass_percent": r.4, "questions": r.5, "external_url": r.6 })).collect::<Vec<_>>() })))
}

pub async fn create(State(st): State<AppState>, me: CurrentUser, Json(b): Json<TestIn>) -> ApiResult<Json<Value>> {
    me.require(Role::Recruiter)?;
    me.require_flag("assessments.tests")?;
    let name: String = b.name.trim().chars().take(120).collect();
    if name.is_empty() { return Err(ApiError::bad_request("Name the test.")); }
    check_questions(&b.questions)?;
    if let Some(t) = b.time_limit_min { if !(1..=600).contains(&t) { return Err(ApiError::bad_request("The time limit is 1 to 600 minutes.")); } }
    let pass = b.pass_percent.unwrap_or(60);
    if !(0..=100).contains(&pass) { return Err(ApiError::bad_request("The pass mark is 0 to 100 percent.")); }
    let ext = b.external_url.map(|u| u.trim().to_string()).filter(|u| !u.is_empty());
    if let Some(u) = &ext { if !u.starts_with("https://") || u.len() > 500 { return Err(ApiError::bad_request("The outside test link must start with https://.")); } }
    let id = Uuid::new_v4();
    sqlx::query("INSERT INTO assessments (id, org_id, name, instructions, time_limit_min, pass_percent, questions, external_url) VALUES ($1,$2,$3,$4,$5,$6,$7,$8)")
        .bind(id).bind(me.org_id).bind(&name).bind(b.instructions.unwrap_or_default().chars().take(5000).collect::<String>())
        .bind(b.time_limit_min).bind(pass).bind(json!(b.questions)).bind(ext).execute(&st.pool).await?;
    audit::log(&st.pool, me.org_id, Some(me.id), "assessment.added", "assessment", Some(id.to_string()), json!({ "name": name })).await?;
    Ok(Json(json!({ "id": id })))
}

pub async fn delete(State(st): State<AppState>, me: CurrentUser, Path(id): Path<Uuid>) -> ApiResult<Json<Value>> {
    me.require(Role::Recruiter)?;
    let r = sqlx::query("DELETE FROM assessments WHERE id=$1 AND org_id=$2").bind(id).bind(me.org_id).execute(&st.pool).await?;
    if r.rows_affected() == 0 { return Err(ApiError::not_found("Test")); }
    Ok(Json(json!({ "ok": true })))
}

// ---------- Sending one to a candidate ----------

#[derive(Deserialize)]
pub struct SendIn {
    pub assessment_id: Uuid,
    pub days_valid: Option<i32>,
}

pub async fn send(State(st): State<AppState>, me: CurrentUser, Path(app): Path<Uuid>, Json(b): Json<SendIn>) -> ApiResult<Json<Value>> {
    me.require(Role::Recruiter)?;
    me.require_flag("assessments.tests")?;
    let ok: Option<(Uuid,)> = sqlx::query_as("SELECT id FROM applications WHERE id=$1 AND org_id=$2").bind(app).bind(me.org_id).fetch_optional(&st.pool).await?;
    if ok.is_none() { return Err(ApiError::not_found("Application")); }
    let t: Option<(Uuid,)> = sqlx::query_as("SELECT id FROM assessments WHERE id=$1 AND org_id=$2").bind(b.assessment_id).bind(me.org_id).fetch_optional(&st.pool).await?;
    if t.is_none() { return Err(ApiError::not_found("Test")); }
    let days = b.days_valid.unwrap_or(7).clamp(1, 60);
    let token = format!("hrt_{}", crate::mailoauth::random_text(32));
    let id = Uuid::new_v4();
    sqlx::query("INSERT INTO assessment_invites (id, org_id, assessment_id, application_id, token_hash, expires_at, created_by) VALUES ($1,$2,$3,$4,$5, now() + make_interval(days => $6), $7)")
        .bind(id).bind(me.org_id).bind(b.assessment_id).bind(app).bind(crate::mailoauth::hash(&token)).bind(days).bind(me.id).execute(&st.pool).await?;
    audit::log(&st.pool, me.org_id, Some(me.id), "assessment.sent", "application", Some(app.to_string()), json!({ "assessment_id": b.assessment_id })).await?;
    Ok(Json(json!({ "id": id, "link": format!("{}/test#{token}", st.settings.public_url.trim_end_matches('/')), "expires_in_days": days })))
}

pub async fn results(State(st): State<AppState>, me: CurrentUser, Path(app): Path<Uuid>) -> ApiResult<Json<Value>> {
    me.require(Role::Interviewer)?;
    let rows: Vec<(Uuid, String, Value, i32, String, Option<chrono::DateTime<chrono::Utc>>, bool, Value, Value, Option<f64>, Option<f64>)> = sqlx::query_as(
        "SELECT i.id, s.name, s.questions, s.pass_percent, i.status, i.submitted_at, i.late, i.answers, i.points, i.score, i.max_score
         FROM assessment_invites i JOIN assessments s ON s.id=i.assessment_id WHERE i.application_id=$1 AND i.org_id=$2 ORDER BY i.created_at DESC")
        .bind(app).bind(me.org_id).fetch_all(&st.pool).await?;
    Ok(Json(json!({ "results": rows.iter().map(|r| {
        let pct = match (r.9, r.10) { (Some(s), Some(m)) if m > 0.0 => Some((s * 1000.0 / m).round() / 10.0), _ => None };
        json!({ "id": r.0, "name": r.1, "questions": r.2, "status": r.4, "submitted_at": r.5, "late": r.6, "answers": r.7, "points": r.8,
                "score": r.9, "max_score": r.10, "percent": pct, "passed": pct.map(|p| p >= r.3 as f64) })
    }).collect::<Vec<_>>() })))
}

#[derive(Deserialize)]
pub struct Review {
    /// Points HR gives for written answers and links, by question id.
    pub points: Map<String, Value>,
}

pub async fn review(State(st): State<AppState>, me: CurrentUser, Path(id): Path<Uuid>, Json(b): Json<Review>) -> ApiResult<Json<Value>> {
    me.require(Role::Interviewer)?;
    let r: Option<(Value, Value, String)> = sqlx::query_as(
        "SELECT s.questions, i.points, i.status FROM assessment_invites i JOIN assessments s ON s.id=i.assessment_id WHERE i.id=$1 AND i.org_id=$2")
        .bind(id).bind(me.org_id).fetch_optional(&st.pool).await?;
    let (qs, pts, status) = r.ok_or_else(|| ApiError::not_found("Test result"))?;
    if status != "submitted" { return Err(ApiError::conflict("The person hasn't handed this test in yet.")); }
    let qs: Vec<Question> = serde_json::from_value(qs).unwrap_or_default();
    let mut pts = match pts { Value::Object(m) => m, _ => Map::new() };
    for (k, v) in b.points {
        let q = qs.iter().find(|q| q.id == k).ok_or_else(|| ApiError::bad_request("No such question."))?;
        if q.kind != "short" && q.kind != "link" { return Err(ApiError::bad_request("Choice questions are marked by ManthanHR.")); }
        let p = v.as_f64().ok_or_else(|| ApiError::bad_request("Points are numbers."))?;
        if !(0.0..=q.points).contains(&p) { return Err(ApiError::bad_request(format!("Points for that question are 0 to {}.", q.points))); }
        pts.insert(k, json!(p));
    }
    let score: f64 = pts.values().filter_map(|v| v.as_f64()).sum();
    sqlx::query("UPDATE assessment_invites SET points=$3, score=$4 WHERE id=$1 AND org_id=$2").bind(id).bind(me.org_id).bind(Value::Object(pts)).bind(score).execute(&st.pool).await?;
    audit::log(&st.pool, me.org_id, Some(me.id), "assessment.reviewed", "assessment_invite", Some(id.to_string()), json!({ "score": score })).await?;
    Ok(Json(json!({ "score": score })))
}

// ---------- The candidate's side ----------

#[derive(sqlx::FromRow)]
struct Invite { id: Uuid, status: String, started_at: Option<chrono::DateTime<chrono::Utc>>, name: String, instructions: String, time_limit_min: Option<i32>, questions: Value, external_url: Option<String>, company: String }

async fn invite(st: &AppState, ip: &str, token: &str) -> ApiResult<Invite> {
    st.limits.hit(&format!("test:{ip}"), 120, std::time::Duration::from_secs(3600))?;
    if !token.starts_with("hrt_") || token.len() > 200 { return Err(ApiError::not_found("Test")); }
    sqlx::query_as("SELECT i.id, i.status, i.started_at, s.name, s.instructions, s.time_limit_min, s.questions, s.external_url, o.name AS company
                    FROM assessment_invites i JOIN assessments s ON s.id=i.assessment_id JOIN orgs o ON o.id=i.org_id
                    WHERE i.token_hash=$1 AND i.expires_at > now()")
        .bind(crate::mailoauth::hash(token)).fetch_optional(&st.pool).await?.ok_or_else(|| ApiError::not_found("Test"))
}

#[derive(Deserialize)]
pub struct TokenIn {
    pub token: String,
}

pub async fn public_view(State(st): State<AppState>, ip: crate::limit::ClientIp, Json(b): Json<TokenIn>) -> ApiResult<Json<Value>> {
    let i = invite(&st, &ip.0, &b.token).await?;
    let qs: Vec<Question> = serde_json::from_value(i.questions).unwrap_or_default();
    let started = i.status != "sent";
    Ok(Json(json!({
        "company": i.company, "name": i.name, "instructions": i.instructions, "time_limit_min": i.time_limit_min, "status": i.status,
        "started_at": i.started_at, "external_url": i.external_url, "question_count": qs.len(),
        // Questions show only once the person presses Start.
        "questions": if started && i.status != "submitted" { json!(public_questions(&qs)) } else { json!([]) },
    })))
}

pub async fn public_start(State(st): State<AppState>, ip: crate::limit::ClientIp, Json(b): Json<TokenIn>) -> ApiResult<Json<Value>> {
    let i = invite(&st, &ip.0, &b.token).await?;
    if i.status == "submitted" { return Err(ApiError::conflict("You've already handed this test in.")); }
    sqlx::query("UPDATE assessment_invites SET status='started', started_at=COALESCE(started_at, now()) WHERE id=$1 AND status IN ('sent','started')").bind(i.id).execute(&st.pool).await?;
    let qs: Vec<Question> = serde_json::from_value(i.questions).unwrap_or_default();
    let (started,): (chrono::DateTime<chrono::Utc>,) = sqlx::query_as("SELECT started_at FROM assessment_invites WHERE id=$1").bind(i.id).fetch_one(&st.pool).await?;
    Ok(Json(json!({ "started_at": started, "time_limit_min": i.time_limit_min, "questions": public_questions(&qs) })))
}

#[derive(Deserialize)]
pub struct Submit {
    pub token: String,
    pub answers: Map<String, Value>,
}

pub async fn public_submit(State(st): State<AppState>, ip: crate::limit::ClientIp, Json(b): Json<Submit>) -> ApiResult<Json<Value>> {
    let i = invite(&st, &ip.0, &b.token).await?;
    if i.status != "started" { return Err(ApiError::conflict(if i.status == "submitted" { "You've already handed this test in." } else { "Press Start first." })); }
    let qs: Vec<Question> = serde_json::from_value(i.questions).unwrap_or_default();
    let mut answers = Map::new();
    for q in &qs {
        if let Some(v) = b.answers.get(&q.id) {
            let v = match (q.kind.as_str(), v) {
                ("short" | "link", Value::String(s)) => Value::String(s.chars().take(10_000).collect()),
                ("choice" | "multi", Value::Number(_)) | ("multi", Value::Array(_)) => v.clone(),
                _ => continue,
            };
            answers.insert(q.id.clone(), v);
        }
    }
    let (points, score, max) = mark(&qs, &answers);
    // A few minutes' grace for slow connections; later answers are kept but marked late.
    let late = match (i.time_limit_min, i.started_at) {
        (Some(m), Some(s)) => chrono::Utc::now() > s + chrono::Duration::minutes(m as i64 + 2),
        _ => false,
    };
    let r = sqlx::query("UPDATE assessment_invites SET status='submitted', submitted_at=now(), answers=$2, points=$3, score=$4, max_score=$5, late=$6 WHERE id=$1 AND status='started'")
        .bind(i.id).bind(Value::Object(answers)).bind(Value::Object(points)).bind(score).bind(max).bind(late).execute(&st.pool).await?;
    if r.rows_affected() == 0 { return Err(ApiError::conflict("You've already handed this test in.")); }
    Ok(Json(json!({ "ok": true, "message": "Handed in. Thank you." })))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn q(id: &str, kind: &str, opts: usize, answer: Vec<usize>) -> Question {
        Question { id: id.into(), kind: kind.into(), text: "?".into(), options: (0..opts).map(|i| format!("o{i}")).collect(), answer, points: 2.0 }
    }

    #[test]
    fn choices_are_marked_and_writing_waits() {
        let qs = vec![q("a", "choice", 3, vec![1]), q("b", "multi", 4, vec![0, 2]), q("c", "short", 0, vec![])];
        let mut ans = Map::new();
        ans.insert("a".into(), json!(1));
        ans.insert("b".into(), json!([2, 0, 2]));
        ans.insert("c".into(), json!("an essay"));
        let (pts, total, max) = mark(&qs, &ans);
        assert_eq!((total, max), (4.0, 6.0));
        assert!(pts.get("c").is_none());
        ans.insert("b".into(), json!([0]));
        assert_eq!(mark(&qs, &ans).1, 2.0);
    }

    #[test]
    fn questions_are_checked() {
        assert!(check_questions(&[q("a", "choice", 3, vec![1])]).is_ok());
        assert!(check_questions(&[q("a", "choice", 3, vec![1, 2])]).is_err());
        assert!(check_questions(&[q("a", "choice", 3, vec![5])]).is_err());
        assert!(check_questions(&[q("a", "essay", 0, vec![])]).is_err());
        assert!(check_questions(&[q("a", "short", 0, vec![]), q("a", "short", 0, vec![])]).is_err());
    }
}
