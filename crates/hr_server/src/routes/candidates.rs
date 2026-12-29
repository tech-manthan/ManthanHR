use crate::audit;
use crate::auth::{CurrentUser, Role};
use crate::error::{ApiError, ApiResult};
use crate::rows::{CandidateRow, CANDIDATE_COLS};
use crate::state::AppState;
use axum::extract::{Path, Query, State};
use axum::http::header;
use axum::response::Response;
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::HashMap;
use uuid::Uuid;

#[derive(Deserialize)]
pub struct ListQuery {
    pub q: Option<String>,
    pub limit: Option<i64>,
    pub offset: Option<i64>,
}

pub async fn list(State(st): State<AppState>, me: CurrentUser, Query(q): Query<ListQuery>) -> ApiResult<Json<Value>> {
    let search = q.q.as_ref().filter(|s| !s.trim().is_empty()).map(|s| format!("%{}%", s.trim().to_lowercase()));
    let limit = q.limit.unwrap_or(50).clamp(1, 500);
    let offset = q.offset.unwrap_or(0).max(0);
    let rows: Vec<CandidateRow> = sqlx::query_as(&format!(
        "SELECT {CANDIDATE_COLS} FROM candidates WHERE org_id=$1
           AND ($2::text IS NULL OR lower(name) LIKE $2 OR lower(coalesce(email,'')) LIKE $2 OR array_to_string(skills,' ') LIKE $2 OR lower(coalesce(location,'')) LIKE $2)
         ORDER BY updated_at DESC LIMIT $3 OFFSET $4"
    ))
    .bind(me.org_id).bind(&search).bind(limit).bind(offset)
    .fetch_all(&st.pool).await?;
    let (total,): (i64,) = sqlx::query_as(
        "SELECT count(*) FROM candidates WHERE org_id=$1 AND ($2::text IS NULL OR lower(name) LIKE $2 OR lower(coalesce(email,'')) LIKE $2 OR array_to_string(skills,' ') LIKE $2 OR lower(coalesce(location,'')) LIKE $2)",
    ).bind(me.org_id).bind(&search).fetch_one(&st.pool).await?;
    // The list leaves out the long resume text.
    let items: Vec<Value> = rows.into_iter().map(|c| {
        let mut v = json!(c);
        v.as_object_mut().unwrap().remove("resume_text");
        v
    }).collect();
    Ok(Json(json!({ "total": total, "items": items })))
}

pub async fn get(State(st): State<AppState>, me: CurrentUser, Path(id): Path<Uuid>) -> ApiResult<Json<Value>> {
    let c: CandidateRow = sqlx::query_as(&format!("SELECT {CANDIDATE_COLS} FROM candidates WHERE id=$1 AND org_id=$2")).bind(id).bind(me.org_id).fetch_one(&st.pool).await?;
    let files: Vec<(Uuid, String, String, i64, chrono::DateTime<chrono::Utc>)> = sqlx::query_as(
        "SELECT id, filename, content_type, size_bytes, created_at FROM candidate_files WHERE candidate_id=$1 AND org_id=$2 ORDER BY created_at DESC",
    ).bind(id).bind(me.org_id).fetch_all(&st.pool).await?;
    let sources: Vec<(String, String, chrono::DateTime<chrono::Utc>)> = sqlx::query_as(
        "SELECT source, source_ref, created_at FROM candidate_sources WHERE candidate_id=$1 AND org_id=$2 ORDER BY created_at",
    ).bind(id).bind(me.org_id).fetch_all(&st.pool).await?;
    let apps: Vec<(Uuid, Uuid, String, String, f64, Value, Value)> = sqlx::query_as(
        "SELECT a.id, j.id, j.title, a.stage, a.score, a.score_detail, a.answers FROM applications a JOIN jobs j ON j.id=a.job_id
         WHERE a.candidate_id=$1 AND a.org_id=$2 ORDER BY a.created_at DESC",
    ).bind(id).bind(me.org_id).fetch_all(&st.pool).await?;
    Ok(Json(json!({
        "candidate": c,
        "files": files.into_iter().map(|(fid, name, ct, size, at)| json!({ "id": fid, "filename": name, "content_type": ct, "size_bytes": size, "created_at": at })).collect::<Vec<_>>(),
        "sources": sources.into_iter().map(|(s, r, at)| json!({ "source": s, "ref": r, "at": at })).collect::<Vec<_>>(),
        "applications": apps.into_iter().map(|(aid, jid, title, stage, score, detail, answers)| json!({ "id": aid, "job_id": jid, "job_title": title, "stage": stage, "score": score, "score_detail": detail, "answers": answers })).collect::<Vec<_>>(),
    })))
}

