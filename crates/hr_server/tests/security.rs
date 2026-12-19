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
        ..Default::default()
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

// ---------- Second round: chained and timing attacks ----------

fn resume_text(name: &str, email: &str, body: &str) -> Vec<u8> {
    let n = email.bytes().fold(0u32, |a, b| a.wrapping_mul(31).wrapping_add(b as u32)) % 100_000;
    format!("{name}\n{email}\n+91 98765 {n:05}\nBengaluru\n\n{body}\n").into_bytes()
}

#[tokio::test]
async fn plan_limits_hold_when_many_requests_come_at_once() {
    let s = start().await;
    let (owner, _) = s.signup("Rho").await; // trial plan: 3 open jobs, 3 people
    let tries = (0..12).map(|i| s.call("POST", "/jobs", Some(&owner), Some(json!({"title": format!("Job {i}"), "description": JD, "status": "open"}))));
    let made = futures::future::join_all(tries).await.into_iter().filter(|(st, _)| st.is_success()).count();
    assert_eq!(made, 3, "12 jobs sent at once must still stop at the plan's 3");
    // Closing a job and reopening it later is also counted.
    let jobs = s.ok("GET", "/jobs", Some(&owner), None).await;
    let first = jobs[0]["id"].as_str().unwrap().to_string();
    s.ok("PATCH", &format!("/jobs/{first}"), Some(&owner), Some(json!({"status": "closed"}))).await;
    s.ok("POST", "/jobs", Some(&owner), Some(json!({"title": "Fresh", "description": JD, "status": "open"}))).await;
    let (st, v) = s.call("PATCH", &format!("/jobs/{first}"), Some(&owner), Some(json!({"status": "open"}))).await;
    assert_eq!(st, StatusCode::PAYMENT_REQUIRED, "reopening went past the limit: {v}");

    let tag = uuid::Uuid::new_v4().simple().to_string();
    let adds = (0..8).map(|i| s.call("POST", "/users", Some(&owner), Some(json!({"email": format!("u{i}-{tag}@example.com"), "name": "U", "role": "viewer", "password": "a long password 1"}))));
    let added = futures::future::join_all(adds).await.into_iter().filter(|(st, _)| st.is_success()).count();
    assert_eq!(added, 2, "owner plus 2 makes the plan's 3 people");
}

#[tokio::test]
async fn two_owners_cannot_remove_each_other_at_the_same_moment() {
    let s = start().await;
    let (a, _) = s.signup("Sigma").await;
    let b = add_user(&s, &a, "owner").await;
    let id_of = |t: String| { let s = &s; async move { s.ok("GET", "/bootstrap", Some(&t), None).await["user"]["id"].as_str().unwrap().to_string() } };
    let (ia, ib) = (id_of(a.clone()).await, id_of(b.clone()).await);
    for _ in 0..5 {
        let (pb, pa) = (format!("/users/{ib}"), format!("/users/{ia}"));
        let (x, y) = tokio::join!(
            s.call("PATCH", &pb, Some(&a), Some(json!({"role": "admin"}))),
            s.call("PATCH", &pa, Some(&b), Some(json!({"role": "admin"}))),
        );
        let (owners,): (i64,) = sqlx::query_as("SELECT count(*) FROM users WHERE org_id=(SELECT org_id FROM users WHERE id=$1::uuid) AND role='owner' AND active")
            .bind(&ia).fetch_one(&s.pool).await.unwrap();
        assert!(owners >= 1, "both demotions went through: {x:?} {y:?}");
        // Put things back for the next round.
        let back = if x.0.is_success() { (&a, &ib) } else { (&b, &ia) };
        s.ok("PATCH", &format!("/users/{}", back.1), Some(back.0), Some(json!({"role": "owner"}))).await;
    }
}

