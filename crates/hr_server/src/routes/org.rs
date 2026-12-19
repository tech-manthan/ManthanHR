use crate::audit;
use crate::auth::{self, check_password_rules, CurrentUser, Role};
use crate::error::{ApiError, ApiResult};
use crate::rows::{OrgRow, UserRow, ORG_COLS, USER_COLS};
use crate::routes::auth::{slugify, valid_email};
use crate::state::AppState;
use axum::extract::{Path, State};
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

pub async fn get_org(State(st): State<AppState>, me: CurrentUser) -> ApiResult<Json<OrgRow>> {
    Ok(Json(sqlx::query_as(&format!("SELECT {ORG_COLS} FROM orgs WHERE id=$1")).bind(me.org_id).fetch_one(&st.pool).await?))
}

#[derive(Deserialize)]
pub struct OrgPatch {
    pub name: Option<String>,
    pub slug: Option<String>,
    pub privacy_email: Option<String>,
    pub retention_days: Option<i32>,
    pub consent_text: Option<String>,
    pub brand_color: Option<String>,
    pub about: Option<String>,
    pub setup_complete: Option<bool>,
}

pub async fn patch_org(State(st): State<AppState>, me: CurrentUser, Json(p): Json<OrgPatch>) -> ApiResult<Json<OrgRow>> {
    me.require(Role::Admin)?;
    let cur: OrgRow = sqlx::query_as(&format!("SELECT {ORG_COLS} FROM orgs WHERE id=$1")).bind(me.org_id).fetch_one(&st.pool).await?;
    let name = p.name.map(|s| s.trim().to_string()).unwrap_or(cur.name.clone());
    if name.is_empty() {
        return Err(ApiError::bad_request("Company name can't be empty."));
    }
    let slug = match p.slug {
        Some(s) => {
            let s = slugify(&s);
            if s != cur.slug {
                let used: Option<(Uuid,)> = sqlx::query_as("SELECT id FROM orgs WHERE slug=$1 AND id<>$2").bind(&s).bind(me.org_id).fetch_optional(&st.pool).await?;
                if used.is_some() {
                    return Err(ApiError::conflict("That careers page address is taken."));
                }
            }
            s
        }
        None => cur.slug.clone(),
    };
    let privacy_email = p.privacy_email.map(|e| e.trim().to_lowercase()).unwrap_or(cur.privacy_email.clone());
    if !privacy_email.is_empty() && !valid_email(&privacy_email) {
        return Err(ApiError::bad_request("The privacy contact email doesn't look right."));
    }
    let retention = p.retention_days.unwrap_or(cur.retention_days);
    if !(30..=3650).contains(&retention) {
        return Err(ApiError::bad_request("Keep data for between 30 and 3650 days."));
    }
    let color = p.brand_color.unwrap_or(cur.brand_color.clone());
    if !(color.len() == 7 && color.starts_with('#') && color[1..].chars().all(|c| c.is_ascii_hexdigit())) {
        return Err(ApiError::bad_request("Brand colour must look like #2f5bea."));
    }
    let consent = p.consent_text.unwrap_or(cur.consent_text.clone());
    if consent.trim().len() < 40 {
        return Err(ApiError::bad_request("The consent notice is too short to tell applicants how their data is used."));
    }
    let org: OrgRow = sqlx::query_as(&format!(
        "UPDATE orgs SET name=$2, slug=$3, privacy_email=$4, retention_days=$5, consent_text=$6, brand_color=$7, about=$8, setup_complete=$9
         WHERE id=$1 RETURNING {ORG_COLS}"
    ))
    .bind(me.org_id).bind(&name).bind(&slug).bind(&privacy_email).bind(retention).bind(&consent).bind(&color)
    .bind(p.about.unwrap_or(cur.about.clone())).bind(p.setup_complete.unwrap_or(cur.setup_complete))
    .fetch_one(&st.pool)
    .await?;
    audit::log(&st.pool, me.org_id, Some(me.id), "org.updated", "org", Some(me.org_id.to_string()), json!({ "slug": slug })).await?;
    Ok(Json(org))
}