#[derive(Deserialize)]
pub struct CandidatePatch {
    pub notes: Option<String>,
    pub name: Option<String>,
    pub email: Option<String>,
    pub phone: Option<String>,
    pub location: Option<String>,
}

pub async fn patch(State(st): State<AppState>, me: CurrentUser, Path(id): Path<Uuid>, Json(p): Json<CandidatePatch>) -> ApiResult<Json<CandidateRow>> {
    me.require(Role::Recruiter)?;
    let cur: CandidateRow = sqlx::query_as(&format!("SELECT {CANDIDATE_COLS} FROM candidates WHERE id=$1 AND org_id=$2")).bind(id).bind(me.org_id).fetch_one(&st.pool).await?;
    let email = p.email.or(cur.email.clone()).filter(|e| !e.trim().is_empty());
    let phone = p.phone.or(cur.phone.clone()).filter(|e| !e.trim().is_empty());
    let (en, pn) = hr_core::dedupe::match_keys(email.as_deref(), phone.as_deref());
    let c: CandidateRow = sqlx::query_as(&format!(
        "UPDATE candidates SET notes=$3, name=$4, email=$5, email_norm=$6, phone=$7, phone_norm=$8, location=$9, updated_at=now()
         WHERE id=$1 AND org_id=$2 RETURNING {CANDIDATE_COLS}"
    ))
    .bind(id).bind(me.org_id).bind(p.notes.unwrap_or(cur.notes.clone())).bind(p.name.unwrap_or(cur.name.clone()))
    .bind(&email).bind(en).bind(&phone).bind(pn).bind(p.location.or(cur.location.clone()))
    .fetch_one(&st.pool).await?;
    audit::log(&st.pool, me.org_id, Some(me.id), "candidate.updated", "candidate", Some(id.to_string()), json!({})).await?;
    Ok(Json(c))
}

/// Erase a person and every file and application of theirs (a DPDP
/// deletion request). The audit log keeps only that it happened.
pub async fn erase(State(st): State<AppState>, me: CurrentUser, Path(id): Path<Uuid>) -> ApiResult<Json<Value>> {
    me.require(Role::Admin)?;
    let keys: Vec<(String,)> = sqlx::query_as("SELECT storage_key FROM candidate_files WHERE candidate_id=$1 AND org_id=$2").bind(id).bind(me.org_id).fetch_all(&st.pool).await?;
    // Their interview recordings go too.
    let recs = crate::routes::recordings::ids_for_candidate(&st, me.org_id, id).await?;
    let mut tx = st.pool.begin().await?;
    let r = sqlx::query("DELETE FROM candidates WHERE id=$1 AND org_id=$2").bind(id).bind(me.org_id).execute(&mut *tx).await?;
    if r.rows_affected() == 0 {
        return Err(ApiError::not_found("Candidate"));
    }
    sqlx::query("UPDATE intake_log SET candidate_id=NULL, item='(erased)' WHERE candidate_id=$1 AND org_id=$2").bind(id).bind(me.org_id).execute(&mut *tx).await?;
    audit::log(&mut *tx, me.org_id, Some(me.id), "candidate.erased", "candidate", Some(id.to_string()), json!({ "files": keys.len(), "recordings": recs.len() })).await?;
    tx.commit().await?;
    crate::routes::recordings::delete_files(&st, me.org_id, &recs).await;
    for (k,) in keys {
        st.storage.delete(me.org_id, &k).await?;
    }
    Ok(Json(json!({ "erased": true })))
}

/// The type a stored file is sent back with. The type came from whoever
/// uploaded it (an applicant, say), so anything that isn't a plain resume
/// format goes out as a download a browser won't open as a page.
pub fn safe_content_type(ct: &str) -> &'static str {
    match ct.split(';').next().unwrap_or("").trim().to_ascii_lowercase().as_str() {
        "application/pdf" => "application/pdf",
        "application/vnd.openxmlformats-officedocument.wordprocessingml.document" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "application/msword" => "application/msword",
        "application/rtf" | "text/rtf" => "application/rtf",
        "text/plain" => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}

pub async fn download_file(State(st): State<AppState>, me: CurrentUser, Path((id, fid)): Path<(Uuid, Uuid)>) -> ApiResult<Response> {
    let (name, ct, key): (String, String, String) = sqlx::query_as(
        "SELECT filename, content_type, storage_key FROM candidate_files WHERE id=$1 AND candidate_id=$2 AND org_id=$3",
    ).bind(fid).bind(id).bind(me.org_id).fetch_one(&st.pool).await?;
    // Sent on piece by piece, never held whole in memory.
    let body = st.storage.stream(me.org_id, &key).await?;
    let safe: String = name.chars().filter(|c| c.is_ascii_alphanumeric() || "._- ".contains(*c)).collect();
    Ok(Response::builder()
        .header(header::CONTENT_TYPE, safe_content_type(&ct))
        .header(header::CONTENT_DISPOSITION, format!("attachment; filename=\"{safe}\""))
        .body(body)
        .unwrap())
}

