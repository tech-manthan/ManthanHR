//! Passwords, sign-in sessions and roles.

use crate::error::{ApiError, ApiResult};
use crate::flags::{self, Resolved};
use crate::state::AppState;
use argon2::password_hash::{rand_core::OsRng, PasswordHash, PasswordHasher, PasswordVerifier, SaltString};
use argon2::Argon2;
use axum::extract::FromRequestParts;
use axum::http::request::Parts;
use rand::RngCore;
use serde::Serialize;
use sha2::{Digest, Sha256};
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    Viewer = 1,
    Interviewer = 2,
    Recruiter = 3,
    Admin = 4,
    Owner = 5,
}

impl Role {
    pub fn parse(s: &str) -> Option<Role> {
        Some(match s {
            "viewer" => Role::Viewer,
            "interviewer" => Role::Interviewer,
            "recruiter" => Role::Recruiter,
            "admin" => Role::Admin,
            "owner" => Role::Owner,
            _ => return None,
        })
    }
    pub fn as_str(self) -> &'static str {
        match self {
            Role::Viewer => "viewer",
            Role::Interviewer => "interviewer",
            Role::Recruiter => "recruiter",
            Role::Admin => "admin",
            Role::Owner => "owner",
        }
    }
}

pub fn hash_password(pw: &str) -> anyhow::Result<String> {
    let salt = SaltString::generate(&mut OsRng);
    Argon2::default()
        .hash_password(pw.as_bytes(), &salt)
        .map(|h| h.to_string())
        .map_err(|e| anyhow::anyhow!("hash failed: {e}"))
}

/// A real Argon2 hash of a random password nobody knows. Sign-in checks
/// against it when the email has no account, so a wrong email takes as long
/// as a wrong password and the timing doesn't reveal who has an account.
pub fn dummy_hash() -> &'static str {
    static H: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    H.get_or_init(|| {
        let mut raw = [0u8; 24];
        rand::thread_rng().fill_bytes(&mut raw);
        hash_password(&hex::encode(raw)).expect("argon2 works")
    })
}

pub fn verify_password(pw: &str, hash: &str) -> bool {
    PasswordHash::new(hash).map(|h| Argon2::default().verify_password(pw.as_bytes(), &h).is_ok()).unwrap_or(false)
}

pub fn check_password_rules(pw: &str) -> ApiResult<()> {
    if pw.chars().count() < 10 {
        return Err(ApiError::bad_request("Use a password of at least 10 characters."));
    }
    Ok(())
}

pub fn token_hash(token: &str) -> String {
    hex::encode(Sha256::digest(token.as_bytes()))
}

/// Start a session and return the bearer token. Only its hash is stored.
pub async fn new_session(st: &AppState, user_id: Uuid) -> ApiResult<String> {
    let mut raw = [0u8; 32];
    rand::thread_rng().fill_bytes(&mut raw);
    let token = format!("hrs_{}", hex::encode(raw));
    sqlx::query("INSERT INTO sessions (token_hash, user_id, expires_at) VALUES ($1, $2, now() + make_interval(hours => $3))")
        .bind(token_hash(&token))
        .bind(user_id)
        .bind(st.settings.session_hours as i32)
        .execute(&st.pool)
        .await?;
    Ok(token)
}

pub async fn end_session(st: &AppState, token: &str) -> ApiResult<()> {
    sqlx::query("DELETE FROM sessions WHERE token_hash = $1").bind(token_hash(token)).execute(&st.pool).await?;
    Ok(())
}

/// The signed-in person, with their company and resolved flags.
#[derive(Debug, Clone)]
pub struct CurrentUser {
    pub id: Uuid,
    pub org_id: Uuid,
    pub email: String,
    pub name: String,
    pub role: Role,
    pub plan: String,
    pub token: String,
    pub flags: Resolved,
}

impl CurrentUser {
    pub fn require(&self, min: Role) -> ApiResult<()> {
        if self.role >= min {
            Ok(())
        } else {
            Err(ApiError::forbidden(format!("This needs the {} role or higher.", min.as_str())))
        }
    }
    pub fn require_flag(&self, key: &str) -> ApiResult<()> {
        if self.flags.on(key) { Ok(()) } else { Err(ApiError::feature_off(key)) }
    }
}

