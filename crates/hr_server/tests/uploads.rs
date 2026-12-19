//! Large uploads in pieces: the whole path, resuming, the background read,
//! the memory-capped file reader and attacks on each step. Local disk by
//! default; set HR_TEST_S3_ENDPOINT (and _BUCKET, _ACCESS_KEY, _SECRET_KEY) to
//! also run them against S3-style storage such as MinIO.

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

fn resume_text(name: &str, email: &str) -> Vec<u8> {
    let n = email.bytes().fold(0u32, |a, b| a.wrapping_mul(31).wrapping_add(b as u32)) % 100_000;
    format!("{name}\n{email}\n+91 98765 {n:05}\nBengaluru\n\nBackend engineer with 4 years of experience building APIs with Rust, PostgreSQL and Docker.\n").into_bytes()
}

/// A ZIP with `count` resumes plus `filler` bytes of a non-resume file, so
/// it spans several 8 MB pieces.
fn zip_of_resumes(count: usize, filler: usize, tag: &str) -> Vec<u8> {
    use std::io::Write;
    let mut buf = std::io::Cursor::new(Vec::new());
    {
        let mut z = zip::ZipWriter::new(&mut buf);
        let stored = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
        for i in 0..count {
            z.start_file(format!("cvs/person{i}.txt"), stored).unwrap();
            z.write_all(&resume_text(&format!("Person {i} {tag}"), &format!("p{i}-{tag}@example.com"))).unwrap();
        }
        // Not a resume: skipped, but makes the ZIP big. Random bytes don't compress.
        z.start_file("photos/office.bin", stored).unwrap();
        let mut x: u64 = 0x9e3779b97f4a7c15;
        let mut v = Vec::with_capacity(filler);
        while v.len() < filler { x ^= x << 13; x ^= x >> 7; x ^= x << 17; v.extend_from_slice(&x.to_le_bytes()); }
        z.write_all(&v[..filler]).unwrap();
        z.finish().unwrap();
    }
    buf.into_inner()
}

/// Send one piece the way an app would: to storage with no sign-in, or to
/// this server with it.
async fn send_piece(s: &Srv, token: &str, link: &Value, bytes: Vec<u8>) -> StatusCode {
    let url = link["url"].as_str().unwrap();
    let full = if url.starts_with('/') { format!("{}{}", s.base.trim_end_matches("/api/v1"), url) } else { url.to_string() };
    let mut rb = s.http.put(full).body(bytes);
    if link["send_token"].as_bool().unwrap() { rb = rb.bearer_auth(token); }
    rb.send().await.unwrap().status()
}

async fn links(s: &Srv, token: &str, id: &str, parts: &[u32]) -> Vec<Value> {
    s.ok("POST", &format!("/uploads/{id}/links"), Some(token), Some(json!({"parts": parts}))).await["parts"].as_array().unwrap().clone()
}

async fn drain_worker(s: &Srv) {
    for _ in 0..50 {
        if !hr_server::worker::run_one(&s.st).await.unwrap() { break; }
    }
}

fn s3_settings(c: &mut Settings) {
    let get = |k: &str| std::env::var(k).unwrap_or_default();
    c.storage = "s3".into();
    c.s3_endpoint = get("HR_TEST_S3_ENDPOINT");
    c.s3_bucket = get("HR_TEST_S3_BUCKET");
    c.s3_access_key = get("HR_TEST_S3_ACCESS_KEY");
    c.s3_secret_key = get("HR_TEST_S3_SECRET_KEY");
    c.s3_path_style = true;
}

fn s3_wanted() -> bool { std::env::var("HR_TEST_S3_ENDPOINT").is_ok() }

