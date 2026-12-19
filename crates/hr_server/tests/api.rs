//! End-to-end tests of the phase 1 API against a real Postgres database.
//! Set TEST_DATABASE_URL (default postgres://postgres@localhost:5432/hr_test).
//! Each test makes its own companies with random names, so tests can share
//! one database and run in parallel.

use hr_server::config::Settings;
use hr_server::{app, build_state, MIGRATOR};
use reqwest::multipart::{Form, Part};
use reqwest::{Client, StatusCode};
use serde_json::{json, Value};
use std::io::Write;

struct Srv {
    base: String,
    http: Client,
    pool: sqlx::PgPool,
    st: hr_server::state::AppState,
}

async fn start() -> Srv {
    let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let data = std::env::temp_dir().join(format!("hr-test-{}", uuid::Uuid::new_v4()));
    // A stand-in for LiveKit's room API (the server opens and ends rooms).
    let lk = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let lk_url = format!("ws://{}", lk.local_addr().unwrap());
    let lk_app = axum::Router::new().route("/twirp/livekit.RoomService/{method}", axum::routing::post(|| async { axum::Json(serde_json::json!({})) }));
    tokio::spawn(async move { axum::serve(lk, lk_app).await.unwrap() });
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
        livekit_url: lk_url,
        livekit_api_key: "devkey".into(),
        livekit_api_secret: "devsecret-devsecret-devsecret-00".into(),
        agent_secret: "agent-secret-for-tests-0123456789".into(),
        ..Default::default()
    };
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

fn resume(name: &str, email: &str, skills: &str, years: u32) -> Vec<u8> {
    format!("{name}\n{email}\n+91 98765 4{years:04}\nBengaluru\n\nSummary\nBackend engineer with {years} years of experience.\n\nSkills\n{skills}\n").into_bytes()
}

async fn make_job(s: &Srv, token: &str) -> String {
    let job = s.ok("POST", "/jobs", Some(token), Some(json!({
        "title": "Backend Engineer", "description": JD, "status": "open", "on_careers_page": true
    }))).await;
    let req: Vec<String> = serde_json::from_value(job["required_skills"].clone()).unwrap();
    assert!(req.contains(&"rust".to_string()), "JD parsing found required skills: {req:?}");
    job["id"].as_str().unwrap().to_string()
}

