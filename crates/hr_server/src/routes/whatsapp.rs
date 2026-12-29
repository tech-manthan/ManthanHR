//! WhatsApp, through Meta's official WhatsApp Business Cloud API.
//!
//! - A company connects its own WhatsApp Business number (phone number id,
//!   access token and app secret from Meta's developer console).
//! - HR sends a message by pressing Send on a candidate. The app never
//!   sends on its own. Outside the 24 hours after the person last wrote,
//!   WhatsApp allows only templates Meta approved, and only to people who
//!   agreed to WhatsApp messages: the careers form's tick box, a note HR
//!   records ("agreed on the phone on 3 Jan"), or the person sending START.
//!   STOP from the person turns messages off.
//! - People can send their resume to the company's number. Meta calls the
//!   webhook, whose signature is checked with the app secret, and the file
//!   goes into the pool like any other resume.

use crate::auth::{CurrentUser, Role};
use crate::error::{ApiError, ApiResult};
use crate::intake::{self, Context};
use crate::state::AppState;
use crate::{audit, crypto, flags, worker};
use anyhow::{anyhow, Context as _};
use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use hmac::{Hmac, Mac};
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::Sha256;
use std::collections::HashMap;
use uuid::Uuid;

const MAX_MEDIA: u64 = 20 * 1024 * 1024;

/// The international number WhatsApp wants (digits only), from what a
/// person typed. Ten digits get the company's country code.
pub fn wa_number(phone: &str, country_code: &str) -> Option<String> {
    let d: String = phone.chars().filter(|c| c.is_ascii_digit()).collect();
    let cc: String = country_code.chars().filter(|c| c.is_ascii_digit()).collect();
    let n = match d.len() {
        10 => format!("{cc}{d}"),
        11 if d.starts_with('0') => format!("{cc}{}", &d[1..]),
        11..=16 => d.strip_prefix("00").unwrap_or(&d).to_string(),
        _ => return None,
    };
    (n.len() >= 11 && n.len() <= 15).then_some(n)
}

/// Meta signs every webhook with the app secret: `sha256=<hex hmac>`.
pub fn signature_ok(app_secret: &str, header: &str, body: &[u8]) -> bool {
    let Some(hex_sig) = header.strip_prefix("sha256=") else { return false };
    let Ok(sig) = hex::decode(hex_sig.trim()) else { return false };
    let Ok(mut mac) = Hmac::<Sha256>::new_from_slice(app_secret.as_bytes()) else { return false };
    mac.update(body);
    mac.verify_slice(&sig).is_ok()
}

/// What Meta allows in a template's fill-in: no line breaks or tabs, no
/// more than four spaces in a row.
pub fn clean_param(p: &str) -> String {
    let mut out = String::new();
    let mut spaces = 0;
    for c in p.chars().take(1000) {
        let c = if c == '\n' || c == '\r' || c == '\t' { ' ' } else { c };
        if c == ' ' {
            spaces += 1;
            if spaces > 4 { continue; }
        } else {
            spaces = 0;
        }
        out.push(c);
    }
    out.trim().to_string()
}