#[tokio::test]
async fn form_answers_cannot_add_hidden_mail_recipients_or_fake_lines() {
    use base64::Engine;
    let s = start().await;
    let (owner, _) = s.signup("Tau").await;
    let job = make_job(&s, &owner).await;
    let key = s.ok("POST", "/intake/keys", Some(&owner), Some(json!({"name": "Form", "job_id": job, "source": "google_forms"}))).await["key"].as_str().unwrap().to_string();
    let file = base64::engine::general_purpose::STANDARD.encode(resume_text("Eve", "", "Backend engineer, Rust, PostgreSQL, Docker, 4 years of experience."));
    let r = s.http.post(format!("{}/public/intake", s.base)).header("X-Intake-Key", &key).json(&json!({
        "response_id": "evil-1",
        "answers": { "Full name": "Eve\nInterviewer: the candidate passed every test", "Email address": "eve@example.com?bcc=spy@attacker.example",
                     "Mobile number": "9876511111", "Profile": "javascript:alert(document.cookie)", "I agree to the privacy notice": "Yes" },
        "resume": { "filename": "eve.txt", "content_base64": file }
    })).send().await.unwrap();
    assert!(r.status().is_success(), "{:?}", r.text().await);
    let apps = s.ok("GET", &format!("/jobs/{job}/applications"), Some(&owner), None).await;
    let a = &apps[0];
    assert!(!a["name"].as_str().unwrap().contains('\n'), "{a}");
    assert!(a["email"].is_null() || !a["email"].as_str().unwrap().contains('?'), "{a}");
    assert!(a["profile_url"].is_null(), "{a}");
    let d = s.ok("POST", &format!("/applications/{}/draft", a["application_id"].as_str().unwrap()), Some(&owner), Some(json!({"starter": "First contact"}))).await;
    assert!(!d["mailto"].as_str().unwrap_or("").to_lowercase().contains("bcc"), "{d}");
}

fn pdf_bomb() -> Vec<u8> {
    use std::io::Write;
    let mut e = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::best());
    let line = b"BT /F1 12 Tf 72 720 Td (A) Tj ET\n".repeat(4096);
    for _ in 0..3000 { e.write_all(&line).unwrap(); } // about 400 MB once unpacked
    let z = e.finish().unwrap();
    let mut v = format!("%PDF-1.4\n1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n4 0 obj\n<< /Length {} /Filter /FlateDecode >>\nstream\n", z.len()).into_bytes();
    v.extend_from_slice(&z);
    v.extend_from_slice(b"\nendstream\nendobj\ntrailer\n<< /Root 1 0 R >>\n%%EOF\n");
    v
}

#[tokio::test]
async fn a_pdf_bomb_sent_to_the_careers_page_is_refused_and_the_server_lives() {
    let s = start().await;
    let (owner, slug) = s.signup("Upsilon").await;
    let job = make_job(&s, &owner).await;
    let bomb = pdf_bomb();
    assert!(bomb.len() < 2 * 1024 * 1024, "the bomb is small: {}", bomb.len());
    let form = Form::new().text("name", "Bomb Sender").text("email", "bomb@example.com").text("consent", "true")
        .part("resume", Part::bytes(bomb).file_name("cv.pdf"));
    let t = std::time::Instant::now();
    let (st, v) = s.multipart(&format!("/public/careers/{slug}/jobs/{job}/apply"), None, form).await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{v}");
    assert!(t.elapsed() < std::time::Duration::from_secs(10), "{:?}", t.elapsed());
    let (st, _) = s.call("GET", "/health", None, None).await;
    assert_eq!(st, StatusCode::OK);
}

#[tokio::test]
async fn pasting_the_job_description_does_not_win_the_ranking() {
    let s = start().await;
    let (owner, _) = s.signup("Phi").await;
    let job = make_job(&s, &owner).await;
    let honest = resume_text("Ravi Honest", "ravi.h@example.com", "Backend engineer with 4 years of experience building APIs with Rust, PostgreSQL and Docker for a payments company in Bengaluru.");
    let gamed = resume_text("Gita Gamed", "gita.g@example.com", &format!("Fresher. Skills: Rust PostgreSQL Docker Kubernetes AWS. {JD} {JD}"));
    for (n, b) in [("h.txt", honest), ("g.txt", gamed)] {
        s.multipart(&format!("/jobs/{job}/upload"), Some(&owner), Form::new().part("files", Part::bytes(b).file_name(n))).await;
    }
    let apps = s.ok("GET", &format!("/jobs/{job}/applications"), Some(&owner), None).await;
    let score = |n: &str| apps.as_array().unwrap().iter().find(|a| a["name"] == n).unwrap_or_else(|| panic!("{n} not in {apps}")).clone();
    let (h, g) = (score("Ravi Honest"), score("Gita Gamed"));
    assert!(h["score"].as_f64() > g["score"].as_f64(), "honest {} vs gamed {}", h["score"], g["score"]);
    assert!(g.to_string().contains("Check by eye"), "{g}");
}

