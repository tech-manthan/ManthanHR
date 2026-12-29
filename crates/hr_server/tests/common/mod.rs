//! Shared start-up and helpers for the newer test files.
#![allow(dead_code)]

use hr_server::config::Settings;
use hr_server::{app, build_state};
use reqwest::multipart::Form;
use reqwest::{Client, StatusCode};
use serde_json::{json, Value};

pub struct Srv {
    pub base: String,
    pub http: Client,
    pub pool: sqlx::PgPool,
    pub st: hr_server::state::AppState,
}

pub async fn start() -> Srv { start_with(|_| {}).await }

pub async fn start_with(change: impl FnOnce(&mut Settings)) -> Srv {
    let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let data = std::env::temp_dir().join(format!("hr-test-{}", uuid::Uuid::new_v4()));
    let settings = Settings {
        database_url: std::env::var("TEST_DATABASE_URL").unwrap_or_else(|_| "postgres://postgres@localhost:5432/hr_test".into()),
        bind: "127.0.0.1:0".into(),
        data_dir: data,
        web_dir: None,
        defaults_file: root.join("config/defaults.toml"),
        secret_key: "11".repeat(32),
        cors_origins: vec![],
        public_url: "http://localhost".into(),
        embedded_worker: false,
        session_hours: 24,
        open_signup: true,
        signup_first_only: false,
        allow_private_network: true,
        trust_proxy_headers: false,
        livekit_url: "wss://livekit.test".into(),
        livekit_api_key: "devkey".into(),
        livekit_api_secret: "devsecret-devsecret-devsecret-00".into(),
        agent_secret: "agent-secret-for-tests-0123456789".into(),
        ..Default::default()
    };
    let mut settings = settings;
    change(&mut settings);
    let st = build_state(settings).await.expect("state");
    let pool = st.pool.clone();
    let keep = st.clone();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app(st).into_make_service_with_connect_info::<std::net::SocketAddr>()).await.unwrap() });
    Srv { base: format!("http://{addr}/api/v1"), http: Client::new(), pool, st: keep }
}

impl Srv {
    pub async fn call(&self, method: &str, path: &str, token: Option<&str>, body: Option<Value>) -> (StatusCode, Value) {
        let url = format!("{}{}", self.base, path);
        let mut rb = self.http.request(method.parse().unwrap(), url);
        if let Some(t) = token { rb = rb.bearer_auth(t); }
        if let Some(b) = body { rb = rb.json(&b); }
        let r = rb.send().await.unwrap();
        let status = r.status();
        let text = r.text().await.unwrap();
        (status, serde_json::from_str(&text).unwrap_or(Value::String(text)))
    }
    pub async fn ok(&self, method: &str, path: &str, token: Option<&str>, body: Option<Value>) -> Value {
        let (s, v) = self.call(method, path, token, body).await;
        assert!(s.is_success(), "{method} {path} -> {s}: {v}");
        v
    }
    pub async fn multipart(&self, path: &str, token: Option<&str>, form: Form) -> (StatusCode, Value) {
        let mut rb = self.http.post(format!("{}{}", self.base, path)).multipart(form);
        if let Some(t) = token { rb = rb.bearer_auth(t); }
        let r = rb.send().await.unwrap();
        let s = r.status();
        let text = r.text().await.unwrap();
        (s, serde_json::from_str(&text).unwrap_or(Value::String(text)))
    }
    pub async fn signup(&self, company: &str) -> (String, String) {
        let tag = uuid::Uuid::new_v4().simple().to_string();
        let v = self.ok("POST", "/auth/signup", None, Some(json!({
            "company": format!("{company} {}", &tag[..6]), "name": "Asha Owner",
            "email": format!("owner-{tag}@example.com"), "password": "correct horse battery"
        }))).await;
        (v["token"].as_str().unwrap().to_string(), v["slug"].as_str().unwrap().to_string())
    }
}

pub const JD: &str = "We are hiring a Backend Engineer in Bengaluru. Required: Rust, PostgreSQL, Docker. \
Nice to have: Kubernetes, AWS. At least 3 years of experience building APIs.";


pub async fn make_job(s: &Srv, token: &str) -> String {
    let job = s.ok("POST", "/jobs", Some(token), Some(json!({"title": "Backend Engineer", "description": JD, "status": "open", "on_careers_page": true}))).await;
    job["id"].as_str().unwrap().to_string()
}

pub async fn add_user(s: &Srv, owner: &str, role: &str) -> String {
    let tag = uuid::Uuid::new_v4().simple().to_string();
    let email = format!("{role}-{tag}@example.com");
    s.ok("POST", "/users", Some(owner), Some(json!({"email": email, "name": format!("Test {role}"), "role": role, "password": "a long password 1"}))).await;
    s.ok("POST", "/auth/login", None, Some(json!({"email": email, "password": "a long password 1"}))).await["token"].as_str().unwrap().to_string()
}


/// Upload one text resume to a job and return (application_id, candidate_id).
pub async fn add_resume(s: &Srv, token: &str, job: &str, name: &str, email: &str, body: &str) -> (String, String) {
    let n = email.bytes().fold(7u64, |a, b| a.wrapping_mul(131).wrapping_add(b as u64)) % 100_000;
    let text = format!("{name}\n{email}\n+91 98765 {n:05}\nBengaluru\n\n{body}\n");
    let form = Form::new().part("files", reqwest::multipart::Part::bytes(text.into_bytes()).file_name("cv.txt"));
    let (st, v) = s.multipart(&format!("/jobs/{job}/upload"), Some(token), form).await;
    assert!(st.is_success(), "{v}");
    let apps = s.ok("GET", &format!("/jobs/{job}/applications"), Some(token), None).await;
    let a = apps.as_array().unwrap().iter().find(|a| a["email"] == email).unwrap_or_else(|| panic!("{apps}"));
    (a["application_id"].as_str().unwrap().to_string(), a["candidate_id"].as_str().unwrap().to_string())
}

pub async fn org_of(s: &Srv, token: &str) -> uuid::Uuid {
    let b = s.ok("GET", "/bootstrap", Some(token), None).await;
    let id = b["org"]["id"].as_str().or(b["user"]["org_id"].as_str()).unwrap_or_else(|| panic!("{b}"));
    id.parse().unwrap()
}

pub async fn drain_worker(s: &Srv) {
    for _ in 0..100 {
        if !hr_server::worker::run_one(&s.st).await.unwrap() { break; }
    }
}

/// Tests that run background jobs take turns: every test server shares one
/// database and one job queue, so a test running jobs could otherwise pick
/// up another test's job with the wrong settings.
pub async fn serial() -> tokio::sync::MutexGuard<'static, ()> {
    static LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    LOCK.lock().await
}

pub fn uniq() -> String { uuid::Uuid::new_v4().simple().to_string()[..10].to_string() }
