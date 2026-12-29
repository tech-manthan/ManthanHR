//! Smarter matching.
//!
//! - **Meaning match.** When a company turns on `matching.embeddings` and
//!   adds an embeddings model (free local Ollama, or a paid service), each
//!   job and resume gets an embedding, and how close they are in meaning is
//!   blended into the score (`matching.semantic_weight`, 30% by default). The
//!   resume text is blind-redacted first, so names, contact details and
//!   personal words never reach the model or sway the match.
//! - **Talent search.** `GET /talent/search?q=...` takes plain words, such as
//!   "backend people in Pune with Kafka, 3+ years", and ranks everyone in the
//!   talent pool, past applicants included, with the reasons.

use crate::auth::CurrentUser;
use crate::embed;
use crate::error::{ApiError, ApiResult};
use crate::rows::{CandidateRow, JobRow, CANDIDATE_COLS, JOB_COLS};
use crate::state::AppState;
use crate::{crypto, flags, worker};
use axum::extract::{Query, State};
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::HashMap;
use uuid::Uuid;

pub struct Model {
    pub kind: String,
    pub base: String,
    pub key: Option<String>,
    pub model: String,
}

/// The company's embeddings model, if matching by meaning is on and set up.
pub async fn model_for(st: &AppState, org: Uuid, f: &flags::Resolved) -> anyhow::Result<Option<Model>> {
    if !f.on("matching.embeddings") { return Ok(None); }
    let wanted: Option<Uuid> = f.str("matching.embeddings_provider").parse().ok();
    let row: Option<(String, String, Option<String>, Vec<String>)> = sqlx::query_as(
        "SELECT kind, base_url, api_key, models FROM model_providers
         WHERE org_id=$1 AND enabled AND purpose='embed' AND ($2::uuid IS NULL OR id=$2) ORDER BY created_at LIMIT 1",
    ).bind(org).bind(wanted).fetch_optional(&st.pool).await?;
    let Some((kind, base, key, models)) = row else { return Ok(None) };
    if f.on("ai.local_models_only") && kind != "ollama" {
        anyhow::bail!("this company allows only local models, so a {kind} embeddings provider can't be used");
    }
    let model = Some(f.str("matching.embeddings_model")).filter(|m| !m.is_empty()).or_else(|| models.first().cloned())
        .ok_or_else(|| anyhow::anyhow!("the embeddings provider has no model listed"))?;
    let key = match key { Some(k) => Some(crypto::decrypt(&st.secret_key, &k)?), None => None };
    let base = if base.is_empty() { crate::llm::default_base(&kind).to_string() } else { base };
    Ok(Some(Model { kind, base, key, model }))
}

fn candidate_text(c: &CandidateRow) -> String {
    let text = hr_core::scoring::redact_for_blind(&c.resume_text, &c.name);
    format!("Skills: {}\n{}", c.skills.join(", "), text)
}

fn job_text(j: &JobRow) -> String {
    format!("{}\nSkills: {}\n{}", j.title, j.required_skills.iter().chain(&j.nice_skills).cloned().collect::<Vec<_>>().join(", "), j.description)
}