#[tokio::test]
async fn phase1_full_flow() {
    let s = start().await;
    let (token, slug) = s.signup("Acme").await;

    // Bootstrap gives the screens everything they need.
    let boot = s.ok("GET", "/bootstrap", Some(&token), None).await;
    assert_eq!(boot["user"]["role"], "owner");
    assert_eq!(boot["flags"]["intake.careers_page"], true);
    assert!(boot["stages"].as_array().unwrap().len() >= 5);

    let job = make_job(&s, &token).await;

    // Careers page: public, lists the job, takes an application with consent.
    let page = s.ok("GET", &format!("/public/careers/{slug}"), None, None).await;
    assert_eq!(page["jobs"].as_array().unwrap().len(), 1, "{page}");
    let jobpage = s.ok("GET", &format!("/public/careers/{slug}/jobs/{job}"), None, None).await;
    assert!(jobpage["consent_text"].as_str().unwrap().len() > 40);

    let apply = |consent: &str, honeypot: &str| {
        Form::new()
            .text("name", "Priya Raman").text("email", "priya@example.com").text("phone", "+91 99887 76655")
            .text("consent", consent.to_string()).text("website", honeypot.to_string())
            .part("resume", Part::bytes(resume("Priya Raman", "priya@example.com", "Rust, PostgreSQL, Docker, Kubernetes", 5)).file_name("priya.txt"))
    };
    let (st, v) = s.multipart(&format!("/public/careers/{slug}/jobs/{job}/apply"), None, apply("false", "")).await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "consent is required: {v}");
    let (st, v) = s.multipart(&format!("/public/careers/{slug}/jobs/{job}/apply"), None, apply("true", "")).await;
    assert!(st.is_success(), "{v}");
    // A bot filling the hidden field is quietly ignored.
    let (st, _) = s.multipart(&format!("/public/careers/{slug}/jobs/{job}/apply"), None, apply("true", "http://spam")).await;
    assert!(st.is_success());

    // Manual upload: one plain file plus a ZIP of two, one of them the same
    // person as the careers applicant (should merge, not duplicate).
    let mut zbuf = std::io::Cursor::new(vec![]);
    {
        let mut z = zip::ZipWriter::new(&mut zbuf);
        let o = zip::write::SimpleFileOptions::default();
        z.start_file("cvs/ravi.txt", o).unwrap();
        z.write_all(&resume("Ravi Kumar", "ravi@example.com", "Java, Spring", 2)).unwrap();
        z.start_file("cvs/priya-again.txt", o).unwrap();
        z.write_all(&resume("Priya Raman", "PRIYA@example.com", "Rust, PostgreSQL, Docker, AWS", 5)).unwrap();
        z.start_file("__MACOSX/._junk.txt", o).unwrap();
        z.write_all(b"junk").unwrap();
        z.finish().unwrap();
    }
    let form = Form::new()
        .part("files", Part::bytes(resume("Meera Shah", "meera@example.com", "Rust, Docker", 4)).file_name("meera.txt"))
        .part("files", Part::bytes(zbuf.into_inner()).file_name("batch.zip"));
    let (st, rep) = s.multipart(&format!("/jobs/{job}/upload"), Some(&token), form).await;
    assert!(st.is_success(), "{rep}");
    assert_eq!(rep["added"], 2, "{rep}");
    assert_eq!(rep["merged"], 1, "{rep}");

    // CSV import from a job portal export.
    let csv = "Name,Email ID,Mobile No.,Key Skills,Total Experience,Current Location\n\
               Kiran Rao,kiran@example.com,9000011111,\"Rust, PostgreSQL\",6 Year(s) 2 Month(s),Pune\n\
               No Contact,,,Python,1 Year(s),Delhi\n";
    let form = Form::new().part("file", Part::bytes(csv.as_bytes().to_vec()).file_name("naukri.csv"));
    let (st, imp) = s.multipart(&format!("/jobs/{job}/import"), Some(&token), form).await;
    assert!(st.is_success(), "{imp}");
    assert_eq!(imp["report"]["added"], 1, "{imp}");

    // Ranked list: best match first; four distinct people on the job.
    let ranked = s.ok("GET", &format!("/jobs/{job}/applications"), Some(&token), None).await;
    let rows = ranked.as_array().unwrap();
    assert_eq!(rows.len(), 4, "{ranked}");
    let scores: Vec<f64> = rows.iter().map(|r| r["score"].as_f64().unwrap()).collect();
    assert!(scores.windows(2).all(|w| w[0] >= w[1]), "sorted by score: {scores:?}");
    assert_ne!(rows[0]["name"], "Ravi Kumar");
    let ravi = rows.iter().find(|r| r["name"] == "Ravi Kumar").unwrap();
    assert!(ravi["score"].as_f64().unwrap() < rows[0]["score"].as_f64().unwrap());

    // Move the top person along the pipeline; unknown stages are refused.
    let app_id = rows[0]["application_id"].as_str().unwrap();
    let (st, _) = s.call("PUT", &format!("/applications/{app_id}/stage"), Some(&token), Some(json!({"stage": "Teleported"}))).await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    let mv = s.ok("PUT", &format!("/applications/{app_id}/stage"), Some(&token), Some(json!({"stage": "Shortlisted"}))).await;
    assert_eq!(mv["changed"], true);
    let hist = s.ok("GET", &format!("/applications/{app_id}/history"), Some(&token), None).await;
    assert_eq!(hist.as_array().unwrap().len(), 1, "{hist}");

    // Exports.
    let r = s.http.get(format!("{}/jobs/{job}/export?format=csv", s.base)).bearer_auth(&token).send().await.unwrap();
    assert!(r.status().is_success());
    let body = r.text().await.unwrap();
    assert_eq!(body.lines().count(), 5, "header + 4 rows:\n{body}");
    let r = s.http.get(format!("{}/jobs/{job}/export?format=xlsx&stages=Shortlisted", s.base)).bearer_auth(&token).send().await.unwrap();
    assert!(r.status().is_success());
    let bytes = r.bytes().await.unwrap();
    assert_eq!(&bytes[..2], b"PK", "xlsx is a zip");

    // Audit trail recorded the work.
    let audit = s.ok("GET", "/audit", Some(&token), None).await;
    assert!(audit.as_array().unwrap().len() >= 5);

    // Privacy erase removes the person entirely.
    let cid = ravi["candidate_id"].as_str().unwrap();
    s.ok("DELETE", &format!("/candidates/{cid}"), Some(&token), None).await;
    let (st, _) = s.call("GET", &format!("/candidates/{cid}"), Some(&token), None).await;
    assert_eq!(st, StatusCode::NOT_FOUND);
    let left: i64 = sqlx::query_scalar("SELECT count(*) FROM candidates WHERE id = $1::uuid").bind(cid).fetch_one(&s.pool).await.unwrap();
    assert_eq!(left, 0);
}

