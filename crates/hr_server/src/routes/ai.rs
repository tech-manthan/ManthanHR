//! AI model providers and agent profiles a company sets up for itself, and
//! the two endpoints the separate AI agent worker uses during interviews.

use crate::audit;
use crate::auth::{CurrentUser, Role};
use crate::crypto;
use crate::error::{ApiError, ApiResult};
use crate::llm;
use crate::state::AppState;
use axum::extract::{Path, State};
use axum::http::HeaderMap;
use axum::Json;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use uuid::Uuid;

const KINDS: &[(&str, &str)] = &[
    ("openai_compatible", "llm"), ("anthropic", "llm"), ("ollama", "llm"), ("gemini", "llm"),
    ("deepgram", "stt"), ("elevenlabs", "tts"), ("livekit_plugin", "stt"),
];

#[derive(Serialize, sqlx::FromRow)]
pub struct ProviderRow {
    pub id: Uuid,
    pub name: String,
    pub kind: String,
    pub purpose: String,
    pub base_url: String,
    pub models: Vec<String>,
    pub enabled: bool,
    #[sqlx(skip)]
    pub has_key: bool,
}

#[derive(Deserialize)]
pub struct ProviderInput {
    pub name: String,
    pub kind: String,
    pub purpose: Option<String>,
    pub base_url: Option<String>,
    /// Leave out to keep the saved key; send "" to remove it.
    pub api_key: Option<String>,
    #[serde(default)]
    pub models: Vec<String>,
    pub enabled: Option<bool>,
}

async fn checked_base(st: &AppState, kind: &str, base: Option<String>) -> ApiResult<String> {
    let base = base.map(|b| b.trim().trim_end_matches('/').to_string()).filter(|b| !b.is_empty()).unwrap_or_else(|| llm::default_base(kind).to_string());
    if base.is_empty() {
        if kind == "livekit_plugin" { return Ok(base); }
        return Err(ApiError::bad_request("Give the provider's address, for example https://api.openai.com/v1 or https://openrouter.ai/api/v1."));
    }
    let (host, port) = crate::net::url_host(&base).map_err(|e| ApiError::bad_request(format!("Address: {e}.")))?;
    if !base.starts_with("https://") && !st.settings.allow_private_network {
        return Err(ApiError::bad_request("The provider's address must start with https://. Local models need a self-hosted server."));
    }
    crate::net::check_host(&host, port, st.settings.allow_private_network).await.map_err(|e| ApiError::bad_request(format!("Address: {e}.")))?;
    Ok(base)
}

fn host_of(url: &str) -> Option<(String, u16)> {
    crate::net::url_host(url).ok().map(|(h, p)| (h.to_lowercase(), p))
}

fn purpose_for(kind: &str, given: Option<String>) -> ApiResult<String> {
    let def = KINDS.iter().find(|(k, _)| *k == kind).ok_or_else(|| ApiError::bad_request("Unknown provider kind."))?.1;
    let p = given.unwrap_or_else(|| def.into());
    if !["llm", "stt", "tts", "embed"].contains(&p.as_str()) { return Err(ApiError::bad_request("Purpose must be llm, stt, tts or embed.")); }
    if p == "embed" && !["openai_compatible", "ollama", "gemini"].contains(&kind) {
        return Err(ApiError::bad_request("Embeddings work with OpenAI-format services, Ollama or Gemini."));
    }
    Ok(p)
}

pub async fn list_providers(State(st): State<AppState>, me: CurrentUser) -> ApiResult<Json<Value>> {
    me.require(Role::Admin)?;
    me.require_flag("ai.providers")?;
    let rows: Vec<(Uuid, String, String, String, String, Vec<String>, bool, bool)> = sqlx::query_as(
        "SELECT id, name, kind, purpose, base_url, models, enabled, api_key IS NOT NULL FROM model_providers WHERE org_id=$1 ORDER BY name",
    ).bind(me.org_id).fetch_all(&st.pool).await?;
    let list: Vec<ProviderRow> = rows.into_iter().map(|(id, name, kind, purpose, base_url, models, enabled, has_key)| ProviderRow { id, name, kind, purpose, base_url, models, enabled, has_key }).collect();
    Ok(Json(json!({ "providers": list, "kinds": KINDS.iter().map(|(k, p)| json!({ "kind": k, "purpose": p, "default_url": llm::default_base(k) })).collect::<Vec<_>>() })))
}

