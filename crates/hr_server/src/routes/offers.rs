//! Offer letters: templates with fields such as salary and joining date,
//! approval before anything goes out, and the candidate's answer.
//!
//! Sending an offer happens only when HR presses Send:
//! - with an e-signature service connected (Leegality, DocuSign, or an
//!   adapter such as an n8n workflow), the letter goes there and the
//!   service asks the candidate to sign. Its callback, signed with the
//!   connection's secret, records signed or declined;
//! - otherwise the app makes a private link for HR to send on, where the
//!   candidate reads the letter and accepts or declines it themselves.

use crate::auth::{CurrentUser, Role};
use crate::error::{ApiError, ApiResult};
use crate::state::AppState;
use crate::{audit, crypto};
use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::HeaderMap;
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Map, Value};
use uuid::Uuid;

const VIEW_DAYS: i32 = 30;

/// Fill `{{field}}` blanks. Unknown blanks stay as they are, so HR sees
/// what is missing.
pub fn render(body: &str, fields: &Map<String, Value>) -> String {
    let mut out = String::with_capacity(body.len());
    let mut rest = body;
    while let Some(start) = rest.find("{{") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        match after.find("}}") {
            Some(end) => {
                let key = after[..end].trim();
                match fields.get(key) {
                    Some(Value::String(s)) => out.push_str(s),
                    Some(Value::Number(n)) => out.push_str(&n.to_string()),
                    _ => { out.push_str("{{"); out.push_str(&after[..end]); out.push_str("}}"); }
                }
                rest = &after[end + 2..];
            }
            None => { out.push_str(&rest[start..]); rest = ""; }
        }
    }
    out.push_str(rest);
    out
}

/// Blanks still empty in a letter.
pub fn missing(letter: &str) -> Vec<String> {
    let mut v = vec![];
    let mut rest = letter;
    while let Some(s) = rest.find("{{") {
        let after = &rest[s + 2..];
        let Some(e) = after.find("}}") else { break };
        let k = after[..e].trim().to_string();
        if !k.is_empty() && k.len() <= 40 && !v.contains(&k) { v.push(k); }
        rest = &after[e + 2..];
    }
    v
}

fn clean_fields(v: Option<Value>) -> ApiResult<Map<String, Value>> {
    let Some(Value::Object(m)) = v else { return Ok(Map::new()) };
    if m.len() > 40 { return Err(ApiError::bad_request("At most 40 fields.")); }
    let mut out = Map::new();
    for (k, v) in m {
        if k.is_empty() || k.len() > 40 || !k.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_') {
            return Err(ApiError::bad_request("Field names are lower-case letters, digits and _."));
        }
        let s = match v {
            Value::String(s) => s,
            Value::Number(n) => n.to_string(),
            Value::Null => continue,
            _ => return Err(ApiError::bad_request("Field values are text or numbers.")),
        };
        out.insert(k, Value::String(s.chars().take(2000).collect()));
    }
    Ok(out)
}

// ---------- Templates ----------

pub async fn list_templates(State(st): State<AppState>, me: CurrentUser) -> ApiResult<Json<Value>> {
    me.require(Role::Recruiter)?;
    let rows: Vec<(Uuid, String, String)> = sqlx::query_as("SELECT id, name, body FROM offer_templates WHERE org_id=$1 ORDER BY name").bind(me.org_id).fetch_all(&st.pool).await?;
    Ok(Json(json!({ "templates": rows.iter().map(|r| json!({ "id": r.0, "name": r.1, "body": r.2, "blanks": missing(&r.2) })).collect::<Vec<_>>() })))
}

#[derive(Deserialize)]
pub struct TemplateIn {
    pub name: String,
    pub body: String,
}

