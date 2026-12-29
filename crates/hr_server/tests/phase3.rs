//! Phase 3: job board feeds and posting, WhatsApp, and the agency portal,
//! against stand-ins for a job board's partner API and Meta's WhatsApp
//! Cloud API.

mod common;
use axum::body::Bytes;
use axum::extract::{Path, State as AxState};
use axum::http::HeaderMap;
use axum::routing::{get, post};
use axum::{Json, Router};
use common::*;
use hmac::{Hmac, Mac};
use reqwest::multipart::{Form, Part};
use reqwest::StatusCode;
use serde_json::{json, Value};
use sha2::Sha256;
use std::sync::{Arc, Mutex};

#[derive(Default)]
struct Fake {
    board_calls: Vec<(String, Value)>,
    wa_sent: Vec<Value>,
}
type Shared = Arc<Mutex<Fake>>;

async fn fake(f: Shared) -> String {
    let app = Router::new()
        .route("/board/jobs", post(|AxState(f): AxState<Shared>, h: HeaderMap, Json(b): Json<Value>| async move {
            let auth = h.get("authorization").and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
            if auth != "Bearer board-key" { return (StatusCode::UNAUTHORIZED, Json(json!({"error": "bad key"}))); }
            f.lock().unwrap().board_calls.push((b["action"].as_str().unwrap_or("").to_string(), b.clone()));
            (StatusCode::OK, Json(json!({"id": "NK-123", "url": "https://board.example/jobs/NK-123"})))
        }))
        .route("/wa/{pnid}/messages", post(|AxState(f): AxState<Shared>, h: HeaderMap, Path(_p): Path<String>, Json(b): Json<Value>| async move {
            if h.get("authorization").and_then(|v| v.to_str().ok()) != Some("Bearer wa-token") {
                return (StatusCode::UNAUTHORIZED, Json(json!({"error": {"message": "Invalid OAuth access token."}})));
            }
            let mut f = f.lock().unwrap();
            f.wa_sent.push(b);
            let n = f.wa_sent.len();
            (StatusCode::OK, Json(json!({"messages": [{"id": format!("wamid.out{n}-{}", uuid::Uuid::new_v4())}]})))
        }))
        .route("/wa/{media}", get(|Path(media): Path<String>, h: HeaderMap| async move {
            let host = h.get("host").and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
            Json(json!({"url": format!("http://{host}/files/{media}"), "file_size": 120, "mime_type": "text/plain"}))
        }))
        .route("/files/{media}", get(|h: HeaderMap| async move {
            if h.get("authorization").and_then(|v| v.to_str().ok()) != Some("Bearer wa-token") { return (StatusCode::UNAUTHORIZED, String::new()); }
            (StatusCode::OK, "Meera Iyer\nmeera.wa@example.com\nPune\nRust, PostgreSQL and Docker, 6 years building APIs.\n".to_string())
        }))
        .with_state(f);
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = l.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    format!("http://{addr}")
}

async fn on(s: &Srv, owner: &str, flag: &str) {
    s.ok("PUT", &format!("/flags/{flag}"), Some(owner), Some(json!({"value": true}))).await;
}

