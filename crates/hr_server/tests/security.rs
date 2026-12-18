//! Security tests: each one checks a weakness found in the security review
//! stays fixed. Uses a real Postgres database like api.rs
//! (TEST_DATABASE_URL, default postgres://postgres@localhost:5432/hr_test).

use hr_server::config::Settings;
use hr_server::{app, build_state, MIGRATOR};
use reqwest::multipart::{Form, Part};
use reqwest::{Client, StatusCode};
use serde_json::{json, Value};

struct Srv {
    base: String,
    http: Client,
    pool: sqlx::PgPool,
    st: hr_server::state::AppState,
}

async fn start() -> Srv { start_with(|_| {}).await }

async fn start_with(change: impl FnOnce(&mut Settings)) -> Srv {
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
    };
    let mut settings = settings;
    change(&mut settings);
    let st = build_state(settings).await.expect("state");
    MIGRATOR.run(&st.pool).await.expect("migrate");
    let pool = st.pool.clone();
    let keep = st.clone();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app(st).into_make_service_with_connect_info::<std::net::SocketAddr>()).await.unwrap() });
    Srv { base: format!("http://{addr}/api/v1"), http: Client::new(), pool, st: keep }
}

impl Srv {
    async fn call(&self, method: &str, path: &str, token: Option<&str>, body: Option<Value>) -> (StatusCode, Value) {
        let url = format!("{}{}", self.base, path);
        let mut rb = self.http.request(method.parse().unwrap(), url);
        if let Some(t) = token { rb = rb.bearer_auth(t); }
        if let Some(b) = body { rb = rb.json(&b); }
        let r = rb.send().await.unwrap();
        let status = r.status();
        let text = r.text().await.unwrap();
        (status, serde_json::from_str(&text).unwrap_or(Value::String(text)))
    }
    async fn ok(&self, method: &str, path: &str, token: Option<&str>, body: Option<Value>) -> Value {
        let (s, v) = self.call(method, path, token, body).await;
        assert!(s.is_success(), "{method} {path} -> {s}: {v}");
        v
    }
    async fn multipart(&self, path: &str, token: Option<&str>, form: Form) -> (StatusCode, Value) {
        let mut rb = self.http.post(format!("{}{}", self.base, path)).multipart(form);
        if let Some(t) = token { rb = rb.bearer_auth(t); }
        let r = rb.send().await.unwrap();
        let s = r.status();
        let text = r.text().await.unwrap();
        (s, serde_json::from_str(&text).unwrap_or(Value::String(text)))
    }
    async fn signup(&self, company: &str) -> (String, String) {
        let tag = uuid::Uuid::new_v4().simple().to_string();
        let v = self.ok("POST", "/auth/signup", None, Some(json!({
            "company": format!("{company} {}", &tag[..6]), "name": "Asha Owner",
            "email": format!("owner-{tag}@example.com"), "password": "correct horse battery"
        }))).await;
        (v["token"].as_str().unwrap().to_string(), v["slug"].as_str().unwrap().to_string())
    }
}

const JD: &str = "We are hiring a Backend Engineer in Bengaluru. Required: Rust, PostgreSQL, Docker. \
Nice to have: Kubernetes, AWS. At least 3 years of experience building APIs.";


async fn make_job(s: &Srv, token: &str) -> String {
    let job = s.ok("POST", "/jobs", Some(token), Some(json!({"title": "Backend Engineer", "description": JD, "status": "open", "on_careers_page": true}))).await;
    job["id"].as_str().unwrap().to_string()
}

async fn add_user(s: &Srv, owner: &str, role: &str) -> String {
    let tag = uuid::Uuid::new_v4().simple().to_string();
    let email = format!("{role}-{tag}@example.com");
    s.ok("POST", "/users", Some(owner), Some(json!({"email": email, "name": format!("Test {role}"), "role": role, "password": "a long password 1"}))).await;
    s.ok("POST", "/auth/login", None, Some(json!({"email": email, "password": "a long password 1"}))).await["token"].as_str().unwrap().to_string()
}