/// The secret the company's webhook receiver uses to check that a call
/// really came from this server (see X-HR-Signature in the README).
pub async fn webhook_secret(State(st): State<AppState>, me: CurrentUser) -> ApiResult<Json<Value>> {
    me.require(Role::Admin)?;
    Ok(Json(json!({ "secret": crate::worker::webhook_secret(&st.secret_key, me.org_id), "header": "X-HR-Signature", "signed": "<X-HR-Timestamp>.<body>" })))
}

pub async fn list_users(State(st): State<AppState>, me: CurrentUser) -> ApiResult<Json<Vec<UserRow>>> {
    Ok(Json(sqlx::query_as(&format!("SELECT {USER_COLS} FROM users WHERE org_id=$1 ORDER BY created_at")).bind(me.org_id).fetch_all(&st.pool).await?))
}

#[derive(Deserialize)]
pub struct NewUser {
    pub email: String,
    pub name: String,
    pub role: String,
    /// A first password the admin shares with the person; they should change it.
    pub password: String,
}

fn may_grant(me: &CurrentUser, role: Role) -> ApiResult<()> {
    if role == Role::Owner && me.role != Role::Owner {
        return Err(ApiError::forbidden("Only the owner can make someone an owner."));
    }
    if role > me.role {
        return Err(ApiError::forbidden("You can't give someone a higher role than your own."));
    }
    Ok(())
}

pub async fn create_user(State(st): State<AppState>, me: CurrentUser, Json(b): Json<NewUser>) -> ApiResult<Json<UserRow>> {
    me.require(Role::Admin)?;
    let role = Role::parse(&b.role).ok_or_else(|| ApiError::bad_request("Unknown role."))?;
    may_grant(&me, role)?;
    let email = b.email.trim().to_lowercase();
    if !valid_email(&email) || b.name.trim().is_empty() {
        return Err(ApiError::bad_request("A name and a valid email are needed."));
    }
    check_password_rules(&b.password)?;
    let hash = auth::hash_password(&b.password)?;
    let mut tx = st.pool.begin().await?;
    super::lock_org(&mut tx, me.org_id).await?;
    let (count,): (i64,) = sqlx::query_as("SELECT count(*) FROM users WHERE org_id=$1 AND active").bind(me.org_id).fetch_one(&mut *tx).await?;
    let max = me.flags.int("limits.max_users", 1000);
    if count >= max {
        return Err(ApiError::limit(format!("Your plan allows {max} team members.")));
    }
    let id = Uuid::new_v4();
    let user: UserRow = sqlx::query_as(&format!(
        "INSERT INTO users (id, org_id, email, name, password_hash, role) VALUES ($1,$2,$3,$4,$5,$6) RETURNING {USER_COLS}"
    ))
    .bind(id).bind(me.org_id).bind(&email).bind(b.name.trim()).bind(hash).bind(role.as_str())
    .fetch_one(&mut *tx)
    .await?;
    tx.commit().await?;
    audit::log(&st.pool, me.org_id, Some(me.id), "user.created", "user", Some(id.to_string()), json!({ "email": email, "role": role.as_str() })).await?;
    Ok(Json(user))
}

#[derive(Deserialize)]
pub struct UserPatch {
    pub role: Option<String>,
    pub active: Option<bool>,
    pub name: Option<String>,
}