/// Find records that are the same person and merge them, keeping the oldest.
pub async fn merge_duplicates(State(st): State<AppState>, me: CurrentUser) -> ApiResult<Json<Value>> {
    me.require(Role::Recruiter)?;
    let all: Vec<CandidateRow> = sqlx::query_as(&format!("SELECT {CANDIDATE_COLS} FROM candidates WHERE org_id=$1 ORDER BY created_at")).bind(me.org_id).fetch_all(&st.pool).await?;
    let mut keep_by_key: HashMap<String, usize> = HashMap::new();
    let mut kept: Vec<hr_core::Candidate> = vec![];
    let mut kept_ids: Vec<Uuid> = vec![];
    let mut merges: Vec<(Uuid, Uuid)> = vec![]; // (from, into)
    for c in &all {
        let (e, p) = hr_core::dedupe::match_keys(c.email.as_deref(), c.phone.as_deref());
        let keys: Vec<String> = [e.map(|e| format!("e:{e}")), p.map(|p| format!("p:{p}"))].into_iter().flatten().collect();
        match keys.iter().find_map(|k| keep_by_key.get(k).copied()) {
            Some(idx) => {
                let core = c.to_core();
                let input = hr_core::CandidateInput {
                    name: core.name, email: core.email, phone: core.phone, location: core.location, years_experience: core.years_experience,
                    skills: core.skills, resume_text: core.resume_text, profile_url: core.profile_url, links: core.links,
                    open_to_work: core.open_to_work, consent: core.consent, ..Default::default()
                };
                hr_core::dedupe::merge_into(&mut kept[idx], &input);
                merges.push((c.id, kept_ids[idx]));
                for k in keys { keep_by_key.entry(k).or_insert(idx); }
            }
            None => {
                let idx = kept.len();
                kept.push(c.to_core());
                kept_ids.push(c.id);
                for k in keys { keep_by_key.entry(k).or_insert(idx); }
            }
        }
    }
    if merges.is_empty() {
        return Ok(Json(json!({ "merged": 0 })));
    }
    let mut tx = st.pool.begin().await?;
    for (from, into) in &merges {
        // Both records applied to the same job: keep the older record's application.
        sqlx::query("DELETE FROM applications a USING applications b WHERE a.candidate_id=$1 AND b.candidate_id=$2 AND a.job_id=b.job_id")
            .bind(from).bind(into).execute(&mut *tx).await?;
        for table in ["applications", "candidate_sources", "candidate_files"] {
            sqlx::query(&format!("UPDATE {table} SET candidate_id=$2 WHERE candidate_id=$1 AND org_id=$3")).bind(from).bind(into).bind(me.org_id).execute(&mut *tx).await?;
        }
        sqlx::query("DELETE FROM candidates WHERE id=$1 AND org_id=$2").bind(from).bind(me.org_id).execute(&mut *tx).await?;
        audit::log(&mut *tx, me.org_id, Some(me.id), "candidate.merged", "candidate", Some(into.to_string()), json!({ "merged_from": from })).await?;
    }
    let touched: std::collections::HashSet<Uuid> = merges.iter().map(|m| m.1).collect();
    for (i, id) in kept_ids.iter().enumerate() {
        if !touched.contains(id) { continue; }
        let c = &kept[i];
        let (en, pn) = hr_core::dedupe::match_keys(c.email.as_deref(), c.phone.as_deref());
        sqlx::query("UPDATE candidates SET name=$2, email=$3, email_norm=$4, phone=$5, phone_norm=$6, location=$7, years_experience=$8, skills=$9,
                     resume_text=$10, profile_url=$11, links=$12, open_to_work=$13, consent=$14, updated_at=now() WHERE id=$1")
            .bind(id).bind(&c.name).bind(&c.email).bind(en).bind(&c.phone).bind(pn).bind(&c.location).bind(c.years_experience)
            .bind(&c.skills).bind(&c.resume_text).bind(&c.profile_url).bind(&c.links).bind(c.open_to_work).bind(c.consent)
            .execute(&mut *tx).await?;
    }
    tx.commit().await?;
    Ok(Json(json!({ "merged": merges.len() })))
}

#[cfg(test)]
mod tests {
    #[test]
    fn uploaded_types_cant_become_web_pages() {
        use super::safe_content_type as t;
        assert_eq!(t("application/pdf"), "application/pdf");
        assert_eq!(t("text/html"), "application/octet-stream");
        assert_eq!(t("image/svg+xml"), "application/octet-stream");
        assert_eq!(t("TEXT/PLAIN; charset=latin1"), "text/plain; charset=utf-8");
    }
}