pub async fn create_provider(State(st): State<AppState>, me: CurrentUser, Json(b): Json<ProviderInput>) -> ApiResult<Json<Value>> {
    me.require(Role::Admin)?;
    me.require_flag("ai.providers")?;
    if b.name.trim().is_empty() { return Err(ApiError::bad_request("Give the provider a name.")); }
    let purpose = purpose_for(&b.kind, b.purpose)?;
    let base = checked_base(&st, &b.kind, b.base_url).await?;
    let key = match b.api_key.filter(|k| !k.trim().is_empty()) {
        Some(k) => Some(crypto::encrypt(&st.secret_key, k.trim()).map_err(|e| ApiError::bad_request(e.to_string()))?),
        None => None,
    };
    let id = Uuid::new_v4();
    let models: Vec<String> = b.models.into_iter().map(|m| m.trim().to_string()).filter(|m| !m.is_empty()).take(50).collect();
    sqlx::query("INSERT INTO model_providers (id, org_id, name, kind, purpose, base_url, api_key, models, enabled) VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9)")
        .bind(id).bind(me.org_id).bind(b.name.trim()).bind(&b.kind).bind(&purpose).bind(&base).bind(&key).bind(&models).bind(b.enabled.unwrap_or(true))
        .execute(&st.pool).await?;
    audit::log(&st.pool, me.org_id, Some(me.id), "ai_provider.created", "model_provider", Some(id.to_string()), json!({ "kind": b.kind, "base_url": base })).await?;
    Ok(Json(json!({ "id": id })))
}

pub async fn update_provider(State(st): State<AppState>, me: CurrentUser, Path(id): Path<Uuid>, Json(b): Json<ProviderInput>) -> ApiResult<Json<Value>> {
    me.require(Role::Admin)?;
    me.require_flag("ai.providers")?;
    let purpose = purpose_for(&b.kind, b.purpose)?;
    let base = checked_base(&st, &b.kind, b.base_url).await?;
    let old: Option<(String,)> = sqlx::query_as("SELECT base_url FROM model_providers WHERE id=$1 AND org_id=$2").bind(id).bind(me.org_id).fetch_optional(&st.pool).await?;
    let old = old.ok_or_else(|| ApiError::not_found("Provider"))?.0;
    // A saved key belongs to the address it was given for. If the address
    // moves to another host, the old key isn't kept: whoever changes the
    // address must type the key again, so it can't be sent somewhere new.
    let host_changed = host_of(&old) != host_of(&base);
    if host_changed && b.api_key.is_none() {
        sqlx::query("UPDATE model_providers SET api_key=NULL WHERE id=$1 AND org_id=$2").bind(id).bind(me.org_id).execute(&st.pool).await?;
    }
    let mut tx = st.pool.begin().await?;
    let r = sqlx::query("UPDATE model_providers SET name=$3, kind=$4, purpose=$5, base_url=$6, models=$7, enabled=$8 WHERE id=$1 AND org_id=$2")
        .bind(id).bind(me.org_id).bind(b.name.trim()).bind(&b.kind).bind(&purpose).bind(&base).bind(&b.models).bind(b.enabled.unwrap_or(true))
        .execute(&mut *tx).await?;
    if r.rows_affected() == 0 { return Err(ApiError::not_found("Provider")); }
    if let Some(k) = b.api_key {
        let enc = if k.trim().is_empty() { None } else { Some(crypto::encrypt(&st.secret_key, k.trim()).map_err(|e| ApiError::bad_request(e.to_string()))?) };
        sqlx::query("UPDATE model_providers SET api_key=$3 WHERE id=$1 AND org_id=$2").bind(id).bind(me.org_id).bind(enc).execute(&mut *tx).await?;
    }
    audit::log(&mut *tx, me.org_id, Some(me.id), "ai_provider.updated", "model_provider", Some(id.to_string()), json!({ "kind": b.kind })).await?;
    tx.commit().await?;
    Ok(Json(json!({ "ok": true })))
}

pub async fn delete_provider(State(st): State<AppState>, me: CurrentUser, Path(id): Path<Uuid>) -> ApiResult<Json<Value>> {
    me.require(Role::Admin)?;
    me.require_flag("ai.providers")?;
    let r = sqlx::query("DELETE FROM model_providers WHERE id=$1 AND org_id=$2").bind(id).bind(me.org_id).execute(&st.pool).await?;
    if r.rows_affected() == 0 { return Err(ApiError::not_found("Provider")); }
    audit::log(&st.pool, me.org_id, Some(me.id), "ai_provider.deleted", "model_provider", Some(id.to_string()), json!({})).await?;
    Ok(Json(json!({ "deleted": true })))
}