pub async fn patch_user(State(st): State<AppState>, me: CurrentUser, Path(id): Path<Uuid>, Json(p): Json<UserPatch>) -> ApiResult<Json<UserRow>> {
    me.require(Role::Admin)?;
    // One change to a company's team at a time, so two owners can't remove
    // each other at once, and reactivating someone can't pass the plan limit.
    let mut tx = st.pool.begin().await?;
    super::lock_org(&mut tx, me.org_id).await?;
    let target: UserRow = sqlx::query_as(&format!("SELECT {USER_COLS} FROM users WHERE id=$1 AND org_id=$2")).bind(id).bind(me.org_id).fetch_one(&mut *tx).await?;
    let target_role = Role::parse(&target.role).unwrap_or(Role::Viewer);
    if target_role > me.role || (target_role == Role::Owner && me.role != Role::Owner) {
        return Err(ApiError::forbidden("You can't change someone with a higher role."));
    }
    let new_role = match &p.role {
        Some(r) => {
            let r = Role::parse(r).ok_or_else(|| ApiError::bad_request("Unknown role."))?;
            may_grant(&me, r)?;
            r
        }
        None => target_role,
    };
    let active = p.active.unwrap_or(target.active);
    if target_role == Role::Owner && (new_role != Role::Owner || !active) {
        let (owners,): (i64,) = sqlx::query_as("SELECT count(*) FROM users WHERE org_id=$1 AND role='owner' AND active").bind(me.org_id).fetch_one(&mut *tx).await?;
        if owners <= 1 {
            return Err(ApiError::bad_request("A company needs at least one active owner."));
        }
    }
    if active && !target.active {
        let (count,): (i64,) = sqlx::query_as("SELECT count(*) FROM users WHERE org_id=$1 AND active").bind(me.org_id).fetch_one(&mut *tx).await?;
        let max = me.flags.int("limits.max_users", 1000);
        if count >= max {
            return Err(ApiError::limit(format!("Your plan allows {max} team members.")));
        }
    }
    let user: UserRow = sqlx::query_as(&format!("UPDATE users SET role=$3, active=$4, name=$5 WHERE id=$1 AND org_id=$2 RETURNING {USER_COLS}"))
        .bind(id).bind(me.org_id).bind(new_role.as_str()).bind(active).bind(p.name.unwrap_or(target.name.clone()))
        .fetch_one(&mut *tx).await?;
    if !active {
        sqlx::query("DELETE FROM sessions WHERE user_id=$1").bind(id).execute(&mut *tx).await?;
    }
    audit::log(&mut *tx, me.org_id, Some(me.id), "user.updated", "user", Some(id.to_string()),
        json!({ "role": [target.role, new_role.as_str()], "active": [target.active, active] })).await?;
    tx.commit().await?;
    Ok(Json(user))
}

#[derive(Deserialize)]
pub struct AuditQuery {
    pub limit: Option<i64>,
    pub entity: Option<String>,
    pub entity_id: Option<String>,
}

pub async fn audit_log(State(st): State<AppState>, me: CurrentUser, axum::extract::Query(q): axum::extract::Query<AuditQuery>) -> ApiResult<Json<Vec<Value>>> {
    me.require(Role::Admin)?;
    let rows: Vec<(Uuid, Option<Uuid>, Option<String>, String, String, Option<String>, Value, chrono::DateTime<chrono::Utc>)> = sqlx::query_as(
        "SELECT a.id, a.user_id, u.name, a.action, a.entity, a.entity_id, a.detail, a.at FROM audit_log a
         LEFT JOIN users u ON u.id = a.user_id
         WHERE a.org_id=$1 AND ($2::text IS NULL OR a.entity=$2) AND ($3::text IS NULL OR a.entity_id=$3)
         ORDER BY a.at DESC LIMIT $4",
    )
    .bind(me.org_id).bind(q.entity).bind(q.entity_id).bind(q.limit.unwrap_or(200).clamp(1, 1000))
    .fetch_all(&st.pool)
    .await?;
    Ok(Json(rows.into_iter().map(|(id, uid, uname, action, entity, eid, detail, at)| json!({
        "id": id, "user_id": uid, "user_name": uname, "action": action, "entity": entity, "entity_id": eid, "detail": detail, "at": at
    })).collect()))
}
