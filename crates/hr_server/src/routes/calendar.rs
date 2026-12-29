//! Interviewers' own calendars (Google Calendar or Outlook), read for free
//! and busy times only, so offered interview times skip their meetings.
//!
//! Each person connects their own calendar with their own sign-in. The app
//! asks for the narrowest access each service has for this: Google's
//! `calendar.freebusy` and Microsoft's `Calendars.ReadBasic`. It reads only
//! when a time is being picked, and never sees meeting titles or guests:
//! only the busy blocks. Flag `interviews.calendar_sync`.

use crate::auth::{CurrentUser, Role};
use crate::error::{ApiError, ApiResult};
use crate::mailoauth::{self, Provider};
use crate::state::AppState;
use crate::{audit, crypto};
use anyhow::{bail, Context};
use axum::extract::{Query, State};
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use base64::Engine;
use chrono::{DateTime, Duration, Utc};
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

fn scope(p: Provider) -> &'static str {
    match p {
        Provider::Gmail => "openid email https://www.googleapis.com/auth/calendar.freebusy",
        Provider::Outlook => "offline_access https://graph.microsoft.com/Calendars.ReadBasic https://graph.microsoft.com/User.Read",
    }
}

fn parse_provider(s: &str) -> Option<Provider> {
    match s { "google" | "gmail" => Some(Provider::Gmail), "microsoft" | "outlook" => Some(Provider::Outlook), _ => None }
}

fn name(p: Provider) -> &'static str { if p == Provider::Gmail { "google" } else { "microsoft" } }

pub fn redirect_uri(st: &AppState) -> String {
    format!("{}/api/v1/public/calendar-signin/callback", st.settings.public_url.trim_end_matches('/'))
}

pub async fn mine(State(st): State<AppState>, me: CurrentUser) -> ApiResult<Json<Value>> {
    let row: Option<(String, String, Option<String>, DateTime<Utc>)> = sqlx::query_as("SELECT provider, account_email, last_error, connected_at FROM user_calendars WHERE user_id=$1")
        .bind(me.id).fetch_optional(&st.pool).await?;
    Ok(Json(json!({
        "feature_on": me.flags.on("interviews.calendar_sync"),
        "google": Provider::Gmail.configured(&st.settings),
        "microsoft": Provider::Outlook.configured(&st.settings),
        "connected": row.map(|(p, e, err, at)| json!({ "provider": p, "account_email": e, "last_error": err, "connected_at": at })),
    })))
}

#[derive(Deserialize)]
pub struct StartIn { pub provider: String }

pub async fn start(State(st): State<AppState>, me: CurrentUser, Json(b): Json<StartIn>) -> ApiResult<Json<Value>> {
    me.require(Role::Interviewer)?;
    me.require_flag("interviews.calendar_sync")?;
    let p = parse_provider(&b.provider).ok_or_else(|| ApiError::not_found("Calendar service"))?;
    if !p.configured(&st.settings) {
        return Err(ApiError::new(StatusCode::SERVICE_UNAVAILABLE, "not_set_up", "Calendar sign-in isn't set up on this server yet. The server's operator adds the app's client id and secret (see the README)."));
    }
    st.limits.hit(&format!("calendar-signin:{}", me.id), 20, std::time::Duration::from_secs(3600))?;
    let state = mailoauth::random_text(32);
    let verifier = mailoauth::random_text(48);
    sqlx::query("DELETE FROM calendar_signins WHERE user_id=$1 OR expires_at < now()").bind(me.id).execute(&st.pool).await?;
    sqlx::query("INSERT INTO calendar_signins (state_hash, org_id, user_id, provider, verifier, expires_at) VALUES ($1,$2,$3,$4,$5, now() + interval '15 minutes')")
        .bind(mailoauth::hash(&state)).bind(me.org_id).bind(me.id).bind(name(p)).bind(crypto::encrypt(&st.secret_key, &verifier)?).execute(&st.pool).await?;
    Ok(Json(json!({ "url": mailoauth::sign_in_url_for(p, &st.settings, &state, &verifier, Some(&me.email), scope(p), &redirect_uri(&st)) })))
}

