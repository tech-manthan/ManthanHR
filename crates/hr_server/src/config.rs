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
    /// Where files are kept: "local" (this server's disk, the default) or
    /// "s3" (Amazon S3, Cloudflare R2, Google Cloud Storage or MinIO).
    pub storage: String,
    /// The storage address this server uses, such as http://minio:9000 or
    /// https://<account>.r2.cloudflarestorage.com.
    pub s3_endpoint: String,
    /// The storage address browsers and apps use for uploads, if different
    /// (for example http://localhost:9000 when the server says minio:9000).
    pub s3_public_endpoint: String,
    pub s3_region: String,
    pub s3_bucket: String,
    pub s3_access_key: String,
    pub s3_secret_key: String,
    /// bucket in the path (MinIO and most self-hosted) instead of the host name.
    pub s3_path_style: bool,
    /// Each file is read in a separate process that may use at most this
    /// much memory and this many seconds, so a bad file can't take the
    /// server down.
    pub parse_memory_mb: u64,
    pub parse_seconds: u64,
    /// The program that reads files in its own process (this server itself,
    /// set at start). None reads in this process, as the tests do.
    #[serde(skip)]
    pub parse_program: Option<PathBuf>,
    /// Interview recordings are turned into adaptive streams with ffmpeg.
    pub ffmpeg: String,
    /// Read scanned resumes with Tesseract (and pdftoppm for PDFs).
    pub ocr: bool,
    pub tesseract: String,
    pub pdftoppm: String,
    /// Tesseract languages, such as eng+hin.
    pub ocr_languages: String,
    pub ocr_memory_mb: u64,
    pub ffprobe: String,
    /// Each ffmpeg run may use at most this much memory and this many
    /// seconds (one run encodes one minute of one quality).
    pub transcode_memory_mb: u64,
    pub transcode_seconds: u64,
    /// How many ffmpeg runs at once. 0 means one per CPU.
    pub transcode_parallel: usize,
    /// Longest recording accepted, in minutes.
    pub max_recording_minutes: u64,
    /// With local storage: the folder inside the LiveKit Egress container
    /// that is the same disk as this server's `data_dir/files` (a shared
    /// volume). Egress writes recordings there. Not needed with S3 storage:
    /// Egress uploads straight to the bucket.
    pub livekit_egress_dir: String,
    /// Address that playback links start with, for example a CDN in front of
    /// this server (https://media.example.com). Empty means the server itself.
    pub media_base_url: String,
    /// Let the database keep companies apart too (row-level security), by
    /// working as the manthanhr_app role. On by default.
    pub db_row_security: bool,
    /// Gmail and Outlook sign-in for email intake: the OAuth app the server
    /// operator registers once with Google (Cloud console) and Microsoft
    /// (Entra ID). Leave empty to hide that sign-in.
    pub google_client_id: String,
    pub google_client_secret: String,
    pub microsoft_client_id: String,
    pub microsoft_client_secret: String,
    /// "common" for any work or personal Microsoft account, or a tenant id.
    pub microsoft_tenant: String,
    /// Where Google's and Microsoft's sign-in and mail services are. Only
    /// changed for tests or a proxy.
    pub google_auth_url: String,
    pub google_token_url: String,
    pub gmail_api_url: String,
    pub google_calendar_api_url: String,
    pub microsoft_login_url: String,
    pub graph_api_url: String,
    /// Meta's Graph API for WhatsApp Business. Changed only by tests.
    pub whatsapp_api_url: String,
    // Subscription billing for the hosted service. Empty keys turn a
    // provider off. Prices and the providers' plan ids are in
    // config/defaults.toml under [billing].
    pub razorpay_key_id: String,
    pub razorpay_key_secret: String,
    pub razorpay_webhook_secret: String,
    pub razorpay_api_url: String,
    pub stripe_secret_key: String,
    pub stripe_webhook_secret: String,
    pub stripe_api_url: String,
    /// The plan a company drops to when its subscription ends.
    pub lapsed_plan: String,
    /// A signed licence for a self-hosted server, and the public key that
    /// checks it (base64). See `hr-server licence`.
    pub licence_key: String,
    pub licence_public_key: String,
    /// Refuse paid plans unless a valid licence is present.
    pub licence_required: bool,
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
            storage: "local".into(),
            s3_endpoint: String::new(),
            s3_public_endpoint: String::new(),
            s3_region: "us-east-1".into(),
            s3_bucket: String::new(),
            s3_access_key: String::new(),
            s3_secret_key: String::new(),
            s3_path_style: true,
            parse_memory_mb: 1024,
            parse_seconds: 45,
            parse_program: None,
            ffmpeg: "ffmpeg".into(),
            ffprobe: "ffprobe".into(),
            transcode_memory_mb: 2048,
            transcode_seconds: 600,
            transcode_parallel: 0,
            max_recording_minutes: 240,
            livekit_egress_dir: String::new(),
            media_base_url: String::new(),
            db_row_security: true,
            google_client_id: String::new(),
            google_client_secret: String::new(),
            microsoft_client_id: String::new(),
            microsoft_client_secret: String::new(),
            microsoft_tenant: "common".into(),
            google_auth_url: "https://accounts.google.com/o/oauth2/v2/auth".into(),
            google_token_url: "https://oauth2.googleapis.com/token".into(),
            gmail_api_url: "https://gmail.googleapis.com".into(),
            google_calendar_api_url: "https://www.googleapis.com".into(),
            microsoft_login_url: "https://login.microsoftonline.com".into(),
            graph_api_url: "https://graph.microsoft.com".into(),
            whatsapp_api_url: "https://graph.facebook.com/v21.0".into(),
            ocr: false,
            tesseract: "tesseract".into(),
            pdftoppm: "pdftoppm".into(),
            ocr_languages: "eng+hin".into(),
            ocr_memory_mb: 1024,
            razorpay_key_id: String::new(),
            razorpay_key_secret: String::new(),
            razorpay_webhook_secret: String::new(),
            razorpay_api_url: "https://api.razorpay.com/v1".into(),
            stripe_secret_key: String::new(),
            stripe_webhook_secret: String::new(),
            stripe_api_url: "https://api.stripe.com/v1".into(),
            lapsed_plan: "trial".into(),
            licence_key: String::new(),
            licence_public_key: String::new(),
            licence_required: false,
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
        if let Some(v) = env("HR_OCR") { s.ocr = v == "true" || v == "1"; }
        if let Some(v) = env("HR_TESSERACT") { s.tesseract = v; }
        if let Some(v) = env("HR_PDFTOPPM") { s.pdftoppm = v; }
        if let Some(v) = env("HR_OCR_LANGUAGES") { s.ocr_languages = v; }
        if let Some(v) = env("HR_RAZORPAY_KEY_ID") { s.razorpay_key_id = v; }
        if let Some(v) = env("HR_RAZORPAY_KEY_SECRET") { s.razorpay_key_secret = v; }
        if let Some(v) = env("HR_RAZORPAY_WEBHOOK_SECRET") { s.razorpay_webhook_secret = v; }
        if let Some(v) = env("HR_STRIPE_SECRET_KEY") { s.stripe_secret_key = v; }
        if let Some(v) = env("HR_STRIPE_WEBHOOK_SECRET") { s.stripe_webhook_secret = v; }
        if let Some(v) = env("HR_LAPSED_PLAN") { s.lapsed_plan = v; }
        if let Some(v) = env("HR_LICENCE_KEY") { s.licence_key = v; }
        if let Some(v) = env("HR_LICENCE_PUBLIC_KEY") { s.licence_public_key = v; }
        if let Some(v) = env("HR_LICENCE_REQUIRED") { s.licence_required = v == "true" || v == "1"; }
        if let Some(v) = env("LIVEKIT_URL") { s.livekit_url = v; }
        if let Some(v) = env("LIVEKIT_API_KEY") { s.livekit_api_key = v; }
        if let Some(v) = env("LIVEKIT_API_SECRET") { s.livekit_api_secret = v; }
        if let Some(v) = env("HR_TRUST_PROXY_HEADERS") { s.trust_proxy_headers = v == "true" || v == "1"; }
        if let Some(v) = env("HR_ALLOW_PRIVATE_NETWORK") { s.allow_private_network = v == "true" || v == "1"; }
        if let Some(v) = env("HR_STORAGE") { s.storage = v; }
        if let Some(v) = env("HR_S3_ENDPOINT") { s.s3_endpoint = v; }
        if let Some(v) = env("HR_S3_PUBLIC_ENDPOINT") { s.s3_public_endpoint = v; }
        if let Some(v) = env("HR_S3_REGION") { s.s3_region = v; }
        if let Some(v) = env("HR_S3_BUCKET") { s.s3_bucket = v; }
        if let Some(v) = env("HR_S3_ACCESS_KEY") { s.s3_access_key = v; }
        if let Some(v) = env("HR_S3_SECRET_KEY") { s.s3_secret_key = v; }
        if let Some(v) = env("HR_S3_PATH_STYLE") { s.s3_path_style = v == "true" || v == "1"; }
        if let Some(v) = env("HR_PARSE_MEMORY_MB").and_then(|v| v.parse().ok()) { s.parse_memory_mb = v; }
        if let Some(v) = env("HR_PARSE_SECONDS").and_then(|v| v.parse().ok()) { s.parse_seconds = v; }
        if let Some(v) = env("HR_FFMPEG") { s.ffmpeg = v; }
        if let Some(v) = env("HR_FFPROBE") { s.ffprobe = v; }
        if let Some(v) = env("HR_TRANSCODE_MEMORY_MB").and_then(|v| v.parse().ok()) { s.transcode_memory_mb = v; }
        if let Some(v) = env("HR_TRANSCODE_SECONDS").and_then(|v| v.parse().ok()) { s.transcode_seconds = v; }
        if let Some(v) = env("HR_TRANSCODE_PARALLEL").and_then(|v| v.parse().ok()) { s.transcode_parallel = v; }
        if let Some(v) = env("HR_MAX_RECORDING_MINUTES").and_then(|v| v.parse().ok()) { s.max_recording_minutes = v; }
        if let Some(v) = env("HR_LIVEKIT_EGRESS_DIR") { s.livekit_egress_dir = v; }
        if let Some(v) = env("HR_MEDIA_BASE_URL") { s.media_base_url = v; }
        if let Some(v) = env("HR_GOOGLE_CLIENT_ID") { s.google_client_id = v; }
        if let Some(v) = env("HR_GOOGLE_CLIENT_SECRET") { s.google_client_secret = v; }
        if let Some(v) = env("HR_MICROSOFT_CLIENT_ID") { s.microsoft_client_id = v; }
        if let Some(v) = env("HR_MICROSOFT_CLIENT_SECRET") { s.microsoft_client_secret = v; }
        if let Some(v) = env("HR_MICROSOFT_TENANT") { s.microsoft_tenant = v; }
        if let Some(v) = env("HR_DB_ROW_SECURITY") { s.db_row_security = v != "false" && v != "0"; }
        Ok(s)
    }

    pub fn secret_key_bytes(&self) -> Result<[u8; 32]> {
        let raw = hex::decode(self.secret_key.trim()).context("HR_SECRET_KEY must be 64 hex characters")?;
        raw.try_into().map_err(|_| anyhow::anyhow!("HR_SECRET_KEY must be 64 hex characters (32 bytes)"))
    }
}