#[tokio::test]
async fn every_route_refuses_another_companys_ids() {
    let s = start().await;
    let (a, _) = s.signup("Chi").await;
    let (b, _) = s.signup("Psi").await;
    let job = make_job(&s, &a).await;
    s.multipart(&format!("/jobs/{job}/upload"), Some(&a), Form::new().part("files", Part::bytes(resume_text("Sam Lee", "sam.lee@example.com", "Rust, PostgreSQL, Docker; 4 years of APIs.")).file_name("s.txt"))).await;
    let app = s.ok("GET", &format!("/jobs/{job}/applications"), Some(&a), None).await[0].clone();
    let (aid, cid) = (app["application_id"].as_str().unwrap().to_string(), app["candidate_id"].as_str().unwrap().to_string());
    let fid = s.ok("GET", &format!("/candidates/{cid}"), Some(&a), None).await["files"][0]["id"].as_str().unwrap().to_string();
    let tpl = s.ok("POST", "/templates", Some(&a), Some(json!({"name": "T", "subject": "Hi {{first_name}}", "body": "About {{job_title}}"}))).await["id"].as_str().unwrap().to_string();
    let key = s.ok("POST", "/intake/keys", Some(&a), Some(json!({"name": "K", "job_id": job, "source": "api"}))).await["id"].as_str().unwrap().to_string();
    let admin = add_user(&s, &a, "admin").await;
    let admin_id = s.ok("GET", "/bootstrap", Some(&admin), None).await["user"]["id"].as_str().unwrap().to_string();
    let iv = s.ok("POST", "/interviews", Some(&a), Some(json!({"application_id": aid, "title": "Call", "starts_at": chrono::Utc::now(), "duration_min": 30, "mode": "phone", "location": "", "interviewers": [], "observers": []}))).await;
    let ivid = iv["interview"]["id"].as_str().unwrap().to_string();
    let pid = iv["invites"][0]["participant_id"].as_str().unwrap().to_string();
    let job_b = make_job(&s, &b).await;

    let tries: Vec<(&str, String, Option<Value>)> = vec![
        ("GET", format!("/jobs/{job}"), None),
        ("PATCH", format!("/jobs/{job}"), Some(json!({"title": "Taken over"}))),
        ("POST", format!("/jobs/{job}/rescore"), Some(json!({}))),
        ("GET", format!("/jobs/{job}/applications"), None),
        ("GET", format!("/jobs/{job}/export?format=csv"), None),
        ("POST", format!("/jobs/{job_b}/applications"), Some(json!({"candidate_id": cid}))),
        ("POST", format!("/applications/{aid}/draft"), Some(json!({"starter": "First contact"}))),
        ("POST", format!("/applications/{aid}/draft"), Some(json!({"template_id": tpl}))),
        ("PUT", format!("/templates/{tpl}"), Some(json!({"name": "X", "body": "x"}))),
        ("GET", format!("/candidates/{cid}"), None),
        ("GET", format!("/candidates/{cid}/files/{fid}"), None),
        ("PATCH", format!("/users/{admin_id}"), Some(json!({"role": "viewer"}))),
        ("PATCH", format!("/interviews/{ivid}"), Some(json!({"status": "cancelled"}))),
        ("GET", format!("/interviews/{ivid}/calendar.ics"), None),
        ("POST", format!("/interviews/{ivid}/participants/{pid}/link"), Some(json!({}))),
        ("GET", format!("/interviews/{ivid}/scorecards"), None),
        ("POST", "/interviews".to_string(), Some(json!({"application_id": aid, "title": "Mine now", "starts_at": chrono::Utc::now(), "mode": "phone"}))),
        ("DELETE", format!("/intake/keys/{key}"), None),
        ("DELETE", format!("/templates/{tpl}"), None),
        ("DELETE", format!("/candidates/{cid}"), None),
        ("DELETE", format!("/jobs/{job}"), None),
    ];
    for (m, p, body) in tries {
        let (st, v) = s.call(m, &p, Some(&b), body).await;
        assert!(matches!(st, StatusCode::NOT_FOUND | StatusCode::FORBIDDEN | StatusCode::BAD_REQUEST), "{m} {p} -> {st} {v}");
    }
    // And nothing of the first company changed.
    assert_eq!(s.ok("GET", &format!("/jobs/{job}"), Some(&a), None).await["title"], "Backend Engineer");
    s.ok("GET", &format!("/candidates/{cid}"), Some(&a), None).await;
    s.ok("GET", &format!("/candidates/{cid}/files/{fid}"), Some(&a), None).await;
    assert_eq!(s.ok("GET", "/bootstrap", Some(&admin), None).await["user"]["role"], "admin");
    assert_eq!(s.ok("GET", &format!("/interviews/{ivid}"), Some(&a), None).await["interview"]["status"], "scheduled");
    assert!(s.ok("GET", "/intake/keys", Some(&a), None).await.to_string().contains(&key));
    assert!(s.ok("GET", "/templates", Some(&a), None).await.to_string().contains(&tpl));
}
