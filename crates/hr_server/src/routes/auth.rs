use crate::audit;
use crate::auth::{self, check_password_rules, CurrentUser, Role};
use crate::error::{ApiError, ApiResult};
use crate::rows::{OrgRow, ORG_COLS};
use crate::state::AppState;
use axum::extract::State;
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

#[derive(Deserialize)]
pub struct Signup {
    pub company: String,
    pub name: String,
    pub email: String,
    pub password: String,
}

pub fn slugify(s: &str) -> String {
    let mut out = String::new();
    for c in s.to_lowercase().chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c);
        } else if !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
    }
    let out = out.trim_matches('-').to_string();
    if out.is_empty() { "company".into() } else { out.chars().take(40).collect() }
}

pub fn valid_email(e: &str) -> bool {
    hr_core::parse::clean_email(e).is_some()
}

pub async fn signup(State(st): State<AppState>, ip: crate::limit::ClientIp, Json(b): Json<Signup>) -> ApiResult<Json<Value>> {
    if !st.settings.open_signup {
        return Err(ApiError::forbidden("New company sign-up is closed on this server. Ask the administrator for an account."));
    }
    if st.settings.signup_first_only {
        let any: Option<Uuid> = sqlx::query_scalar("SELECT id FROM orgs LIMIT 1").fetch_optional(&st.pool).await?;
        if any.is_some() {
            return Err(ApiError::forbidden("This server already has its company. Ask the administrator for an account."));
        }
    }
    st.limits.hit(&format!("signup:{}", ip.0), 10, std::time::Duration::from_secs(60 * 60))?;
    let email = b.email.trim().to_lowercase();
    if b.company.trim().is_empty() || b.name.trim().is_empty() {
        return Err(ApiError::bad_request("Company name and your name are needed."));
    }
    if !valid_email(&email) {
        return Err(ApiError::bad_request("That email address doesn't look right."));
    }
    check_password_rules(&b.password)?;
    let taken: Option<(Uuid,)> = sqlx::query_as("SELECT id FROM users WHERE email = $1").bind(&email).fetch_optional(&st.pool).await?;
    if taken.is_some() {
        return Err(ApiError::conflict("An account with that email already exists. Try signing in."));
    }

    let base = slugify(&b.company);
    let mut slug = base.clone();
    for n in 2..200 {
        let used: Option<(Uuid,)> = sqlx::query_as("SELECT id FROM orgs WHERE slug=$1").bind(&slug).fetch_optional(&st.pool).await?;
        if used.is_none() { break; }
        slug = format!("{base}-{n}");
    }
    let org_id = Uuid::new_v4();
    let user_id = Uuid::new_v4();
    let hash = auth::hash_password(&b.password)?;
    let consent = default_consent(b.company.trim());

    let mut tx = st.pool.begin().await?;
    sqlx::query("INSERT INTO orgs (id, name, slug, privacy_email, consent_text) VALUES ($1,$2,$3,$4,$5)")
        .bind(org_id).bind(b.company.trim()).bind(&slug).bind(&email).bind(&consent)
        .execute(&mut *tx).await?;
    sqlx::query("INSERT INTO users (id, org_id, email, name, password_hash, role) VALUES ($1,$2,$3,$4,$5,'owner')")
        .bind(user_id).bind(org_id).bind(&email).bind(b.name.trim()).bind(&hash)
        .execute(&mut *tx).await?;
    audit::log(&mut *tx, org_id, Some(user_id), "org.created", "org", Some(org_id.to_string()), json!({ "slug": slug })).await?;
    tx.commit().await?;

    let token = auth::new_session(&st, user_id).await?;
    Ok(Json(json!({ "token": token, "org_id": org_id, "slug": slug })))
}

pub fn default_consent(company: &str) -> String {
    format!(
        "By applying, you agree that {company} may store and use your resume and contact details to consider you for this and similar roles. \
         We keep them for up to 12 months and then delete them. You can ask us at any time to see, correct or delete your data. \
         (Digital Personal Data Protection Act, 2023)"
    )
}

#[derive(Deserialize)]
pub struct Login {
    pub email: String,
    pub password: String,
}

