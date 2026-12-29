//! Connecting a Gmail or Outlook mailbox by signing in with Google or
//! Microsoft, instead of an app password.
//!
//! 1. An admin presses Connect: `POST /intake/mail-signin/{provider}/start`
//!    gives the sign-in address. The state in it is random, kept only as a
//!    hash, works once and for 15 minutes.
//! 2. Google or Microsoft sends the browser back to
//!    `/public/mail-signin/callback`. The server swaps the code for tokens
//!    (with the PKCE verifier) and notes which mailbox it is, but connects
//!    nothing yet.
//! 3. The app shows "Connect jobs@acme.com?" and the same admin, signed in,
//!    confirms with `POST /intake/mail-signin/{id}/finish`. So a sign-in link
//!    sent to someone else can't connect their mailbox to another company.

use crate::auth::{CurrentUser, Role};
use crate::error::{ApiError, ApiResult};
use crate::mailoauth::{self, Provider};
use crate::state::AppState;
use crate::{audit, crypto, intake};
use axum::extract::{Path, Query, State};
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

pub async fn providers(State(st): State<AppState>, me: CurrentUser) -> ApiResult<Json<Value>> {
    me.require(Role::Admin)?;
    let on = me.flags.on("intake.mail_signin");
    Ok(Json(json!({
        "gmail": on && Provider::Gmail.configured(&st.settings),
        "outlook": on && Provider::Outlook.configured(&st.settings),
    })))
}

#[derive(Deserialize)]
pub struct Start {
    pub name: Option<String>,
    pub job_id: Option<Uuid>,
    /// A Gmail label or Outlook folder to read; empty reads the inbox.
    pub folder: Option<String>,
}

pub async fn start(State(st): State<AppState>, me: CurrentUser, Path(provider): Path<String>, Json(b): Json<Start>) -> ApiResult<Json<Value>> {
    me.require(Role::Admin)?;
    me.require_flag("intake.mail_signin")?;
    let p = Provider::parse(&provider).ok_or_else(|| ApiError::not_found("Mail service"))?;
    if !p.configured(&st.settings) {
        return Err(ApiError::new(StatusCode::SERVICE_UNAVAILABLE, "not_set_up",
            format!("{} sign-in isn't set up on this server yet. The server's operator adds the app's client id and secret (see the README).", if p == Provider::Gmail { "Google" } else { "Microsoft" })));
    }
    st.limits.hit(&format!("mail-signin:{}", me.id), 20, std::time::Duration::from_secs(3600))?;
    if let Some(j) = b.job_id { intake::load_job(&st, me.org_id, j).await?; }
    let state = mailoauth::random_text(32);
    let verifier = mailoauth::random_text(48);
    let id = Uuid::new_v4();
    let name = b.name.as_deref().map(str::trim).filter(|n| !n.is_empty()).unwrap_or(if p == Provider::Gmail { "Gmail" } else { "Outlook" }).chars().take(100).collect::<String>();
    sqlx::query("INSERT INTO mail_signins (id, org_id, user_id, provider, state_hash, verifier, name, job_id, folder, expires_at)
                 VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9, now() + interval '15 minutes')")
        .bind(id).bind(me.org_id).bind(me.id).bind(p.as_str()).bind(mailoauth::hash(&state))
        .bind(crypto::encrypt(&st.secret_key, &verifier)?).bind(&name).bind(b.job_id)
        .bind(mailoauth::clean_folder(b.folder.as_deref().unwrap_or(""))).execute(&st.pool).await?;
    Ok(Json(json!({ "url": mailoauth::sign_in_url(p, &st.settings, &state, &verifier, None), "expires_in": 900 })))
}

#[derive(Deserialize)]
pub struct Callback {
    pub state: Option<String>,
    pub code: Option<String>,
    pub error: Option<String>,
}

fn back_to_app(st: &AppState, q: &str) -> Response {
    let to = format!("{}/intake?{q}", st.settings.public_url.trim_end_matches('/'));
    (StatusCode::FOUND, [(header::LOCATION, to), (header::CACHE_CONTROL, "no-store".to_string())]).into_response()
}