/// Embeddings for these owners, made only where missing or out of date.
pub async fn vectors(st: &AppState, org: Uuid, m: &Model, owner_kind: &str, items: Vec<(Uuid, String)>) -> anyhow::Result<HashMap<Uuid, Vec<f32>>> {
    let ids: Vec<Uuid> = items.iter().map(|i| i.0).collect();
    let have: Vec<(Uuid, String, Vec<f32>)> = sqlx::query_as(
        "SELECT owner_id, text_hash, vec FROM embeddings WHERE owner_kind=$1 AND owner_id = ANY($2) AND model=$3 AND org_id=$4",
    ).bind(owner_kind).bind(&ids).bind(&m.model).bind(org).fetch_all(&st.pool).await?;
    let have: HashMap<Uuid, (String, Vec<f32>)> = have.into_iter().map(|(i, h, v)| (i, (h, v))).collect();
    let mut out = HashMap::new();
    let mut todo = vec![];
    for (id, text) in items {
        let h = embed::text_hash(&m.model, &text);
        match have.get(&id) {
            Some((hh, v)) if *hh == h => { out.insert(id, v.clone()); }
            _ => todo.push((id, text, h)),
        }
    }
    for chunk in todo.chunks(embed::BATCH) {
        let texts: Vec<String> = chunk.iter().map(|c| c.1.clone()).collect();
        let vecs = embed::embed(&st.http, &m.kind, &m.base, m.key.as_deref(), &m.model, &texts).await?;
        for ((id, _, h), v) in chunk.iter().zip(vecs) {
            sqlx::query("INSERT INTO embeddings (org_id, owner_kind, owner_id, model, text_hash, vec) VALUES ($1,$2,$3,$4,$5,$6)
                         ON CONFLICT (owner_kind, owner_id, model) DO UPDATE SET text_hash=EXCLUDED.text_hash, vec=EXCLUDED.vec, created_at=now()")
                .bind(org).bind(owner_kind).bind(id).bind(&m.model).bind(h).bind(&v).execute(&st.pool).await?;
            out.insert(*id, v);
        }
    }
    Ok(out)
}

/// Every minute: companies with applications not yet matched by meaning.
pub async fn schedule(st: &AppState) -> anyhow::Result<()> {
    let orgs: Vec<(Uuid, String)> = sqlx::query_as(
        "SELECT DISTINCT a.org_id, o.plan FROM applications a JOIN orgs o ON o.id = a.org_id
         WHERE NOT (a.score_detail ? 'semantic') AND NOT (a.score_detail ? 'semantic_error') AND a.updated_at > now() - interval '30 days'
           AND EXISTS (SELECT 1 FROM model_providers p WHERE p.org_id = a.org_id AND p.enabled AND p.purpose = 'embed')
           AND NOT EXISTS (SELECT 1 FROM background_jobs b WHERE b.kind='semantic_score' AND b.status IN ('queued','running') AND b.org_id = a.org_id)
         LIMIT 50",
    ).fetch_all(&st.pool).await?;
    for (org, plan) in orgs {
        let f = flags::resolve(&st.pool, &st.flags, org, &plan, None).await?;
        if f.on("matching.embeddings") {
            worker::enqueue(st, Some(org), "semantic_score", json!({})).await?;
        }
    }
    Ok(())
}

/// Blend the meaning match into up to 200 applications of a company.
pub async fn run_for_org(st: &AppState, org: Uuid) -> anyhow::Result<()> {
    let (plan,): (String,) = sqlx::query_as("SELECT plan FROM orgs WHERE id=$1").bind(org).fetch_one(&st.pool).await?;
    let f = flags::resolve(&st.pool, &st.flags, org, &plan, None).await?;
    let model = match model_for(st, org, &f).await {
        Ok(Some(m)) => m,
        Ok(None) => return Ok(()),
        Err(e) => {
            mark_error(st, org, &e.to_string()).await?;
            return Ok(());
        }
    };
    let apps: Vec<(Uuid, Uuid, Uuid)> = sqlx::query_as(
        "SELECT id, job_id, candidate_id FROM applications WHERE org_id=$1 AND NOT (score_detail ? 'semantic') AND NOT (score_detail ? 'semantic_error') ORDER BY updated_at DESC LIMIT 200",
    ).bind(org).fetch_all(&st.pool).await?;
    if apps.is_empty() { return Ok(()); }
    let job_ids: Vec<Uuid> = apps.iter().map(|a| a.1).collect::<std::collections::HashSet<_>>().into_iter().collect();
    let cand_ids: Vec<Uuid> = apps.iter().map(|a| a.2).collect::<std::collections::HashSet<_>>().into_iter().collect();
    let jobs: Vec<JobRow> = sqlx::query_as(&format!("SELECT {JOB_COLS} FROM jobs WHERE org_id=$1 AND id = ANY($2)")).bind(org).bind(&job_ids).fetch_all(&st.pool).await?;
    let cands: Vec<CandidateRow> = sqlx::query_as(&format!("SELECT {CANDIDATE_COLS} FROM candidates WHERE org_id=$1 AND id = ANY($2)")).bind(org).bind(&cand_ids).fetch_all(&st.pool).await?;
    let result = async {
        let jv = vectors(st, org, &model, "job", jobs.iter().map(|j| (j.id, job_text(j))).collect()).await?;
        let cv = vectors(st, org, &model, "candidate", cands.iter().map(|c| (c.id, candidate_text(c))).collect()).await?;
        anyhow::Ok((jv, cv))
    }.await;
    let (jv, cv) = match result {
        Ok(v) => v,
        Err(e) => { mark_error(st, org, &e.to_string()).await?; return Ok(()); }
    };
    let jobs: HashMap<Uuid, &JobRow> = jobs.iter().map(|j| (j.id, j)).collect();
    let cands: HashMap<Uuid, &CandidateRow> = cands.iter().map(|c| (c.id, c)).collect();
    let weight = f.int("matching.semantic_weight", 30).clamp(0, 50) as f64 / 100.0;
    for (app, job, cand) in apps {
        let (Some(j), Some(c), Some(a), Some(b)) = (jobs.get(&job), cands.get(&cand), jv.get(&job), cv.get(&cand)) else { continue };
        let mut s = hr_core::scoring::score(&j.to_core(), &c.to_core());
        let cos = embed::cosine(a, b);
        hr_core::scoring::blend_semantic_weighted(&mut s, cos, weight, "Meaning match with the job");
        let mut detail = json!(s);
        detail["semantic"] = json!({ "cosine": (cos * 1000.0).round() / 1000.0, "percent": hr_core::scoring::semantic_percent(cos), "model": model.model, "weight": weight });
        sqlx::query("UPDATE applications SET score=$2, score_detail=$3, updated_at=now() WHERE id=$1 AND org_id=$4")
            .bind(app).bind(s.score).bind(detail).bind(org).execute(&st.pool).await?;
    }
    Ok(())
}

/// The model couldn't be used: note it on the waiting applications, so the
/// rule score stands and they aren't tried again every minute.
async fn mark_error(st: &AppState, org: Uuid, msg: &str) -> anyhow::Result<()> {
    let msg: String = msg.chars().take(300).collect();
    sqlx::query("UPDATE applications SET score_detail = score_detail || jsonb_build_object('semantic_error', $2::text) WHERE org_id=$1 AND NOT (score_detail ? 'semantic')")
        .bind(org).bind(msg).execute(&st.pool).await?;
    Ok(())
}

#[derive(Deserialize)]
pub struct SearchQuery {
    pub q: String,
    pub limit: Option<usize>,
}

/// Plain-words search across everyone in the company's talent pool.
pub async fn search(State(st): State<AppState>, me: CurrentUser, Query(q): Query<SearchQuery>) -> ApiResult<Json<Value>> {
    me.require_flag("talent.search")?;
    let text = q.q.trim();
    if text.len() < 2 || text.len() > 500 {
        return Err(ApiError::bad_request("Describe who you're looking for in 2 to 500 characters."));
    }
    st.limits.hit(&format!("talent-search:{}", me.id), 120, std::time::Duration::from_secs(3600))?;
    // Read the request the way a job description is read: skills, city, years.
    let mut wanted = hr_core::parse::parse_jd(text, text, &[]);
    if wanted.required_skills.is_empty() { std::mem::swap(&mut wanted.required_skills, &mut wanted.nice_skills); }
    let pool: Vec<CandidateRow> = sqlx::query_as(&format!(
        "SELECT {CANDIDATE_COLS} FROM candidates WHERE org_id=$1 ORDER BY updated_at DESC LIMIT 2000"
    )).bind(me.org_id).fetch_all(&st.pool).await?;
    let model = model_for(&st, me.org_id, &me.flags).await.ok().flatten();
    let mut meaning: HashMap<Uuid, f64> = HashMap::new();
    let mut used_meaning = false;
    if let Some(m) = &model {
        if let Ok(qv) = embed::embed(&st.http, &m.kind, &m.base, m.key.as_deref(), &m.model, &[text.to_string()]).await {
            let have: Vec<(Uuid, Vec<f32>)> = sqlx::query_as("SELECT owner_id, vec FROM embeddings WHERE org_id=$1 AND owner_kind='candidate' AND model=$2")
                .bind(me.org_id).bind(&m.model).fetch_all(&st.pool).await?;
            for (id, v) in have { meaning.insert(id, embed::cosine(&qv[0], &v)); }
            used_meaning = !meaning.is_empty();
        }
    }
    let weight = me.flags.int("matching.semantic_weight", 30).clamp(0, 50) as f64 / 100.0;
    let mut rows: Vec<(f64, Value)> = pool.iter().map(|c| {
        let mut s = hr_core::scoring::score(&wanted, &c.to_core());
        if let Some(cos) = meaning.get(&c.id) { hr_core::scoring::blend_semantic_weighted(&mut s, *cos, weight, "Meaning match"); }
        (s.score, json!({
            "candidate_id": c.id, "name": c.name, "location": c.location, "years_experience": c.years_experience,
            "skills": c.skills, "open_to_work": c.open_to_work, "score": s.score, "reasons": s.reasons,
        }))
    }).collect();
    rows.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
    let limit = q.limit.unwrap_or(25).clamp(1, 100);
    Ok(Json(json!({
        "understood": { "skills": wanted.required_skills, "location": wanted.location, "min_years": wanted.min_years, "remote": wanted.remote },
        "by_meaning": used_meaning,
        "searched": pool.len(),
        "results": rows.into_iter().take(limit).map(|r| r.1).collect::<Vec<_>>(),
    })))
}
