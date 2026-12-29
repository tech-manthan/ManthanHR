//! Approvals: a short chain of people who say yes in turn before a job
//! opens (flag `approvals.jobs`) or an offer goes out (`approvals.offers`).
//! Nobody approves their own request.

use crate::auth::{CurrentUser, Role};
use crate::error::{ApiError, ApiResult};
use crate::state::AppState;
use crate::audit;
use axum::extract::{Path, Query, State};
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

/// Whether the latest approval for this subject is a yes.
pub async fn approved(st: &AppState, org: Uuid, kind: &str, subject: Uuid) -> ApiResult<bool> {
    let r: Option<(String,)> = sqlx::query_as("SELECT status FROM approvals WHERE org_id=$1 AND kind=$2 AND subject_id=$3 ORDER BY created_at DESC LIMIT 1")
        .bind(org).bind(kind).bind(subject).fetch_optional(&st.pool).await?;
    Ok(r.map(|r| r.0 == "approved").unwrap_or(false))
}

#[derive(Deserialize)]
pub struct Ask {
    pub kind: String,
    pub subject_id: Uuid,
    pub approver_ids: Vec<Uuid>,
    pub note: Option<String>,
}

pub async fn request(State(st): State<AppState>, me: CurrentUser, Json(b): Json<Ask>) -> ApiResult<Json<Value>> {
    me.require(Role::Recruiter)?;
    let kind = b.kind.as_str();
    match kind {
        "job" => { crate::intake::load_job(&st, me.org_id, b.subject_id).await?; }
        "offer" => {
            me.require_flag("offers.letters")?;
            let s: Option<(String,)> = sqlx::query_as("SELECT status FROM offers WHERE id=$1 AND org_id=$2").bind(b.subject_id).bind(me.org_id).fetch_optional(&st.pool).await?;
            match s.map(|s| s.0) {
                None => return Err(ApiError::not_found("Offer")),
                Some(s) if s != "draft" && s != "pending_approval" => return Err(ApiError::bad_request("Only a draft offer can go for approval.")),
                _ => {}
            }
        }
        _ => return Err(ApiError::bad_request("Approvals are for jobs or offers.")),
    }
    let mut ids = b.approver_ids.clone();
    ids.dedup();
    if ids.is_empty() || ids.len() > 5 { return Err(ApiError::bad_request("Pick one to five approvers, in the order they approve.")); }
    if ids.iter().collect::<std::collections::HashSet<_>>().len() != ids.len() { return Err(ApiError::bad_request("Each approver appears once.")); }
    if ids.contains(&me.id) { return Err(ApiError::bad_request("You can't approve your own request. Pick someone else.")); }
    for id in &ids {
        let ok: Option<(bool,)> = sqlx::query_as("SELECT active FROM users WHERE id=$1 AND org_id=$2 AND role <> 'viewer'").bind(id).bind(me.org_id).fetch_optional(&st.pool).await?;
        if ok.map(|o| o.0) != Some(true) { return Err(ApiError::bad_request("Each approver must be an active member of your team (not a viewer).")); }
    }
    let mut tx = st.pool.begin().await?;
    sqlx::query("UPDATE approvals SET status='cancelled', decided_at=now() WHERE org_id=$1 AND kind=$2 AND subject_id=$3 AND status='pending'")
        .bind(me.org_id).bind(kind).bind(b.subject_id).execute(&mut *tx).await?;
    let aid = Uuid::new_v4();
    sqlx::query("INSERT INTO approvals (id, org_id, kind, subject_id, requested_by, note) VALUES ($1,$2,$3,$4,$5,$6)")
        .bind(aid).bind(me.org_id).bind(kind).bind(b.subject_id).bind(me.id)
        .bind(b.note.unwrap_or_default().chars().take(1000).collect::<String>()).execute(&mut *tx).await?;
    for (i, id) in ids.iter().enumerate() {
        sqlx::query("INSERT INTO approval_steps (id, org_id, approval_id, position, approver_id, status) VALUES ($1,$2,$3,$4,$5,$6)")
            .bind(Uuid::new_v4()).bind(me.org_id).bind(aid).bind(i as i32).bind(id).bind(if i == 0 { "pending" } else { "waiting" })
            .execute(&mut *tx).await?;
    }
    if kind == "offer" {
        sqlx::query("UPDATE offers SET status='pending_approval', updated_at=now() WHERE id=$1 AND org_id=$2").bind(b.subject_id).bind(me.org_id).execute(&mut *tx).await?;
    }
    audit::log(&mut *tx, me.org_id, Some(me.id), "approval.requested", kind, Some(b.subject_id.to_string()), json!({ "approvers": ids })).await?;
    tx.commit().await?;
    Ok(Json(json!({ "id": aid })))
}

#[derive(Deserialize)]
pub struct Which {
    pub kind: Option<String>,
    pub subject_id: Option<Uuid>,
}