/// Google or Microsoft sends the browser here. Nothing is connected yet.
pub async fn callback(State(st): State<AppState>, Query(q): Query<Callback>) -> Response {
    let Some(state) = q.state.filter(|s| s.len() <= 200) else { return back_to_app(&st, "mail_signin_error=missing") };
    // The state works once: it is swapped for a value nobody knows.
    let row: Option<(Uuid, String, String)> = sqlx::query_as(
        "UPDATE mail_signins SET state_hash = $2 WHERE state_hash = $1 AND status = 'started' AND expires_at > now() RETURNING id, provider, verifier",
    ).bind(mailoauth::hash(&state)).bind(mailoauth::hash(&mailoauth::random_text(32))).fetch_optional(&st.pool).await.unwrap_or(None);
    let Some((id, provider, verifier)) = row else { return back_to_app(&st, "mail_signin_error=expired") };
    if q.error.is_some() { return back_to_app(&st, "mail_signin_error=refused"); }
    let Some(code) = q.code.filter(|c| !c.is_empty() && c.len() < 4096) else { return back_to_app(&st, "mail_signin_error=missing") };
    let p = Provider::parse(&provider).unwrap_or(Provider::Gmail);
    let done = async {
        let verifier = crypto::decrypt(&st.secret_key, &verifier)?;
        let t = mailoauth::exchange_code(p, &st.settings, &code, &verifier).await?;
        let refresh = t.refresh.ok_or_else(|| anyhow::anyhow!("no lasting access was given"))?;
        let email = mailoauth::account_email(p, &st.settings, &t.access).await?;
        sqlx::query("UPDATE mail_signins SET status='signed_in', account_email=$2, refresh_token=$3, expires_at = now() + interval '15 minutes' WHERE id=$1")
            .bind(id).bind(&email).bind(crypto::encrypt(&st.secret_key, &refresh)?).execute(&st.pool).await?;
        anyhow::Ok(())
    }.await;
    match done {
        Ok(()) => back_to_app(&st, &format!("mail_signin={id}")),
        Err(e) => {
            tracing::warn!(error = %e, "mail sign-in failed");
            back_to_app(&st, "mail_signin_error=failed")
        }
    }
}

async fn pending(st: &AppState, me: &CurrentUser, id: Uuid) -> ApiResult<(String, String, String, Option<Uuid>, String, String)> {
    sqlx::query_as(
        "SELECT provider, account_email, name, job_id, folder, refresh_token FROM mail_signins
         WHERE id=$1 AND org_id=$2 AND user_id=$3 AND status='signed_in' AND expires_at > now()",
    ).bind(id).bind(me.org_id).bind(me.id).fetch_optional(&st.pool).await?
        .ok_or_else(|| ApiError::not_found("Mailbox sign-in (it may have expired; connect again)"))
}

/// What the confirmation screen shows.
pub async fn show(State(st): State<AppState>, me: CurrentUser, Path(id): Path<Uuid>) -> ApiResult<Json<Value>> {
    me.require(Role::Admin)?;
    let (provider, email, name, job, folder, _) = pending(&st, &me, id).await?;
    Ok(Json(json!({ "id": id, "provider": provider, "account_email": email, "name": name, "job_id": job, "folder": folder })))
}

pub async fn finish(State(st): State<AppState>, me: CurrentUser, Path(id): Path<Uuid>) -> ApiResult<Json<Value>> {
    me.require(Role::Admin)?;
    me.require_flag("intake.mail_signin")?;
    let (provider, email, name, job, folder, refresh) = pending(&st, &me, id).await?;
    let mut tx = st.pool.begin().await?;
    let r = sqlx::query("UPDATE mail_signins SET status='done', refresh_token=NULL WHERE id=$1 AND status='signed_in'").bind(id).execute(&mut *tx).await?;
    if r.rows_affected() == 0 { return Err(ApiError::not_found("Mailbox sign-in")); }
    let source = Uuid::new_v4();
    let cfg = json!({ "email": email, "folder": folder, "refresh_token": refresh });
    sqlx::query("INSERT INTO intake_sources (id, org_id, kind, name, config, job_id) VALUES ($1,$2,$3,$4,$5,$6)")
        .bind(source).bind(me.org_id).bind(&provider).bind(&name).bind(&cfg).bind(job).execute(&mut *tx).await?;
    tx.commit().await?;
    audit::log(&st.pool, me.org_id, Some(me.id), "intake_source.created", "intake_source", Some(source.to_string()), json!({ "kind": provider, "mailbox": email })).await?;
    Ok(Json(json!({ "id": source, "kind": provider, "account_email": email })))
}

/// Clear away sign-ins that were never finished.
pub async fn clear_stale(st: &AppState) -> anyhow::Result<()> {
    sqlx::query("DELETE FROM mail_signins WHERE expires_at < now() - interval '1 hour' OR status = 'done'").execute(&st.pool).await?;
    Ok(())
}
