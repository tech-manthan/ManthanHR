//! Two-step sign-in: after the password, a code from an authenticator app
//! or one of ten one-time recovery codes.
//!
//! Flags: `security.two_step` lets people turn it on; with
//! `security.two_step_required`, a signed-in person who hasn't set it up
//! can only reach the setup screens (see `auth::CurrentUser`).

use crate::auth::{self, CurrentUser, Role};
use crate::error::{ApiError, ApiResult};
use crate::mailoauth::{hash, random_text};
use crate::state::AppState;
use crate::{audit, crypto, totp};
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};
use std::time::Duration;
use uuid::Uuid;

const CHALLENGE_MINUTES: i64 = 5;
const CHALLENGE_TRIES: i32 = 5;

/// Whether this person has two-step sign-in turned on.
pub async fn is_on(st: &AppState, user_id: Uuid) -> ApiResult<bool> {
    Ok(sqlx::query_scalar::<_, i64>("SELECT count(*) FROM user_totp WHERE user_id=$1 AND confirmed_at IS NOT NULL")
        .bind(user_id).fetch_one(&st.pool).await? > 0)
}

/// Called by login once the password is right: a short-lived challenge
/// instead of a session.
pub async fn challenge(st: &AppState, user_id: Uuid) -> ApiResult<String> {
    let token = format!("hr2_{}", random_text(32));
    sqlx::query("DELETE FROM login_challenges WHERE user_id=$1 OR expires_at < now()").bind(user_id).execute(&st.pool).await?;
    sqlx::query("INSERT INTO login_challenges (token_hash, user_id, org_id, expires_at) SELECT $1, id, org_id, now() + make_interval(mins => $2) FROM users WHERE id=$3")
        .bind(hash(&token)).bind(CHALLENGE_MINUTES as i32).bind(user_id).execute(&st.pool).await?;
    Ok(token)
}

/// Check a code (or a recovery code) for a person, using it up.
async fn use_code(st: &AppState, user_id: Uuid, code: &str) -> ApiResult<Option<&'static str>> {
    let row: Option<(String, i64)> = sqlx::query_as("SELECT secret_enc, last_step FROM user_totp WHERE user_id=$1 AND confirmed_at IS NOT NULL")
        .bind(user_id).fetch_optional(&st.pool).await?;
    let Some((enc, last)) = row else { return Ok(None) };
    let secret = crypto::decrypt(&st.secret_key, &enc).map_err(|_| ApiError::bad_request("Two-step sign-in can't be read on this server."))?;
    if let Some(step) = totp::check(&secret, code, totp::step_now(), last.max(0) as u64) {
        // Only the request that moves last_step forward wins, so a code can't be replayed in a race.
        let n = sqlx::query("UPDATE user_totp SET last_step=$1 WHERE user_id=$2 AND last_step < $1").bind(step as i64).bind(user_id).execute(&st.pool).await?.rows_affected();
        return Ok((n == 1).then_some("app"));
    }
    let rc = totp::normalise_recovery(code);
    if rc.len() == 10 {
        let n = sqlx::query("UPDATE user_recovery_codes SET used_at=now() WHERE user_id=$1 AND code_hash=$2 AND used_at IS NULL")
            .bind(user_id).bind(code_hash(st, &rc)).execute(&st.pool).await?.rows_affected();
        if n == 1 { return Ok(Some("recovery")); }
    }
    Ok(None)
}

#[derive(Deserialize)]
pub struct Verify { pub challenge: String, pub code: String }

/// The second step of signing in.
pub async fn verify(State(st): State<AppState>, ip: crate::limit::ClientIp, Json(b): Json<Verify>) -> ApiResult<Json<Value>> {
    st.limits.hit(&format!("two-step-ip:{}", ip.0), 30, Duration::from_secs(15 * 60))?;
    let wrong = || ApiError::new(StatusCode::UNAUTHORIZED, "bad_code", "That code is wrong or has expired. Sign in again if this keeps happening.");
    // Count the try before checking, so parallel guesses all count.
    let row: Option<(Uuid, i32)> = sqlx::query_as(
        "UPDATE login_challenges SET tries = tries + 1 WHERE token_hash=$1 AND expires_at > now() AND tries < $2 RETURNING user_id, tries",
    ).bind(hash(b.challenge.trim())).bind(CHALLENGE_TRIES).fetch_optional(&st.pool).await?;
    let Some((user_id, _)) = row else { return Err(wrong()) };
    st.limits.hit(&format!("two-step:{user_id}"), 10, Duration::from_secs(15 * 60))?;
    let Some(how) = use_code(&st, user_id, &b.code).await? else { return Err(wrong()) };
    sqlx::query("DELETE FROM login_challenges WHERE token_hash=$1").bind(hash(b.challenge.trim())).execute(&st.pool).await?;
    let (org_id, active): (Uuid, bool) = sqlx::query_as("SELECT org_id, active FROM users WHERE id=$1").bind(user_id).fetch_one(&st.pool).await?;
    if !active { return Err(ApiError::forbidden("This account has been switched off by your company's admin.")); }
    if how == "recovery" {
        audit::log(&st.pool, org_id, Some(user_id), "user.two_step.recovery_used", "user", Some(user_id.to_string()), json!({})).await?;
    }
    let token = auth::new_session(&st, user_id).await?;
    let left: i64 = sqlx::query_scalar("SELECT count(*) FROM user_recovery_codes WHERE user_id=$1 AND used_at IS NULL").bind(user_id).fetch_one(&st.pool).await?;
    Ok(Json(json!({ "token": token, "recovery_codes_left": left })))
}