async fn load_provider(st: &AppState, org_id: Uuid, id: Uuid) -> ApiResult<(String, String, Option<String>, Vec<String>)> {
    let (kind, base, key, models): (String, String, Option<String>, Vec<String>) =
        sqlx::query_as("SELECT kind, base_url, api_key, models FROM model_providers WHERE id=$1 AND org_id=$2 AND enabled").bind(id).bind(org_id).fetch_one(&st.pool).await?;
    let key = match key { Some(k) => Some(crypto::decrypt(&st.secret_key, &k).map_err(|e| ApiError::bad_request(e.to_string()))?), None => None };
    Ok((kind, base, key, models))
}

#[derive(Deserialize)]
pub struct TestReq {
    pub model: Option<String>,
}

/// Send one tiny message to check the address, key and model work.
pub async fn test_provider(State(st): State<AppState>, me: CurrentUser, Path(id): Path<Uuid>, Json(b): Json<TestReq>) -> ApiResult<Json<Value>> {
    me.require(Role::Admin)?;
    me.require_flag("ai.providers")?;
    let (kind, base, key, models) = load_provider(&st, me.org_id, id).await?;
    let model = b.model.or_else(|| models.first().cloned()).ok_or_else(|| ApiError::bad_request("Add a model name first, such as gpt-4o-mini or llama3.1."))?;
    let (host, port) = crate::net::url_host(&base).map_err(|e| ApiError::bad_request(e.to_string()))?;
    crate::net::check_host(&host, port, st.settings.allow_private_network).await.map_err(|e| ApiError::bad_request(e.to_string()))?;
    let p = llm::Provider { kind: &kind, base_url: &base, api_key: key.as_deref() };
    match llm::chat(&st.http, &p, &model, "You are a connection test.", "Reply with the single word OK.").await {
        Ok(reply) => Ok(Json(json!({ "ok": true, "model": model, "reply": reply.chars().take(200).collect::<String>() }))),
        Err(e) => Ok(Json(json!({ "ok": false, "model": model, "error": e.to_string() }))),
    }
}

// ---------- Agent profiles ----------

#[derive(Serialize, Deserialize, sqlx::FromRow)]
pub struct AgentRow {
    #[serde(default)]
    pub id: Uuid,
    pub name: String,
    pub role: String,
    pub instructions: String,
    pub announce_text: String,
    pub llm_provider: Option<Uuid>,
    pub llm_model: String,
    pub stt_provider: Option<Uuid>,
    pub stt_model: String,
    pub tts_provider: Option<Uuid>,
    pub tts_voice: String,
    pub speaks: bool,
    pub enabled: bool,
}
const A_COLS: &str = "id, name, role, instructions, announce_text, llm_provider, llm_model, stt_provider, stt_model, tts_provider, tts_voice, speaks, enabled";

/// The agent must say it is an AI at the start of every call.
pub fn announce_ok(t: &str) -> bool {
    let l = t.to_lowercase();
    t.trim().len() >= 20 && (l.split(|c: char| !c.is_alphanumeric()).any(|w| w == "ai") || l.contains("artificial intelligence") || l.contains("automated assistant"))
}

async fn check_agent(st: &AppState, me: &CurrentUser, a: &AgentRow) -> ApiResult<()> {
    if a.name.trim().is_empty() { return Err(ApiError::bad_request("Give the agent a name.")); }
    if !["note_taker", "screener", "coach"].contains(&a.role.as_str()) { return Err(ApiError::bad_request("Role must be note_taker, screener or coach.")); }
    if !announce_ok(&a.announce_text) {
        return Err(ApiError::bad_request("The opening line must tell people they are talking to an AI, for example \"Hi, I'm an AI note-taker for Acme. I'll take notes only if everyone has agreed.\""));
    }
    if a.instructions.len() > 20_000 { return Err(ApiError::bad_request("Instructions can be up to 20,000 characters.")); }
    for (p, want) in [(a.llm_provider, "llm"), (a.stt_provider, "stt"), (a.tts_provider, "tts")] {
        if let Some(pid) = p {
            let (purpose,): (String,) = sqlx::query_as("SELECT purpose FROM model_providers WHERE id=$1 AND org_id=$2").bind(pid).bind(me.org_id).fetch_one(&st.pool).await
                .map_err(|_| ApiError::bad_request("One of the providers picked isn't set up for your company."))?;
            if purpose != want { return Err(ApiError::bad_request(format!("Pick a {want} provider for that slot."))); }
        }
    }
    Ok(())
}