async fn whole_flow(s: &Srv) {
    let (owner, _) = s.signup("Pieces").await;
    let job = make_job(s, &owner).await;
    let tag = uuid::Uuid::new_v4().simple().to_string()[..8].to_string();
    let zip = zip_of_resumes(30, 19 * 1024 * 1024, &tag);
    let size = zip.len();
    let up = s.ok("POST", "/uploads", Some(&owner), Some(json!({"job_id": job, "filename": "../../batch.zip", "size": size}))).await;
    let id = up["id"].as_str().unwrap().to_string();
    assert_eq!(up["filename"], "batch.zip", "the name loses its path");
    assert_eq!(up["parts"], 3);
    let part = up["part_size"].as_u64().unwrap() as usize;
    let piece = |n: usize| zip[(n - 1) * part..(n * part).min(size)].to_vec();

    // Send piece 1, then "lose the connection".
    let l = links(s, &owner, &id, &[1, 2, 3]).await;
    assert_eq!(send_piece(s, &owner, &l[0], piece(1)).await, StatusCode::OK);
    let (st, v) = s.call("POST", &format!("/uploads/{id}/complete"), Some(&owner), None).await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "finishing early must fail: {v}");
    assert!(v["error"].as_str().unwrap().contains("2, 3"), "{v}");

    // Pick up where it stopped: the server says what it has.
    let now = s.ok("GET", &format!("/uploads/{id}"), Some(&owner), None).await;
    assert_eq!(now["received"], json!([1]));
    // A piece of the wrong size is refused (storage or server).
    let mut short = piece(2);
    short.truncate(1000);
    assert!(!send_piece(s, &owner, &l[1], short).await.is_success());
    for (i, n) in [2usize, 3].iter().enumerate() {
        assert_eq!(send_piece(s, &owner, &l[i + 1], piece(*n)).await, StatusCode::OK);
    }
    let done = s.ok("POST", &format!("/uploads/{id}/complete"), Some(&owner), None).await;
    assert_eq!(done["status"], "queued");
    // Finishing twice doesn't queue it twice.
    s.ok("POST", &format!("/uploads/{id}/complete"), Some(&owner), None).await;
    drain_worker(s).await;
    let after = s.ok("GET", &format!("/uploads/{id}"), Some(&owner), None).await;
    assert_eq!(after["status"], "done", "{after}");
    assert_eq!(after["report"]["added"], 30, "{after}");
    let apps = s.ok("GET", &format!("/jobs/{job}/applications"), Some(&owner), None).await;
    assert_eq!(apps.as_array().unwrap().len(), 30);
    // A resume from inside the ZIP downloads (streamed from storage).
    let cid = apps[0]["candidate_id"].as_str().unwrap();
    let c = s.ok("GET", &format!("/candidates/{cid}"), Some(&owner), None).await;
    let fid = c["files"][0]["id"].as_str().unwrap();
    let r = s.http.get(format!("{}/candidates/{cid}/files/{fid}", s.base)).bearer_auth(&owner).send().await.unwrap();
    assert!(r.status().is_success());
    assert!(String::from_utf8_lossy(&r.bytes().await.unwrap()).contains("Backend engineer"));
}

#[tokio::test]
async fn a_big_zip_goes_up_in_pieces_resumes_and_is_read_in_the_background() {
    let s = start().await;
    whole_flow(&s).await;
    // The incoming copy is gone once it has been read.
    let left: Vec<_> = walk(&s.st.settings.data_dir.join("files")).into_iter().filter(|p| p.contains("/incoming/") && !p.ends_with(".parts")).collect();
    assert!(left.is_empty(), "{left:?}");
}

#[tokio::test]
async fn the_same_flow_works_straight_to_s3_style_storage() {
    if !s3_wanted() { eprintln!("skipped: set HR_TEST_S3_ENDPOINT to run against S3-style storage"); return; }
    let s = start_with(s3_settings).await;
    whole_flow(&s).await;
}

fn walk(dir: &std::path::Path) -> Vec<String> {
    let mut out = vec![];
    if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() { out.extend(walk(&p)); out.push(p.display().to_string()); } else { out.push(p.display().to_string()); }
        }
    }
    out
}

async fn attacks(s: &Srv) {
    let (a, _) = s.signup("UpA").await;
    let (b, _) = s.signup("UpB").await;
    let job = make_job(s, &a).await;
    let job_b = make_job(s, &b).await;
    let body = resume_text("Asha Rao", "asha.rao@example.com");
    let up = s.ok("POST", "/uploads", Some(&a), Some(json!({"job_id": job, "filename": "asha.txt", "size": body.len()}))).await;
    let id = up["id"].as_str().unwrap().to_string();

    // Limits and names are checked before anything is stored.
    for (what, req) in [
        ("too big", json!({"job_id": job, "filename": "huge.pdf", "size": 21u64 * 1024 * 1024})),
        ("zip over the plan", json!({"job_id": job, "filename": "all.zip", "size": 3000u64 * 1024 * 1024})),
        ("wrong kind", json!({"job_id": job, "filename": "run.exe", "size": 10})),
        ("empty", json!({"job_id": job, "filename": "a.pdf", "size": 0})),
        ("other company's job", json!({"job_id": job_b, "filename": "a.pdf", "size": 10})),
    ] {
        let (st, v) = s.call("POST", "/uploads", Some(&a), Some(req)).await;
        assert!(st == StatusCode::BAD_REQUEST || st == StatusCode::NOT_FOUND, "{what}: {st} {v}");
    }
    // Another company can't see, feed, finish or cancel it.
    for (m, p) in [("GET", format!("/uploads/{id}")), ("POST", format!("/uploads/{id}/links")), ("POST", format!("/uploads/{id}/complete")), ("DELETE", format!("/uploads/{id}"))] {
        let body = (m == "POST").then(|| json!({"parts": [1]}));
        let (st, v) = s.call(m, &p, Some(&b), body).await;
        assert_eq!(st, StatusCode::NOT_FOUND, "{m} {p}: {v}");
    }
    let r = s.http.put(format!("{}/uploads/{id}/parts/1", s.base)).bearer_auth(&b).body(body.clone()).send().await.unwrap();
    assert!(!r.status().is_success());
    // No sign-in, no piece (local disk).
    let r = s.http.put(format!("{}/uploads/{id}/parts/1", s.base)).body(body.clone()).send().await.unwrap();
    assert_eq!(r.status(), StatusCode::UNAUTHORIZED);
    // Pieces that don't exist.
    for n in [0u32, 2, 10_001] {
        let (st, _) = s.call("POST", &format!("/uploads/{id}/links"), Some(&a), Some(json!({"parts": [n]}))).await;
        assert_eq!(st, StatusCode::BAD_REQUEST, "piece {n}");
    }
    // A viewer can't upload.
    let viewer = add_user(s, &a, "viewer").await;
    let (st, _) = s.call("POST", "/uploads", Some(&viewer), Some(json!({"job_id": job, "filename": "a.pdf", "size": 10}))).await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    // A piece larger than promised is refused.
    let l = links(s, &a, &id, &[1]).await;
    let mut bigger = body.clone();
    bigger.extend_from_slice(b" extra bytes the app never declared");
    assert!(!send_piece(s, &a, &l[0], bigger).await.is_success());
    // The real piece goes through and the upload finishes.
    assert_eq!(send_piece(s, &a, &l[0], body).await, StatusCode::OK);
    s.ok("POST", &format!("/uploads/{id}/complete"), Some(&a), None).await;
    // Once finished it takes no more pieces.
    let (st, _) = s.call("POST", &format!("/uploads/{id}/links"), Some(&a), Some(json!({"parts": [1]}))).await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    drain_worker(s).await;
    assert_eq!(s.ok("GET", &format!("/uploads/{id}"), Some(&a), None).await["report"]["added"], 1);
}

