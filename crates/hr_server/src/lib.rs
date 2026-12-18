//! HR platform server: the API every screen talks to (web, desktop and
//! mobile), plus the background worker.

pub mod audit;
pub mod auth;
pub mod config;
pub mod crypto;
pub mod error;
pub mod flags;
pub mod intake;
pub mod limit;
pub mod livekit;
pub mod llm;
pub mod net;
pub mod routes;
pub mod rows;
pub mod state;
pub mod storage;
pub mod worker;

use anyhow::{Context, Result};
use axum::http::{header, HeaderValue, Method};
use axum::Router;
use config::Settings;
use sqlx::postgres::PgPoolOptions;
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

pub static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!("./migrations");

pub async fn build_state(settings: Settings) -> Result<AppState> {
    let pool = PgPoolOptions::new()
        .max_connections(20)
        .connect(&settings.database_url)
        .await
        .with_context(|| "connecting to the database (check DATABASE_URL)")?;
    let flags = flags::FlagDefaults::load(&settings.defaults_file)?;
    let storage = storage::Storage::new(&settings.data_dir)?;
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

    let mut router = Router::new().nest("/api/v1", routes::api());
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
        .layer(set(header::CONTENT_SECURITY_POLICY, CSP))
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