pub async fn list_agents(State(st): State<AppState>, me: CurrentUser) -> ApiResult<Json<Vec<AgentRow>>> {
    me.require(Role::Recruiter)?;
    Ok(Json(sqlx::query_as(&format!("SELECT {A_COLS} FROM agent_profiles WHERE org_id=$1 ORDER BY name")).bind(me.org_id).fetch_all(&st.pool).await?))
}

pub async fn create_agent(State(st): State<AppState>, me: CurrentUser, Json(a): Json<AgentRow>) -> ApiResult<Json<AgentRow>> {
    me.require(Role::Recruiter)?;
    me.require_flag("ai.agents")?;
    check_agent(&st, &me, &a).await?;
    let id = Uuid::new_v4();
    let row: AgentRow = sqlx::query_as(&format!(
        "INSERT INTO agent_profiles (id, org_id, name, role, instructions, announce_text, llm_provider, llm_model, stt_provider, stt_model, tts_provider, tts_voice, speaks, enabled, created_by)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15) RETURNING {A_COLS}"
    )).bind(id).bind(me.org_id).bind(a.name.trim()).bind(&a.role).bind(&a.instructions).bind(a.announce_text.trim()).bind(a.llm_provider).bind(&a.llm_model)
    .bind(a.stt_provider).bind(&a.stt_model).bind(a.tts_provider).bind(&a.tts_voice).bind(a.speaks).bind(a.enabled).bind(me.id)
    .fetch_one(&st.pool).await?;
    audit::log(&st.pool, me.org_id, Some(me.id), "agent.created", "agent_profile", Some(id.to_string()), json!({ "name": a.name, "role": a.role })).await?;
    Ok(Json(row))
}

pub async fn update_agent(State(st): State<AppState>, me: CurrentUser, Path(id): Path<Uuid>, Json(a): Json<AgentRow>) -> ApiResult<Json<AgentRow>> {
    me.require(Role::Recruiter)?;
    me.require_flag("ai.agents")?;
    check_agent(&st, &me, &a).await?;
    let row: AgentRow = sqlx::query_as(&format!(
        "UPDATE agent_profiles SET name=$3, role=$4, instructions=$5, announce_text=$6, llm_provider=$7, llm_model=$8, stt_provider=$9, stt_model=$10,
           tts_provider=$11, tts_voice=$12, speaks=$13, enabled=$14, updated_at=now() WHERE id=$1 AND org_id=$2 RETURNING {A_COLS}"
    )).bind(id).bind(me.org_id).bind(a.name.trim()).bind(&a.role).bind(&a.instructions).bind(a.announce_text.trim()).bind(a.llm_provider).bind(&a.llm_model)
    .bind(a.stt_provider).bind(&a.stt_model).bind(a.tts_provider).bind(&a.tts_voice).bind(a.speaks).bind(a.enabled)
    .fetch_one(&st.pool).await?;
    audit::log(&st.pool, me.org_id, Some(me.id), "agent.updated", "agent_profile", Some(id.to_string()), json!({})).await?;
    Ok(Json(row))
}

// ---------- For the agent worker (a separate service next to LiveKit) ----------

fn agent_auth(st: &AppState, h: &HeaderMap) -> ApiResult<()> {
    let s = &st.settings.agent_secret;
    let given = h.get("x-agent-secret").and_then(|v| v.to_str().ok()).unwrap_or("");
    if s.len() < 24 || given.len() != s.len() || subtle_eq(given.as_bytes(), s.as_bytes()) == 0 {
        return Err(ApiError::unauthorized());
    }
    Ok(())
}

fn subtle_eq(a: &[u8], b: &[u8]) -> u8 {
    // Constant-time comparison so the secret can't be guessed byte by byte.
    let mut d = 0u8;
    for (x, y) in a.iter().zip(b) { d |= x ^ y; }
    (d == 0) as u8
}

