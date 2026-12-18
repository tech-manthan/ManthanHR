use crate::config::Settings;
use crate::flags::FlagDefaults;
use crate::storage::Storage;
use sqlx::PgPool;
use std::sync::Arc;

#[derive(Clone)]
pub struct AppState {
    pub pool: PgPool,
    pub settings: Arc<Settings>,
    pub flags: Arc<FlagDefaults>,
    pub storage: Storage,
    pub secret_key: [u8; 32],
    pub http: reqwest::Client,
    pub limits: crate::limit::RateLimiter,
}
