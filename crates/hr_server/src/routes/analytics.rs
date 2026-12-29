//! Hiring reports: the funnel, time to hire, where good people come from,
//! what each hire cost, where people drop out and how much interviewing
//! each person does.

use crate::auth::{CurrentUser, Role};
use crate::error::{ApiError, ApiResult};
use crate::state::AppState;
use crate::audit;
use axum::extract::{Path, Query, State};
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::HashMap;
use uuid::Uuid;

#[derive(Deserialize)]
pub struct Range {
    pub days: Option<i64>,
    pub job_id: Option<Uuid>,
}

pub fn median(v: &mut [f64]) -> Option<f64> {
    if v.is_empty() { return None; }
    v.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let n = v.len();
    Some(if n % 2 == 1 { v[n / 2] } else { (v[n / 2 - 1] + v[n / 2]) / 2.0 })
}

fn round1(x: f64) -> f64 { (x * 10.0).round() / 10.0 }

pub async fn report(State(st): State<AppState>, me: CurrentUser, Query(q): Query<Range>) -> ApiResult<Json<Value>> {
    me.require(Role::Recruiter)?;
    me.require_flag("analytics.reports")?;
    let days = q.days.unwrap_or(90).clamp(1, 730);
    if let Some(j) = q.job_id { crate::intake::load_job(&st, me.org_id, j).await?; }
    let stages = me.flags.list("pipeline.stages");
    let hired = stages.iter().find(|s| s.eq_ignore_ascii_case("hired")).cloned().unwrap_or_else(|| "Hired".into());
    let rejected = stages.iter().find(|s| s.eq_ignore_ascii_case("rejected")).cloned().unwrap_or_else(|| "Rejected".into());
    let first = stages.first().cloned().unwrap_or_else(|| "New".into());

    // Applications made in the period, with every stage each one reached.
    let apps: Vec<(Uuid, String, f64, String, Vec<String>)> = sqlx::query_as(
        "SELECT a.id, a.stage, a.score, c.source,
                COALESCE(array_agg(DISTINCT e.to_stage) FILTER (WHERE e.to_stage IS NOT NULL), '{}')
         FROM applications a JOIN candidates c ON c.id=a.candidate_id
         LEFT JOIN stage_events e ON e.application_id=a.id
         WHERE a.org_id=$1 AND a.created_at > now() - make_interval(days => $2::int) AND ($3::uuid IS NULL OR a.job_id=$3)
         GROUP BY a.id, a.stage, a.score, c.source")
        .bind(me.org_id).bind(days as i32).bind(q.job_id).fetch_all(&st.pool).await?;
    let reached = |a: &(Uuid, String, f64, String, Vec<String>), s: &str| a.1 == s || a.4.iter().any(|x| x == s);
    let funnel: Vec<Value> = stages.iter().map(|s| {
        let n = if *s == first { apps.len() } else { apps.iter().filter(|a| reached(a, s)).count() };
        json!({ "stage": s, "reached": n })
    }).collect();

    // Hires in the period and how long each took.
    let hires: Vec<(Uuid, String, f64)> = sqlx::query_as(
        "SELECT a.id, c.source, (EXTRACT(EPOCH FROM (min(e.at) - a.created_at)) / 86400.0)::float8
         FROM stage_events e JOIN applications a ON a.id=e.application_id JOIN candidates c ON c.id=a.candidate_id
         WHERE e.org_id=$1 AND e.to_stage=$2 AND e.at > now() - make_interval(days => $3::int) AND ($4::uuid IS NULL OR a.job_id=$4)
         GROUP BY a.id, c.source, a.created_at")
        .bind(me.org_id).bind(&hired).bind(days as i32).bind(q.job_id).fetch_all(&st.pool).await?;
    let mut tth: Vec<f64> = hires.iter().map(|h| h.2.max(0.0)).collect();
    let avg = if tth.is_empty() { None } else { Some(round1(tth.iter().sum::<f64>() / tth.len() as f64)) };
    let med = median(&mut tth).map(round1);

    // Money spent in the period.
    let costs: Vec<(String, i64)> = sqlx::query_as(
        "SELECT source, sum(amount)::bigint FROM hiring_costs WHERE org_id=$1 AND spent_on > (now() - make_interval(days => $2::int))::date
           AND ($3::uuid IS NULL OR job_id=$3 OR job_id IS NULL) GROUP BY source")
        .bind(me.org_id).bind(days as i32).bind(q.job_id).fetch_all(&st.pool).await?;
    let cost_by: HashMap<String, i64> = costs.iter().cloned().collect();
    let total_cost: i64 = costs.iter().map(|c| c.1).sum();

    // Interviews held for these applications, by source.
    let interviewed: Vec<(String, i64)> = sqlx::query_as(
        "SELECT c.source, count(DISTINCT a.id) FROM interviews i JOIN applications a ON a.id=i.application_id JOIN candidates c ON c.id=a.candidate_id
         WHERE i.org_id=$1 AND i.status <> 'cancelled' AND a.created_at > now() - make_interval(days => $2::int) AND ($3::uuid IS NULL OR a.job_id=$3)
         GROUP BY c.source")
        .bind(me.org_id).bind(days as i32).bind(q.job_id).fetch_all(&st.pool).await?;
    let interviewed: HashMap<String, i64> = interviewed.into_iter().collect();

    let mut sources: HashMap<String, (i64, i64, f64, i64)> = HashMap::new(); // applicants, past first stage, score sum, hires
    for a in &apps {
        let e = sources.entry(a.3.clone()).or_default();
        e.0 += 1;
        if a.1 != first || !a.4.is_empty() && a.4.iter().any(|s| *s != first) { e.1 += 1; }
        e.2 += a.2;
    }
    for h in &hires { sources.entry(h.1.clone()).or_default().3 += 1; }
    for s in cost_by.keys() { sources.entry(s.clone()).or_default(); }
    let mut by_source: Vec<Value> = sources.iter().map(|(s, (n, past, sum, h))| {
        let cost = cost_by.get(s).copied().unwrap_or(0);
        json!({
            "source": s, "applicants": n, "moved_forward": past, "interviewed": interviewed.get(s).copied().unwrap_or(0), "hired": h,
            "average_score": if *n > 0 { Some(round1(sum / *n as f64)) } else { None },
            "cost": cost, "cost_per_hire": if *h > 0 { Some(cost / h) } else { None },
        })
    }).collect();
    by_source.sort_by(|a, b| b["applicants"].as_i64().cmp(&a["applicants"].as_i64()));

    // Where people were turned down.
    let drop: Vec<(Option<String>, i64)> = sqlx::query_as(
        "SELECT e.from_stage, count(*) FROM stage_events e JOIN applications a ON a.id=e.application_id
         WHERE e.org_id=$1 AND e.to_stage=$2 AND e.at > now() - make_interval(days => $3::int) AND ($4::uuid IS NULL OR a.job_id=$4)
         GROUP BY e.from_stage ORDER BY 2 DESC")
        .bind(me.org_id).bind(&rejected).bind(days as i32).bind(q.job_id).fetch_all(&st.pool).await?;

    // Interviewer load.
    let load: Vec<(Uuid, String, i64, i64, i64)> = sqlx::query_as(
        "SELECT u.id, u.name, count(DISTINCT i.id),
                count(DISTINCT s.id),
                count(DISTINCT i.id) FILTER (WHERE s.id IS NULL AND i.starts_at < now())
         FROM interview_participants p JOIN interviews i ON i.id=p.interview_id JOIN users u ON u.id=p.user_id
         JOIN applications a ON a.id=i.application_id
         LEFT JOIN scorecards s ON s.interview_id=i.id AND s.user_id=u.id
         WHERE p.org_id=$1 AND p.role IN ('host','interviewer') AND i.status <> 'cancelled'
           AND i.starts_at > now() - make_interval(days => $2::int) AND ($3::uuid IS NULL OR a.job_id=$3)
         GROUP BY u.id, u.name ORDER BY 3 DESC LIMIT 50")
        .bind(me.org_id).bind(days as i32).bind(q.job_id).fetch_all(&st.pool).await?;

    // Offers.
    let offers: Vec<(String, i64)> = sqlx::query_as(
        "SELECT o.status, count(*) FROM offers o JOIN applications a ON a.id=o.application_id
         WHERE o.org_id=$1 AND o.created_at > now() - make_interval(days => $2::int) AND ($3::uuid IS NULL OR a.job_id=$3) GROUP BY o.status")
        .bind(me.org_id).bind(days as i32).bind(q.job_id).fetch_all(&st.pool).await?;
    let offers: HashMap<String, i64> = offers.into_iter().collect();
    let made: i64 = ["sent", "accepted", "signed", "declined"].iter().map(|s| offers.get(*s).copied().unwrap_or(0)).sum();
    let yes: i64 = ["accepted", "signed"].iter().map(|s| offers.get(*s).copied().unwrap_or(0)).sum();

    Ok(Json(json!({
        "days": days,
        "applicants": apps.len(),
        "hires": hires.len(),
        "time_to_hire_days": { "median": med, "average": avg },
        "funnel": funnel,
        "by_source": by_source,
        "costs": { "total": total_cost, "per_hire": if !hires.is_empty() { Some(total_cost / hires.len() as i64) } else { None } },
        "turned_down_at": drop.iter().map(|d| json!({ "stage": d.0, "count": d.1 })).collect::<Vec<_>>(),
        "interviewers": load.iter().map(|l| json!({ "user_id": l.0, "name": l.1, "interviews": l.2, "scorecards": l.3, "scorecards_missing": l.4 })).collect::<Vec<_>>(),
        "offers": { "made": made, "accepted": yes, "acceptance_rate": if made > 0 { Some(round1(yes as f64 * 100.0 / made as f64)) } else { None } },
    })))
}

// ---------- What hiring cost ----------

pub async fn list_costs(State(st): State<AppState>, me: CurrentUser) -> ApiResult<Json<Value>> {
    me.require(Role::Recruiter)?;
    let rows: Vec<(Uuid, String, Option<Uuid>, i64, String, String, chrono::NaiveDate)> = sqlx::query_as(
        "SELECT id, source, job_id, amount, currency, note, spent_on FROM hiring_costs WHERE org_id=$1 ORDER BY spent_on DESC LIMIT 500")
        .bind(me.org_id).fetch_all(&st.pool).await?;
    Ok(Json(json!({ "costs": rows.iter().map(|r| json!({ "id": r.0, "source": r.1, "job_id": r.2, "amount": r.3, "currency": r.4, "note": r.5, "spent_on": r.6 })).collect::<Vec<_>>() })))
}

#[derive(Deserialize)]
pub struct CostIn {
    pub source: String,
    pub job_id: Option<Uuid>,
    /// In paise (or cents).
    pub amount: i64,
    pub currency: Option<String>,
    pub note: Option<String>,
    pub spent_on: chrono::NaiveDate,
}

pub async fn add_cost(State(st): State<AppState>, me: CurrentUser, Json(b): Json<CostIn>) -> ApiResult<Json<Value>> {
    me.require(Role::Recruiter)?;
    let source: String = b.source.trim().chars().take(60).collect();
    if source.is_empty() { return Err(ApiError::bad_request("Say what the money was for, such as naukri or agency.")); }
    if !(0..=1_000_000_000_000).contains(&b.amount) { return Err(ApiError::bad_request("That amount doesn't look right.")); }
    let cur = b.currency.unwrap_or_else(|| "INR".into()).to_uppercase();
    if cur.len() != 3 || !cur.chars().all(|c| c.is_ascii_uppercase()) { return Err(ApiError::bad_request("Currency is a three-letter code, such as INR.")); }
    if let Some(j) = b.job_id { crate::intake::load_job(&st, me.org_id, j).await?; }
    let id = Uuid::new_v4();
    sqlx::query("INSERT INTO hiring_costs (id, org_id, source, job_id, amount, currency, note, spent_on, created_by) VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9)")
        .bind(id).bind(me.org_id).bind(&source).bind(b.job_id).bind(b.amount).bind(&cur)
        .bind(b.note.unwrap_or_default().chars().take(300).collect::<String>()).bind(b.spent_on).bind(me.id).execute(&st.pool).await?;
    audit::log(&st.pool, me.org_id, Some(me.id), "hiring_cost.added", "hiring_cost", Some(id.to_string()), json!({ "source": source, "amount": b.amount })).await?;
    Ok(Json(json!({ "id": id })))
}

pub async fn delete_cost(State(st): State<AppState>, me: CurrentUser, Path(id): Path<Uuid>) -> ApiResult<Json<Value>> {
    me.require(Role::Recruiter)?;
    let r = sqlx::query("DELETE FROM hiring_costs WHERE id=$1 AND org_id=$2").bind(id).bind(me.org_id).execute(&st.pool).await?;
    if r.rows_affected() == 0 { return Err(ApiError::not_found("Cost")); }
    Ok(Json(json!({ "ok": true })))
}

#[cfg(test)]
mod tests {
    #[test]
    fn median_of_odd_and_even() {
        assert_eq!(super::median(&mut [5.0, 1.0, 3.0]), Some(3.0));
        assert_eq!(super::median(&mut [4.0, 1.0, 3.0, 2.0]), Some(2.5));
        assert_eq!(super::median(&mut []), None);
    }
}