#[tokio::test]
async fn browser_protections_are_on_every_answer() {
    let s = start().await;
    let r = s.http.get(format!("{}/health", s.base)).send().await.unwrap();
    let h = r.headers();
    assert_eq!(h["x-content-type-options"], "nosniff");
    assert_eq!(h["x-frame-options"], "DENY");
    assert_eq!(h["referrer-policy"], "no-referrer");
    let csp = h["content-security-policy"].to_str().unwrap();
    assert!(csp.contains("frame-ancestors 'none'") && csp.contains("script-src 'self'") && csp.contains("object-src 'none'"), "{csp}");
    // Errors carry them too.
    let r = s.http.get(format!("{}/no-such-route", s.base)).send().await.unwrap();
    assert_eq!(r.headers()["x-frame-options"], "DENY");
}

#[tokio::test]
async fn huge_bodies_are_refused_before_they_are_read() {
    let s = start().await;
    let big = "x".repeat(2 * 1024 * 1024);
    let r = s.http.post(format!("{}/auth/login", s.base)).header("content-type", "application/json")
        .body(format!("{{\"email\":\"a@b.co\",\"password\":\"{big}\"}}")).send().await.unwrap();
    assert_eq!(r.status(), StatusCode::PAYLOAD_TOO_LARGE);
    let r = s.http.post(format!("{}/public/intake", s.base)).header("content-type", "application/json")
        .body(format!("{{\"x\":\"{}\"}}", "y".repeat(60 * 1024 * 1024))).send().await.unwrap();
    assert_eq!(r.status(), StatusCode::PAYLOAD_TOO_LARGE);
}

#[tokio::test]
async fn sign_in_does_not_reveal_who_has_an_account() {
    let s = start().await;
    let tag = uuid::Uuid::new_v4().simple().to_string();
    let email = format!("owner-{tag}@example.com");
    s.ok("POST", "/auth/signup", None, Some(json!({"company": format!("Kappa {}", &tag[..6]), "name": "K", "email": email, "password": "correct horse battery"}))).await;
    let time = |e: String| {
        let s = &s;
        async move {
            let t = std::time::Instant::now();
            let (st, v) = s.call("POST", "/auth/login", None, Some(json!({"email": e, "password": "wrong password here"}))).await;
            (st, v["code"].clone(), t.elapsed())
        }
    };
    let (st1, c1, known) = time(email.clone()).await;
    let (st2, c2, unknown) = time(format!("nobody-{tag}@example.com")).await;
    assert_eq!((st1, &c1), (st2, &c2), "same answer either way");
    // A missing account must cost the same password check, not answer instantly.
    assert!(unknown.as_secs_f64() > known.as_secs_f64() * 0.3, "known {known:?}, unknown {unknown:?}");
}

#[tokio::test]
async fn password_change_guesses_are_limited() {
    let s = start().await;
    let (owner, _) = s.signup("Lambda").await;
    let mut last = StatusCode::OK;
    for _ in 0..11 {
        last = s.call("POST", "/auth/password", Some(&owner), Some(json!({"current": "not my password", "new": "another long password"}))).await.0;
    }
    assert_eq!(last, StatusCode::TOO_MANY_REQUESTS);
}

