use crate::audit;
use crate::auth::{CurrentUser, Role};
use crate::error::{ApiError, ApiResult};
use crate::state::AppState;
use crate::worker;
use axum::extract::{Path, State};
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

#[derive(Deserialize)]
pub struct Move {
    pub stage: String,
}

pub async fn set_stage(State(st): State<AppState>, me: CurrentUser, Path(id): Path<Uuid>, Json(b): Json<Move>) -> ApiResult<Json<Value>> {
    me.require(Role::Recruiter)?;
    let stages = me.flags.list("pipeline.stages");
    if !stages.iter().any(|s| s == &b.stage) {
        return Err(ApiError::bad_request(format!("Stage must be one of: {}", stages.join(", "))));
    }
    let mut tx = st.pool.begin().await?;
    let (from, job_id, cand_id): (String, Uuid, Uuid) = sqlx::query_as("SELECT stage, job_id, candidate_id FROM applications WHERE id=$1 AND org_id=$2 FOR UPDATE")
        .bind(id).bind(me.org_id).fetch_one(&mut *tx).await?;
    if from == b.stage {
        return Ok(Json(json!({ "id": id, "stage": from, "changed": false })));
    }
    sqlx::query("UPDATE applications SET stage=$3, updated_at=now() WHERE id=$1 AND org_id=$2").bind(id).bind(me.org_id).bind(&b.stage).execute(&mut *tx).await?;
    sqlx::query("INSERT INTO stage_events (id, org_id, application_id, from_stage, to_stage, by_user) VALUES ($1,$2,$3,$4,$5,$6)")
        .bind(Uuid::new_v4()).bind(me.org_id).bind(id).bind(&from).bind(&b.stage).bind(me.id).execute(&mut *tx).await?;
    audit::log(&mut *tx, me.org_id, Some(me.id), "application.stage_changed", "application", Some(id.to_string()), json!({ "from": from, "to": b.stage })).await?;
    tx.commit().await?;
    crate::routes::referrals::on_stage(&st, &me, cand_id, job_id, &b.stage).await?;
    crate::routes::hris::on_stage(&st, &me, id, &b.stage).await?;
    if me.flags.on("integrations.webhook") {
        worker::enqueue_webhook(&st, me.org_id, &me.flags.str("integrations.webhook_url"), "application.stage_changed",
            json!({ "application_id": id, "job_id": job_id, "candidate_id": cand_id, "from": from, "to": b.stage })).await?;
    }
    Ok(Json(json!({ "id": id, "stage": b.stage, "changed": true })))
}

pub async fn history(State(st): State<AppState>, me: CurrentUser, Path(id): Path<Uuid>) -> ApiResult<Json<Vec<Value>>> {
    // Same answer for "not yours" and "doesn't exist".
    sqlx::query_scalar::<_, Uuid>("SELECT id FROM applications WHERE id=$1 AND org_id=$2")
        .bind(id).bind(me.org_id).fetch_optional(&st.pool).await?
        .ok_or_else(|| crate::error::ApiError::not_found("Application"))?;
    let rows: Vec<(Option<String>, String, Option<String>, chrono::DateTime<chrono::Utc>)> = sqlx::query_as(
        "SELECT e.from_stage, e.to_stage, u.name, e.at FROM stage_events e LEFT JOIN users u ON u.id=e.by_user
         WHERE e.application_id=$1 AND e.org_id=$2 ORDER BY e.at",
    ).bind(id).bind(me.org_id).fetch_all(&st.pool).await?;
    Ok(Json(rows.into_iter().map(|(f, t, by, at)| json!({ "from": f, "to": t, "by": by, "at": at })).collect()))
}

#[derive(Deserialize)]
pub struct AddToJob {
    pub candidate_id: Uuid,
}

/// Put an existing candidate (say, from the talent pool) on another job.
pub async fn add_to_job(State(st): State<AppState>, me: CurrentUser, Path(job_id): Path<Uuid>, Json(b): Json<AddToJob>) -> ApiResult<Json<Value>> {
    me.require(Role::Recruiter)?;
    let job = crate::intake::load_job(&st, me.org_id, job_id).await?;
    let c: crate::rows::CandidateRow = sqlx::query_as(&format!("SELECT {} FROM candidates WHERE id=$1 AND org_id=$2", crate::rows::CANDIDATE_COLS))
        .bind(b.candidate_id).bind(me.org_id).fetch_one(&st.pool).await?;
    let s = hr_core::scoring::score(&job.to_core(), &c.to_core());
    let (id,): (Uuid,) = sqlx::query_as(
        "INSERT INTO applications (id, org_id, job_id, candidate_id, score, score_detail) VALUES ($1,$2,$3,$4,$5,$6)
         ON CONFLICT (job_id, candidate_id) DO UPDATE SET score=EXCLUDED.score, score_detail=EXCLUDED.score_detail RETURNING id",
    ).bind(Uuid::new_v4()).bind(me.org_id).bind(job_id).bind(c.id).bind(s.score).bind(json!(s)).fetch_one(&st.pool).await?;
    audit::log(&st.pool, me.org_id, Some(me.id), "application.created", "application", Some(id.to_string()), json!({ "job_id": job_id, "candidate_id": c.id })).await?;
    Ok(Json(json!({ "id": id, "score": s.score })))
}