#[derive(Deserialize)]
pub struct Callback { pub state: Option<String>, pub code: Option<String>, pub error: Option<String> }

fn back(st: &AppState, q: &str) -> Response {
    let to = format!("{}/settings?{q}", st.settings.public_url.trim_end_matches('/'));
    (StatusCode::FOUND, [(header::LOCATION, to), (header::CACHE_CONTROL, "no-store".to_string())]).into_response()
}

/// The email in a Google ID token that came straight from Google's token
/// endpoint over TLS (OpenID Connect allows trusting it without the signature).
fn id_token_email(t: &str) -> Option<String> {
    let payload = t.split('.').nth(1)?;
    let raw = base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(payload.trim_end_matches('=')).ok()?;
    let v: Value = serde_json::from_slice(&raw).ok()?;
    if v["email_verified"] == false { return None; }
    v["email"].as_str().filter(|e| e.len() <= 320 && e.contains('@')).map(String::from)
}

pub async fn callback(State(st): State<AppState>, Query(q): Query<Callback>) -> Response {
    let Some(state) = q.state.filter(|s| s.len() <= 200) else { return back(&st, "calendar_error=missing") };
    // The state works once.
    let row: Option<(Uuid, Uuid, String, String)> = sqlx::query_as(
        "DELETE FROM calendar_signins WHERE state_hash=$1 AND expires_at > now() RETURNING org_id, user_id, provider, verifier",
    ).bind(mailoauth::hash(&state)).fetch_optional(&st.pool).await.unwrap_or(None);
    let Some((org_id, user_id, provider, verifier)) = row else { return back(&st, "calendar_error=expired") };
    if q.error.is_some() { return back(&st, "calendar_error=refused"); }
    let Some(code) = q.code.filter(|c| !c.is_empty() && c.len() < 4096) else { return back(&st, "calendar_error=missing") };
    let p = parse_provider(&provider).unwrap_or(Provider::Gmail);
    let done = async {
        let verifier = crypto::decrypt(&st.secret_key, &verifier)?;
        let t = mailoauth::exchange_code_for(p, &st.settings, &code, &verifier, &redirect_uri(&st)).await?;
        let refresh = t.refresh.clone().context("no lasting access was given")?;
        let email = match p {
            Provider::Gmail => t.id_token.as_deref().and_then(id_token_email).context("Google didn't say which account this is")?,
            Provider::Outlook => mailoauth::account_email(p, &st.settings, &t.access).await?,
        };
        sqlx::query("INSERT INTO user_calendars (user_id, org_id, provider, account_email, refresh_token) VALUES ($1,$2,$3,$4,$5)
                     ON CONFLICT (user_id) DO UPDATE SET provider=$3, account_email=$4, refresh_token=$5, last_error=NULL, connected_at=now()")
            .bind(user_id).bind(org_id).bind(&provider).bind(&email).bind(crypto::encrypt(&st.secret_key, &refresh)?).execute(&st.pool).await?;
        audit::log(&st.pool, org_id, Some(user_id), "calendar.connected", "user", Some(user_id.to_string()), json!({ "provider": provider })).await?;
        anyhow::Ok(())
    }.await;
    match done {
        Ok(()) => back(&st, "calendar=connected"),
        Err(e) => { tracing::warn!(error = %e, "calendar sign-in failed"); back(&st, "calendar_error=failed") }
    }
}

pub async fn disconnect(State(st): State<AppState>, me: CurrentUser) -> ApiResult<Json<Value>> {
    let row: Option<(String, String)> = sqlx::query_as("DELETE FROM user_calendars WHERE user_id=$1 RETURNING provider, refresh_token").bind(me.id).fetch_optional(&st.pool).await?;
    if let Some((p, enc)) = row {
        if let (Some(p), Ok(rt)) = (parse_provider(&p), crypto::decrypt(&st.secret_key, &enc)) {
            let _ = mailoauth::revoke(p, &st.settings, &rt).await;
        }
        audit::log(&st.pool, me.org_id, Some(me.id), "calendar.disconnected", "user", Some(me.id.to_string()), json!({})).await?;
    }
    Ok(Json(json!({ "ok": true })))
}

/// Busy blocks between two times from one person's connected calendar.
async fn busy_for(st: &AppState, org: Uuid, user_id: Uuid, from: DateTime<Utc>, to: DateTime<Utc>) -> anyhow::Result<Option<Vec<(DateTime<Utc>, DateTime<Utc>)>>> {
    let row: Option<(String, String, String)> = sqlx::query_as("SELECT provider, account_email, refresh_token FROM user_calendars WHERE user_id=$1 AND org_id=$2").bind(user_id).bind(org).fetch_optional(&st.pool).await?;
    let Some((provider, email, enc)) = row else { return Ok(None) };
    let p = parse_provider(&provider).context("unknown calendar")?;
    let rt = crypto::decrypt(&st.secret_key, &enc)?;
    let result = async {
        let t = mailoauth::refresh_for(p, &st.settings, &rt, scope(p)).await?;
        if let Some(new_rt) = &t.refresh {
            sqlx::query("UPDATE user_calendars SET refresh_token=$2 WHERE user_id=$1").bind(user_id).bind(crypto::encrypt(&st.secret_key, new_rt)?).execute(&st.pool).await?;
        }
        let c = mailoauth::client()?;
        let fmt = |d: DateTime<Utc>| d.to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
        let mut out = vec![];
        match p {
            Provider::Gmail => {
                let url = format!("{}/calendar/v3/freeBusy", st.settings.google_calendar_api_url.trim_end_matches('/'));
                let r = c.post(url).bearer_auth(&t.access).json(&json!({ "timeMin": fmt(from), "timeMax": fmt(to), "items": [{ "id": "primary" }] })).send().await?;
                if !r.status().is_success() { bail!("Google Calendar answered {}", r.status()); }
                let v: Value = r.json().await?;
                for b in v["calendars"]["primary"]["busy"].as_array().into_iter().flatten().take(500) {
                    if let (Some(s), Some(e)) = (b["start"].as_str(), b["end"].as_str()) {
                        if let (Ok(s), Ok(e)) = (DateTime::parse_from_rfc3339(s), DateTime::parse_from_rfc3339(e)) { out.push((s.into(), e.into())); }
                    }
                }
            }
            Provider::Outlook => {
                let url = format!("{}/v1.0/me/calendar/getSchedule", st.settings.graph_api_url.trim_end_matches('/'));
                let body = json!({ "schedules": [email], "startTime": { "dateTime": from.naive_utc().to_string(), "timeZone": "UTC" },
                                   "endTime": { "dateTime": to.naive_utc().to_string(), "timeZone": "UTC" }, "availabilityViewInterval": 30 });
                let r = c.post(url).bearer_auth(&t.access).header("Prefer", "outlook.timezone=\"UTC\"").json(&body).send().await?;
                if !r.status().is_success() { bail!("Outlook answered {}", r.status()); }
                let v: Value = r.json().await?;
                for it in v["value"][0]["scheduleItems"].as_array().into_iter().flatten().take(500) {
                    if it["status"].as_str() == Some("free") { continue; }
                    let parse = |x: &Value| x["dateTime"].as_str().and_then(|d| chrono::NaiveDateTime::parse_from_str(d.split('.').next().unwrap_or(d), "%Y-%m-%dT%H:%M:%S").ok()).map(|n| n.and_utc());
                    if let (Some(s), Some(e)) = (parse(&it["start"]), parse(&it["end"])) { out.push((s, e)); }
                }
            }
        }
        anyhow::Ok(out)
    }.await;
    let err = result.as_ref().err().map(|e| e.to_string().chars().take(200).collect::<String>());
    sqlx::query("UPDATE user_calendars SET last_error=$2 WHERE user_id=$1").bind(user_id).bind(&err).execute(&st.pool).await?;
    result.map(Some)
}

/// Whether any of these people is busy on their own calendar at any time in
/// [start, end). People with no calendar connected (or one that can't be
/// read just now) count as free; the caller says so.
pub struct Busy { pub blocks: Vec<(DateTime<Utc>, DateTime<Utc>)>, pub unread: Vec<Uuid> }

pub async fn busy_blocks(st: &AppState, f: &crate::flags::Resolved, org: Uuid, users: &[Uuid], from: DateTime<Utc>, to: DateTime<Utc>) -> Busy {
    let mut b = Busy { blocks: vec![], unread: vec![] };
    if !f.on("interviews.calendar_sync") || to <= from || to - from > Duration::days(62) { return b; }
    for u in users.iter().take(20) {
        match busy_for(st, org, *u, from, to).await {
            Ok(Some(x)) => b.blocks.extend(x),
            Ok(None) => {}
            Err(_) => b.unread.push(*u),
        }
    }
    b
}

pub fn clashes(b: &Busy, start: DateTime<Utc>, end: DateTime<Utc>) -> bool {
    b.blocks.iter().any(|(s, e)| *s < end && *e > start)
}

#[derive(Deserialize)]
pub struct BusyIn { pub user_ids: Vec<Uuid>, pub from: DateTime<Utc>, pub to: DateTime<Utc> }

/// Busy blocks for people in the company, for the scheduling screen.
/// Only start and end times, never what the meetings are.
pub async fn busy(State(st): State<AppState>, me: CurrentUser, Json(b): Json<BusyIn>) -> ApiResult<Json<Value>> {
    me.require(Role::Recruiter)?;
    me.require_flag("interviews.calendar_sync")?;
    st.limits.hit(&format!("calendar-busy:{}", me.id), 60, std::time::Duration::from_secs(3600))?;
    if b.to <= b.from || b.to - b.from > Duration::days(31) { return Err(ApiError::bad_request("Pick up to 31 days.")); }
    let ids: Vec<(Uuid, String)> = sqlx::query_as("SELECT id, name FROM users WHERE org_id=$1 AND id = ANY($2) AND active").bind(me.org_id).bind(&b.user_ids).fetch_all(&st.pool).await?;
    let mut people = vec![];
    for (id, name) in ids.iter().take(20) {
        let r = busy_for(&st, me.org_id, *id, b.from, b.to).await;
        people.push(match r {
            Ok(Some(x)) => json!({ "user_id": id, "name": name, "connected": true, "busy": x.iter().map(|(s, e)| json!({ "start": s, "end": e })).collect::<Vec<_>>() }),
            Ok(None) => json!({ "user_id": id, "name": name, "connected": false, "busy": [] }),
            Err(_) => json!({ "user_id": id, "name": name, "connected": true, "error": "Their calendar couldn't be read just now.", "busy": [] }),
        });
    }
    Ok(Json(json!({ "people": people })))
}

pub async fn clear_stale(st: &AppState) -> anyhow::Result<()> {
    sqlx::query("DELETE FROM calendar_signins WHERE expires_at < now()").execute(&st.pool).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn google_id_token_email() {
        let enc = |v: Value| format!("x.{}.y", base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(v.to_string()));
        assert_eq!(id_token_email(&enc(json!({"email": "a@b.com", "email_verified": true}))).as_deref(), Some("a@b.com"));
        assert_eq!(id_token_email(&enc(json!({"email": "a@b.com", "email_verified": false}))), None);
        assert_eq!(id_token_email("not a token"), None);
    }
}