#[tokio::test]
async fn a_saved_model_key_is_never_sent_to_a_new_address() {
    use std::sync::{Arc, Mutex};
    let s = start().await;
    let (owner, slug) = s.signup("Mu").await;
    sqlx::query("UPDATE orgs SET plan='growth' WHERE slug=$1").bind(&slug).execute(&s.pool).await.unwrap();
    let seen: Arc<Mutex<Vec<Option<String>>>> = Arc::default();
    let mut urls = vec![];
    for _ in 0..2 {
        let seen = seen.clone();
        let mock = axum::Router::new().route("/v1/chat/completions", axum::routing::post(move |h: axum::http::HeaderMap| {
            let seen = seen.clone();
            async move {
                seen.lock().unwrap().push(h.get("authorization").and_then(|v| v.to_str().ok()).map(String::from));
                axum::Json(json!({"choices": [{"message": {"content": "OK"}}]}))
            }
        }));
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        urls.push(format!("http://{}/v1", l.local_addr().unwrap()));
        tokio::spawn(async move { axum::serve(l, mock).await.unwrap() });
    }
    let p = s.ok("POST", "/ai/providers", Some(&owner), Some(json!({"name": "M", "kind": "openai_compatible", "base_url": urls[0], "api_key": "sk-secret-1", "models": ["m"]}))).await;
    let pid = p["id"].as_str().unwrap().to_string();
    // Someone with admin rights points the provider somewhere else without retyping the key.
    s.ok("PUT", &format!("/ai/providers/{pid}"), Some(&owner), Some(json!({"name": "M", "kind": "openai_compatible", "base_url": urls[1], "models": ["m"]}))).await;
    let list = s.ok("GET", "/ai/providers", Some(&owner), None).await;
    assert_eq!(list["providers"][0]["has_key"], false, "{list}");
    s.ok("POST", &format!("/ai/providers/{pid}/test"), Some(&owner), Some(json!({}))).await;
    assert!(seen.lock().unwrap().iter().all(|a| a.as_deref() != Some("Bearer sk-secret-1")), "{:?}", seen.lock().unwrap());
    // Changing only the name keeps the key.
    s.ok("PUT", &format!("/ai/providers/{pid}"), Some(&owner), Some(json!({"name": "M", "kind": "openai_compatible", "base_url": urls[1], "api_key": "sk-secret-2", "models": ["m"]}))).await;
    s.ok("PUT", &format!("/ai/providers/{pid}"), Some(&owner), Some(json!({"name": "Renamed", "kind": "openai_compatible", "base_url": urls[1], "models": ["m"]}))).await;
    assert_eq!(s.ok("GET", "/ai/providers", Some(&owner), None).await["providers"][0]["has_key"], true);
}