#[tokio::test]
async fn companies_cannot_see_each_other() {
    let s = start().await;
    let (a, _) = s.signup("Alpha").await;
    let (b, _) = s.signup("Beta").await;
    let job = make_job(&s, &a).await;
    let form = Form::new().part("files", Part::bytes(resume("Sam Lee", "sam@example.com", "Rust", 3)).file_name("sam.txt"));
    let (_, rep) = s.multipart(&format!("/jobs/{job}/upload"), Some(&a), form).await;
    let cid = rep["items"][0]["candidate_id"].as_str().unwrap().to_string();

    for path in [format!("/jobs/{job}"), format!("/jobs/{job}/applications"), format!("/candidates/{cid}"), format!("/jobs/{job}/export")] {
        let (st, _) = s.call("GET", &path, Some(&b), None).await;
        assert_eq!(st, StatusCode::NOT_FOUND, "Beta must not read {path}");
    }
    let (st, _) = s.call("DELETE", &format!("/candidates/{cid}"), Some(&b), None).await;
    assert_eq!(st, StatusCode::NOT_FOUND);
    let list = s.ok("GET", "/candidates", Some(&b), None).await;
    assert_eq!(list["items"].as_array().map(|v| v.len()).unwrap_or_else(|| list.as_array().unwrap().len()), 0, "{list}");
    let (st, _) = s.call("GET", "/jobs", None, None).await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn roles_flags_and_blind_mode() {
    let s = start().await;
    let (owner, slug) = s.signup("Gamma").await;
    let job = make_job(&s, &owner).await;
    let form = Form::new().part("files", Part::bytes(resume("Nisha Verma", "nisha@example.com", "Rust, Docker", 4)).file_name("n.txt"));
    s.multipart(&format!("/jobs/{job}/upload"), Some(&owner), form).await;

    // A viewer can read but not change things.
    let tag = uuid::Uuid::new_v4().simple().to_string();
    let email = format!("viewer-{tag}@example.com");
    s.ok("POST", "/users", Some(&owner), Some(json!({"email": email, "name": "Vik Viewer", "role": "viewer", "password": "viewer password 1"}))).await;
    let viewer = s.ok("POST", "/auth/login", None, Some(json!({"email": email, "password": "viewer password 1"}))).await["token"].as_str().unwrap().to_string();
    s.ok("GET", "/jobs", Some(&viewer), None).await;
    let (st, _) = s.call("POST", "/jobs", Some(&viewer), Some(json!({"title": "X", "description": JD}))).await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    let (st, _) = s.call("GET", "/flags", Some(&viewer), None).await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    let (st, _) = s.call("POST", "/auth/login", None, Some(json!({"email": email, "password": "wrong password!!"}))).await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);

    // Owner turns blind screening on: names are hidden for New applicants.
    s.ok("PUT", "/flags/screening.blind_mode", Some(&owner), Some(json!({"value": true}))).await;
    let rows = s.ok("GET", &format!("/jobs/{job}/applications"), Some(&owner), None).await;
    assert_eq!(rows[0]["hidden"], true, "{rows}");
    assert_ne!(rows[0]["name"], "Nisha Verma");
    assert!(rows[0]["email"].is_null());

    // Values are type-checked, and locked flags can't be changed by a company.
    let (st, _) = s.call("PUT", "/flags/screening.blind_mode", Some(&owner), Some(json!({"value": "yes"}))).await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    let (st, _) = s.call("PUT", "/flags/interviews.live", Some(&owner), Some(json!({"value": true}))).await;
    assert!(st == StatusCode::FORBIDDEN || st == StatusCode::BAD_REQUEST, "{st}");

    // Turning the careers page off hides it from the public at once.
    s.ok("PUT", "/flags/intake.careers_page", Some(&owner), Some(json!({"value": false}))).await;
    let (st, _) = s.call("GET", &format!("/public/careers/{slug}"), None, None).await;
    assert_eq!(st, StatusCode::NOT_FOUND);
    // And clearing goes back to the default.
    s.ok("DELETE", "/flags/intake.careers_page", Some(&owner), None).await;
    s.ok("GET", &format!("/public/careers/{slug}"), None, None).await;

    // Custom pipeline stages must start with New.
    let (st, _) = s.call("PUT", "/flags/pipeline.stages", Some(&owner), Some(json!({"value": ["Applied", "Hired"]}))).await;
    assert_eq!(st, StatusCode::BAD_REQUEST);

    // Trial plan job limit (3) is enforced.
    make_job(&s, &owner).await;
    make_job(&s, &owner).await;
    let (st, v) = s.call("POST", "/jobs", Some(&owner), Some(json!({"title": "Fourth", "description": JD}))).await;
    assert_eq!(st, StatusCode::PAYMENT_REQUIRED, "{v}");

    // Logging out ends the session.
    s.ok("POST", "/auth/logout", Some(&viewer), None).await;
    let (st, _) = s.call("GET", "/jobs", Some(&viewer), None).await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn webhook_is_delivered_by_the_worker() {
    use std::sync::{Arc, Mutex};
    let s = start().await;
    let (owner, _) = s.signup("Delta").await;
    let job = make_job(&s, &owner).await;

    // A stand-in for n8n that records what it receives.
    let got: Arc<Mutex<Vec<Value>>> = Arc::default();
    let g = got.clone();
    let hook = axum::Router::new().route("/hook", axum::routing::post(move |axum::Json(v): axum::Json<Value>| {
        let g = g.clone();
        async move { g.lock().unwrap().push(v); "ok" }
    }));
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/hook", l.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(l, hook).await.unwrap() });

    s.ok("PUT", "/flags/integrations.webhook", Some(&owner), Some(json!({"value": true}))).await;
    s.ok("PUT", "/flags/integrations.webhook_url", Some(&owner), Some(json!({"value": url}))).await;
    let form = Form::new().part("files", Part::bytes(resume("Omar Ali", "omar@example.com", "Rust", 3)).file_name("o.txt"));
    s.multipart(&format!("/jobs/{job}/upload"), Some(&owner), form).await;

    for _ in 0..20 {
        if !hr_server::worker::run_one(&s.st).await.unwrap() { break; }
    }
    let got = got.lock().unwrap();
    assert!(got.iter().any(|v| v["event"] == "candidate.applied" && v["data"]["name"] == "Omar Ali"), "{got:?}");
}

#[tokio::test]
async fn hosted_mode_refuses_private_webhooks() {
    assert!(hr_server::net::check_host("127.0.0.1", 80, false).await.is_err());
}

#[tokio::test]
async fn forms_send_applicants_with_an_intake_key() {
    use base64::Engine;
    let s = start().await;
    let (owner, _) = s.signup("Epsilon").await;
    let job = make_job(&s, &owner).await;
    let k = s.ok("POST", "/intake/keys", Some(&owner), Some(json!({"name": "Google Form", "job_id": job, "source": "google_forms"}))).await;
    let key = k["key"].as_str().unwrap().to_string();
    assert!(key.starts_with("hrk_"));

    let post = |body: Value, key: String| {
        let http = s.http.clone();
        let url = format!("{}/public/intake", s.base);
        async move {
            let r = http.post(url).header("X-Intake-Key", key).json(&body).send().await.unwrap();
            let st = r.status();
            (st, r.json::<Value>().await.unwrap_or(Value::Null))
        }
    };
    let file = base64::engine::general_purpose::STANDARD.encode(resume("Anjali Gupta", "anjali@example.com", "Rust, PostgreSQL, Docker", 4));
    let body = json!({
        "response_id": "resp-1",
        "answers": { "Full name": "Anjali Gupta", "Email address": "anjali@example.com", "Mobile number": "9876500000", "I agree to the privacy notice": "Yes" },
        "resume": { "filename": "anjali.txt", "content_base64": file }
    });
    let (st, v) = post(body.clone(), key.clone()).await;
    assert!(st.is_success(), "{v}");
    assert_eq!(v["outcome"], "added", "{v}");
    let (_, again) = post(body, key.clone()).await;
    assert_eq!(again["outcome"], "skipped", "{again}");

    let (st, _) = post(json!({ "email": "noconsent@example.com" }), key.clone()).await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    let (st, _) = post(json!({ "email": "x@example.com", "consent": true }), "hrk_wrong".into()).await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);

    let rows = s.ok("GET", &format!("/jobs/{job}/applications"), Some(&owner), None).await;
    assert_eq!(rows.as_array().unwrap().len(), 1);
    assert_eq!(rows[0]["source"], "google_forms");
    assert_eq!(rows[0]["consent"], true);

    let kid = k["id"].as_str().unwrap();
    s.ok("DELETE", &format!("/intake/keys/{kid}"), Some(&owner), None).await;
    let (st, _) = post(json!({ "email": "late@example.com", "consent": true }), key).await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn templates_draft_but_never_send() {
    let s = start().await;
    let (owner, _) = s.signup("Zeta").await;
    let job = make_job(&s, &owner).await;
    let form = Form::new().part("files", Part::bytes(resume("Kavya Nair", "kavya@example.com", "Rust, PostgreSQL", 5)).file_name("k.txt"));
    s.multipart(&format!("/jobs/{job}/upload"), Some(&owner), form).await;
    let rows = s.ok("GET", &format!("/jobs/{job}/applications"), Some(&owner), None).await;
    let app = rows[0]["application_id"].as_str().unwrap().to_string();

    let list = s.ok("GET", "/templates", Some(&owner), None).await;
    assert!(list["starters"].as_array().unwrap().len() >= 3);
    let d = s.ok("POST", &format!("/applications/{app}/draft"), Some(&owner), Some(json!({"starter": "First contact"}))).await;
    assert!(d["body"].as_str().unwrap().starts_with("Hi Kavya,"), "{d}");
    assert!(d["subject"].as_str().unwrap().contains("Backend Engineer"));
    assert!(d["mailto"].as_str().unwrap().starts_with("mailto:kavya@example.com?subject="));
    assert!(d["whatsapp"].as_str().unwrap().starts_with("https://wa.me/91"));
    assert_eq!(d["missing"].as_array().unwrap().len(), 0, "{d}");

    let t = s.ok("POST", "/templates", Some(&owner), Some(json!({"name": "Mine", "subject": "Hello {{first_name}}", "body": "Re {{job_title}} {{unknown}}"}))).await;
    let d = s.ok("POST", &format!("/applications/{app}/draft"), Some(&owner), Some(json!({"template_id": t["id"]}))).await;
    assert_eq!(d["subject"], "Hello Kavya");
    assert_eq!(d["missing"][0], "unknown");
}

#[tokio::test]
async fn interviews_need_everyones_consent_before_recording() {
    let s = start().await;
    let (owner, slug) = s.signup("Eta").await;
    let job = make_job(&s, &owner).await;
    let form = Form::new().part("files", Part::bytes(resume("Rahul Mehta", "rahul@example.com", "Rust, Docker", 6)).file_name("r.txt"));
    s.multipart(&format!("/jobs/{job}/upload"), Some(&owner), form).await;
    let app = s.ok("GET", &format!("/jobs/{job}/applications"), Some(&owner), None).await[0]["application_id"].as_str().unwrap().to_string();

    // Video needs the growth plan; recording is a company switch.
    let start_at = (chrono::Utc::now() + chrono::Duration::minutes(5)).to_rfc3339();
    let (st, _) = s.call("POST", "/interviews", Some(&owner), Some(json!({"application_id": app, "starts_at": start_at}))).await;
    assert_eq!(st, StatusCode::FORBIDDEN, "video is off on the trial plan");
    sqlx::query("UPDATE orgs SET plan='growth' WHERE slug=$1").bind(&slug).execute(&s.pool).await.unwrap();
    let (st, _) = s.call("POST", "/interviews", Some(&owner), Some(json!({"application_id": app, "starts_at": start_at, "record": true}))).await;
    assert_eq!(st, StatusCode::FORBIDDEN, "recording is off until the company turns it on");
    s.ok("PUT", "/flags/interviews.recording", Some(&owner), Some(json!({"value": true}))).await;

    let tag = uuid::Uuid::new_v4().simple().to_string();
    let iemail = format!("int-{tag}@example.com");
    let iu = s.ok("POST", "/users", Some(&owner), Some(json!({"email": iemail, "name": "Ira Interviewer", "role": "interviewer", "password": "interviewer pw 1"}))).await;
    let itok = s.ok("POST", "/auth/login", None, Some(json!({"email": iemail, "password": "interviewer pw 1"}))).await["token"].as_str().unwrap().to_string();
    let tpl = s.ok("POST", "/scorecard-templates", Some(&owner), Some(json!({"name": "Backend", "criteria": [
        {"key": "rust", "label": "Rust", "weight": 2}, {"key": "comm", "label": "Communication", "weight": 1}]}))).await;

    let created = s.ok("POST", "/interviews", Some(&owner), Some(json!({
        "application_id": app, "starts_at": start_at, "record": true, "transcribe": true,
        "interviewers": [iu["id"]], "scorecard_template_id": tpl["id"]
    }))).await;
    let iid = created["interview"]["id"].as_str().unwrap().to_string();
    let invites = created["invites"].as_array().unwrap();
    assert_eq!(invites.len(), 3, "{created}");
    let cand_link = invites.iter().find(|i| i["role"] == "candidate").unwrap()["link"].as_str().unwrap();
    let ctoken = cand_link.rsplit('/').next().unwrap().to_string();

    let info = s.ok("GET", &format!("/public/interviews/{ctoken}"), None, None).await;
    assert_eq!(info["consent_needed"], true);
    assert_eq!(info["you"]["name"], "Rahul Mehta");
    let (st, _) = s.call("POST", &format!("/public/interviews/{ctoken}/join"), None, None).await;
    assert_eq!(st, StatusCode::PRECONDITION_REQUIRED, "must answer the consent question first");
    s.ok("POST", &format!("/public/interviews/{ctoken}/consent"), None, Some(json!({"agree": true}))).await;
    let joined = s.ok("POST", &format!("/public/interviews/{ctoken}/join"), None, None).await;
    assert!(joined["url"].as_str().unwrap().starts_with("ws://127.0.0.1:"));
    assert_eq!(joined["token"].as_str().unwrap().split('.').count(), 3);

    let view = s.ok("GET", &format!("/interviews/{iid}"), Some(&owner), None).await;
    assert_eq!(view["recording_allowed"], false, "host and interviewer haven't agreed yet");
    s.ok("POST", &format!("/interviews/{iid}/consent"), Some(&owner), Some(json!({"agree": true}))).await;
    s.ok("POST", &format!("/interviews/{iid}/consent"), Some(&itok), Some(json!({"agree": false}))).await;
    let view = s.ok("GET", &format!("/interviews/{iid}"), Some(&owner), None).await;
    assert_eq!(view["recording_allowed"], false, "one person said no, so no recording");
    s.ok("POST", &format!("/interviews/{iid}/join"), Some(&itok), None).await; // saying no still lets them join
    s.ok("POST", &format!("/interviews/{iid}/consent"), Some(&itok), Some(json!({"agree": true}))).await;
    let view = s.ok("GET", &format!("/interviews/{iid}"), Some(&owner), None).await;
    assert_eq!(view["recording_allowed"], true);

    // Calendar file.
    let r = s.http.get(format!("{}/interviews/{iid}/calendar.ics", s.base)).bearer_auth(&owner).send().await.unwrap();
    assert!(r.text().await.unwrap().contains("BEGIN:VEVENT"));

    // Scorecards: hidden from an interviewer until they hand in theirs.
    s.ok("PUT", &format!("/interviews/{iid}/scorecard"), Some(&owner), Some(json!({"ratings": {"rust": 5, "comm": 2}, "recommendation": "yes"}))).await;
    let sc = s.ok("GET", &format!("/interviews/{iid}/scorecards"), Some(&itok), None).await;
    assert_eq!(sc["hidden"], true);
    let (st, _) = s.call("PUT", &format!("/interviews/{iid}/scorecard"), Some(&itok), Some(json!({"ratings": {"rust": 4}, "recommendation": "yes"}))).await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "every item must be rated");
    let mine = s.ok("PUT", &format!("/interviews/{iid}/scorecard"), Some(&itok), Some(json!({"ratings": {"rust": 4, "comm": 4}, "recommendation": "strong_yes"}))).await;
    assert_eq!(mine["overall"], 4.0);
    let sc = s.ok("GET", &format!("/interviews/{iid}/scorecards"), Some(&itok), None).await;
    assert_eq!(sc["scorecards"].as_array().unwrap().len(), 2, "{sc}");
    let owner_card = sc["scorecards"].as_array().unwrap().iter().find(|c| c["recommendation"] == "yes").unwrap().clone();
    assert!((owner_card["overall"].as_f64().unwrap() - 4.0).abs() < 0.01, "weighted (5*2+2*1)/3 = 4");

    // A new time asks everyone again.
    let later = (chrono::Utc::now() + chrono::Duration::days(2)).to_rfc3339();
    s.ok("PATCH", &format!("/interviews/{iid}"), Some(&owner), Some(json!({"starts_at": later}))).await;
    let view = s.ok("GET", &format!("/interviews/{iid}"), Some(&owner), None).await;
    assert_eq!(view["recording_allowed"], false);
    let (st, _) = s.call("POST", &format!("/public/interviews/{ctoken}/consent"), None, Some(json!({"agree": true}))).await;
    assert!(st.is_success());
    let (st, v) = s.call("POST", &format!("/public/interviews/{ctoken}/join"), None, None).await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "too early to join: {v}");

    // Another company can't see it, and interviewers can't schedule.
    let (other, _) = s.signup("Theta").await;
    let (st, _) = s.call("GET", &format!("/interviews/{iid}"), Some(&other), None).await;
    assert_eq!(st, StatusCode::NOT_FOUND);
    let (st, _) = s.call("POST", "/interviews", Some(&itok), Some(json!({"application_id": app, "starts_at": later, "mode": "phone"}))).await;
    assert_eq!(st, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn ai_models_and_agents_follow_the_consent_rules() {
    let s = start().await;
    let (owner, slug) = s.signup("Iota").await;
    sqlx::query("UPDATE orgs SET plan='growth' WHERE slug=$1").bind(&slug).execute(&s.pool).await.unwrap();

    // A stand-in for any OpenAI-format model (OpenAI, OpenRouter, Groq, vLLM, LM Studio).
    let seen = std::sync::Arc::new(std::sync::Mutex::new(None::<String>));
    let seen2 = seen.clone();
    let mock = axum::Router::new().route("/v1/chat/completions", axum::routing::post(move |h: axum::http::HeaderMap, axum::Json(b): axum::Json<Value>| {
        let seen = seen2.clone();
        async move {
            *seen.lock().unwrap() = h.get("authorization").and_then(|v| v.to_str().ok()).map(String::from);
            assert_eq!(b["model"], "test-model");
            axum::Json(json!({"choices": [{"message": {"content": "OK"}}]}))
        }
    }));
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mock_url = format!("http://{}/v1", l.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(l, mock).await.unwrap() });

    let p = s.ok("POST", "/ai/providers", Some(&owner), Some(json!({"name": "My model", "kind": "openai_compatible", "base_url": mock_url, "api_key": "sk-test-123", "models": ["test-model"]}))).await;
    let pid = p["id"].as_str().unwrap().to_string();
    let list = s.ok("GET", "/ai/providers", Some(&owner), None).await;
    assert_eq!(list["providers"][0]["has_key"], true);
    assert!(!list.to_string().contains("sk-test-123"), "the key is never shown again");
    let stored: (String,) = sqlx::query_as("SELECT api_key FROM model_providers WHERE id=$1::uuid").bind(&pid).fetch_one(&s.pool).await.unwrap();
    assert!(stored.0.starts_with("enc:v1:"), "the key is stored encrypted");
    let t = s.ok("POST", &format!("/ai/providers/{pid}/test"), Some(&owner), Some(json!({}))).await;
    assert_eq!(t["ok"], true, "{t}");
    assert_eq!(seen.lock().unwrap().as_deref(), Some("Bearer sk-test-123"));

    // The agent must say it is an AI.
    let agent = |announce: &str| json!({"name": "Note taker", "role": "note_taker", "instructions": "Take short notes.", "announce_text": announce,
        "llm_provider": pid, "llm_model": "test-model", "stt_provider": null, "stt_model": "", "tts_provider": null, "tts_voice": "", "speaks": false, "enabled": true});
    let (st, _) = s.call("POST", "/ai/agents", Some(&owner), Some(agent("Hi, I'm Maya and I'll be taking notes today."))).await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    let a = s.ok("POST", "/ai/agents", Some(&owner), Some(agent("Hi, I'm an AI note-taker. I keep notes only if everyone agrees."))).await;

    let job = make_job(&s, &owner).await;
    let form = Form::new().part("files", Part::bytes(resume("Sara Khan", "sara@example.com", "Rust", 4)).file_name("r.txt"));
    s.multipart(&format!("/jobs/{job}/upload"), Some(&owner), form).await;
    let app = s.ok("GET", &format!("/jobs/{job}/applications"), Some(&owner), None).await[0]["application_id"].as_str().unwrap().to_string();
    let start_at = (chrono::Utc::now() + chrono::Duration::minutes(5)).to_rfc3339();
    let created = s.ok("POST", "/interviews", Some(&owner), Some(json!({"application_id": app, "starts_at": start_at, "agent_profile_id": a["id"]}))).await;
    let iid = created["interview"]["id"].as_str().unwrap().to_string();
    let room = created["interview"]["room_name"].as_str().unwrap().to_string();
    let ctoken = created["invites"].as_array().unwrap().iter().find(|i| i["role"] == "candidate").unwrap()["link"].as_str().unwrap().rsplit('/').next().unwrap().to_string();

    // The agent worker needs the shared secret.
    let url = format!("{}/agent/sessions/{room}", s.base);
    assert_eq!(s.http.get(&url).send().await.unwrap().status(), StatusCode::UNAUTHORIZED);
    assert_eq!(s.http.get(&url).header("x-agent-secret", "wrong").send().await.unwrap().status(), StatusCode::UNAUTHORIZED);
    let sess: Value = s.http.get(&url).header("x-agent-secret", "agent-secret-for-tests-0123456789").send().await.unwrap().json().await.unwrap();
    assert_eq!(sess["providers"]["llm"]["api_key"], "sk-test-123");
    assert_eq!(sess["agent"]["announce_text"], "Hi, I'm an AI note-taker. I keep notes only if everyone agrees.");

    let note = |kind: &str| s.http.post(format!("{url}/notes")).header("x-agent-secret", "agent-secret-for-tests-0123456789").json(&json!({"kind": kind, "body": "Strong on Rust."}));
    assert_eq!(note("summary").send().await.unwrap().status(), StatusCode::FORBIDDEN, "no notes before everyone agrees");

    s.ok("POST", &format!("/public/interviews/{ctoken}/consent"), None, Some(json!({"agree": true}))).await;
    s.ok("POST", &format!("/interviews/{iid}/consent"), Some(&owner), Some(json!({"agree": true}))).await;
    assert!(note("summary").send().await.unwrap().status().is_success());
    assert_eq!(note("transcript").send().await.unwrap().status(), StatusCode::FORBIDDEN, "this interview didn't ask to transcribe");
    let notes = s.ok("GET", &format!("/interviews/{iid}/notes"), Some(&owner), None).await;
    assert_eq!(notes.as_array().unwrap().len(), 1);
    assert_eq!(notes[0]["body"], "Strong on Rust.");

    let (other, _) = s.signup("Kappa").await;
    let (st, _) = s.call("GET", &format!("/interviews/{iid}/notes"), Some(&other), None).await;
    assert_eq!(st, StatusCode::NOT_FOUND);
    let (st, _) = s.call("GET", "/ai/providers", Some(&other), None).await;
    assert!(st.is_success());
}

#[tokio::test]
async fn a_large_resume_from_a_form_is_accepted() {
    use base64::Engine;
    let s = start().await;
    let (owner, _) = s.signup("Lambda").await;
    let job = make_job(&s, &owner).await;
    let k = s.ok("POST", "/intake/keys", Some(&owner), Some(json!({"name": "Form", "job_id": job}))).await;
    let mut big = resume("Nikhil Rao", "nikhil@example.com", "Rust, SQL", 3);
    big.extend(std::iter::repeat(b' ').take(5 * 1024 * 1024));
    let body = json!({"email": "nikhil@example.com", "consent": true,
        "resume": {"filename": "nikhil.txt", "content_base64": base64::engine::general_purpose::STANDARD.encode(&big)}});
    let r = s.http.post(format!("{}/public/intake", s.base)).header("X-Intake-Key", k["key"].as_str().unwrap()).json(&body).send().await.unwrap();
    assert!(r.status().is_success(), "{}", r.text().await.unwrap());
}