/// The chain for one job or offer, or (with no filter) what waits on me.
pub async fn list(State(st): State<AppState>, me: CurrentUser, Query(q): Query<Which>) -> ApiResult<Json<Value>> {
    me.require(Role::Interviewer)?;
    if let (Some(kind), Some(subject)) = (&q.kind, q.subject_id) {
        let rows: Vec<(Uuid, String, Option<String>, String, chrono::DateTime<chrono::Utc>)> = sqlx::query_as(
            "SELECT a.id, a.status, u.name, a.note, a.created_at FROM approvals a LEFT JOIN users u ON u.id=a.requested_by
             WHERE a.org_id=$1 AND a.kind=$2 AND a.subject_id=$3 ORDER BY a.created_at DESC LIMIT 10")
            .bind(me.org_id).bind(kind).bind(subject).fetch_all(&st.pool).await?;
        let mut out = vec![];
        for r in rows {
            let steps: Vec<(i32, String, String, String, Option<chrono::DateTime<chrono::Utc>>)> = sqlx::query_as(
                "SELECT s.position, u.name, s.status, s.comment, s.decided_at FROM approval_steps s JOIN users u ON u.id=s.approver_id
                 WHERE s.approval_id=$1 AND s.org_id=$2 ORDER BY s.position")
                .bind(r.0).bind(me.org_id).fetch_all(&st.pool).await?;
            out.push(json!({ "id": r.0, "status": r.1, "requested_by": r.2, "note": r.3, "created_at": r.4,
                "steps": steps.iter().map(|s| json!({ "position": s.0, "approver": s.1, "status": s.2, "comment": s.3, "decided_at": s.4 })).collect::<Vec<_>>() }));
        }
        return Ok(Json(json!({ "approvals": out })));
    }
    let rows: Vec<(Uuid, String, Uuid, Option<String>, String, chrono::DateTime<chrono::Utc>)> = sqlx::query_as(
        "SELECT a.id, a.kind, a.subject_id, u.name, a.note, a.created_at FROM approval_steps s JOIN approvals a ON a.id=s.approval_id
         LEFT JOIN users u ON u.id=a.requested_by
         WHERE s.org_id=$1 AND s.approver_id=$2 AND s.status='pending' AND a.status='pending' ORDER BY a.created_at")
        .bind(me.org_id).bind(me.id).fetch_all(&st.pool).await?;
    let mut out = vec![];
    for r in rows {
        let title: Option<(String,)> = if r.1 == "job" {
            sqlx::query_as("SELECT title FROM jobs WHERE id=$1 AND org_id=$2").bind(r.2).bind(me.org_id).fetch_optional(&st.pool).await?
        } else {
            sqlx::query_as("SELECT c.name || ' · ' || j.title FROM offers o JOIN applications a ON a.id=o.application_id JOIN candidates c ON c.id=a.candidate_id JOIN jobs j ON j.id=a.job_id WHERE o.id=$1 AND o.org_id=$2")
                .bind(r.2).bind(me.org_id).fetch_optional(&st.pool).await?
        };
        out.push(json!({ "id": r.0, "kind": r.1, "subject_id": r.2, "title": title.map(|t| t.0), "requested_by": r.3, "note": r.4, "created_at": r.5 }));
    }
    Ok(Json(json!({ "waiting_on_me": out })))
}

#[derive(Deserialize)]
pub struct Decide {
    pub approve: bool,
    pub comment: Option<String>,
}

pub async fn decide(State(st): State<AppState>, me: CurrentUser, Path(id): Path<Uuid>, Json(b): Json<Decide>) -> ApiResult<Json<Value>> {
    me.require(Role::Interviewer)?;
    let mut tx = st.pool.begin().await?;
    let a: Option<(String, Uuid, String, Option<Uuid>)> = sqlx::query_as("SELECT kind, subject_id, status, requested_by FROM approvals WHERE id=$1 AND org_id=$2 FOR UPDATE")
        .bind(id).bind(me.org_id).fetch_optional(&mut *tx).await?;
    let (kind, subject, status, requested_by) = a.ok_or_else(|| ApiError::not_found("Approval"))?;
    if status != "pending" { return Err(ApiError::conflict("This approval is already decided.")); }
    if requested_by == Some(me.id) { return Err(ApiError::forbidden("You can't approve your own request.")); }
    let step: Option<(Uuid, i32)> = sqlx::query_as("SELECT id, position FROM approval_steps WHERE approval_id=$1 AND approver_id=$2 AND status='pending' AND org_id=$3")
        .bind(id).bind(me.id).bind(me.org_id).fetch_optional(&mut *tx).await?;
    let (sid, pos) = step.ok_or_else(|| ApiError::forbidden("This isn't waiting on you."))?;
    let comment: String = b.comment.unwrap_or_default().chars().take(1000).collect();
    sqlx::query("UPDATE approval_steps SET status=$2, comment=$3, decided_at=now() WHERE id=$1")
        .bind(sid).bind(if b.approve { "approved" } else { "rejected" }).bind(&comment).execute(&mut *tx).await?;
    let outcome = if b.approve {
        let next = sqlx::query("UPDATE approval_steps SET status='pending' WHERE approval_id=$1 AND position=$2 AND status='waiting'")
            .bind(id).bind(pos + 1).execute(&mut *tx).await?;
        if next.rows_affected() == 0 { "approved" } else { "pending" }
    } else {
        sqlx::query("UPDATE approval_steps SET status='skipped' WHERE approval_id=$1 AND status='waiting'").bind(id).execute(&mut *tx).await?;
        "rejected"
    };
    if outcome != "pending" {
        sqlx::query("UPDATE approvals SET status=$2, decided_at=now() WHERE id=$1").bind(id).bind(outcome).execute(&mut *tx).await?;
        if kind == "offer" {
            sqlx::query("UPDATE offers SET status=$3, updated_at=now() WHERE id=$1 AND org_id=$2 AND status='pending_approval'")
                .bind(subject).bind(me.org_id).bind(if outcome == "approved" { "approved" } else { "draft" }).execute(&mut *tx).await?;
        }
    }
    audit::log(&mut *tx, me.org_id, Some(me.id), if b.approve { "approval.approved" } else { "approval.rejected" }, &kind, Some(subject.to_string()),
        json!({ "approval_id": id, "comment": comment, "outcome": outcome })).await?;
    tx.commit().await?;
    Ok(Json(json!({ "status": outcome })))
}