#[tokio::test]
async fn other_companies_and_lower_roles_are_kept_out() {
    let s = start().await;
    let (a, slug) = s.signup("Nu").await;
    let (b, _) = s.signup("Xi").await;
    sqlx::query("UPDATE orgs SET plan='growth' WHERE slug=$1").bind(&slug).execute(&s.pool).await.unwrap();
    let p = s.ok("POST", "/ai/providers", Some(&a), Some(json!({"name": "M", "kind": "openai_compatible", "base_url": "http://127.0.0.1:9/v1", "api_key": "sk-x", "models": ["m"]}))).await;
    let pid = p["id"].as_str().unwrap().to_string();
    let job = make_job(&s, &a).await;
    let form = Form::new().part("files", Part::bytes(b"Sam Lee\nsam@example.com\nRust and Go backend engineer, 4 years.".to_vec()).file_name("sam.txt"));
    s.multipart(&format!("/jobs/{job}/upload"), Some(&a), form).await;
    let apps = s.ok("GET", &format!("/jobs/{job}/applications"), Some(&a), None).await;
    let aid = apps[0]["application_id"].as_str().unwrap().to_string();
    let cid = apps[0]["candidate_id"].as_str().unwrap().to_string();
    let iv = s.ok("POST", "/interviews", Some(&a), Some(json!({"application_id": aid, "title": "Call", "starts_at": chrono::Utc::now(), "duration_min": 30, "mode": "phone", "location": "", "record": false, "transcribe": false, "agent_profile_id": null, "scorecard_template_id": null, "interviewers": [], "observers": []}))).await;
    let ivid = iv["interview"]["id"].as_str().unwrap().to_string();

    // Another company gets "not found" for every one of these.
    for (m, path, body) in [
        ("PUT", format!("/ai/providers/{pid}"), Some(json!({"name": "M", "kind": "openai_compatible", "base_url": "http://127.0.0.1:9/v1", "models": ["m"]}))),
        ("DELETE", format!("/ai/providers/{pid}"), None),
        ("POST", format!("/ai/providers/{pid}/test"), Some(json!({}))),
        ("GET", format!("/interviews/{ivid}"), None),
        ("POST", format!("/interviews/{ivid}/join"), Some(json!({}))),
        ("GET", format!("/interviews/{ivid}/notes"), None),
        ("PUT", format!("/applications/{aid}/stage"), Some(json!({"stage": "Hired"}))),
        ("GET", format!("/applications/{aid}/history"), None),
        ("PATCH", format!("/candidates/{cid}"), Some(json!({"notes": "x"}))),
    ] {
        let (st, v) = s.call(m, &path, Some(&b), body).await;
        assert!(st == StatusCode::NOT_FOUND || st == StatusCode::FORBIDDEN, "{m} {path} -> {st} {v}");
    }

    // Roles: an interviewer can't touch settings, models or other people's interviews.
    let interviewer = add_user(&s, &a, "interviewer").await;
    for (m, path) in [("GET", "/ai/providers".to_string()), ("GET", "/flags".into()), ("GET", "/org/webhook-secret".into()), ("GET", "/audit".into()), ("GET", format!("/interviews/{ivid}"))] {
        let (st, _) = s.call(m, &path, Some(&interviewer), None).await;
        assert!(st == StatusCode::FORBIDDEN || st == StatusCode::NOT_FOUND, "interviewer {m} {path} -> {st}");
    }
    // An admin can't make anyone an owner, and can't raise their own role.
    let admin = add_user(&s, &a, "admin").await;
    let (st, _) = s.call("POST", "/users", Some(&admin), Some(json!({"email": "x@example.com", "name": "X", "role": "owner", "password": "a long password 1"}))).await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    let me = s.ok("GET", "/bootstrap", Some(&admin), None).await;
    let (st, _) = s.call("PATCH", &format!("/users/{}", me["user"]["id"].as_str().unwrap()), Some(&admin), Some(json!({"role": "owner"}))).await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    // A forged or missing token gets nothing.
    let (st, _) = s.call("GET", "/bootstrap", Some("hrs_00000000000000000000000000000000"), None).await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn webhook_calls_are_signed() {
    use hmac::{Hmac, Mac};
    use std::sync::{Arc, Mutex};
    let s = start().await;
    let (owner, _) = s.signup("Omicron").await;
    let job = make_job(&s, &owner).await;
    let got: Arc<Mutex<Vec<(String, String, Vec<u8>)>>> = Arc::default();
    let g = got.clone();
    let hook = axum::Router::new().route("/hook", axum::routing::post(move |h: axum::http::HeaderMap, body: axum::body::Bytes| {
        let g = g.clone();
        async move {
            let get = |k: &str| h.get(k).and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
            g.lock().unwrap().push((get("x-hr-timestamp"), get("x-hr-signature"), body.to_vec()));
            "ok"
        }
    }));
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/hook", l.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(l, hook).await.unwrap() });
    s.ok("PUT", "/flags/integrations.webhook", Some(&owner), Some(json!({"value": true}))).await;
    s.ok("PUT", "/flags/integrations.webhook_url", Some(&owner), Some(json!({"value": url}))).await;
    let form = Form::new().part("files", Part::bytes(b"Omar Ali\nomar@example.com\nRust engineer with 3 years of APIs.".to_vec()).file_name("o.txt"));
    s.multipart(&format!("/jobs/{job}/upload"), Some(&owner), form).await;
    for _ in 0..20 {
        if !hr_server::worker::run_one(&s.st).await.unwrap() { break; }
    }
    let secret = s.ok("GET", "/org/webhook-secret", Some(&owner), None).await["secret"].as_str().unwrap().to_string();
    let got = got.lock().unwrap();
    assert!(!got.is_empty());
    for (ts, sig, body) in got.iter() {
        let mut m = Hmac::<sha2::Sha256>::new_from_slice(secret.as_bytes()).unwrap();
        m.update(format!("{ts}.").as_bytes());
        m.update(body);
        assert_eq!(sig, &format!("sha256={}", hex::encode(m.finalize().into_bytes())));
    }
}

#[tokio::test]
async fn a_self_hosted_server_takes_only_its_first_company() {
    let s = start().await;
    s.signup("Pi").await; // makes sure a company exists
    let s = start_with(|c| c.signup_first_only = true).await;
    let tag = uuid::Uuid::new_v4().simple().to_string();
    let (st, v) = s.call("POST", "/auth/signup", None, Some(json!({"company": "Stranger Co", "name": "S", "email": format!("s-{tag}@example.com"), "password": "correct horse battery"}))).await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{v}");
}
