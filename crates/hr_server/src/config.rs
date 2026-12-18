//! Server settings: read from `server.toml` (if present) and then from
//! environment variables, which win. Nothing here is a feature flag; flags
//! live in `config/defaults.toml` and the database.

use anyhow::{Context, Result};
use serde::Deserialize;
use std::path::PathBuf;

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Postgres connection string.
    pub database_url: String,
    /// Address to listen on, for example 0.0.0.0:8080.
    pub bind: String,
    /// Where uploaded resumes are stored (local disk in phase 1).
    pub data_dir: PathBuf,
    /// Built web app to serve at `/` (the `web/dist` folder).
    pub web_dir: Option<PathBuf>,
    /// Feature flag defaults file.
    pub defaults_file: PathBuf,
    /// 32-byte key, as 64 hex characters, used to encrypt stored secrets
    /// such as inbox passwords.
    pub secret_key: String,
    /// Extra browser origins allowed to call the API (the desktop app's
    /// origin is always allowed).
    pub cors_origins: Vec<String>,
    /// Public address of this server, used in links.
    pub public_url: String,
    /// Run the background worker inside the API process.
    pub embedded_worker: bool,
    /// Hours a login stays valid.
    pub session_hours: i64,
    /// Allow anyone to sign up a new company (hosted service). Turn off for
    /// a self-hosted install after the first company exists.
    pub open_signup: bool,
    /// With open sign-up on, allow it only until the first company exists
    /// (`HR_OPEN_SIGNUP=first`, the self-hosted default).
    pub signup_first_only: bool,
    /// Let webhooks and inboxes point at private network addresses
    /// (localhost, 10.x, 192.168.x). Off on the hosted service; a
    /// self-hosted install can turn it on to reach n8n on the same machine.
    pub allow_private_network: bool,
    /// Trust the X-Forwarded-For header for the caller's address. Turn on
    /// only behind a reverse proxy that sets it.
    pub trust_proxy_headers: bool,
    /// LiveKit server for video interviews, such as wss://livekit.example.com.
    /// LiveKit runs on its own machine or VPS (or LiveKit Cloud), not inside
    /// the desktop app. Leave empty to turn video interviews off.
    pub livekit_url: String,
    pub livekit_api_key: String,
    pub livekit_api_secret: String,
    /// Shared secret the AI agent worker uses to fetch its instructions and
    /// hand back notes. Leave empty to keep the agent endpoints off.
    pub agent_secret: String,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            database_url: "postgres://postgres@localhost:5432/hr".into(),
            bind: "127.0.0.1:8080".into(),
            data_dir: "./data".into(),
            web_dir: None,
            defaults_file: "./config/defaults.toml".into(),
            secret_key: String::new(),
            cors_origins: vec![],
            public_url: "http://localhost:8080".into(),
            embedded_worker: true,
            session_hours: 24 * 14,
            open_signup: true,
            signup_first_only: false,
            allow_private_network: false,
            trust_proxy_headers: false,
            livekit_url: String::new(),
            livekit_api_key: String::new(),
            livekit_api_secret: String::new(),
            agent_secret: String::new(),
        }
    }
}

impl Settings {
    pub fn load(path: Option<&str>) -> Result<Settings> {
        let path = path.map(PathBuf::from).unwrap_or_else(|| "server.toml".into());
        let mut s: Settings = if path.exists() {
            let raw = std::fs::read_to_string(&path).with_context(|| format!("reading {}", path.display()))?;
            toml::from_str(&raw).with_context(|| format!("parsing {}", path.display()))?
        } else {
            Settings::default()
        };
        let env = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
        if let Some(v) = env("DATABASE_URL") { s.database_url = v; }
        if let Some(v) = env("HR_BIND") { s.bind = v; }
        if let Some(v) = env("HR_DATA_DIR") { s.data_dir = v.into(); }
        if let Some(v) = env("HR_WEB_DIR") { s.web_dir = Some(v.into()); }
        if let Some(v) = env("HR_DEFAULTS_FILE") { s.defaults_file = v.into(); }
        if let Some(v) = env("HR_SECRET_KEY") { s.secret_key = v; }
        if let Some(v) = env("HR_CORS_ORIGINS") { s.cors_origins = v.split(',').map(|x| x.trim().to_string()).collect(); }
        if let Some(v) = env("HR_PUBLIC_URL") { s.public_url = v; }
        if let Some(v) = env("HR_EMBEDDED_WORKER") { s.embedded_worker = v == "true" || v == "1"; }
        if let Some(v) = env("HR_OPEN_SIGNUP") {
            s.signup_first_only = v == "first";
            s.open_signup = v == "true" || v == "1" || s.signup_first_only;
        }
        if let Some(v) = env("HR_AGENT_SECRET") { s.agent_secret = v; }
        if let Some(v) = env("LIVEKIT_URL") { s.livekit_url = v; }
        if let Some(v) = env("LIVEKIT_API_KEY") { s.livekit_api_key = v; }
        if let Some(v) = env("LIVEKIT_API_SECRET") { s.livekit_api_secret = v; }
        if let Some(v) = env("HR_TRUST_PROXY_HEADERS") { s.trust_proxy_headers = v == "true" || v == "1"; }
        if let Some(v) = env("HR_ALLOW_PRIVATE_NETWORK") { s.allow_private_network = v == "true" || v == "1"; }
        Ok(s)
    }

    pub fn secret_key_bytes(&self) -> Result<[u8; 32]> {
        let raw = hex::decode(self.secret_key.trim()).context("HR_SECRET_KEY must be 64 hex characters")?;
        raw.try_into().map_err(|_| anyhow::anyhow!("HR_SECRET_KEY must be 64 hex characters (32 bytes)"))
    }
}