fn check_template(b: &TemplateIn) -> ApiResult<(String, String)> {
    let name: String = b.name.trim().chars().take(120).collect();
    if name.is_empty() { return Err(ApiError::bad_request("Name the template.")); }
    if b.body.trim().is_empty() || b.body.len() > 50_000 { return Err(ApiError::bad_request("Write the letter (up to 50,000 characters).")); }
    Ok((name, b.body.clone()))
}

pub async fn create_template(State(st): State<AppState>, me: CurrentUser, Json(b): Json<TemplateIn>) -> ApiResult<Json<Value>> {
    me.require(Role::Admin)?;
    me.require_flag("offers.letters")?;
    let (name, body) = check_template(&b)?;
    let id = Uuid::new_v4();
    sqlx::query("INSERT INTO offer_templates (id, org_id, name, body) VALUES ($1,$2,$3,$4)").bind(id).bind(me.org_id).bind(&name).bind(&body).execute(&st.pool).await?;
    audit::log(&st.pool, me.org_id, Some(me.id), "offer_template.added", "offer_template", Some(id.to_string()), json!({ "name": name })).await?;
    Ok(Json(json!({ "id": id })))
}

pub async fn update_template(State(st): State<AppState>, me: CurrentUser, Path(id): Path<Uuid>, Json(b): Json<TemplateIn>) -> ApiResult<Json<Value>> {
    me.require(Role::Admin)?;
    let (name, body) = check_template(&b)?;
    let r = sqlx::query("UPDATE offer_templates SET name=$3, body=$4 WHERE id=$1 AND org_id=$2").bind(id).bind(me.org_id).bind(&name).bind(&body).execute(&st.pool).await?;
    if r.rows_affected() == 0 { return Err(ApiError::not_found("Offer template")); }
    Ok(Json(json!({ "ok": true })))
}

pub async fn delete_template(State(st): State<AppState>, me: CurrentUser, Path(id): Path<Uuid>) -> ApiResult<Json<Value>> {
    me.require(Role::Admin)?;
    let r = sqlx::query("DELETE FROM offer_templates WHERE id=$1 AND org_id=$2").bind(id).bind(me.org_id).execute(&st.pool).await?;
    if r.rows_affected() == 0 { return Err(ApiError::not_found("Offer template")); }
    Ok(Json(json!({ "ok": true })))
}

// ---------- Offers ----------

#[derive(sqlx::FromRow)]
struct OfferRow {
    id: Uuid,
    application_id: Uuid,
    fields: Value,
    letter: String,
    status: String,
    esign_ref: Option<String>,
    response_note: Option<String>,
    responded_at: Option<chrono::DateTime<chrono::Utc>>,
    created_at: chrono::DateTime<chrono::Utc>,
    updated_at: chrono::DateTime<chrono::Utc>,
}
const OFFER_COLS: &str = "id, application_id, fields, letter, status, esign_ref, response_note, responded_at, created_at, updated_at";

fn offer_json(o: &OfferRow) -> Value {
    json!({ "id": o.id, "application_id": o.application_id, "fields": o.fields, "letter": o.letter, "status": o.status,
            "blanks": missing(&o.letter), "with_esign": o.esign_ref.is_some(), "response_note": o.response_note,
            "responded_at": o.responded_at, "created_at": o.created_at, "updated_at": o.updated_at })
}

async fn load(st: &AppState, org: Uuid, id: Uuid) -> ApiResult<OfferRow> {
    sqlx::query_as(&format!("SELECT {OFFER_COLS} FROM offers WHERE id=$1 AND org_id=$2")).bind(id).bind(org)
        .fetch_optional(&st.pool).await?.ok_or_else(|| ApiError::not_found("Offer"))
}