#[tokio::test]
async fn job_feeds_and_posting_to_a_board() {
    let _serial = serial().await;
    let f: Shared = Default::default();
    let fake_url = fake(f.clone()).await;
    let s = start().await;
    let (owner, slug) = s.signup("Boards").await;
    let job = make_job(&s, &owner).await;
    s.ok("PATCH", &format!("/jobs/{job}"), Some(&owner), Some(json!({"title": "Backend Engineer <R&D>"}))).await;

    // The XML feed escapes what it carries and tags the source.
    let r = s.http.get(format!("{}/public/careers/{slug}/feed.xml?source=naukri", s.base)).send().await.unwrap();
    assert_eq!(r.status(), 200);
    assert!(r.headers()["content-type"].to_str().unwrap().contains("xml"));
    let x = r.text().await.unwrap();
    assert!(x.contains("<title>Backend Engineer &lt;R&amp;D&gt;</title>"), "{x}");
    assert!(x.contains(&format!("/careers/{slug}/jobs/{job}?source=naukri")), "{x}");
    let r = s.http.get(format!("{}/public/careers/{slug}/feed.xml?source=%22%3E%3Cx", s.base)).send().await.unwrap();
    assert!(!r.text().await.unwrap().contains("source="), "an odd source is dropped");
    let v = s.ok("GET", &format!("/public/careers/{slug}/feed.json"), None, None).await;
    assert_eq!(v["jobs"][0]["schema_org"]["@type"], "JobPosting");
    let v = s.ok("GET", &format!("/public/careers/{slug}/jobs/{job}"), None, None).await;
    assert_eq!(v["schema_org"]["hiringOrganization"]["@type"], "Organization");

    // Turning feeds off hides them.
    s.ok("PUT", "/flags/jobs.feeds", Some(&owner), Some(json!({"value": false}))).await;
    let (st, _) = s.call("GET", &format!("/public/careers/{slug}/feed.json"), None, None).await;
    assert_eq!(st, StatusCode::NOT_FOUND);

    // An apply from a board's link is tagged with that board.
    let form = Form::new().text("name", "Kiran Rao").text("email", format!("kiran-{}@example.com", uniq()))
        .text("consent", "true").text("source", "naukri")
        .part("resume", Part::bytes(b"Kiran Rao\nRust and Docker engineer, 4 years.".to_vec()).file_name("cv.txt"));
    let (st, v) = s.multipart(&format!("/public/careers/{slug}/jobs/{job}/apply"), None, form).await;
    assert!(st.is_success(), "{v}");
    let (src,): (String,) = sqlx::query_as("SELECT source FROM candidates WHERE name='Kiran Rao' ORDER BY created_at DESC LIMIT 1").fetch_one(&s.pool).await.unwrap();
    assert_eq!(src, "job_board:naukri");

    // Posting needs the feature on.
    let (st, _) = s.call("POST", "/job-boards", Some(&owner), Some(json!({"board": "naukri", "endpoint": format!("{fake_url}/board/jobs"), "api_key": "board-key"}))).await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    on(&s, &owner, "jobs.multiposting").await;
    let (st, _) = s.call("POST", "/job-boards", Some(&owner), Some(json!({"board": "monster-scraper", "endpoint": format!("{fake_url}/board/jobs")}))).await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    let (st, _) = s.call("POST", "/job-boards", Some(&owner), Some(json!({"board": "naukri", "endpoint": "ftp://x"}))).await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    let b = s.ok("POST", "/job-boards", Some(&owner), Some(json!({"board": "naukri", "endpoint": format!("{fake_url}/board/jobs"), "api_key": "board-key"}))).await;
    let bid = b["id"].as_str().unwrap();
    let list = s.ok("GET", "/job-boards", Some(&owner), None).await;
    assert_eq!(list["boards"][0]["has_key"], true);
    assert!(list["boards"][0].get("api_key").is_none(), "the key is never sent back");
    let (key,): (String,) = sqlx::query_as("SELECT api_key FROM job_boards WHERE id=$1::uuid").bind(bid).fetch_one(&s.pool).await.unwrap();
    assert!(!key.contains("board-key"), "the key is stored encrypted");

    s.ok("POST", &format!("/jobs/{job}/postings"), Some(&owner), Some(json!({"board_ids": [bid]}))).await;
    drain_worker(&s).await;
    let p = s.ok("GET", &format!("/jobs/{job}/postings"), Some(&owner), None).await;
    assert_eq!(p["postings"][0]["status"], "posted", "{p}");
    assert_eq!(p["postings"][0]["url"], "https://board.example/jobs/NK-123");
    {
        let f = f.lock().unwrap();
        assert_eq!(f.board_calls[0].0, "post");
        assert!(f.board_calls[0].1["job"]["apply_url"].as_str().unwrap().ends_with("?source=naukri"));
    }

    // Closing the job takes the posting down.
    s.ok("PATCH", &format!("/jobs/{job}"), Some(&owner), Some(json!({"status": "closed"}))).await;
    hr_server::routes::boards::schedule(&s.st).await.unwrap();
    drain_worker(&s).await;
    let p = s.ok("GET", &format!("/jobs/{job}/postings"), Some(&owner), None).await;
    assert_eq!(p["postings"][0]["status"], "closed", "{p}");
    {
        let f = f.lock().unwrap();
        assert_eq!(f.board_calls[1].0, "close");
        assert_eq!(f.board_calls[1].1["external_id"], "NK-123");
    }

    // Another company can't post to this company's board or see its postings.
    let (other, _) = s.signup("Other").await;
    let job2 = make_job(&s, &other).await;
    on(&s, &other, "jobs.multiposting").await;
    let (st, _) = s.call("POST", &format!("/jobs/{job2}/postings"), Some(&other), Some(json!({"board_ids": [bid]}))).await;
    assert_eq!(st, StatusCode::NOT_FOUND);
    let (st, _) = s.call("GET", &format!("/jobs/{job}/postings"), Some(&other), None).await;
    assert_eq!(st, StatusCode::NOT_FOUND);
}