/// What the agent needs when it joins a room: its instructions, its models
/// and whether it may record or transcribe right now.
pub async fn agent_session(State(st): State<AppState>, headers: HeaderMap, Path(room): Path<String>) -> ApiResult<Json<Value>> {
    agent_auth(&st, &headers)?;
    let (iid, org_id, agent_id, record, transcribe, status, title): (Uuid, Uuid, Option<Uuid>, bool, bool, String, String) = sqlx::query_as(
        "SELECT id, org_id, agent_profile_id, record, transcribe, status, title FROM interviews WHERE room_name=$1",
    ).bind(&room).fetch_one(&st.pool).await?;
    let agent_id = agent_id.ok_or_else(|| ApiError::not_found("Agent for this interview"))?;
    let a: AgentRow = sqlx::query_as(&format!("SELECT {A_COLS} FROM agent_profiles WHERE id=$1 AND org_id=$2 AND enabled")).bind(agent_id).bind(org_id).fetch_one(&st.pool).await?;
    let consents: Vec<(Option<bool>,)> = sqlx::query_as("SELECT consent FROM interview_participants WHERE interview_id=$1").bind(iid).fetch_all(&st.pool).await?;
    let everyone_agreed = !consents.is_empty() && consents.iter().all(|c| c.0 == Some(true));
    let mut providers = serde_json::Map::new();
    for (slot, pid) in [("llm", a.llm_provider), ("stt", a.stt_provider), ("tts", a.tts_provider)] {
        if let Some(pid) = pid {
            let (kind, base, key, _) = load_provider(&st, org_id, pid).await?;
            providers.insert(slot.into(), json!({ "kind": kind, "base_url": base, "api_key": key }));
        }
    }
    Ok(Json(json!({
        "interview_id": iid, "title": title, "status": status,
        "agent": a, "providers": providers,
        "may_record": record && everyone_agreed, "may_transcribe": transcribe && everyone_agreed,
        "rules": "Say the announce text first. Take no recording or transcript unless may_record or may_transcribe is true. Never decide on hiring.",
    })))
}

#[derive(Deserialize)]
pub struct AgentNote {
    pub kind: String,
    pub body: String,
}

pub async fn agent_note(State(st): State<AppState>, headers: HeaderMap, Path(room): Path<String>, Json(b): Json<AgentNote>) -> ApiResult<Json<Value>> {
    agent_auth(&st, &headers)?;
    let (iid, org_id, agent_id, transcribe): (Uuid, Uuid, Option<Uuid>, bool) =
        sqlx::query_as("SELECT id, org_id, agent_profile_id, transcribe FROM interviews WHERE room_name=$1").bind(&room).fetch_one(&st.pool).await?;
    if !["summary", "transcript"].contains(&b.kind.as_str()) || b.body.trim().is_empty() || b.body.len() > 2_000_000 {
        return Err(ApiError::bad_request("Send a summary or transcript."));
    }
    // Checked again here, in case someone changed their answer mid-call.
    let consents: Vec<(Option<bool>,)> = sqlx::query_as("SELECT consent FROM interview_participants WHERE interview_id=$1").bind(iid).fetch_all(&st.pool).await?;
    let agreed = !consents.is_empty() && consents.iter().all(|c| c.0 == Some(true));
    if !agreed || (b.kind == "transcript" && !transcribe) {
        return Err(ApiError::forbidden("Not everyone agreed, so notes from this call can't be kept."));
    }
    sqlx::query("INSERT INTO interview_notes (id, org_id, interview_id, agent_profile, kind, body) VALUES ($1,$2,$3,$4,$5,$6)")
        .bind(Uuid::new_v4()).bind(org_id).bind(iid).bind(agent_id).bind(&b.kind).bind(&b.body).execute(&st.pool).await?;
    audit::log(&st.pool, org_id, None, "interview.notes_saved", "interview", Some(iid.to_string()), json!({ "kind": b.kind })).await?;
    Ok(Json(json!({ "saved": true })))
}

pub async fn interview_notes(State(st): State<AppState>, me: CurrentUser, Path(id): Path<Uuid>) -> ApiResult<Json<Vec<Value>>> {
    me.require(Role::Interviewer)?;
    let _ = crate::routes::interviews::get(State(st.clone()), me.clone(), Path(id)).await?;
    let rows: Vec<(String, String, chrono::DateTime<chrono::Utc>)> = sqlx::query_as("SELECT kind, body, created_at FROM interview_notes WHERE interview_id=$1 AND org_id=$2 ORDER BY created_at")
        .bind(id).bind(me.org_id).fetch_all(&st.pool).await?;
    Ok(Json(rows.into_iter().map(|(k, b, t)| json!({ "kind": k, "body": b, "at": t })).collect()))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn announce_must_say_ai() {
        assert!(announce_ok("Hi, I'm an AI note-taker for Acme. I take notes only if you agree."));
        assert!(!announce_ok("Hi, I'm Maya from Acme, here to take notes."));
        assert!(!announce_ok("AI"));
        assert!(!announce_ok("Hi, I'm here to help with this call, said Kai."));
    }
}
