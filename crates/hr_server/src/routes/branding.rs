//! White-label (flag `branding.white_label`, set by plan): the company's
//! own logo, its own careers address (such as careers.acme.com) and no
//! "ManthanHR" on its careers pages.
//!
//! For a careers address, the company points the name at the server
//! (a CNAME), and the server's web front (Caddy, for example) gets a
//! certificate for it after asking `/public/domain-check?domain=...`,
//! which says yes only for addresses a company here has set.

use crate::auth::{CurrentUser, Role};
use crate::error::{ApiError, ApiResult};
use crate::state::AppState;
use crate::audit;
use axum::extract::{Multipart, Path, Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};

const MAX_LOGO: usize = 512 * 1024;

/// The picture type, from the file's own first bytes. SVG isn't taken,
/// because it can carry scripts.
pub fn logo_type(b: &[u8]) -> Option<&'static str> {
    if b.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]) { Some("image/png") }
    else if b.starts_with(&[0xFF, 0xD8, 0xFF]) { Some("image/jpeg") }
    else if b.len() > 12 && &b[0..4] == b"RIFF" && &b[8..12] == b"WEBP" { Some("image/webp") }
    else { None }
}

pub fn clean_domain(d: &str) -> Option<String> {
    let d = d.trim().trim_end_matches('.').to_lowercase();
    let ok = d.len() <= 253 && d.contains('.') && !d.starts_with('-')
        && d.split('.').all(|l| !l.is_empty() && l.len() <= 63 && !l.starts_with('-') && !l.ends_with('-') && l.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'))
        && d.rsplit('.').next().map(|t| t.chars().all(|c| c.is_ascii_alphabetic())).unwrap_or(false);
    ok.then_some(d)
}

pub async fn get(State(st): State<AppState>, me: CurrentUser) -> ApiResult<Json<Value>> {
    me.require(Role::Admin)?;
    let (slug, logo, domain, hide): (String, Option<String>, Option<String>, bool) =
        sqlx::query_as("SELECT slug, logo_key, careers_domain, hide_powered_by FROM orgs WHERE id=$1").bind(me.org_id).fetch_one(&st.pool).await?;
    Ok(Json(json!({
        "feature_on": me.flags.on("branding.white_label"),
        "logo_url": logo.map(|_| format!("/api/v1/public/logo/{slug}")),
        "careers_domain": domain, "hide_powered_by": hide,
        "server_host": url::Url::parse(&st.settings.public_url).ok().and_then(|u| u.host_str().map(String::from)),
    })))
}

#[derive(Deserialize)]
pub struct BrandIn {
    pub careers_domain: Option<String>,
    pub hide_powered_by: Option<bool>,
}

pub async fn put(State(st): State<AppState>, me: CurrentUser, Json(b): Json<BrandIn>) -> ApiResult<Json<Value>> {
    me.require(Role::Admin)?;
    me.require_flag("branding.white_label")?;
    let domain = match b.careers_domain.as_deref().map(str::trim) {
        None => None,
        Some("") => Some(None),
        Some(d) => {
            let d = clean_domain(d).ok_or_else(|| ApiError::bad_request("That isn't a web address name, such as careers.acme.com."))?;
            let own = url::Url::parse(&st.settings.public_url).ok().and_then(|u| u.host_str().map(String::from));
            if own.as_deref() == Some(d.as_str()) || own.map(|o| d.ends_with(&format!(".{o}"))).unwrap_or(false) {
                return Err(ApiError::bad_request("Use an address on your own company's domain."));
            }
            Some(Some(d))
        }
    };
    if let Some(d) = &domain {
        sqlx::query("UPDATE orgs SET careers_domain=$2 WHERE id=$1").bind(me.org_id).bind(d).execute(&st.pool).await
            .map_err(|e| match &e {
                sqlx::Error::Database(x) if x.code().as_deref() == Some("23505") => ApiError::conflict("Another company already uses that address."),
                _ => e.into(),
            })?;
    }
    if let Some(h) = b.hide_powered_by {
        sqlx::query("UPDATE orgs SET hide_powered_by=$2 WHERE id=$1").bind(me.org_id).bind(h).execute(&st.pool).await?;
    }
    audit::log(&st.pool, me.org_id, Some(me.id), "branding.changed", "org", None, json!({ "careers_domain": domain })).await?;
    Ok(Json(json!({ "ok": true })))
}

pub async fn upload_logo(State(st): State<AppState>, me: CurrentUser, mut mp: Multipart) -> ApiResult<Json<Value>> {
    me.require(Role::Admin)?;
    me.require_flag("branding.white_label")?;
    let mut bytes = None;
    while let Some(f) = mp.next_field().await.map_err(|e| ApiError::bad_request(e.to_string()))? {
        if f.name() == Some("logo") {
            let b = f.bytes().await.map_err(|e| ApiError::bad_request(e.to_string()))?;
            if b.len() > MAX_LOGO { return Err(ApiError::bad_request("The logo must be under 512 KB.")); }
            bytes = Some(b.to_vec());
        }
    }
    let bytes = bytes.ok_or_else(|| ApiError::bad_request("Attach the logo."))?;
    let kind = logo_type(&bytes).ok_or_else(|| ApiError::bad_request("Use a PNG, JPEG or WebP picture."))?;
    let key = st.storage.put(me.org_id, &bytes).await?;
    let old: (Option<String>,) = sqlx::query_as("SELECT logo_key FROM orgs WHERE id=$1").bind(me.org_id).fetch_one(&st.pool).await?;
    sqlx::query("UPDATE orgs SET logo_key=$2, logo_type=$3 WHERE id=$1").bind(me.org_id).bind(&key).bind(kind).execute(&st.pool).await?;
    if let Some(o) = old.0 { let _ = st.storage.delete(me.org_id, &o).await; }
    audit::log(&st.pool, me.org_id, Some(me.id), "branding.logo", "org", None, json!({})).await?;
    Ok(Json(json!({ "ok": true })))
}

pub async fn logo(State(st): State<AppState>, Path(slug): Path<String>) -> ApiResult<Response> {
    let r: Option<(uuid::Uuid, Option<String>, Option<String>)> = sqlx::query_as("SELECT id, logo_key, logo_type FROM orgs WHERE slug=$1").bind(&slug).fetch_optional(&st.pool).await?;
    let Some((org, Some(key), Some(kind))) = r else { return Err(ApiError::not_found("Logo")) };
    let bytes = st.storage.get(org, &key).await?;
    Ok((StatusCode::OK, [
        (header::CONTENT_TYPE, kind),
        (header::CACHE_CONTROL, "public, max-age=3600".to_string()),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff".to_string()),
        (header::CONTENT_SECURITY_POLICY, "default-src 'none'".to_string()),
    ], bytes).into_response())
}

/// Which company's careers page this address shows, for the web app.
pub async fn by_host(State(st): State<AppState>, headers: HeaderMap) -> ApiResult<Json<Value>> {
    let host = headers.get(header::HOST).and_then(|h| h.to_str().ok()).unwrap_or("");
    let host = host.split(':').next().unwrap_or("");
    let Some(d) = clean_domain(host) else { return Ok(Json(json!({ "slug": null }))) };
    let r: Option<(String,)> = sqlx::query_as("SELECT slug FROM orgs WHERE careers_domain=$1").bind(&d).fetch_optional(&st.pool).await?;
    Ok(Json(json!({ "slug": r.map(|r| r.0) })))
}

#[derive(Deserialize)]
pub struct DomainQ {
    pub domain: String,
}

/// For the web front's on-demand certificates: yes only for addresses a
/// company here has set.
pub async fn domain_check(State(st): State<AppState>, Query(q): Query<DomainQ>) -> ApiResult<StatusCode> {
    let Some(d) = clean_domain(&q.domain) else { return Ok(StatusCode::NOT_FOUND) };
    let r: Option<(i32,)> = sqlx::query_as("SELECT 1 FROM orgs WHERE careers_domain=$1").bind(&d).fetch_optional(&st.pool).await?;
    Ok(if r.is_some() { StatusCode::OK } else { StatusCode::NOT_FOUND })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn logos_are_checked_by_their_bytes() {
        assert_eq!(logo_type(b"\x89PNG\r\n\x1a\n...."), Some("image/png"));
        assert_eq!(logo_type(b"\xff\xd8\xff\xe0"), Some("image/jpeg"));
        assert_eq!(logo_type(b"<svg onload=alert(1)>"), None);
    }

    #[test]
    fn domains_are_plain_names() {
        assert_eq!(clean_domain("Careers.Acme.com."), Some("careers.acme.com".into()));
        assert_eq!(clean_domain("localhost"), None);
        assert_eq!(clean_domain("acme.com/evil"), None);
        assert_eq!(clean_domain("10.0.0.1"), None);
        assert_eq!(clean_domain("-a.acme.com"), None);
    }
}
