//! Interview recordings: upload, encoding into adaptive streams, signed
//! playback links, LiveKit's webhook, and attacks on each step. Local disk
//! by default; set HR_TEST_S3_ENDPOINT (and _BUCKET, _ACCESS_KEY,
//! _SECRET_KEY) to also run them against S3-style storage such as MinIO.
//! Needs ffmpeg and ffprobe installed.

use hr_server::config::Settings;
use hr_server::{app, build_state};
use reqwest::multipart::{Form, Part};
use base64::Engine;
use hmac::Mac;
use sha2::Digest;
use reqwest::{Client, StatusCode};
use serde_json::{json, Value};

struct Srv {
    base: String,
    http: Client,
    pool: sqlx::PgPool,
    data: std::path::PathBuf,
    st: hr_server::state::AppState,
}

/// These tests run background jobs, so they take turns (see common::serial).
async fn serial() -> tokio::sync::MutexGuard<'static, ()> {
    static LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    LOCK.lock().await
}

async fn start() -> Srv { start_with(|_| {}).await }

async fn start_with(change: impl FnOnce(&mut Settings)) -> Srv {
    let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let data = std::env::temp_dir().join(format!("hr-test-{}", uuid::Uuid::new_v4()));
    let settings = Settings {
        database_url: std::env::var("TEST_DATABASE_URL").unwrap_or_else(|_| "postgres://postgres@localhost:5432/hr_test".into()),
        bind: "127.0.0.1:0".into(),
        data_dir: data.clone(),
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
    Srv { base: format!("http://{addr}/api/v1"), http: Client::new(), pool, st: keep, data }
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

async fn add_user(s: &Srv, owner: &str, role: &str) -> String {
    let tag = uuid::Uuid::new_v4().simple().to_string();
    let email = format!("{role}-{tag}@example.com");
    s.ok("POST", "/users", Some(owner), Some(json!({"email": email, "name": format!("Test {role}"), "role": role, "password": "a long password 1"}))).await;
    s.ok("POST", "/auth/login", None, Some(json!({"email": email, "password": "a long password 1"}))).await["token"].as_str().unwrap().to_string()
}

fn have_ffmpeg() -> bool {
    std::process::Command::new("ffmpeg").arg("-version").output().map(|o| o.status.success()).unwrap_or(false)
}

/// A test video: `secs` seconds of moving colour bars with a tone.
fn test_video(secs: u32, w: u32, h: u32) -> Vec<u8> {
    encoded(secs, w, h, "mp4", &["-c:v", "libx264", "-preset", "ultrafast", "-crf", "35", "-pix_fmt", "yuv420p", "-c:a", "aac"])
}

fn encoded(secs: u32, w: u32, h: u32, ext: &str, codec: &[&str]) -> Vec<u8> {
    let dir = std::env::temp_dir().join(format!("hr-vid-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let out = dir.join(format!("call.{ext}"));
    let st = std::process::Command::new("ffmpeg")
        .args(["-v", "error", "-y", "-f", "lavfi", "-i", &format!("testsrc=size={w}x{h}:rate=15"), "-f", "lavfi", "-i", "sine=frequency=440",
            "-t", &secs.to_string()])
        .args(codec).arg("-shortest")
        .arg(&out).status().unwrap();
    assert!(st.success());
    let b = std::fs::read(&out).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    b
}

fn resume(name: &str, email: &str) -> Vec<u8> {
    format!("{name}\n{email}\n+91 98765 43210\nBengaluru\n\nBackend engineer, 5 years with Rust, PostgreSQL and Docker.\n").into_bytes()
}

struct Setup { owner: String, interviewer: String, cand_invite: String, iid: String, app: String, candidate: String, job: String }

/// A company on the growth plan with recording on, and an interview that
/// asks to record, with a candidate and an interviewer. Nobody has agreed yet.
async fn interview(s: &Srv) -> Setup {
    let (owner, slug) = s.signup("Rec").await;
    sqlx::query("UPDATE orgs SET plan='growth' WHERE slug=$1").bind(&slug).execute(&s.pool).await.unwrap();
    s.ok("PUT", "/flags/interviews.recording", Some(&owner), Some(json!({"value": true}))).await;
    let job = s.ok("POST", "/jobs", Some(&owner), Some(json!({"title": "Backend Engineer", "description": "Rust, PostgreSQL and Docker in Bengaluru.", "status": "open"}))).await["id"].as_str().unwrap().to_string();
    let tag = uuid::Uuid::new_v4().simple().to_string();
    let form = Form::new().part("files", Part::bytes(resume("Meera Iyer", &format!("meera-{tag}@example.com"))).file_name("m.txt"));
    let (st, v) = s.multipart(&format!("/jobs/{job}/upload"), Some(&owner), form).await;
    assert!(st.is_success(), "{v}");
    let apps = s.ok("GET", &format!("/jobs/{job}/applications"), Some(&owner), None).await;
    let app = apps[0]["application_id"].as_str().unwrap().to_string();
    let candidate = apps[0]["candidate_id"].as_str().or(apps[0]["id"].as_str()).unwrap().to_string();
    let iemail = format!("int-{tag}@example.com");
    let iu = s.ok("POST", "/users", Some(&owner), Some(json!({"email": iemail, "name": "Ira Interviewer", "role": "interviewer", "password": "interviewer pw 1"}))).await;
    let interviewer = s.ok("POST", "/auth/login", None, Some(json!({"email": iemail, "password": "interviewer pw 1"}))).await["token"].as_str().unwrap().to_string();
    let start_at = (chrono::Utc::now() + chrono::Duration::minutes(5)).to_rfc3339();
    let created = s.ok("POST", "/interviews", Some(&owner), Some(json!({
        "application_id": app, "starts_at": start_at, "record": true, "interviewers": [iu["id"]]
    }))).await;
    let iid = created["interview"]["id"].as_str().unwrap().to_string();
    let link = created["invites"].as_array().unwrap().iter().find(|i| i["role"] == "candidate").unwrap()["link"].as_str().unwrap().to_string();
    Setup { owner, interviewer, cand_invite: link.rsplit('/').next().unwrap().to_string(), iid, app, candidate, job }
}

async fn everyone_agrees(s: &Srv, x: &Setup) {
    s.ok("POST", &format!("/public/interviews/{}/consent", x.cand_invite), None, Some(json!({"agree": true}))).await;
    s.ok("POST", &format!("/interviews/{}/consent", x.iid), Some(&x.owner), Some(json!({"agree": true}))).await;
    s.ok("POST", &format!("/interviews/{}/consent", x.iid), Some(&x.interviewer), Some(json!({"agree": true}))).await;
}

/// Upload a recording in pieces and finish it. Returns (status, body).
async fn upload_recording(s: &Srv, token: &str, iid: &str, name: &str, bytes: &[u8]) -> (StatusCode, Value) {
    let (st, up) = s.call("POST", "/uploads", Some(token), Some(json!({"interview_id": iid, "filename": name, "size": bytes.len()}))).await;
    if !st.is_success() { return (st, up); }
    let id = up["id"].as_str().unwrap().to_string();
    let part = up["part_size"].as_u64().unwrap() as usize;
    let n = up["parts"].as_u64().unwrap() as u32;
    let links = s.ok("POST", &format!("/uploads/{id}/links"), Some(token), Some(json!({"parts": (1..=n).collect::<Vec<_>>()}))).await;
    for (i, l) in links["parts"].as_array().unwrap().iter().enumerate() {
        let chunk = bytes[i * part..((i + 1) * part).min(bytes.len())].to_vec();
        let url = l["url"].as_str().unwrap();
        let full = if url.starts_with('/') { format!("{}{}", s.base.trim_end_matches("/api/v1"), url) } else { url.to_string() };
        let mut rb = s.http.put(full).body(chunk);
        if l["send_token"].as_bool().unwrap() { rb = rb.bearer_auth(token); }
        assert!(rb.send().await.unwrap().status().is_success());
    }
    s.call("POST", &format!("/uploads/{id}/complete"), Some(token), None).await
}

async fn drain_worker(s: &Srv) {
    for _ in 0..50 {
        if !hr_server::worker::run_one(&s.st).await.unwrap() { break; }
    }
}

fn root(s: &Srv) -> String { s.base.trim_end_matches("/api/v1").to_string() }

async fn get_raw(s: &Srv, url: &str) -> (StatusCode, Vec<u8>, String) {
    let r = s.http.get(url).send().await.unwrap();
    let st = r.status();
    let ct = r.headers().get("content-type").and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
    (st, r.bytes().await.unwrap().to_vec(), ct)
}

fn files_under(dir: &std::path::Path) -> Vec<String> {
    let mut out = vec![];
    if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() { out.extend(files_under(&p)); } else { out.push(p.display().to_string()); }
        }
    }
    out
}

async fn whole_flow(s: &Srv) {
    let x = interview(s).await;
    let video = test_video(75, 1280, 720);

    // Nobody has agreed yet: the recording is refused before any byte is sent.
    let (st, v) = s.call("POST", "/uploads", Some(&x.owner), Some(json!({"interview_id": x.iid, "filename": "call.mp4", "size": video.len()}))).await;
    assert_eq!(st, StatusCode::CONFLICT, "{v}");
    everyone_agrees(s, &x).await;

    let (st, done) = upload_recording(s, &x.owner, &x.iid, "call.mp4", &video).await;
    assert!(st.is_success(), "{done}");
    let rec = done["recording_id"].as_str().unwrap().to_string();
    let list = s.ok("GET", &format!("/interviews/{}/recordings", x.iid), Some(&x.owner), None).await;
    assert_eq!(list[0]["status"], "waiting");
    let t0 = std::time::Instant::now();
    drain_worker(s).await;
    let list = s.ok("GET", &format!("/interviews/{}/recordings", x.iid), Some(&x.owner), None).await;
    assert_eq!(list[0]["status"], "ready", "{list}");
    assert_eq!(list[0]["qualities"], json!(["360p", "720p", "audio"]), "no 1080p from a 720p source");
    println!("encoded 75 s of 720p into 3 qualities in {:?}", t0.elapsed());

    // Playback: master playlist, a quality's playlist, a piece.
    let play = s.ok("GET", &format!("/recordings/{rec}/play"), Some(&x.owner), None).await;
    let url = play["url"].as_str().unwrap().to_string();
    assert!(url.starts_with("/api/v1/media/") && url.ends_with("/master.m3u8"));
    let master_url = format!("{}{url}", root(s));
    let (st, master, ct) = get_raw(s, &master_url).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(ct, "application/vnd.apple.mpegurl");
    let master = String::from_utf8(master).unwrap();
    assert!(master.contains("RESOLUTION=1280x720") && master.contains("RESOLUTION=640x360") && master.contains("audio/index.m3u8"), "{master}");
    let base = master_url.trim_end_matches("master.m3u8").to_string();
    let (_, idx, _) = get_raw(s, &format!("{base}720p/index.m3u8")).await;
    let idx = String::from_utf8(idx).unwrap();
    let segs: Vec<&str> = idx.lines().filter(|l| l.ends_with(".ts")).collect();
    assert!(segs.len() >= 12, "75 s in 6 s pieces: {idx}");
    assert!(idx.contains("#EXT-X-ENDLIST") && idx.contains("#EXT-X-DISCONTINUITY"));
    // reqwest follows the redirect to storage when storage is S3-style.
    let (st, seg, _) = get_raw(s, &format!("{base}720p/{}", segs[0])).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(seg[0], 0x47, "an MPEG-TS piece");
    // ffprobe plays the whole stream from the link, as a player would.
    let out = tokio::process::Command::new("ffprobe")
        .args(["-v", "error", "-show_entries", "format=duration", "-of", "default=nw=1:nk=1", &master_url]).output().await.unwrap();
    let dur: f64 = String::from_utf8_lossy(&out.stdout).trim().parse().unwrap_or(0.0);
    assert!((dur - 75.0).abs() < 3.0, "played length {dur}: {}", String::from_utf8_lossy(&out.stderr));

    // The interviewer in the call may watch; a viewer who wasn't there may not.
    s.ok("GET", &format!("/recordings/{rec}/play"), Some(&x.interviewer), None).await;
    let viewer = add_user(s, &x.owner, "viewer").await;
    let (st, _) = s.call("GET", &format!("/recordings/{rec}/play"), Some(&viewer), None).await;
    assert_eq!(st, StatusCode::NOT_FOUND);

    // ---- Attacks on playback ----
    let token = url.trim_start_matches("/api/v1/media/").trim_end_matches("/master.m3u8").to_string();
    let media = |t: &str, p: &str| format!("{}/api/v1/media/{t}/{p}", root(s));
    // Changing any letter of the link breaks it.
    let mut bad = token.clone().into_bytes();
    bad[10] = if bad[10] == b'A' { b'B' } else { b'A' };
    assert_eq!(get_raw(s, &media(&String::from_utf8(bad).unwrap(), "master.m3u8")).await.0, StatusCode::FORBIDDEN);
    // Only stream files can be asked for: not the original, not other paths.
    for p in ["%2e%2e%2fsource", "720p%2f..%2f..%2fsource", "source", "1080p/index.m3u8", "720p/c9999_0000.ts", "720p/index.m3u8%00", "4k/index.m3u8"] {
        let st = get_raw(s, &media(&token, p)).await.0;
        assert!(st == StatusCode::NOT_FOUND || st == StatusCode::BAD_REQUEST, "{p} -> {st}");
    }
    // An expired link.
    let (org,): (uuid::Uuid,) = sqlx::query_as("SELECT org_id FROM recordings WHERE id=$1").bind(uuid::Uuid::parse_str(&rec).unwrap()).fetch_one(&s.pool).await.unwrap();
    let rid = uuid::Uuid::parse_str(&rec).unwrap();
    let old = hr_server::media::media_token(&s.st.secret_key, rid, org, chrono::Utc::now().timestamp() - 1);
    assert_eq!(get_raw(s, &media(&old, "master.m3u8")).await.0, StatusCode::FORBIDDEN);

    // Another company can't see, play or delete it, even with a genuine link
    // for its own company naming this recording.
    let (other, _) = s.signup("Other").await;
    for (m, p) in [("GET", format!("/recordings/{rec}/play")), ("DELETE", format!("/recordings/{rec}")), ("GET", format!("/interviews/{}/recordings", x.iid))] {
        let (st, _) = s.call(m, &p, Some(&other), None).await;
        assert!(st == StatusCode::NOT_FOUND || st == StatusCode::FORBIDDEN, "{m} {p} -> {st}");
    }
    let (other_org,): (uuid::Uuid,) = sqlx::query_as("SELECT id FROM orgs WHERE id <> $1 ORDER BY created_at DESC LIMIT 1").bind(org).fetch_one(&s.pool).await.unwrap();
    let forged = hr_server::media::media_token(&s.st.secret_key, rid, other_org, chrono::Utc::now().timestamp() + 600);
    assert_eq!(get_raw(s, &media(&forged, "master.m3u8")).await.0, StatusCode::NOT_FOUND);
    // A link signed with another server's key.
    let foreign = hr_server::media::media_token(&[9u8; 32], rid, org, chrono::Utc::now().timestamp() + 600);
    assert_eq!(get_raw(s, &media(&foreign, "master.m3u8")).await.0, StatusCode::FORBIDDEN);
    // Only admins delete.
    let (st, _) = s.call("DELETE", &format!("/recordings/{rec}"), Some(&x.interviewer), None).await;
    assert_eq!(st, StatusCode::FORBIDDEN);

    // Erasing the candidate erases the recording's files too.
    s.ok("DELETE", &format!("/candidates/{}", x.candidate), Some(&x.owner), None).await;
    assert_eq!(get_raw(s, &master_url).await.0, StatusCode::NOT_FOUND);
    let key = format!("{org}/recordings/{rec}/hls/720p/index.m3u8");
    assert_eq!(s.st.storage.size(org, &key).await.unwrap(), None, "streams deleted");
    assert_eq!(s.st.storage.size(org, &format!("{org}/recordings/{rec}/source")).await.unwrap(), None, "original deleted");
    let _ = (&x.app, &x.job);
}

#[tokio::test]
async fn a_recording_becomes_adaptive_streams_played_by_signed_links() {
    let _serial = serial().await;
    if !have_ffmpeg() { eprintln!("skipped: ffmpeg not installed"); return; }
    let s = start().await;
    whole_flow(&s).await;
    let left = files_under(&s.data.join("files")).into_iter().filter(|f| f.contains("/recordings/")).collect::<Vec<_>>();
    assert!(left.is_empty(), "nothing left behind: {left:?}");
    assert!(files_under(&s.data.join("tmp")).is_empty(), "no temporary files left");
}

#[tokio::test]
async fn the_same_recording_flow_works_with_s3_style_storage() {
    let _serial = serial().await;
    if !have_ffmpeg() || !s3_wanted() { eprintln!("skipped: needs ffmpeg and HR_TEST_S3_ENDPOINT"); return; }
    let s = start_with(s3_settings).await;
    whole_flow(&s).await;
}

/// Files made to trick a video reader into opening other files.
#[tokio::test]
async fn crafted_recordings_are_refused_safely() {
    let _serial = serial().await;
    if !have_ffmpeg() { eprintln!("skipped: ffmpeg not installed"); return; }
    let s = start().await;
    let x = interview(&s).await;
    everyone_agrees(&s, &x).await;
    let secret = s.data.join("secret.txt");
    std::fs::write(&secret, "TOP SECRET").unwrap();
    let evil: Vec<(&str, Vec<u8>)> = vec![
        ("playlist.mp4", format!("#EXTM3U\n#EXT-X-TARGETDURATION:10\n#EXTINF:10,\nfile://{}\n#EXT-X-ENDLIST\n", secret.display()).into_bytes()),
        ("concat.mp4", format!("ffconcat version 1.0\nfile '{}'\n", secret.display()).into_bytes()),
        ("noise.webm", (0..50_000u32).map(|i| (i.wrapping_mul(2654435761) >> 13) as u8).collect()),
        ("empty-ish.wav", b"RIFF\x00\x00\x00\x00WAVEfmt ".to_vec()),
        // A real video, but in a rarely used codec that isn't allowed.
        ("mjpeg.mkv", encoded(3, 320, 240, "mkv", &["-c:v", "mjpeg", "-an"])),
        // Wider than 4K.
        ("wide.mp4", encoded(1, 4400, 64, "mp4", &["-c:v", "libx264", "-preset", "ultrafast", "-pix_fmt", "yuv420p", "-an"])),
    ];
    for (name, bytes) in evil {
        let (st, done) = upload_recording(&s, &x.owner, &x.iid, name, &bytes).await;
        assert!(st.is_success(), "{name}: {done}");
        drain_worker(&s).await;
        let rec = done["recording_id"].as_str().unwrap();
        let list = s.ok("GET", &format!("/interviews/{}/recordings", x.iid), Some(&x.owner), None).await;
        let row = list.as_array().unwrap().iter().find(|r| r["id"] == rec).unwrap().clone();
        assert_eq!(row["status"], "failed", "{name}: {row}");
        let err = row["error"].as_str().unwrap();
        assert!(!err.contains("TOP SECRET") && !err.contains(&secret.display().to_string()), "{name}: {err}");
        let (st, _) = s.call("GET", &format!("/recordings/{rec}/play"), Some(&x.owner), None).await;
        assert_eq!(st, StatusCode::CONFLICT, "{name} can't be played");
    }
    // A browser-style WebM (VP8 and Opus) is fine.
    let webm = encoded(8, 640, 360, "webm", &["-c:v", "libvpx", "-b:v", "300k", "-c:a", "libopus"]);
    let (st, done) = upload_recording(&s, &x.owner, &x.iid, "call.webm", &webm).await;
    assert!(st.is_success(), "{done}");
    drain_worker(&s).await;
    let list = s.ok("GET", &format!("/interviews/{}/recordings", x.iid), Some(&x.owner), None).await;
    let row = list.as_array().unwrap().iter().find(|r| r["id"] == done["recording_id"]).unwrap().clone();
    assert_eq!(row["status"], "ready", "{row}");
    // Wrong file types never get an upload at all.
    for name in ["list.m3u8", "x.txt", "a.concat"] {
        let (st, _) = s.call("POST", "/uploads", Some(&x.owner), Some(json!({"interview_id": x.iid, "filename": name, "size": 100}))).await;
        assert_eq!(st, StatusCode::BAD_REQUEST, "{name}");
    }
    // Too big for the plan.
    let (st, _) = s.call("POST", "/uploads", Some(&x.owner), Some(json!({"interview_id": x.iid, "filename": "big.mp4", "size": 5u64 << 30}))).await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert!(files_under(&s.data.join("tmp")).is_empty(), "no temporary files left");
}

#[tokio::test]
async fn withdrawn_consent_stops_an_upload_and_other_companies_cant_upload() {
    let _serial = serial().await;
    let s = start().await;
    let x = interview(&s).await;
    everyone_agrees(&s, &x).await;
    let up = s.ok("POST", "/uploads", Some(&x.owner), Some(json!({"interview_id": x.iid, "filename": "call.mp4", "size": 1000}))).await;
    let id = up["id"].as_str().unwrap();
    // The candidate changes their mind before the upload finishes.
    s.ok("POST", &format!("/public/interviews/{}/consent", x.cand_invite), None, Some(json!({"agree": false}))).await;
    let (st, v) = s.call("POST", &format!("/uploads/{id}/complete"), Some(&x.owner), None).await;
    assert_eq!(st, StatusCode::CONFLICT, "{v}");
    let (n,): (i64,) = sqlx::query_as("SELECT count(*) FROM recordings WHERE interview_id=$1").bind(uuid::Uuid::parse_str(&x.iid).unwrap()).fetch_one(&s.pool).await.unwrap();
    assert_eq!(n, 0);
    // And recording the live call is refused too.
    let (st, _) = s.call("POST", &format!("/interviews/{}/recording/start", x.iid), Some(&x.owner), None).await;
    assert_eq!(st, StatusCode::CONFLICT);
    // Another company can't upload a recording to this interview.
    let (other, _) = s.signup("Other").await;
    let (st, _) = s.call("POST", "/uploads", Some(&other), Some(json!({"interview_id": x.iid, "filename": "call.mp4", "size": 1000}))).await;
    assert!(st == StatusCode::NOT_FOUND || st == StatusCode::FORBIDDEN, "{st}");
    // Both a job and an interview, or neither: refused.
    let (st, _) = s.call("POST", "/uploads", Some(&x.owner), Some(json!({"interview_id": x.iid, "job_id": x.job, "filename": "call.mp4", "size": 1000}))).await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
}

fn livekit_webhook_token(secret: &str, key: &str, body: &[u8]) -> String {
    use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
    let header = URL_SAFE_NO_PAD.encode(br#"{"alg":"HS256","typ":"JWT"}"#);
    let claims = json!({ "iss": key, "exp": chrono::Utc::now().timestamp() + 300, "sha256": STANDARD.encode(sha2::Sha256::digest(body)) });
    let payload = URL_SAFE_NO_PAD.encode(serde_json::to_vec(&claims).unwrap());
    let mut mac = hmac::Hmac::<sha2::Sha256>::new_from_slice(secret.as_bytes()).unwrap();
    mac.update(format!("{header}.{payload}").as_bytes());
    format!("{header}.{payload}.{}", URL_SAFE_NO_PAD.encode(mac.finalize().into_bytes()))
}

#[tokio::test]
async fn livekits_webhook_must_be_signed_and_starts_the_encoding() {
    let _serial = serial().await;
    if !have_ffmpeg() { eprintln!("skipped: ffmpeg not installed"); return; }
    let s = start().await;
    let x = interview(&s).await;
    everyone_agrees(&s, &x).await;
    // As if Egress had recorded the call and written it to storage.
    let iid = uuid::Uuid::parse_str(&x.iid).unwrap();
    let (org,): (uuid::Uuid,) = sqlx::query_as("SELECT org_id FROM interviews WHERE id=$1").bind(iid).fetch_one(&s.pool).await.unwrap();
    let rec = uuid::Uuid::new_v4();
    let eg = format!("EG_{}", rec.simple());
    let key = format!("{org}/recordings/{rec}/source.mp4");
    s.st.storage.put_at(org, &key, test_video(14, 640, 360)).await.unwrap();
    sqlx::query("INSERT INTO recordings (id, org_id, interview_id, source, egress_id, source_key, status) VALUES ($1,$2,$3,'livekit',$5,$4,'recording')")
        .bind(rec).bind(org).bind(iid).bind(&key).bind(&eg).execute(&s.pool).await.unwrap();

    let body = serde_json::to_vec(&json!({"event": "egress_ended", "egressInfo": {"egressId": eg, "status": "EGRESS_COMPLETE"}})).unwrap();
    let send = |auth: String, body: Vec<u8>| {
        let url = format!("{}/public/livekit/webhook", s.base);
        let http = s.http.clone();
        async move { http.post(url).header("authorization", auth).header("content-type", "application/webhook+json").body(body).send().await.unwrap().status() }
    };
    let secret = &s.st.settings.livekit_api_secret;
    let key_id = &s.st.settings.livekit_api_key;
    // Not signed, signed with the wrong secret, or the body changed: refused.
    assert_eq!(send(String::new(), body.clone()).await, StatusCode::UNAUTHORIZED);
    assert_eq!(send(livekit_webhook_token("not-the-secret", key_id, &body), body.clone()).await, StatusCode::UNAUTHORIZED);
    let other = serde_json::to_vec(&json!({"event": "egress_ended", "egressInfo": {"egressId": "EG_someone_else", "status": "EGRESS_COMPLETE"}})).unwrap();
    assert_eq!(send(livekit_webhook_token(secret, key_id, &body), other).await, StatusCode::UNAUTHORIZED);
    let (status,): (String,) = sqlx::query_as("SELECT status FROM recordings WHERE id=$1").bind(rec).fetch_one(&s.pool).await.unwrap();
    assert_eq!(status, "recording");
    // The real one.
    assert_eq!(send(livekit_webhook_token(secret, key_id, &body), body.clone()).await, StatusCode::OK);
    // Sent twice (LiveKit retries): still one encoding.
    assert_eq!(send(livekit_webhook_token(secret, key_id, &body), body.clone()).await, StatusCode::OK);
    let (jobs,): (i64,) = sqlx::query_as("SELECT count(*) FROM background_jobs WHERE kind='transcode_recording' AND payload->>'recording_id'=$1").bind(rec.to_string()).fetch_one(&s.pool).await.unwrap();
    assert_eq!(jobs, 1);
    drain_worker(&s).await;
    let list = s.ok("GET", &format!("/interviews/{}/recordings", x.iid), Some(&x.owner), None).await;
    assert_eq!(list[0]["status"], "ready", "{list}");
    assert_eq!(list[0]["qualities"], json!(["360p", "audio"]));
    assert_eq!(list[0]["source"], "livekit");
}