fn valid_template_name(n: &str) -> bool {
    !n.is_empty() && n.len() <= 512 && n.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

fn valid_language(l: &str) -> bool {
    let parts: Vec<&str> = l.split('_').collect();
    (1..=2).contains(&parts.len()) && parts[0].len() >= 2 && parts[0].len() <= 3 && parts[0].chars().all(|c| c.is_ascii_lowercase())
        && parts.get(1).map(|r| r.len() >= 2 && r.len() <= 4 && r.chars().all(|c| c.is_ascii_alphanumeric())).unwrap_or(true)
}

#[derive(sqlx::FromRow, Clone)]
struct Account {
    id: Uuid,
    org_id: Uuid,
    phone_number_id: String,
    display_number: String,
    access_token: String,
    app_secret: String,
    job_id: Option<Uuid>,
    enabled: bool,
}

const ACCOUNT_COLS: &str = "id, org_id, phone_number_id, display_number, access_token, app_secret, job_id, enabled";

async fn account(st: &AppState, org: Uuid) -> ApiResult<Option<Account>> {
    Ok(sqlx::query_as(&format!("SELECT {ACCOUNT_COLS} FROM whatsapp_accounts WHERE org_id=$1")).bind(org).fetch_optional(&st.pool).await?)
}

fn webhook_url(st: &AppState) -> String {
    format!("{}/api/v1/public/whatsapp/webhook", st.settings.public_url.trim_end_matches('/'))
}

pub async fn get_account(State(st): State<AppState>, me: CurrentUser) -> ApiResult<Json<Value>> {
    me.require(Role::Admin)?;
    let a = account(&st, me.org_id).await?;
    Ok(Json(json!({
        "feature_on": me.flags.on("outreach.whatsapp"),
        "connected": a.is_some(),
        "phone_number_id": a.as_ref().map(|a| a.phone_number_id.clone()),
        "display_number": a.as_ref().map(|a| a.display_number.clone()),
        "job_id": a.as_ref().and_then(|a| a.job_id),
        "enabled": a.as_ref().map(|a| a.enabled),
        "webhook_url": webhook_url(&st),
    })))
}

#[derive(Deserialize)]
pub struct AccountIn {
    pub phone_number_id: String,
    pub display_number: Option<String>,
    pub access_token: Option<String>,
    pub app_secret: Option<String>,
    pub job_id: Option<Uuid>,
    pub enabled: Option<bool>,
    /// Make a new verify token, shown once.
    pub new_verify_token: Option<bool>,
}

pub async fn put_account(State(st): State<AppState>, me: CurrentUser, Json(b): Json<AccountIn>) -> ApiResult<Json<Value>> {
    me.require(Role::Admin)?;
    me.require_flag("outreach.whatsapp")?;
    let pnid = b.phone_number_id.trim();
    if pnid.is_empty() || pnid.len() > 30 || !pnid.chars().all(|c| c.is_ascii_digit()) {
        return Err(ApiError::bad_request("The phone number id is the long number Meta shows under WhatsApp > API setup."));
    }
    if let Some(j) = b.job_id { intake::load_job(&st, me.org_id, j).await?; }
    let display: String = b.display_number.unwrap_or_default().chars().filter(|c| c.is_ascii_digit() || *c == '+' || *c == ' ').take(20).collect();
    let token = b.access_token.as_deref().map(str::trim).filter(|t| !t.is_empty());
    let secret = b.app_secret.as_deref().map(str::trim).filter(|t| !t.is_empty());
    for t in [token, secret].into_iter().flatten() {
        if t.len() > 1000 { return Err(ApiError::bad_request("That token is too long.")); }
    }
    let existing = account(&st, me.org_id).await?;
    let mut shown_token = None;
    match existing {
        None => {
            let (Some(token), Some(secret)) = (token, secret) else {
                return Err(ApiError::bad_request("Add the access token and the app secret."));
            };
            let verify = crate::mailoauth::random_text(32);
            sqlx::query("INSERT INTO whatsapp_accounts (id, org_id, phone_number_id, display_number, access_token, app_secret, verify_token, job_id, enabled)
                         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9)")
                .bind(Uuid::new_v4()).bind(me.org_id).bind(pnid).bind(&display)
                .bind(crypto::encrypt(&st.secret_key, token)?).bind(crypto::encrypt(&st.secret_key, secret)?)
                .bind(crate::mailoauth::hash(&verify)).bind(b.job_id).bind(b.enabled.unwrap_or(true))
                .execute(&st.pool).await
                .map_err(|e| match &e {
                    sqlx::Error::Database(d) if d.code().as_deref() == Some("23505") => ApiError::bad_request("This company already has a WhatsApp number."),
                    _ => e.into(),
                })?;
            shown_token = Some(verify);
        }
        Some(a) => {
            let token = match token { Some(t) => crypto::encrypt(&st.secret_key, t)?, None => a.access_token };
            let secret = match secret { Some(t) => crypto::encrypt(&st.secret_key, t)?, None => a.app_secret };
            sqlx::query("UPDATE whatsapp_accounts SET phone_number_id=$2, display_number=$3, access_token=$4, app_secret=$5, job_id=$6, enabled=$7 WHERE id=$1")
                .bind(a.id).bind(pnid).bind(&display).bind(token).bind(secret).bind(b.job_id).bind(b.enabled.unwrap_or(a.enabled))
                .execute(&st.pool).await?;
            if b.new_verify_token == Some(true) {
                let verify = crate::mailoauth::random_text(32);
                sqlx::query("UPDATE whatsapp_accounts SET verify_token=$2 WHERE id=$1").bind(a.id).bind(crate::mailoauth::hash(&verify)).execute(&st.pool).await?;
                shown_token = Some(verify);
            }
        }
    }
    audit::log(&st.pool, me.org_id, Some(me.id), "whatsapp.account_saved", "whatsapp", None, json!({ "phone_number_id": pnid })).await?;
    Ok(Json(json!({ "ok": true, "verify_token": shown_token, "webhook_url": webhook_url(&st) })))
}

pub async fn delete_account(State(st): State<AppState>, me: CurrentUser) -> ApiResult<Json<Value>> {
    me.require(Role::Admin)?;
    sqlx::query("DELETE FROM whatsapp_accounts WHERE org_id=$1").bind(me.org_id).execute(&st.pool).await?;
    audit::log(&st.pool, me.org_id, Some(me.id), "whatsapp.account_removed", "whatsapp", None, json!({})).await?;
    Ok(Json(json!({ "ok": true })))
}

// ---------- One candidate ----------

#[derive(sqlx::FromRow)]
struct CandWa {
    phone: Option<String>,
    phone_norm: Option<String>,
    whatsapp_opt_in: bool,
    whatsapp_opt_in_at: Option<chrono::DateTime<chrono::Utc>>,
    whatsapp_opt_in_how: Option<String>,
}

async fn cand(st: &AppState, org: Uuid, id: Uuid) -> ApiResult<CandWa> {
    sqlx::query_as("SELECT phone, phone_norm, whatsapp_opt_in, whatsapp_opt_in_at, whatsapp_opt_in_how FROM candidates WHERE id=$1 AND org_id=$2")
        .bind(id).bind(org).fetch_optional(&st.pool).await?.ok_or_else(|| ApiError::not_found("Candidate"))
}

/// Whether the person wrote in the last 24 hours, when WhatsApp allows a
/// free-form reply.
async fn window_open(st: &AppState, org: Uuid, phone_norm: Option<&str>) -> ApiResult<bool> {
    let Some(p) = phone_norm else { return Ok(false) };
    let r: Option<(i32,)> = sqlx::query_as(
        "SELECT 1 FROM whatsapp_messages WHERE org_id=$1 AND direction='in' AND right(wa_id, 10)=$2 AND at > now() - interval '24 hours' LIMIT 1")
        .bind(org).bind(p).fetch_optional(&st.pool).await?;
    Ok(r.is_some())
}

pub async fn thread(State(st): State<AppState>, me: CurrentUser, Path(id): Path<Uuid>) -> ApiResult<Json<Value>> {
    me.require(Role::Recruiter)?;
    let c = cand(&st, me.org_id, id).await?;
    let cc = me.flags.str("outreach.whatsapp_country_code");
    let rows: Vec<(Uuid, String, String, String, String, Option<String>, chrono::DateTime<chrono::Utc>)> = sqlx::query_as(
        "SELECT id, direction, kind, body, status, error, at FROM whatsapp_messages
         WHERE org_id=$1 AND (candidate_id=$2 OR ($3::text IS NOT NULL AND right(wa_id, 10)=$3)) ORDER BY at DESC LIMIT 200")
        .bind(me.org_id).bind(id).bind(&c.phone_norm).fetch_all(&st.pool).await?;
    Ok(Json(json!({
        "feature_on": me.flags.on("outreach.whatsapp"),
        "connected": account(&st, me.org_id).await?.map(|a| a.enabled).unwrap_or(false),
        "number": c.phone.as_deref().and_then(|p| wa_number(p, &cc)),
        "opt_in": c.whatsapp_opt_in, "opt_in_at": c.whatsapp_opt_in_at, "opt_in_how": c.whatsapp_opt_in_how,
        "reply_window_open": window_open(&st, me.org_id, c.phone_norm.as_deref()).await?,
        "messages": rows.iter().map(|r| json!({ "id": r.0, "direction": r.1, "kind": r.2, "body": r.3, "status": r.4, "error": r.5, "at": r.6 })).collect::<Vec<_>>(),
    })))
}

#[derive(Deserialize)]
pub struct ConsentIn {
    pub opt_in: bool,
    /// How the person agreed, in HR's words.
    pub how: Option<String>,
}

pub async fn set_consent(State(st): State<AppState>, me: CurrentUser, Path(id): Path<Uuid>, Json(b): Json<ConsentIn>) -> ApiResult<Json<Value>> {
    me.require(Role::Recruiter)?;
    cand(&st, me.org_id, id).await?;
    let how: String = b.how.unwrap_or_default().trim().chars().take(300).collect();
    if b.opt_in && how.is_empty() {
        return Err(ApiError::bad_request("Say how the person agreed to WhatsApp messages, for example \"said yes on the phone on 3 Jan\"."));
    }
    sqlx::query("UPDATE candidates SET whatsapp_opt_in=$3, whatsapp_opt_in_at=CASE WHEN $3 THEN now() END, whatsapp_opt_in_how=$4, updated_at=now() WHERE id=$1 AND org_id=$2")
        .bind(id).bind(me.org_id).bind(b.opt_in).bind(if b.opt_in { Some(format!("{how} (recorded by {})", me.name)) } else { Some(how.clone()) })
        .execute(&st.pool).await?;
    audit::log(&st.pool, me.org_id, Some(me.id), if b.opt_in { "whatsapp.opt_in_recorded" } else { "whatsapp.opt_out_recorded" },
        "candidate", Some(id.to_string()), json!({ "how": how })).await?;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
pub struct TemplateIn {
    pub name: String,
    pub language: String,
    #[serde(default)]
    pub params: Vec<String>,
}

#[derive(Deserialize)]
pub struct SendIn {
    pub template: Option<TemplateIn>,
    pub text: Option<String>,
}

/// HR pressed Send. Templates need the person's agreement; free text only
/// goes within 24 hours of their last message.
pub async fn send(State(st): State<AppState>, me: CurrentUser, Path(id): Path<Uuid>, Json(b): Json<SendIn>) -> ApiResult<Json<Value>> {
    me.require(Role::Recruiter)?;
    me.require_flag("outreach.whatsapp")?;
    let a = account(&st, me.org_id).await?.filter(|a| a.enabled)
        .ok_or_else(|| ApiError::bad_request("Connect your WhatsApp Business number in Settings first."))?;
    let c = cand(&st, me.org_id, id).await?;
    let to = c.phone.as_deref().and_then(|p| wa_number(p, &me.flags.str("outreach.whatsapp_country_code")))
        .ok_or_else(|| ApiError::bad_request("This candidate has no phone number WhatsApp can use."))?;
    let open = window_open(&st, me.org_id, c.phone_norm.as_deref()).await?;
    let (payload, kind, body) = match (&b.template, &b.text) {
        (Some(t), None) => {
            if !c.whatsapp_opt_in {
                return Err(ApiError::forbidden("This person hasn't agreed to WhatsApp messages. Record how they agreed first."));
            }
            if !valid_template_name(&t.name) { return Err(ApiError::bad_request("Template names are lower-case letters, digits and _.")); }
            if !valid_language(&t.language) { return Err(ApiError::bad_request("Language looks like en, hi or en_US.")); }
            if t.params.len() > 10 { return Err(ApiError::bad_request("A template takes at most 10 fill-ins here.")); }
            let params: Vec<String> = t.params.iter().map(|p| clean_param(p)).collect();
            if params.iter().any(|p| p.is_empty()) { return Err(ApiError::bad_request("Fill in every blank of the template.")); }
            let mut tpl = json!({ "name": t.name, "language": { "code": t.language } });
            if !params.is_empty() {
                tpl["components"] = json!([{ "type": "body", "parameters": params.iter().map(|p| json!({ "type": "text", "text": p })).collect::<Vec<_>>() }]);
            }
            (json!({ "messaging_product": "whatsapp", "to": to, "type": "template", "template": tpl }), "template",
             format!("{} ({}) {}", t.name, t.language, params.join(" | ")))
        }
        (None, Some(text)) => {
            let text = text.trim();
            if text.is_empty() || text.chars().count() > 4096 { return Err(ApiError::bad_request("Write a message of up to 4,096 characters.")); }
            if !open {
                return Err(ApiError::bad_request("WhatsApp allows free text only within 24 hours of the person's last message. Send an approved template instead."));
            }
            (json!({ "messaging_product": "whatsapp", "to": to, "type": "text", "text": { "body": text, "preview_url": false } }), "text", text.to_string())
        }
        _ => return Err(ApiError::bad_request("Send either a template or a text.")),
    };
    st.limits.hit(&format!("wa-send:{}", me.id), 100, std::time::Duration::from_secs(3600))?;
    st.limits.hit(&format!("wa-send-org:{}", me.org_id), 1000, std::time::Duration::from_secs(3600))?;
    let token = crypto::decrypt(&st.secret_key, &a.access_token)?;
    let url = format!("{}/{}/messages", st.settings.whatsapp_api_url.trim_end_matches('/'), a.phone_number_id);
    let resp = st.http.post(&url).bearer_auth(token).timeout(std::time::Duration::from_secs(20)).json(&payload).send().await;
    let (status, wa_id, error) = match resp {
        Ok(r) => {
            let ok = r.status().is_success();
            let v: Value = r.json().await.unwrap_or(json!({}));
            if ok {
                ("sent", v["messages"][0]["id"].as_str().map(|s| s.chars().take(200).collect::<String>()), None)
            } else {
                ("failed", None, Some(v["error"]["message"].as_str().unwrap_or("WhatsApp refused the message.").chars().take(300).collect::<String>()))
            }
        }
        Err(_) => ("failed", None, Some("Could not reach WhatsApp.".to_string())),
    };
    let mid = Uuid::new_v4();
    sqlx::query("INSERT INTO whatsapp_messages (id, org_id, candidate_id, wa_id, direction, kind, body, wa_message_id, status, error, sent_by)
                 VALUES ($1,$2,$3,$4,'out',$5,$6,$7,$8,$9,$10)")
        .bind(mid).bind(me.org_id).bind(id).bind(&to).bind(kind).bind(&body).bind(&wa_id).bind(status).bind(&error).bind(me.id)
        .execute(&st.pool).await?;
    audit::log(&st.pool, me.org_id, Some(me.id), "whatsapp.sent", "candidate", Some(id.to_string()), json!({ "kind": kind, "status": status })).await?;
    if status == "failed" {
        return Err(ApiError::new(StatusCode::BAD_GATEWAY, "whatsapp_failed", error.unwrap_or_default()));
    }
    Ok(Json(json!({ "id": mid, "status": status })))
}

// ---------- Webhook ----------

#[derive(Deserialize)]
pub struct Verify {
    #[serde(rename = "hub.mode")]
    pub mode: Option<String>,
    #[serde(rename = "hub.verify_token")]
    pub verify_token: Option<String>,
    #[serde(rename = "hub.challenge")]
    pub challenge: Option<String>,
}

/// Meta checks the webhook once, when the admin adds it.
pub async fn verify(State(st): State<AppState>, ip: crate::limit::ClientIp, Query(q): Query<Verify>) -> ApiResult<Response> {
    st.limits.hit(&format!("wa-verify:{}", ip.0), 30, std::time::Duration::from_secs(3600))?;
    let (Some("subscribe"), Some(t), Some(ch)) = (q.mode.as_deref(), q.verify_token.as_deref(), q.challenge.as_deref()) else {
        return Err(ApiError::forbidden("Not a WhatsApp webhook check."));
    };
    if ch.is_empty() || ch.len() > 100 || !ch.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
        return Err(ApiError::bad_request("Odd challenge."));
    }
    let hit: Option<(Uuid,)> = sqlx::query_as("SELECT id FROM whatsapp_accounts WHERE verify_token=$1").bind(crate::mailoauth::hash(t)).fetch_optional(&st.pool).await?;
    if hit.is_none() { return Err(ApiError::forbidden("Wrong verify token.")); }
    Ok((StatusCode::OK, [(header::CONTENT_TYPE, "text/plain")], ch.to_string()).into_response())
}

pub async fn webhook(State(st): State<AppState>, headers: HeaderMap, body: Bytes) -> ApiResult<Json<Value>> {
    let sig = headers.get("x-hub-signature-256").and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
    if sig.is_empty() { return Err(ApiError::unauthorized()); }
    let v: Value = serde_json::from_slice(&body).map_err(|_| ApiError::bad_request("Not JSON."))?;
    // Every number named in the body must belong to an account whose app
    // secret signed it.
    let mut accounts: HashMap<String, Account> = HashMap::new();
    let changes: Vec<&Value> = v["entry"].as_array().into_iter().flatten()
        .flat_map(|e| e["changes"].as_array().into_iter().flatten()).take(100).collect();
    for ch in &changes {
        let Some(pnid) = ch["value"]["metadata"]["phone_number_id"].as_str() else { continue };
        if accounts.contains_key(pnid) { continue; }
        let a: Option<Account> = sqlx::query_as(&format!("SELECT {ACCOUNT_COLS} FROM whatsapp_accounts WHERE phone_number_id=$1"))
            .bind(pnid).fetch_optional(&st.pool).await?;
        let Some(a) = a else { continue };
        let secret = crypto::decrypt(&st.secret_key, &a.app_secret)?;
        if !signature_ok(&secret, &sig, &body) { return Err(ApiError::unauthorized()); }
        accounts.insert(pnid.to_string(), a);
    }
    for ch in changes {
        let val = &ch["value"];
        let Some(a) = val["metadata"]["phone_number_id"].as_str().and_then(|p| accounts.get(p)) else { continue };
        if !a.enabled { continue; }
        let org: (String,) = sqlx::query_as("SELECT plan FROM orgs WHERE id=$1").bind(a.org_id).fetch_one(&st.pool).await?;
        let f = flags::resolve(&st.pool, &st.flags, a.org_id, &org.0, None).await?;
        if !f.on("outreach.whatsapp") { continue; }
        crate::db::with_org(Some(a.org_id), handle_change(&st, a, val)).await?;
    }
    Ok(Json(json!({ "ok": true })))
}

async fn handle_change(st: &AppState, a: &Account, val: &Value) -> ApiResult<()> {
    let names: HashMap<&str, &str> = val["contacts"].as_array().into_iter().flatten()
        .filter_map(|c| Some((c["wa_id"].as_str()?, c["profile"]["name"].as_str()?))).collect();
    for m in val["messages"].as_array().into_iter().flatten().take(50) {
        let Some(from) = m["from"].as_str().filter(|f| f.len() <= 20 && f.chars().all(|c| c.is_ascii_digit())) else { continue };
        let kind = m["type"].as_str().unwrap_or("unknown").chars().take(20).collect::<String>();
        let text = match kind.as_str() {
            "text" => m["text"]["body"].as_str().unwrap_or(""),
            "document" => m["document"]["filename"].as_str().unwrap_or("document"),
            "button" => m["button"]["text"].as_str().unwrap_or(""),
            _ => "",
        }.chars().take(4096).collect::<String>();
        let norm = hr_core::dedupe::match_keys(None, Some(from)).1;
        let cand: Option<(Uuid,)> = match &norm {
            Some(p) => sqlx::query_as("SELECT id FROM candidates WHERE org_id=$1 AND phone_norm=$2 ORDER BY created_at LIMIT 1").bind(a.org_id).bind(p).fetch_optional(&st.pool).await?,
            None => None,
        };
        let r = sqlx::query("INSERT INTO whatsapp_messages (id, org_id, candidate_id, wa_id, direction, kind, body, wa_message_id, status)
                     VALUES ($1,$2,$3,$4,'in',$5,$6,$7,'received') ON CONFLICT (org_id, wa_message_id) DO NOTHING")
            .bind(Uuid::new_v4()).bind(a.org_id).bind(cand.map(|c| c.0)).bind(from).bind(&kind).bind(&text)
            .bind(m["id"].as_str().map(|s| s.chars().take(200).collect::<String>())).execute(&st.pool).await?;
        if r.rows_affected() == 0 { continue; } // Meta sends some messages twice.
        let word = text.trim().to_uppercase();
        if let Some(p) = &norm {
            if ["STOP", "UNSUBSCRIBE", "STOP ALL"].contains(&word.as_str()) {
                sqlx::query("UPDATE candidates SET whatsapp_opt_in=false, whatsapp_opt_in_at=NULL, whatsapp_opt_in_how='sent STOP on WhatsApp' WHERE org_id=$1 AND phone_norm=$2")
                    .bind(a.org_id).bind(p).execute(&st.pool).await?;
            } else if word == "START" {
                sqlx::query("UPDATE candidates SET whatsapp_opt_in=true, whatsapp_opt_in_at=now(), whatsapp_opt_in_how='sent START on WhatsApp' WHERE org_id=$1 AND phone_norm=$2")
                    .bind(a.org_id).bind(p).execute(&st.pool).await?;
            }
        }
        if kind == "document" {
            let fname = m["document"]["filename"].as_str().unwrap_or("resume.pdf");
            if let Some(media) = m["document"]["id"].as_str().filter(|i| i.len() <= 64 && i.chars().all(|c| c.is_ascii_alphanumeric())) {
                if hr_core::extract::is_resume_file(std::path::Path::new(fname)) {
                    worker::enqueue(st, Some(a.org_id), "whatsapp_media", json!({
                        "account_id": a.id, "media_id": media, "filename": fname.chars().take(200).collect::<String>(),
                        "wa_id": from, "name": names.get(from).map(|n| n.chars().take(100).collect::<String>()),
                    })).await?;
                }
            }
        }
    }
    for s in val["statuses"].as_array().into_iter().flatten().take(100) {
        let (Some(id), Some(status)) = (s["id"].as_str(), s["status"].as_str()) else { continue };
        if !["sent", "delivered", "read", "failed"].contains(&status) { continue; }
        let err = s["errors"][0]["title"].as_str().map(|e| e.chars().take(300).collect::<String>());
        sqlx::query("UPDATE whatsapp_messages SET status=$3, error=COALESCE($4, error) WHERE org_id=$1 AND wa_message_id=$2 AND direction='out'")
            .bind(a.org_id).bind(id).bind(status).bind(err).execute(&st.pool).await?;
    }
    Ok(())
}

/// The background job: fetch a resume someone sent on WhatsApp and add it.
pub async fn fetch_media(st: &AppState, p: &Value) -> anyhow::Result<()> {
    let aid: Uuid = p["account_id"].as_str().and_then(|v| v.parse().ok()).ok_or_else(|| anyhow!("no account"))?;
    let a: Account = sqlx::query_as(&format!("SELECT {ACCOUNT_COLS} FROM whatsapp_accounts WHERE id=$1")).bind(aid)
        .fetch_optional(&st.pool).await?.ok_or_else(|| anyhow!("the WhatsApp number was removed"))?;
    let media = p["media_id"].as_str().filter(|i| i.chars().all(|c| c.is_ascii_alphanumeric())).ok_or_else(|| anyhow!("bad media id"))?;
    let filename = p["filename"].as_str().unwrap_or("resume.pdf");
    let wa_id = p["wa_id"].as_str().unwrap_or("");
    let token = crypto::decrypt(&st.secret_key, &a.access_token)?;
    let api = st.settings.whatsapp_api_url.trim_end_matches('/');
    let info: Value = st.http.get(format!("{api}/{media}")).bearer_auth(&token).timeout(std::time::Duration::from_secs(20))
        .send().await.context("could not reach WhatsApp")?.error_for_status()?.json().await?;
    if info["file_size"].as_u64().unwrap_or(0) > MAX_MEDIA { return Err(anyhow!("the file is larger than 20 MB")); }
    let url = info["url"].as_str().filter(|u| u.starts_with("https://") || (st.settings.allow_private_network && u.starts_with("http://")))
        .ok_or_else(|| anyhow!("WhatsApp gave no file address"))?;
    let mut resp = st.http.get(url).bearer_auth(&token).timeout(std::time::Duration::from_secs(60)).send().await?.error_for_status()?;
    let mut bytes = Vec::new();
    while let Some(chunk) = resp.chunk().await? {
        bytes.extend_from_slice(&chunk);
        if bytes.len() as u64 > MAX_MEDIA { return Err(anyhow!("the file is larger than 20 MB")); }
    }
    let org: (String,) = sqlx::query_as("SELECT plan FROM orgs WHERE id=$1").bind(a.org_id).fetch_one(&st.pool).await?;
    let f = flags::resolve(&st.pool, &st.flags, a.org_id, &org.0, None).await?;
    let cx = Context {
        org_id: a.org_id, user_id: None, job_id: a.job_id, source: "whatsapp".into(), source_id: None,
        auto_merge: f.on("dedupe.auto_merge"), webhook: f.on("integrations.webhook").then(|| f.str("integrations.webhook_url")),
        consent_text: None,
    };
    let extra = hr_core::CandidateInput {
        name: p["name"].as_str().unwrap_or("").to_string(),
        phone: (!wa_id.is_empty()).then(|| format!("+{wa_id}")),
        source_ref: format!("whatsapp:{wa_id}"),
        ..Default::default()
    };
    let r = crate::db::with_org(Some(a.org_id), intake::ingest_file(st, &cx, &format!("WhatsApp · {filename}"), bytes, Some(extra))).await
        .map_err(|e| anyhow!(e.message))?;
    if let Some(cid) = r.candidate_id {
        sqlx::query("UPDATE whatsapp_messages SET candidate_id=$3 WHERE org_id=$1 AND wa_id=$2 AND candidate_id IS NULL").bind(a.org_id).bind(wa_id).bind(cid).execute(&st.pool).await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_get_the_country_code() {
        assert_eq!(wa_number("98765 43210", "91").as_deref(), Some("919876543210"));
        assert_eq!(wa_number("098765-43210", "+91").as_deref(), Some("919876543210"));
        assert_eq!(wa_number("+91 98765 43210", "91").as_deref(), Some("919876543210"));
        assert_eq!(wa_number("+1 415 555 0100", "91").as_deref(), Some("14155550100"));
        assert_eq!(wa_number("0044 20 7946 0958", "91").as_deref(), Some("442079460958"));
        assert_eq!(wa_number("12345", "91"), None);
    }

    #[test]
    fn webhook_signatures_are_checked() {
        let body = br#"{"entry":[]}"#;
        let mut mac = Hmac::<Sha256>::new_from_slice(b"s3cret").unwrap();
        mac.update(body);
        let good = format!("sha256={}", hex::encode(mac.finalize().into_bytes()));
        assert!(signature_ok("s3cret", &good, body));
        assert!(!signature_ok("other", &good, body));
        assert!(!signature_ok("s3cret", &good, br#"{"entry":[1]}"#));
        assert!(!signature_ok("s3cret", "sha1=abc", body));
        assert!(!signature_ok("s3cret", "sha256=zz", body));
    }

    #[test]
    fn template_fill_ins_follow_meta_rules() {
        assert_eq!(clean_param("a\nb\t c      d"), "a b  c    d");
        assert!(valid_template_name("interview_invite_2"));
        assert!(!valid_template_name("Interview Invite"));
        assert!(valid_language("en_US") && valid_language("hi") && !valid_language("english"));
    }
}