/// A team member as if they were signed in, for work done on their behalf
/// (such as an interview a candidate booked from the times they offered).
pub async fn as_user(st: &AppState, user: Uuid) -> ApiResult<CurrentUser> {
    let row: Option<(Uuid, Uuid, String, String, String, String)> = sqlx::query_as(
        "SELECT u.id, u.org_id, u.email, u.name, u.role, o.plan FROM users u JOIN orgs o ON o.id=u.org_id WHERE u.id=$1 AND u.active")
        .bind(user).fetch_optional(&st.pool).await?;
    let (id, org_id, email, name, role, plan) = row.ok_or_else(|| ApiError::bad_request("The person who offered these times is no longer on the team."))?;
    let flags = crate::flags::resolve(&st.pool, &st.flags, org_id, &plan, Some(id)).await?;
    Ok(CurrentUser { id, org_id, email, name, role: Role::parse(&role).unwrap_or(Role::Viewer), plan, token: String::new(), flags })
}

/// The company a session token belongs to, if it is current. Used before
/// a request runs, to tell the database which company's rows it may see.
pub async fn session_org(pool: &sqlx::PgPool, token: &str) -> Option<Uuid> {
    if token.len() > 200 { return None; }
    if token.starts_with("hra_") {
        return sqlx::query_as::<_, (Uuid,)>("SELECT org_id FROM agency_sessions WHERE token_hash = $1 AND expires_at > now()")
            .bind(token_hash(token)).fetch_optional(pool).await.ok().flatten().map(|r| r.0);
    }
    if !token.starts_with("hrs_") { return None; }
    sqlx::query_as::<_, (Uuid,)>(
        "SELECT u.org_id FROM sessions s JOIN users u ON u.id = s.user_id WHERE s.token_hash = $1 AND s.expires_at > now() AND u.active",
    ).bind(token_hash(token)).fetch_optional(pool).await.ok().flatten().map(|r| r.0)
}

fn bearer(parts: &Parts) -> Option<String> {
    let h = parts.headers.get(axum::http::header::AUTHORIZATION)?.to_str().ok()?;
    h.strip_prefix("Bearer ").map(|t| t.trim().to_string())
}

impl FromRequestParts<AppState> for CurrentUser {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, st: &AppState) -> Result<Self, Self::Rejection> {
        let token = bearer(parts).ok_or_else(ApiError::unauthorized)?;
        let row: Option<(Uuid, Uuid, String, String, String, String)> = sqlx::query_as(
            "SELECT u.id, u.org_id, u.email, u.name, u.role, o.plan
             FROM sessions s JOIN users u ON u.id = s.user_id JOIN orgs o ON o.id = u.org_id
             WHERE s.token_hash = $1 AND s.expires_at > now() AND u.active",
        )
        .bind(token_hash(&token))
        .fetch_optional(&st.pool)
        .await?;
        let (id, org_id, email, name, role, plan) = row.ok_or_else(ApiError::unauthorized)?;
        let role = Role::parse(&role).ok_or_else(ApiError::unauthorized)?;
        let flags = flags::resolve(&st.pool, &st.flags, org_id, &plan, Some(id)).await?;
        // A company that requires two-step sign-in lets people who haven't set
        // it up reach only the setup screens.
        if flags.on("security.two_step_required") {
            let path = parts.extensions.get::<axum::extract::OriginalUri>().map(|u| u.0.path().to_string()).unwrap_or_else(|| parts.uri.path().to_string());
            if !crate::routes::twostep::allowed_before_setup(&path) && !crate::routes::twostep::is_on(st, id).await? {
                return Err(ApiError::new(axum::http::StatusCode::FORBIDDEN, "two_step_setup_needed", "Your company requires two-step sign-in. Set it up to carry on."));
            }
        }
        Ok(CurrentUser { id, org_id, email, name, role, plan, token, flags })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passwords() {
        let h = hash_password("correct horse battery").unwrap();
        assert!(verify_password("correct horse battery", &h));
        assert!(!verify_password("wrong", &h));
        assert!(Role::Owner > Role::Admin && Role::Admin > Role::Recruiter);
        assert!(dummy_hash().starts_with("$argon2"));
        assert!(!verify_password("", dummy_hash()) && !verify_password("correct horse battery", dummy_hash()));
    }
}