#[tokio::test]
async fn attacks_on_the_upload_path_are_refused() {
    let s = start().await;
    attacks(&s).await;
}

#[tokio::test]
async fn attacks_on_the_upload_path_are_refused_with_s3_style_storage() {
    if !s3_wanted() { eprintln!("skipped: set HR_TEST_S3_ENDPOINT"); return; }
    let s = start_with(s3_settings).await;
    attacks(&s).await;
}

#[tokio::test]
async fn too_many_unfinished_uploads_are_refused() {
    let s = start().await;
    let (a, _) = s.signup("UpC").await;
    let job = make_job(&s, &a).await;
    let mut last = StatusCode::OK;
    for i in 0..21 {
        last = s.call("POST", "/uploads", Some(&a), Some(json!({"job_id": job, "filename": format!("{i}.pdf"), "size": 1000}))).await.0;
    }
    assert_eq!(last, StatusCode::BAD_REQUEST, "the 21st unfinished upload should be refused");
}

fn pdf_needing_memory(unpacked: usize) -> Vec<u8> {
    use std::io::Write;
    let mut e = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::best());
    let line = b"BT /F1 12 Tf 72 720 Td (Ravi Kumar ravi@example.com Rust Docker) Tj ET\n";
    let mut n = 0;
    while n < unpacked { e.write_all(line).unwrap(); n += line.len(); }
    let z = e.finish().unwrap();
    let objs = [
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >>".to_string(),
        String::new(),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_string(),
    ];
    let mut out = b"%PDF-1.4\n".to_vec();
    let mut offs = vec![];
    for (i, o) in objs.iter().enumerate() {
        offs.push(out.len());
        if i == 3 {
            out.extend(format!("4 0 obj\n<< /Length {} /Filter /FlateDecode >>\nstream\n", z.len()).as_bytes());
            out.extend(&z);
            out.extend(b"\nendstream\nendobj\n");
        } else {
            out.extend(format!("{} 0 obj\n{o}\nendobj\n", i + 1).as_bytes());
        }
    }
    let xref = out.len();
    out.extend(format!("xref\n0 6\n0000000000 65535 f \n").as_bytes());
    for o in offs { out.extend(format!("{o:010} 00000 n \n").as_bytes()); }
    out.extend(format!("trailer\n<< /Size 6 /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n").as_bytes());
    out
}

#[tokio::test]
async fn each_file_is_read_in_its_own_process_with_a_memory_cap() {
    let s = start_with(|c| {
        c.parse_program = Some(env!("CARGO_BIN_EXE_hr-server").into());
        c.parse_memory_mb = 200;
        c.parse_seconds = 20;
    }).await;
    let (owner, _) = s.signup("Sandbox").await;
    let job = make_job(&s, &owner).await;
    // A normal small PDF reads fine in the separate process.
    let small = pdf_needing_memory(2_000);
    let (_, rep) = s.multipart(&format!("/jobs/{job}/upload"), Some(&owner), Form::new().part("files", Part::bytes(small).file_name("ok.pdf"))).await;
    assert_eq!(rep["added"], 1, "{rep}");
    // A PDF under the unpack limit that still needs far more memory than allowed:
    // the reader process is stopped and the server carries on.
    let heavy = pdf_needing_memory(60 * 1024 * 1024);
    let t = std::time::Instant::now();
    let (_, rep) = s.multipart(&format!("/jobs/{job}/upload"), Some(&owner), Form::new().part("files", Part::bytes(heavy).file_name("heavy.pdf"))).await;
    assert_eq!(rep["failed"], 1, "{rep}");
    assert!(rep.to_string().contains("read safely") || rep.to_string().contains("memory"), "{rep}");
    assert!(t.elapsed() < std::time::Duration::from_secs(40), "{:?}", t.elapsed());
    let (st, _) = s.call("GET", "/health", None, None).await;
    assert_eq!(st, StatusCode::OK);
}