fn sign(secret: &str, body: &[u8]) -> String {
    let mut mac = Hmac::<Sha256>::new_from_slice(secret.as_bytes()).unwrap();
    mac.update(body);
    format!("sha256={}", hex::encode(mac.finalize().into_bytes()))
}

#[tokio::test]
async fn whatsapp_needs_agreement_and_checks_meta_signatures() {
    let _serial = serial().await;
    let f: Shared = Default::default();
    let fake_url = fake(f.clone()).await;
    let s = start_with(|c| c.whatsapp_api_url = format!("{fake_url}/wa")).await;
    let (owner, slug) = s.signup("WhatsApp").await;
    let job = make_job(&s, &owner).await;
    let (_, cand) = add_resume(&s, &owner, &job, "Ravi Kumar", &format!("ravi-{}@example.com", uniq()), "Rust and PostgreSQL, 5 years.").await;
    let pnid = format!("1{}", &uniq().chars().filter(|c| c.is_ascii_digit()).collect::<String>());
    let pnid = format!("{pnid}{}", rand_digits());

    let (st, _) = s.call("PUT", "/whatsapp/account", Some(&owner), Some(json!({"phone_number_id": pnid, "access_token": "wa-token", "app_secret": "app-secret"}))).await;
    assert_eq!(st, StatusCode::FORBIDDEN, "off until the company turns it on");
    on(&s, &owner, "outreach.whatsapp").await;
    let a = s.ok("PUT", "/whatsapp/account", Some(&owner), Some(json!({"phone_number_id": pnid, "access_token": "wa-token", "app_secret": "app-secret", "job_id": job}))).await;
    let verify = a["verify_token"].as_str().unwrap().to_string();
    let g = s.ok("GET", "/whatsapp/account", Some(&owner), None).await;
    assert!(g.get("access_token").is_none() && g.get("verify_token").is_none());

    // Meta's one-time webhook check.
    let r = s.http.get(format!("{}/public/whatsapp/webhook?hub.mode=subscribe&hub.verify_token={verify}&hub.challenge=12345", s.base)).send().await.unwrap();
    assert_eq!(r.status(), 200);
    assert_eq!(r.text().await.unwrap(), "12345");
    let r = s.http.get(format!("{}/public/whatsapp/webhook?hub.mode=subscribe&hub.verify_token=wrong&hub.challenge=1", s.base)).send().await.unwrap();
    assert_eq!(r.status(), 403);
    let r = s.http.get(format!("{}/public/whatsapp/webhook?hub.mode=subscribe&hub.verify_token={verify}&hub.challenge=%3Cscript%3E", s.base)).send().await.unwrap();
    assert_eq!(r.status(), 400, "the challenge can't carry markup");

    // No agreement yet: templates are refused.
    let send = json!({"template": {"name": "interview_invite", "language": "en", "params": ["Ravi", "Monday 11 AM"]}});
    let (st, _) = s.call("POST", &format!("/candidates/{cand}/whatsapp"), Some(&owner), Some(send.clone())).await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    // Free text outside the 24 hours is refused too.
    let (st, _) = s.call("POST", &format!("/candidates/{cand}/whatsapp"), Some(&owner), Some(json!({"text": "Hi"}))).await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    // HR records how the person agreed; then the template goes.
    let (st, _) = s.call("PUT", &format!("/candidates/{cand}/whatsapp/consent"), Some(&owner), Some(json!({"opt_in": true}))).await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "how they agreed is needed");
    s.ok("PUT", &format!("/candidates/{cand}/whatsapp/consent"), Some(&owner), Some(json!({"opt_in": true, "how": "said yes on the phone"}))).await;
    s.ok("POST", &format!("/candidates/{cand}/whatsapp"), Some(&owner), Some(send.clone())).await;
    let wa_to = {
        let f = f.lock().unwrap();
        let sent = &f.wa_sent[0];
        assert_eq!(sent["type"], "template");
        assert_eq!(sent["template"]["components"][0]["parameters"][1]["text"], "Monday 11 AM");
        sent["to"].as_str().unwrap().to_string()
    };
    let (first_out,): (String,) = sqlx::query_as("SELECT wa_message_id FROM whatsapp_messages WHERE candidate_id=$1::uuid AND direction='out'").bind(&cand).fetch_one(&s.pool).await.unwrap();
    assert!(wa_to.starts_with("91") && wa_to.len() == 12, "{wa_to}");
    // A viewer can't send.
    let viewer = add_user(&s, &owner, "viewer").await;
    let (st, _) = s.call("POST", &format!("/candidates/{cand}/whatsapp"), Some(&viewer), Some(send.clone())).await;
    assert_eq!(st, StatusCode::FORBIDDEN);

    // Webhooks: a wrong or missing signature is refused.
    let body = json!({"entry": [{"changes": [{"value": {"metadata": {"phone_number_id": pnid},
        "contacts": [{"wa_id": wa_to, "profile": {"name": "Ravi"}}],
        "messages": [{"from": wa_to, "id": format!("wamid.in-{}", uniq()), "type": "text", "text": {"body": "STOP"}}],
        "statuses": [{"id": first_out, "status": "read"}]}}]}]}).to_string();
    let post = |sig: Option<String>, body: String| {
        let mut rb = s.http.post(format!("{}/public/whatsapp/webhook", s.base)).header("content-type", "application/json").body(body);
        if let Some(sig) = sig { rb = rb.header("x-hub-signature-256", sig); }
        rb.send()
    };
    assert_eq!(post(None, body.clone()).await.unwrap().status(), 401);
    assert_eq!(post(Some(sign("wrong", body.as_bytes())), body.clone()).await.unwrap().status(), 401);
    assert_eq!(post(Some(sign("app-secret", body.as_bytes())), body.clone()).await.unwrap().status(), 200);
    // The same message again does nothing new.
    assert_eq!(post(Some(sign("app-secret", body.as_bytes())), body.clone()).await.unwrap().status(), 200);
    let t = s.ok("GET", &format!("/candidates/{cand}/whatsapp"), Some(&owner), None).await;
    assert_eq!(t["opt_in"], false, "STOP turns messages off: {t}");
    assert_eq!(t["reply_window_open"], true);
    let ins = t["messages"].as_array().unwrap().iter().filter(|m| m["direction"] == "in").count();
    assert_eq!(ins, 1);
    assert!(t["messages"].as_array().unwrap().iter().any(|m| m["direction"] == "out" && m["status"] == "read"));
    let (st, _) = s.call("POST", &format!("/candidates/{cand}/whatsapp"), Some(&owner), Some(send)).await;
    assert_eq!(st, StatusCode::FORBIDDEN, "no templates after STOP");

    // Someone sends a resume to the company's number.
    let doc = json!({"entry": [{"changes": [{"value": {"metadata": {"phone_number_id": pnid},
        "contacts": [{"wa_id": "919811122233", "profile": {"name": "Meera Iyer"}}],
        "messages": [{"from": "919811122233", "id": format!("wamid.doc-{}", uniq()), "type": "document",
                      "document": {"id": "MEDIA42", "filename": "Meera-CV.txt", "mime_type": "text/plain"}}]}}]}]}).to_string();
    assert_eq!(post(Some(sign("app-secret", doc.as_bytes())), doc.clone()).await.unwrap().status(), 200);
    drain_worker(&s).await;
    let apps = s.ok("GET", &format!("/jobs/{job}/applications"), Some(&owner), None).await;
    let m = apps.as_array().unwrap().iter().find(|a| a["name"] == "Meera Iyer").unwrap_or_else(|| panic!("{apps}"));
    assert_eq!(m["source"], "whatsapp", "{m}");

    // A body naming another company's number can't be signed with this secret.
    let (other, _) = s.signup("Other WA").await;
    on(&s, &other, "outreach.whatsapp").await;
    let pn2 = format!("{pnid}9");
    s.ok("PUT", "/whatsapp/account", Some(&other), Some(json!({"phone_number_id": pn2, "access_token": "x", "app_secret": "other-secret"}))).await;
    let mixed = json!({"entry": [{"changes": [
        {"value": {"metadata": {"phone_number_id": pnid}, "messages": []}},
        {"value": {"metadata": {"phone_number_id": pn2}, "messages": [{"from": "919800000000", "id": format!("wamid.x-{}", uniq()), "type": "text", "text": {"body": "hi"}}]}}]}]}).to_string();
    assert_eq!(post(Some(sign("app-secret", mixed.as_bytes())), mixed).await.unwrap().status(), 401);
    let _ = slug;
}