pub async fn status(State(st): State<AppState>, me: CurrentUser) -> ApiResult<Json<Value>> {
    let left: i64 = sqlx::query_scalar("SELECT count(*) FROM user_recovery_codes WHERE user_id=$1 AND used_at IS NULL").bind(me.id).fetch_one(&st.pool).await?;
    Ok(Json(json!({
        "available": me.flags.on("security.two_step") || me.flags.on("security.two_step_required"),
        "required": me.flags.on("security.two_step_required"),
        "on": is_on(&st, me.id).await?,
        "recovery_codes_left": left,
    })))
}

/// Start setting it up: a new secret for the app, not yet in use.
pub async fn setup(State(st): State<AppState>, me: CurrentUser) -> ApiResult<Json<Value>> {
    if !(me.flags.on("security.two_step") || me.flags.on("security.two_step_required")) {
        return Err(ApiError::forbidden("Two-step sign-in isn't turned on for your company."));
    }
    if is_on(&st, me.id).await? {
        return Err(ApiError::new(StatusCode::CONFLICT, "already_on", "Two-step sign-in is already on. Turn it off first to move it to a new app."));
    }
    let secret = totp::new_secret();
    let enc = crypto::encrypt(&st.secret_key, &secret).map_err(|e| ApiError::bad_request(e.to_string()))?;
    sqlx::query("INSERT INTO user_totp (user_id, org_id, secret_enc) VALUES ($1,$2,$3) ON CONFLICT (user_id) DO UPDATE SET secret_enc=$3, confirmed_at=NULL, last_step=0, created_at=now()")
        .bind(me.id).bind(me.org_id).bind(&enc).execute(&st.pool).await?;
    Ok(Json(json!({ "secret": secret, "otpauth_url": totp::otpauth_url("ManthanHR", &me.email, &secret) })))
}

#[derive(Deserialize)]
pub struct Confirm { pub code: String }

/// The first code from the app turns it on, and gives the recovery codes once.
pub async fn confirm(State(st): State<AppState>, me: CurrentUser, Json(b): Json<Confirm>) -> ApiResult<Json<Value>> {
    st.limits.hit(&format!("two-step-setup:{}", me.id), 10, Duration::from_secs(15 * 60))?;
    let row: Option<(String,)> = sqlx::query_as("SELECT secret_enc FROM user_totp WHERE user_id=$1 AND confirmed_at IS NULL").bind(me.id).fetch_optional(&st.pool).await?;
    let Some((enc,)) = row else { return Err(ApiError::bad_request("Start the setup first.")) };
    let secret = crypto::decrypt(&st.secret_key, &enc).map_err(|_| ApiError::bad_request("Start the setup again."))?;
    let Some(step) = totp::check(&secret, &b.code, totp::step_now(), 0) else {
        return Err(ApiError::bad_request("That code didn't match. Check the phone's clock is right and try the newest code."));
    };
    let codes = totp::recovery_codes();
    let mut tx = st.pool.begin().await?;
    sqlx::query("UPDATE user_totp SET confirmed_at=now(), last_step=$1 WHERE user_id=$2").bind(step as i64).bind(me.id).execute(&mut *tx).await?;
    sqlx::query("DELETE FROM user_recovery_codes WHERE user_id=$1").bind(me.id).execute(&mut *tx).await?;
    for c in &codes {
        sqlx::query("INSERT INTO user_recovery_codes (user_id, org_id, code_hash) VALUES ($1,$2,$3)").bind(me.id).bind(me.org_id).bind(code_hash(&st, &totp::normalise_recovery(c))).execute(&mut *tx).await?;
    }
    // Other devices signed in with the password alone are signed out.
    sqlx::query("DELETE FROM sessions WHERE user_id=$1 AND token_hash <> $2").bind(me.id).bind(auth::token_hash(&me.token)).execute(&mut *tx).await?;
    audit::log(&mut *tx, me.org_id, Some(me.id), "user.two_step.on", "user", Some(me.id.to_string()), json!({})).await?;
    tx.commit().await?;
    Ok(Json(json!({ "on": true, "recovery_codes": codes })))
}