/// The fields every letter can use, from the application.
async fn base_fields(st: &AppState, org: Uuid, app: Uuid) -> ApiResult<Map<String, Value>> {
    let r: Option<(String, String, Option<String>, String)> = sqlx::query_as(
        "SELECT c.name, j.title, j.location, o.name FROM applications a JOIN candidates c ON c.id=a.candidate_id JOIN jobs j ON j.id=a.job_id
         JOIN orgs o ON o.id=a.org_id WHERE a.id=$1 AND a.org_id=$2")
        .bind(app).bind(org).fetch_optional(&st.pool).await?;
    let (name, title, loc, company) = r.ok_or_else(|| ApiError::not_found("Application"))?;
    let mut m = Map::new();
    m.insert("candidate_name".into(), json!(name));
    m.insert("first_name".into(), json!(name.split_whitespace().next().unwrap_or(&name)));
    m.insert("job_title".into(), json!(title));
    m.insert("company".into(), json!(company));
    if let Some(l) = loc { m.insert("location".into(), json!(l)); }
    m.insert("date".into(), json!(chrono::Utc::now().format("%-d %B %Y").to_string()));
    Ok(m)
}

pub async fn list_for_application(State(st): State<AppState>, me: CurrentUser, Path(app): Path<Uuid>) -> ApiResult<Json<Value>> {
    me.require(Role::Recruiter)?;
    let rows: Vec<OfferRow> = sqlx::query_as(&format!("SELECT {OFFER_COLS} FROM offers WHERE application_id=$1 AND org_id=$2 ORDER BY created_at DESC"))
        .bind(app).bind(me.org_id).fetch_all(&st.pool).await?;
    Ok(Json(json!({ "feature_on": me.flags.on("offers.letters"), "needs_approval": me.flags.on("approvals.offers"),
                    "offers": rows.iter().map(offer_json).collect::<Vec<_>>() })))
}

#[derive(Deserialize)]
pub struct OfferIn {
    pub template_id: Option<Uuid>,
    pub letter: Option<String>,
    pub fields: Option<Value>,
}

pub async fn create(State(st): State<AppState>, me: CurrentUser, Path(app): Path<Uuid>, Json(b): Json<OfferIn>) -> ApiResult<Json<Value>> {
    me.require(Role::Recruiter)?;
    me.require_flag("offers.letters")?;
    let mut fields = base_fields(&st, me.org_id, app).await?;
    for (k, v) in clean_fields(b.fields)? { fields.insert(k, v); }
    let body = match (b.template_id, &b.letter) {
        (Some(t), _) => sqlx::query_as::<_, (String,)>("SELECT body FROM offer_templates WHERE id=$1 AND org_id=$2").bind(t).bind(me.org_id)
            .fetch_optional(&st.pool).await?.ok_or_else(|| ApiError::not_found("Offer template"))?.0,
        (None, Some(l)) if !l.trim().is_empty() && l.len() <= 50_000 => l.clone(),
        _ => return Err(ApiError::bad_request("Pick a template or write the letter.")),
    };
    let id = Uuid::new_v4();
    sqlx::query("INSERT INTO offers (id, org_id, application_id, template_id, fields, letter, created_by) VALUES ($1,$2,$3,$4,$5,$6,$7)")
        .bind(id).bind(me.org_id).bind(app).bind(b.template_id).bind(Value::Object(fields.clone())).bind(render(&body, &fields)).bind(me.id)
        .execute(&st.pool).await?;
    audit::log(&st.pool, me.org_id, Some(me.id), "offer.drafted", "offer", Some(id.to_string()), json!({ "application_id": app })).await?;
    Ok(Json(offer_json(&load(&st, me.org_id, id).await?)))
}

pub async fn update(State(st): State<AppState>, me: CurrentUser, Path(id): Path<Uuid>, Json(b): Json<OfferIn>) -> ApiResult<Json<Value>> {
    me.require(Role::Recruiter)?;
    let o = load(&st, me.org_id, id).await?;
    if o.status != "draft" { return Err(ApiError::conflict("Only a draft can be changed. Withdraw it and make a new one.")); }
    let mut fields = match o.fields { Value::Object(m) => m, _ => Map::new() };
    for (k, v) in clean_fields(b.fields)? { fields.insert(k, v); }
    let letter = match b.letter { Some(l) if !l.trim().is_empty() && l.len() <= 50_000 => l, Some(_) => return Err(ApiError::bad_request("Write the letter.")), None => o.letter };
    sqlx::query("UPDATE offers SET fields=$3, letter=$4, updated_at=now() WHERE id=$1 AND org_id=$2")
        .bind(id).bind(me.org_id).bind(Value::Object(fields.clone())).bind(render(&letter, &fields)).execute(&st.pool).await?;
    Ok(Json(offer_json(&load(&st, me.org_id, id).await?)))
}

pub async fn withdraw(State(st): State<AppState>, me: CurrentUser, Path(id): Path<Uuid>) -> ApiResult<Json<Value>> {
    me.require(Role::Recruiter)?;
    let r = sqlx::query("UPDATE offers SET status='withdrawn', view_hash=NULL, updated_at=now() WHERE id=$1 AND org_id=$2 AND status NOT IN ('accepted','signed','declined','withdrawn')")
        .bind(id).bind(me.org_id).execute(&st.pool).await?;
    if r.rows_affected() == 0 { return Err(ApiError::conflict("This offer can't be withdrawn now.")); }
    sqlx::query("UPDATE approvals SET status='cancelled', decided_at=now() WHERE org_id=$1 AND kind='offer' AND subject_id=$2 AND status='pending'").bind(me.org_id).bind(id).execute(&st.pool).await?;
    audit::log(&st.pool, me.org_id, Some(me.id), "offer.withdrawn", "offer", Some(id.to_string()), json!({})).await?;
    Ok(Json(json!({ "ok": true })))
}

/// HR pressed Send.
pub async fn send(State(st): State<AppState>, me: CurrentUser, Path(id): Path<Uuid>) -> ApiResult<Json<Value>> {
    me.require(Role::Recruiter)?;
    me.require_flag("offers.letters")?;
    let o = load(&st, me.org_id, id).await?;
    let ready = o.status == "approved" || (o.status == "draft" && !me.flags.on("approvals.offers"));
    if !ready {
        return Err(ApiError::conflict(if o.status == "draft" || o.status == "pending_approval" { "This offer needs its approvals first." } else { "This offer was already sent or closed." }));
    }
    let blanks = missing(&o.letter);
    if !blanks.is_empty() { return Err(ApiError::bad_request(format!("Fill in these blanks first: {}.", blanks.join(", ")))); }
    st.limits.hit(&format!("offer-send:{}", me.org_id), 200, std::time::Duration::from_secs(3600))?;
    let (name, email): (String, Option<String>) = sqlx::query_as(
        "SELECT c.name, c.email FROM applications a JOIN candidates c ON c.id=a.candidate_id WHERE a.id=$1 AND a.org_id=$2")
        .bind(o.application_id).bind(me.org_id).fetch_one(&st.pool).await?;
    let conn: Option<(String, String, Option<String>)> = sqlx::query_as("SELECT provider, endpoint, api_key FROM esign_connections WHERE org_id=$1")
        .bind(me.org_id).fetch_optional(&st.pool).await?;
    if let Some((provider, endpoint, key)) = conn {
        let email = email.ok_or_else(|| ApiError::bad_request("The e-signature service needs the candidate's email address."))?;
        let body = json!({
            "reference": o.id, "title": format!("Offer letter for {name}"), "document_text": o.letter,
            "signer": { "name": name, "email": email },
            "callback_url": format!("{}/api/v1/public/esign/callback", st.settings.public_url.trim_end_matches('/')),
            "provider": provider,
        });
        let mut req = st.http.post(&endpoint).timeout(std::time::Duration::from_secs(30)).json(&body);
        if let Some(k) = key { req = req.bearer_auth(crypto::decrypt(&st.secret_key, &k)?); }
        let resp = req.send().await.map_err(|_| ApiError::new(axum::http::StatusCode::BAD_GATEWAY, "esign_failed", "Couldn't reach the e-signature service."))?;
        if !resp.status().is_success() {
            return Err(ApiError::new(axum::http::StatusCode::BAD_GATEWAY, "esign_failed", format!("The e-signature service answered {}.", resp.status())));
        }
        let v: Value = resp.json().await.unwrap_or(json!({}));
        let ext = v["id"].as_str().map(|s| s.chars().take(200).collect::<String>())
            .ok_or_else(|| ApiError::new(axum::http::StatusCode::BAD_GATEWAY, "esign_failed", "The e-signature service gave no document id."))?;
        let url = v["sign_url"].as_str().filter(|u| u.starts_with("https://") && u.len() < 1000).map(String::from);
        sqlx::query("UPDATE offers SET status='sent', esign_ref=$3, esign_url=$4, updated_at=now() WHERE id=$1 AND org_id=$2")
            .bind(id).bind(me.org_id).bind(&ext).bind(&url).execute(&st.pool).await?;
        audit::log(&st.pool, me.org_id, Some(me.id), "offer.sent", "offer", Some(id.to_string()), json!({ "via": provider })).await?;
        return Ok(Json(json!({ "status": "sent", "via": "esign" })));
    }
    let token = format!("hro_{}", crate::mailoauth::random_text(32));
    sqlx::query("UPDATE offers SET status='sent', view_hash=$3, view_expires=now() + make_interval(days => $4), updated_at=now() WHERE id=$1 AND org_id=$2")
        .bind(id).bind(me.org_id).bind(crate::mailoauth::hash(&token)).bind(VIEW_DAYS).execute(&st.pool).await?;
    audit::log(&st.pool, me.org_id, Some(me.id), "offer.sent", "offer", Some(id.to_string()), json!({ "via": "link" })).await?;
    Ok(Json(json!({
        "status": "sent", "via": "link",
        "link": format!("{}/offer#{token}", st.settings.public_url.trim_end_matches('/')),
        "expires_in_days": VIEW_DAYS,
    })))
}

// ---------- The candidate's side ----------

async fn by_token(st: &AppState, token: &str) -> ApiResult<(Uuid, Uuid, String, String)> {
    if !token.starts_with("hro_") || token.len() > 200 { return Err(ApiError::not_found("Offer")); }
    let r: Option<(Uuid, Uuid, String, String)> = sqlx::query_as(
        "SELECT id, org_id, status, letter FROM offers WHERE view_hash=$1 AND view_expires > now()")
        .bind(crate::mailoauth::hash(token)).fetch_optional(&st.pool).await?;
    r.ok_or_else(|| ApiError::not_found("Offer"))
}

#[derive(Deserialize)]
pub struct TokenIn {
    pub token: String,
}

pub async fn public_view(State(st): State<AppState>, ip: crate::limit::ClientIp, Json(b): Json<TokenIn>) -> ApiResult<Json<Value>> {
    st.limits.hit(&format!("offer-view:{}", ip.0), 60, std::time::Duration::from_secs(3600))?;
    let (_, org, status, letter) = by_token(&st, &b.token).await?;
    let (company, color): (String, String) = sqlx::query_as("SELECT name, brand_color FROM orgs WHERE id=$1").bind(org).fetch_one(&st.pool).await?;
    Ok(Json(json!({ "company": company, "brand_color": color, "letter": letter, "status": status })))
}

#[derive(Deserialize)]
pub struct Respond {
    pub token: String,
    pub accept: bool,
    /// The person types their full name to accept.
    pub full_name: Option<String>,
    pub note: Option<String>,
}

pub async fn public_respond(State(st): State<AppState>, ip: crate::limit::ClientIp, Json(b): Json<Respond>) -> ApiResult<Json<Value>> {
    st.limits.hit(&format!("offer-view:{}", ip.0), 60, std::time::Duration::from_secs(3600))?;
    let (id, org, status, _) = by_token(&st, &b.token).await?;
    if status != "sent" { return Err(ApiError::conflict("This offer has already been answered or withdrawn.")); }
    let note: String = b.note.unwrap_or_default().trim().chars().take(1000).collect();
    let (status, note) = if b.accept {
        let n: String = b.full_name.unwrap_or_default().trim().chars().take(120).collect();
        if n.chars().count() < 2 { return Err(ApiError::bad_request("Type your full name to accept.")); }
        ("accepted", format!("Accepted online; typed name: {n}{}", if note.is_empty() { String::new() } else { format!(". Note: {note}") }))
    } else {
        ("declined", if note.is_empty() { "Declined online".to_string() } else { format!("Declined online. Note: {note}") })
    };
    sqlx::query("UPDATE offers SET status=$2, response_note=$3, responded_at=now(), updated_at=now() WHERE id=$1 AND status='sent'")
        .bind(id).bind(status).bind(&note).execute(&st.pool).await?;
    audit::log(&st.pool, org, None, &format!("offer.{status}"), "offer", Some(id.to_string()), json!({ "ip": ip.0 })).await?;
    Ok(Json(json!({ "status": status })))
}

// ---------- E-signature service ----------

pub async fn get_esign(State(st): State<AppState>, me: CurrentUser) -> ApiResult<Json<Value>> {
    me.require(Role::Admin)?;
    let c: Option<(String, String, bool)> = sqlx::query_as("SELECT provider, endpoint, api_key IS NOT NULL FROM esign_connections WHERE org_id=$1").bind(me.org_id).fetch_optional(&st.pool).await?;
    Ok(Json(json!({
        "connected": c.is_some(), "provider": c.as_ref().map(|c| c.0.clone()), "endpoint": c.as_ref().map(|c| c.1.clone()), "has_key": c.map(|c| c.2),
        "callback_url": format!("{}/api/v1/public/esign/callback", st.settings.public_url.trim_end_matches('/')),
    })))
}

#[derive(Deserialize)]
pub struct EsignIn {
    pub provider: String,
    pub endpoint: String,
    pub api_key: Option<String>,
}

pub async fn put_esign(State(st): State<AppState>, me: CurrentUser, Json(b): Json<EsignIn>) -> ApiResult<Json<Value>> {
    me.require(Role::Admin)?;
    me.require_flag("offers.letters")?;
    if !["leegality", "docusign", "webhook"].contains(&b.provider.as_str()) { return Err(ApiError::bad_request("Pick Leegality, DocuSign or a webhook.")); }
    let endpoint = b.endpoint.trim().to_string();
    let u = url::Url::parse(&endpoint).map_err(|_| ApiError::bad_request("That isn't a web address."))?;
    if u.scheme() != "https" && !(st.settings.allow_private_network && u.scheme() == "http") { return Err(ApiError::bad_request("The address must start with https://.")); }
    let (host, port) = crate::net::url_host(&endpoint).map_err(|e| ApiError::bad_request(format!("Address: {e}.")))?;
    crate::net::check_host(&host, port, st.settings.allow_private_network).await.map_err(|e| ApiError::bad_request(format!("Address: {e}.")))?;
    let key = match b.api_key.as_deref().map(str::trim).filter(|k| !k.is_empty()) { Some(k) => Some(crypto::encrypt(&st.secret_key, k)?), None => None };
    let secret = crate::mailoauth::random_text(32);
    sqlx::query("INSERT INTO esign_connections (id, org_id, provider, endpoint, api_key, webhook_secret) VALUES ($1,$2,$3,$4,$5,$6)
                 ON CONFLICT (org_id) DO UPDATE SET provider=EXCLUDED.provider, endpoint=EXCLUDED.endpoint, api_key=COALESCE(EXCLUDED.api_key, esign_connections.api_key), webhook_secret=EXCLUDED.webhook_secret")
        .bind(Uuid::new_v4()).bind(me.org_id).bind(&b.provider).bind(&endpoint).bind(key).bind(crypto::encrypt(&st.secret_key, &secret)?)
        .execute(&st.pool).await?;
    audit::log(&st.pool, me.org_id, Some(me.id), "esign.connected", "esign", None, json!({ "provider": b.provider })).await?;
    Ok(Json(json!({ "ok": true, "callback_secret": secret })))
}

pub async fn delete_esign(State(st): State<AppState>, me: CurrentUser) -> ApiResult<Json<Value>> {
    me.require(Role::Admin)?;
    sqlx::query("DELETE FROM esign_connections WHERE org_id=$1").bind(me.org_id).execute(&st.pool).await?;
    Ok(Json(json!({ "ok": true })))
}

/// The e-signature service (or its adapter) reports back:
/// `{"reference": "<offer id>", "id": "<its document id>", "status": "signed" | "declined"}`
/// with `X-Signature: sha256=<hmac of the body with the callback secret>`.
pub async fn callback(State(st): State<AppState>, headers: HeaderMap, body: Bytes) -> ApiResult<Json<Value>> {
    let sig = headers.get("x-signature").and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
    let v: Value = serde_json::from_slice(&body).map_err(|_| ApiError::bad_request("Not JSON."))?;
    let offer: Uuid = v["reference"].as_str().and_then(|s| s.parse().ok()).ok_or_else(|| ApiError::bad_request("No reference."))?;
    let row: Option<(Uuid, Option<String>, String, String)> = sqlx::query_as(
        "SELECT o.org_id, o.esign_ref, o.status, c.webhook_secret FROM offers o JOIN esign_connections c ON c.org_id=o.org_id WHERE o.id=$1")
        .bind(offer).fetch_optional(&st.pool).await?;
    let Some((org, ext, status, secret)) = row else { return Err(ApiError::unauthorized()) };
    let secret = crypto::decrypt(&st.secret_key, &secret)?;
    if !crate::routes::whatsapp::signature_ok(&secret, &sig, &body) { return Err(ApiError::unauthorized()); }
    if ext.as_deref() != v["id"].as_str() { return Err(ApiError::bad_request("That document isn't this offer's.")); }
    let new = match v["status"].as_str() { Some("signed") => "signed", Some("declined") => "declined", _ => return Ok(Json(json!({ "ok": true }))) };
    if status != "sent" { return Ok(Json(json!({ "ok": true }))); }
    sqlx::query("UPDATE offers SET status=$2, response_note=$3, responded_at=now(), updated_at=now() WHERE id=$1")
        .bind(offer).bind(new).bind(if new == "signed" { "Signed through the e-signature service" } else { "Declined through the e-signature service" })
        .execute(&st.pool).await?;
    audit::log(&st.pool, org, None, &format!("offer.{new}"), "offer", Some(offer.to_string()), json!({ "via": "esign" })).await?;
    Ok(Json(json!({ "ok": true })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn letters_fill_known_blanks_and_keep_the_rest() {
        let mut f = Map::new();
        f.insert("candidate_name".into(), json!("Asha Rao"));
        f.insert("ctc".into(), json!("18,00,000"));
        let out = render("Dear {{ candidate_name }}, your CTC is ₹{{ctc}} from {{joining_date}}. {{", &f);
        assert_eq!(out, "Dear Asha Rao, your CTC is ₹18,00,000 from {{joining_date}}. {{");
        assert_eq!(missing(&out), vec!["joining_date".to_string()]);
    }

    #[test]
    fn field_names_are_plain() {
        assert!(clean_fields(Some(json!({"ctc": "10"}))).is_ok());
        assert!(clean_fields(Some(json!({"<b>": "10"}))).is_err());
        assert!(clean_fields(Some(json!({"x": {"y": 1}}))).is_err());
    }
}
