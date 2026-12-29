//! HR platform server: the API every screen talks to (web, desktop and
//! mobile), plus the background worker.

pub mod audit;
pub mod auth;
pub mod config;
pub mod crypto;
pub mod embed;
pub mod db;
pub mod error;
pub mod flags;
pub mod intake;
pub mod licence;
pub mod limit;
pub mod livekit;
pub mod mailoauth;
pub mod llm;
pub mod net;
pub mod ocr;
pub mod totp;
pub mod routes;
pub mod media;
pub mod s3;
pub mod sandbox;
pub mod rows;
pub mod state;
pub mod storage;
pub mod worker;

use anyhow::{Context, Result};
use axum::http::{header, HeaderValue, Method};
use axum::Router;
use config::Settings;
use state::AppState;
use std::sync::Arc;
use tower_http::cors::{AllowOrigin, CorsLayer};
use tower_http::services::{ServeDir, ServeFile};
use tower_http::set_header::SetResponseHeaderLayer;
use tower_http::trace::TraceLayer;

/// The web app's content rules: scripts only from this server, no framing
/// by other sites, and no plugins. Calls may reach the server and LiveKit.
pub const CSP: &str = "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; \
media-src 'self' blob:; font-src 'self' data:; connect-src 'self' https: wss:; frame-ancestors 'none'; base-uri 'self'; \
form-action 'self'; object-src 'none'";

/// The content rules for this server. Plain-http storage or a plain-http
/// media address (a MinIO on the same machine, say) is added so players can
/// fetch recording pieces from it; https addresses are already allowed.
pub fn csp_for(s: &Settings) -> String {
    let mut sources: Vec<&str> = vec![&s.media_base_url];
    if s.storage == "s3" {
        sources.push(if s.s3_public_endpoint.is_empty() { &s.s3_endpoint } else { &s.s3_public_endpoint });
    }
    let mut extra = String::new();
    for u in sources {
        if let Some(rest) = u.strip_prefix("http://") {
            let host = rest.split('/').next().unwrap_or("");
            if !host.is_empty() && host.chars().all(|c| c.is_ascii_alphanumeric() || ".-:[]".contains(c)) {
                extra.push_str(&format!(" http://{host}"));
            }
        }
    }
    if extra.is_empty() { return CSP.to_string(); }
    CSP.replace("connect-src 'self' https: wss:", &format!("connect-src 'self' https: wss:{extra}"))
        .replace("media-src 'self' blob:", &format!("media-src 'self' blob:{extra}"))
}

async fn org_scope(
    axum::extract::State(st): axum::extract::State<AppState>,
    req: axum::extract::Request,
    next: axum::middleware::Next,
) -> axum::response::Response {
    let token = req.headers().get(header::AUTHORIZATION).and_then(|v| v.to_str().ok())
        .and_then(|h| h.strip_prefix("Bearer ")).map(|t| t.trim().to_string());
    let org = match token {
        Some(t) => auth::session_org(&st.pool, &t).await,
        None => None,
    };
    db::with_org(org, next.run(req)).await
}

pub static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!("./migrations");

pub async fn build_state(settings: Settings) -> Result<AppState> {
    // Bring the tables up to date first, with the login's own rights.
    db::migrate(&settings.database_url).await.with_context(|| "connecting to the database (check DATABASE_URL)")?;
    let app_role = settings.db_row_security && db::app_role_usable(&settings.database_url).await;
    if settings.db_row_security && !app_role {
        tracing::warn!("the database role manthanhr_app can't be used, so row security applies only if this login isn't a superuser");
    }
    let pool = db::pool(&settings.database_url, app_role, 20).await
        .with_context(|| "connecting to the database (check DATABASE_URL)")?;
    let flags = flags::FlagDefaults::load(&settings.defaults_file)?;
    let storage = storage::Storage::from_settings(&settings)?;
    if let storage::Storage::S3(s3) = &storage {
        if let Err(e) = s3.ensure_bucket().await {
            tracing::warn!(error = %e, "could not check or make the storage bucket");
        }
    }
    let secret_key = settings.secret_key_bytes()?;
    let settings_allow_private = settings.allow_private_network;
    Ok(AppState {
        pool,
        settings: Arc::new(settings),
        flags: Arc::new(flags),
        storage,
        secret_key,
        limits: limit::RateLimiter::default(),
        http: reqwest::Client::builder()
            .user_agent("hr-platform-webhooks/1")
            .redirect(reqwest::redirect::Policy::none())
            .dns_resolver(Arc::new(net::GuardedResolver { allow_private: settings_allow_private }))
            .build()?,
    })
}

pub fn app(st: AppState) -> Router {
    let mut origins: Vec<HeaderValue> = ["tauri://localhost", "http://tauri.localhost", "https://tauri.localhost", "http://localhost:5173"]
        .iter()
        .map(|o| HeaderValue::from_static(o))
        .collect();
    for o in &st.settings.cors_origins {
        if let Ok(v) = HeaderValue::from_str(o) {
            origins.push(v);
        }
    }
    let cors = CorsLayer::new()
        .allow_origin(AllowOrigin::list(origins))
        .allow_methods([Method::GET, Method::POST, Method::PUT, Method::PATCH, Method::DELETE])
        .allow_headers([header::AUTHORIZATION, header::CONTENT_TYPE])
        .expose_headers([header::CONTENT_DISPOSITION]);

    // Every signed-in request runs as its company, so the database's row
    // security hides other companies' rows from it.
    let api = routes::api().layer(axum::middleware::from_fn_with_state(st.clone(), org_scope));
    let mut router = Router::new().nest("/api/v1", api);
    if let Some(dir) = &st.settings.web_dir {
        // The built web app, with every unknown path sent to index.html so
        // links like /jobs/123 or /careers/acme open the right screen.
        let index = dir.join("index.html");
        router = router.fallback_service(ServeDir::new(dir).fallback(ServeFile::new(index)));
    }
    // Body size limits are set per route in routes::api(): small by default,
    // larger only where resumes come in.
    let hsts = st.settings.public_url.starts_with("https://");
    let set = |name: header::HeaderName, value: &'static str| SetResponseHeaderLayer::if_not_present(name, HeaderValue::from_static(value));
    let mut router = router
        .layer(set(header::X_CONTENT_TYPE_OPTIONS, "nosniff"))
        .layer(set(header::X_FRAME_OPTIONS, "DENY"))
        // Invite links carry a secret in the address, so never send it on.
        .layer(set(header::REFERRER_POLICY, "no-referrer"))
        .layer(SetResponseHeaderLayer::if_not_present(header::CONTENT_SECURITY_POLICY,
            HeaderValue::from_str(&csp_for(&st.settings)).unwrap_or(HeaderValue::from_static(CSP))))
        .layer(set(header::HeaderName::from_static("permissions-policy"), "camera=(self), microphone=(self), geolocation=()"))
        .layer(set(header::HeaderName::from_static("cross-origin-opener-policy"), "same-origin"));
    if hsts {
        router = router.layer(set(header::STRICT_TRANSPORT_SECURITY, "max-age=31536000; includeSubDomains"));
    }
    router
        .layer(cors)
        .layer(TraceLayer::new_for_http())
        .with_state(st)
}