#[derive(Deserialize)]
pub struct Off { pub password: String, pub code: String }

pub async fn turn_off(State(st): State<AppState>, me: CurrentUser, Json(b): Json<Off>) -> ApiResult<Json<Value>> {
    st.limits.hit(&format!("two-step-off:{}", me.id), 10, Duration::from_secs(15 * 60))?;
    if me.flags.on("security.two_step_required") {
        return Err(ApiError::forbidden("Your company requires two-step sign-in, so it can't be turned off."));
    }
    let (ph,): (String,) = sqlx::query_as("SELECT password_hash FROM users WHERE id=$1").bind(me.id).fetch_one(&st.pool).await?;
    if !auth::verify_password(&b.password, &ph) { return Err(ApiError::bad_request("Your password is wrong.")); }
    if use_code(&st, me.id, &b.code).await?.is_none() { return Err(ApiError::bad_request("That code is wrong.")); }
    remove(&st, me.org_id, me.id, Some(me.id), "user.two_step.off").await?;
    Ok(Json(json!({ "on": false })))
}

async fn remove(st: &AppState, org_id: Uuid, user_id: Uuid, by: Option<Uuid>, what: &str) -> ApiResult<()> {
    let mut tx = st.pool.begin().await?;
    sqlx::query("DELETE FROM user_totp WHERE user_id=$1").bind(user_id).execute(&mut *tx).await?;
    sqlx::query("DELETE FROM user_recovery_codes WHERE user_id=$1").bind(user_id).execute(&mut *tx).await?;
    sqlx::query("DELETE FROM login_challenges WHERE user_id=$1").bind(user_id).execute(&mut *tx).await?;
    audit::log(&mut *tx, org_id, by, what, "user", Some(user_id.to_string()), json!({})).await?;
    tx.commit().await?;
    Ok(())
}

/// An admin clears it for someone who lost their phone and recovery codes.
/// Their sessions end, so they sign in again with the password and set it up.
pub async fn admin_reset(State(st): State<AppState>, me: CurrentUser, Path(id): Path<Uuid>) -> ApiResult<Json<Value>> {
    me.require(Role::Admin)?;
    let target: Option<(String,)> = sqlx::query_as("SELECT role FROM users WHERE id=$1 AND org_id=$2").bind(id).bind(me.org_id).fetch_optional(&st.pool).await?;
    let (role,) = target.ok_or_else(|| ApiError::not_found("User"))?;
    // Only the owner can reset the owner.
    if role == "owner" && me.role != Role::Owner { return Err(ApiError::forbidden("Only the owner can do this for the owner.")); }
    if id == me.id { return Err(ApiError::bad_request("Turn your own off from your settings.")); }
    remove(&st, me.org_id, id, Some(me.id), "user.two_step.reset_by_admin").await?;
    sqlx::query("DELETE FROM sessions WHERE user_id=$1").bind(id).execute(&st.pool).await?;
    Ok(Json(json!({ "ok": true })))
}

/// Paths a person who must set up two-step sign-in can still use.
pub fn allowed_before_setup(path: &str) -> bool {
    let p = path.strip_prefix("/api/v1").unwrap_or(path);
    matches!(p, "/auth/two-step" | "/auth/two-step/setup" | "/auth/two-step/confirm" | "/bootstrap" | "/auth/logout")
}

/// Recovery codes are kept as a keyed hash, so a copy of the database alone
/// isn't enough to try guesses offline.
fn code_hash(st: &AppState, code: &str) -> String {
    use hmac::{Hmac, Mac};
    let mut m = Hmac::<sha2::Sha256>::new_from_slice(&st.secret_key).expect("any key length");
    m.update(b"recovery-code:");
    m.update(code.as_bytes());
    hex::encode(m.finalize().into_bytes())
}

#[cfg(test)]
mod tests {
    #[test]
    fn only_the_setup_screens_answer_before_setup() {
        use super::allowed_before_setup as ok;
        assert!(ok("/api/v1/auth/two-step/setup") && ok("/api/v1/bootstrap") && ok("/auth/logout"));
        assert!(!ok("/api/v1/jobs") && !ok("/api/v1/auth/two-step/off") && !ok("/api/v1/candidates/auth/two-step"));
        assert!(!ok("/api/v1/auth/two-step/../../jobs"));
    }
}