fn rand_digits() -> String {
    uuid::Uuid::new_v4().as_u128().to_string()[..8].to_string()
}

#[tokio::test]
async fn agencies_see_only_their_own_work() {
    let _serial = serial().await;
    let s = start().await;
    let (owner, slug) = s.signup("Agency Co").await;
    let job = make_job(&s, &owner).await;
    let hidden_job = make_job(&s, &owner).await;
    let (_, known) = add_resume(&s, &owner, &job, "Known Person", &format!("known-{}@example.com", uniq()), "Rust, 5 years.").await;
    let known_email: (Option<String>,) = sqlx::query_as("SELECT email FROM candidates WHERE id=$1::uuid").bind(&known).fetch_one(&s.pool).await.unwrap();

    let (st, _) = s.call("POST", "/agencies", Some(&owner), Some(json!({"name": "TalentBridge"}))).await;
    assert_eq!(st, StatusCode::FORBIDDEN, "off until turned on");
    on(&s, &owner, "agency.portal").await;
    let ag = s.ok("POST", "/agencies", Some(&owner), Some(json!({"name": "TalentBridge", "ownership_days": 60, "fee_terms": "8.33% of first-year CTC"}))).await;
    let aid = ag["id"].as_str().unwrap().to_string();
    let ag2 = s.ok("POST", "/agencies", Some(&owner), Some(json!({"name": "HireFast"}))).await;
    let aid2 = ag2["id"].as_str().unwrap().to_string();
    s.ok("PUT", &format!("/agencies/{aid}/jobs"), Some(&owner), Some(json!({"job_ids": [job]}))).await;
    s.ok("PUT", &format!("/agencies/{aid2}/jobs"), Some(&owner), Some(json!({"job_ids": [job]}))).await;

    let email = format!("rec-{}@talentbridge.example", uniq());
    let inv = s.ok("POST", &format!("/agencies/{aid}/users"), Some(&owner), Some(json!({"email": email, "name": "Tara"}))).await;
    let url = inv["invite_url"].as_str().unwrap();
    let token = url.split('#').nth(1).unwrap().to_string();
    let (st, _) = s.call("POST", "/agency/join", None, Some(json!({"token": token, "password": "short"}))).await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    let j = s.ok("POST", "/agency/join", None, Some(json!({"token": token, "password": "a long agency password"}))).await;
    let at = j["token"].as_str().unwrap().to_string();
    assert!(at.starts_with("hra_"));
    let (st, _) = s.call("POST", "/agency/join", None, Some(json!({"token": token, "password": "a long agency password"}))).await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "an invite works once");
    let l = s.ok("POST", "/agency/login", None, Some(json!({"company": slug, "email": email, "password": "a long agency password"}))).await;
    assert!(l["token"].as_str().unwrap().starts_with("hra_"));
    let (st, _) = s.call("POST", "/agency/login", None, Some(json!({"company": slug, "email": email, "password": "wrong password!!"}))).await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);

    // An agency token opens nothing on the company side, and the other way round.
    for p in ["/candidates", "/jobs", "/bootstrap", "/agencies"] {
        let (st, _) = s.call("GET", p, Some(&at), None).await;
        assert_eq!(st, StatusCode::UNAUTHORIZED, "{p}");
    }
    let (st, _) = s.call("GET", "/agency/jobs", Some(&owner), None).await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);

    // Only shared jobs show.
    let jobs = s.ok("GET", "/agency/jobs", Some(&at), None).await;
    let ids: Vec<&str> = jobs["jobs"].as_array().unwrap().iter().map(|j| j["id"].as_str().unwrap()).collect();
    assert_eq!(ids, vec![job.as_str()]);

    let submit = |job: String, name: &str, email: String, agreed: bool, tok: String| {
        let mut form = Form::new().text("name", name.to_string()).text("email", email)
            .part("resume", Part::bytes(format!("{name}\nRust and PostgreSQL engineer, 4 years of APIs.").into_bytes()).file_name("cv.txt"));
        if agreed { form = form.text("candidate_agreed", "true"); }
        let s = &s;
        async move { s.multipart(&format!("/agency/jobs/{job}/submit"), Some(&tok), form).await }
    };
    let (st, _) = submit(hidden_job.clone(), "Neel Shah", format!("neel-{}@example.com", uniq()), true, at.clone()).await;
    assert_eq!(st, StatusCode::NOT_FOUND, "a job not shared");
    let (st, _) = submit(job.clone(), "Neel Shah", format!("neel-{}@example.com", uniq()), false, at.clone()).await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "the candidate's agreement is needed");
    let neel = format!("neel-{}@example.com", uniq());
    let (st, v) = submit(job.clone(), "Neel Shah", neel.clone(), true, at.clone()).await;
    assert!(st.is_success(), "{v}");
    assert_eq!(v["status"], "submitted");
    let (_, v) = submit(job.clone(), "Neel Shah", neel.clone(), true, at.clone()).await;
    assert_eq!(v["status"], "already_yours");
    let (_, v) = submit(job.clone(), "Known Person", known_email.0.clone().unwrap(), true, at.clone()).await;
    assert_eq!(v["status"], "already_known");
    let blob = v.to_string();
    assert!(!blob.contains(&known), "nothing about the existing person leaks");

    // A second agency can't take over Neel.
    let e2 = format!("rec-{}@hirefast.example", uniq());
    let inv2 = s.ok("POST", &format!("/agencies/{aid2}/users"), Some(&owner), Some(json!({"email": e2, "name": "Omar"}))).await;
    let t2 = inv2["invite_url"].as_str().unwrap().split('#').nth(1).unwrap().to_string();
    let at2 = s.ok("POST", "/agency/join", None, Some(json!({"token": t2, "password": "another long password"}))).await["token"].as_str().unwrap().to_string();
    let (_, v) = submit(job.clone(), "Neel Shah", neel.clone(), true, at2.clone()).await;
    assert_eq!(v["status"], "already_known");

    // Each agency sees only its own submissions, with plain statuses.
    let mine = s.ok("GET", "/agency/submissions", Some(&at), None).await;
    assert_eq!(mine["submissions"].as_array().unwrap().len(), 1);
    assert_eq!(mine["submissions"][0]["name"], "Neel Shah");
    assert_eq!(mine["submissions"][0]["status"], "Received");
    assert!(mine["submissions"][0].get("score").is_none());
    let theirs = s.ok("GET", "/agency/submissions", Some(&at2), None).await;
    assert_eq!(theirs["submissions"].as_array().unwrap().len(), 0);

    // The company sees who put Neel forward, and the application is marked.
    let subs = s.ok("GET", &format!("/agencies/{aid}/submissions"), Some(&owner), None).await;
    assert_eq!(subs["submissions"][0]["submitted_by"], "Tara");
    let (agency_on_app,): (Option<uuid::Uuid>,) = sqlx::query_as("SELECT a.agency_id FROM applications a JOIN candidates c ON c.id=a.candidate_id WHERE c.email=$1")
        .bind(&neel).fetch_one(&s.pool).await.unwrap();
    assert_eq!(agency_on_app.unwrap().to_string(), aid);

    // Switching the agency off ends its sessions; so does the portal flag.
    s.ok("PATCH", &format!("/agencies/{aid2}"), Some(&owner), Some(json!({"active": false}))).await;
    let (st, _) = s.call("GET", "/agency/me", Some(&at2), None).await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);
    s.ok("PUT", "/flags/agency.portal", Some(&owner), Some(json!({"value": false}))).await;
    let (st, _) = s.call("GET", "/agency/me", Some(&at), None).await;
    assert_eq!(st, StatusCode::FORBIDDEN);

    // Another company can't touch this company's agencies.
    let (other, _) = s.signup("Other Agency Co").await;
    on(&s, &other, "agency.portal").await;
    let (st, _) = s.call("POST", &format!("/agencies/{aid}/users"), Some(&other), Some(json!({"email": "x@example.com", "name": "X"}))).await;
    assert_eq!(st, StatusCode::NOT_FOUND);
    let (st, v) = s.call("GET", &format!("/agencies/{aid}/submissions"), Some(&other), None).await;
    assert!(st == StatusCode::NOT_FOUND || v["submissions"].as_array().map(|a| a.is_empty()).unwrap_or(false), "{v}");
    let _ = Bytes::new();
}