pub async fn login(State(st): State<AppState>, ip: crate::limit::ClientIp, Json(b): Json<Login>) -> ApiResult<Json<Value>> {
    let email = b.email.trim().to_lowercase();
    // Slow down password guessing: per account and per address.
    let key = format!("login:{email}");
    st.limits.hit(&key, 10, std::time::Duration::from_secs(15 * 60))?;
    st.limits.hit(&format!("login-ip:{}", ip.0), 50, std::time::Duration::from_secs(15 * 60))?;
    let row: Option<(Uuid, String, bool)> = sqlx::query_as("SELECT id, password_hash, active FROM users WHERE email=$1").bind(&email).fetch_optional(&st.pool).await?;
    // Same answer whether the email exists or not.
    let bad = || ApiError::new(axum::http::StatusCode::UNAUTHORIZED, "bad_login", "Email or password is wrong.");
    let Some((id, hash, active)) = row else {
        let _ = auth::verify_password(&b.password, auth::dummy_hash());
        return Err(bad());
    };
    if !auth::verify_password(&b.password, &hash) {
        return Err(bad());
    }
    if !active {
        return Err(ApiError::forbidden("This account has been switched off by your company's admin."));
    }
    st.limits.clear(&key);
    // With two-step sign-in on, the password only earns a short-lived challenge.
    if super::twostep::is_on(&st, id).await? {
        return Ok(Json(json!({ "two_step": true, "challenge": super::twostep::challenge(&st, id).await? })));
    }
    let token = auth::new_session(&st, id).await?;
    Ok(Json(json!({ "token": token })))
}

pub async fn logout(State(st): State<AppState>, me: CurrentUser) -> ApiResult<Json<Value>> {
    auth::end_session(&st, &me.token).await?;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
pub struct ChangePassword {
    pub current: String,
    pub new: String,
}

pub async fn change_password(State(st): State<AppState>, me: CurrentUser, Json(b): Json<ChangePassword>) -> ApiResult<Json<Value>> {
    // Someone holding a stolen session shouldn't get unlimited guesses at the password.
    st.limits.hit(&format!("password:{}", me.id), 10, std::time::Duration::from_secs(15 * 60))?;
    let (hash,): (String,) = sqlx::query_as("SELECT password_hash FROM users WHERE id=$1").bind(me.id).fetch_one(&st.pool).await?;
    if !auth::verify_password(&b.current, &hash) {
        return Err(ApiError::bad_request("Your current password is wrong."));
    }
    check_password_rules(&b.new)?;
    let mut tx = st.pool.begin().await?;
    sqlx::query("UPDATE users SET password_hash=$1 WHERE id=$2").bind(auth::hash_password(&b.new)?).bind(me.id).execute(&mut *tx).await?;
    // Sign out every other device.
    sqlx::query("DELETE FROM sessions WHERE user_id=$1").bind(me.id).execute(&mut *tx).await?;
    audit::log(&mut *tx, me.org_id, Some(me.id), "user.password_changed", "user", Some(me.id.to_string()), json!({})).await?;
    tx.commit().await?;
    let token = auth::new_session(&st, me.id).await?;
    Ok(Json(json!({ "token": token })))
}

/// Everything a screen needs to draw itself: who you are, your company,
/// and every flag and config value as it applies to you.
pub async fn bootstrap(State(st): State<AppState>, me: CurrentUser) -> ApiResult<Json<Value>> {
    let org: OrgRow = sqlx::query_as(&format!("SELECT {ORG_COLS} FROM orgs WHERE id=$1")).bind(me.org_id).fetch_one(&st.pool).await?;
    let stages = me.flags.list("pipeline.stages");
    let two_step = super::twostep::is_on(&st, me.id).await?;
    Ok(Json(json!({
        "api_version": 1,
        "user": { "id": me.id, "email": me.email, "name": me.name, "role": me.role.as_str(), "two_step": two_step,
                  "two_step_setup_needed": me.flags.on("security.two_step_required") && !two_step },
        "org": org,
        "flags": me.flags.values,
        "stages": stages,
        "roles": ["owner", "admin", "recruiter", "interviewer", "viewer"],
        "permissions": {
            "manage_company": me.role >= Role::Admin,
            "manage_jobs": me.role >= Role::Recruiter,
            "move_candidates": me.role >= Role::Recruiter,
            "export": me.role >= Role::Recruiter,
            "erase_candidates": me.role >= Role::Admin,
            "view_audit": me.role >= Role::Admin,
        },
        "careers_url": format!("{}/careers/{}", st.settings.public_url.trim_end_matches('/'), org.slug),
    })))
}
