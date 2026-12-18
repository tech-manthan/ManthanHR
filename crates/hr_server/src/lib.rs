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
use tower_http::trace::TraceLayer;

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
    // Resumes come in as files or as base64 inside JSON, so allow more than
    // Axum's 2 MB default. Each file is still checked against
    // limits.max_upload_mb.
    router
        .layer(axum::extract::DefaultBodyLimit::max(64 * 1024 * 1024))
        .layer(cors)
        .layer(TraceLayer::new_for_http())
        .with_state(st)
}
