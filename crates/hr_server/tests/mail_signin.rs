//! Gmail and Outlook connected by signing in (OAuth with PKCE), against a
//! stand-in for Google's and Microsoft's sign-in and mail services.

mod common;
use axum::extract::{Form, Path, Query, State as AxState};
use axum::http::HeaderMap;
use axum::routing::{get, post};
use axum::{Json, Router};
use base64::Engine;
use common::*;
use reqwest::StatusCode;
use serde_json::{json, Value};
use sha2::Digest;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

#[derive(Default)]
struct Fake {
    challenge: Option<String>,
    refresh_ok: bool,
    refreshes: u32,
    fetched: Vec<String>,
}
type Shared = Arc<Mutex<Fake>>;

fn mime(name: &str, email: &str) -> Vec<u8> {
    format!("From: {name} <{email}>\r\nSubject: Application\r\nMIME-Version: 1.0\r\nContent-Type: multipart/mixed; boundary=\"b\"\r\n\r\n--b\r\nContent-Type: text/plain\r\n\r\nHi, my resume is attached.\r\n--b\r\nContent-Type: text/plain; name=\"cv.txt\"\r\nContent-Disposition: attachment; filename=\"cv.txt\"\r\n\r\n{name}\r\n{email}\r\nBengaluru\r\nRust and PostgreSQL engineer, 5 years of APIs.\r\n--b--\r\n").into_bytes()
}

fn authed(h: &HeaderMap) -> bool {
    h.get("authorization").and_then(|v| v.to_str().ok()).map(|v| v.starts_with("Bearer at-")).unwrap_or(false)
}

async fn token(AxState(f): AxState<Shared>, Form(p): Form<HashMap<String, String>>) -> (StatusCode, Json<Value>) {
    let mut f = f.lock().unwrap();
    if p.get("client_secret").map(String::as_str) != Some("secret") { return (StatusCode::UNAUTHORIZED, Json(json!({"error": "invalid_client"}))); }
    match p.get("grant_type").map(String::as_str) {
        Some("authorization_code") => {
            let v = p.get("code_verifier").cloned().unwrap_or_default();
            let ch = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(sha2::Sha256::digest(v.as_bytes()));
            if p.get("code").map(String::as_str) != Some("good-code") || Some(ch) != f.challenge {
                return (StatusCode::BAD_REQUEST, Json(json!({"error": "invalid_grant", "error_description": "bad code or verifier"})));
            }
            (StatusCode::OK, Json(json!({"access_token": "at-1", "refresh_token": "rt-1", "expires_in": 3600})))
        }
        Some("refresh_token") => {
            f.refreshes += 1;
            if !f.refresh_ok { return (StatusCode::BAD_REQUEST, Json(json!({"error": "invalid_grant", "error_description": "Token has been expired or revoked."}))); }
            // Microsoft hands out a new refresh token each time.
            (StatusCode::OK, Json(json!({"access_token": "at-2", "refresh_token": format!("rt-{}", f.refreshes + 1)})))
        }
        _ => (StatusCode::BAD_REQUEST, Json(json!({"error": "unsupported_grant_type"}))),
    }
}

async fn fake_server(f: Shared) -> String {
    let app = Router::new()
        .route("/google/token", post(token))
        .route("/ms/{tenant}/oauth2/v2.0/token", post(|s: AxState<Shared>, f: Form<HashMap<String, String>>| async move { token(s, f).await }))
        .route("/gmail/v1/users/me/profile", get(|h: HeaderMap| async move {
            if !authed(&h) { return (StatusCode::UNAUTHORIZED, Json(json!({}))); }
            (StatusCode::OK, Json(json!({"emailAddress": "jobs@acme.test"})))
        }))
        .route("/gmail/v1/users/me/messages", get(|h: HeaderMap, Query(q): Query<HashMap<String, String>>| async move {
            if !authed(&h) { return (StatusCode::UNAUTHORIZED, Json(json!({}))); }
            assert!(q["q"].contains("has:attachment") && q["q"].contains("label:\"Careers\""), "{q:?}");
            (StatusCode::OK, Json(json!({"messages": [{"id": "m1"}, {"id": "m2"}, {"id": "../evil"}]})))
        }))
        .route("/gmail/v1/users/me/messages/{id}", get(|AxState(f): AxState<Shared>, h: HeaderMap, Path(id): Path<String>| async move {
            if !authed(&h) { return (StatusCode::UNAUTHORIZED, Json(json!({}))); }
            f.lock().unwrap().fetched.push(id.clone());
            let raw = mime(&format!("Gmail Person {id}"), &format!("gmail-{id}@example.com"));
            (StatusCode::OK, Json(json!({"id": id, "raw": base64::engine::general_purpose::URL_SAFE.encode(raw)})))
        }))
        .route("/graph/v1.0/me", get(|h: HeaderMap| async move {
            if !authed(&h) { return (StatusCode::UNAUTHORIZED, Json(json!({}))); }
            (StatusCode::OK, Json(json!({"mail": "hr@contoso.test", "userPrincipalName": "hr@contoso.test"})))
        }))
        .route("/graph/v1.0/me/mailFolders", get(|Query(q): Query<HashMap<String, String>>| async move {
            assert_eq!(q["$filter"], "displayName eq 'Applicants'");
            Json(json!({"value": [{"id": "FOLDER-1"}]}))
        }))
        .route("/graph/v1.0/me/mailFolders/{id}/messages", get(|h: HeaderMap, Path(id): Path<String>| async move {
            if !authed(&h) { return (StatusCode::UNAUTHORIZED, Json(json!({}))); }
            assert_eq!(id, "FOLDER-1");
            (StatusCode::OK, Json(json!({"value": [{"id": "AAMk1"}]})))
        }))
        .route("/graph/v1.0/me/messages/{id}/$value", get(|AxState(f): AxState<Shared>, Path(id): Path<String>| async move {
            f.lock().unwrap().fetched.push(id.clone());
            mime("Outlook Person", "outlook-person@example.com")
        }))
        .with_state(f);
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = l.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    format!("http://{addr}")
}

async fn setup() -> (Srv, Shared, Client) {
    let f: Shared = Arc::new(Mutex::new(Fake { refresh_ok: true, ..Default::default() }));
    let base = fake_server(f.clone()).await;
    let s = start_with(|c| {
        c.google_client_id = "gid".into(); c.google_client_secret = "secret".into();
        c.microsoft_client_id = "mid".into(); c.microsoft_client_secret = "secret".into();
        c.google_auth_url = format!("{base}/google/auth"); c.google_token_url = format!("{base}/google/token");
        c.gmail_api_url = base.clone(); c.microsoft_login_url = format!("{base}/ms"); c.graph_api_url = format!("{base}/graph");
        c.public_url = "https://hire.example.com".into();
    }).await;
    let no_redirect = reqwest::Client::builder().redirect(reqwest::redirect::Policy::none()).build().unwrap();
    (s, f, no_redirect)
}
use reqwest::Client;

fn query_of(url: &str) -> HashMap<String, String> {
    url::Url::parse(url).unwrap().query_pairs().map(|(k, v)| (k.into_owned(), v.into_owned())).collect()
}

async fn callback(s: &Srv, c: &Client, q: &str) -> String {
    let r = c.get(format!("{}/public/mail-signin/callback?{q}", s.base)).send().await.unwrap();
    assert_eq!(r.status(), StatusCode::FOUND);
    r.headers()["location"].to_str().unwrap().to_string()
}

#[tokio::test]
async fn gmail_connects_by_sign_in_and_reads_new_mail_once() {
    let _serial = serial().await;
    let (s, f, c) = setup().await;
    let (owner, _) = s.signup("MailCo").await;
    let job = make_job(&s, &owner).await;
    assert_eq!(s.ok("GET", "/intake/mail-signin/providers", Some(&owner), None).await, json!({"gmail": true, "outlook": true}));
    let start = s.ok("POST", "/intake/mail-signin/gmail/start", Some(&owner), Some(json!({"name": "Careers inbox", "job_id": job, "folder": "Careers"}))).await;
    let url = start["url"].as_str().unwrap();
    assert!(url.contains("/google/auth?"));
    let q = query_of(url);
    assert_eq!(q["scope"], "https://www.googleapis.com/auth/gmail.readonly");
    assert_eq!(q["redirect_uri"], "https://hire.example.com/api/v1/public/mail-signin/callback");
    f.lock().unwrap().challenge = Some(q["code_challenge"].clone());
    let state = q["state"].clone();

    // A made-up state goes nowhere.
    assert!(callback(&s, &c, "state=madeup&code=good-code").await.ends_with("mail_signin_error=expired"));
    // The real one, once.
    let loc = callback(&s, &c, &format!("state={state}&code=good-code")).await;
    let id = loc.split("mail_signin=").nth(1).unwrap_or_else(|| panic!("{loc}")).to_string();
    assert!(loc.starts_with("https://hire.example.com/intake?"));
    assert!(callback(&s, &c, &format!("state={state}&code=good-code")).await.ends_with("mail_signin_error=expired"), "a state works once");

    // Only the admin who started it can see or finish it.
    let other_admin = add_user(&s, &owner, "admin").await;
    let (st, _) = s.call("GET", &format!("/intake/mail-signin/{id}"), Some(&other_admin), None).await;
    assert_eq!(st, StatusCode::NOT_FOUND);
    let (stranger, _) = s.signup("Stranger").await;
    let (st, _) = s.call("POST", &format!("/intake/mail-signin/{id}/finish"), Some(&stranger), None).await;
    assert_eq!(st, StatusCode::NOT_FOUND);
    let shown = s.ok("GET", &format!("/intake/mail-signin/{id}"), Some(&owner), None).await;
    assert_eq!(shown["account_email"], "jobs@acme.test");
    let done = s.ok("POST", &format!("/intake/mail-signin/{id}/finish"), Some(&owner), None).await;
    let source = done["id"].as_str().unwrap().to_string();
    let (st, _) = s.call("POST", &format!("/intake/mail-signin/{id}/finish"), Some(&owner), None).await;
    assert_eq!(st, StatusCode::NOT_FOUND, "finishing twice makes one mailbox");

    // The token never comes back out.
    let list = s.ok("GET", "/intake/sources", Some(&owner), None).await;
    let src = list.as_array().unwrap().iter().find(|x| x["id"] == source.as_str()).unwrap();
    assert_eq!(src["kind"], "gmail");
    assert!(src["config"].get("refresh_token").is_none(), "{src}");
    let (raw,): (Value,) = sqlx::query_as("SELECT config FROM intake_sources WHERE id=$1").bind(uuid::Uuid::parse_str(&source).unwrap()).fetch_one(&s.pool).await.unwrap();
    assert!(raw["refresh_token"].as_str().unwrap().starts_with("enc:v1:"), "stored encrypted");

    // Read the mailbox: two messages, the odd id skipped.
    s.ok("POST", &format!("/intake/sources/{source}/run"), Some(&owner), None).await;
    drain_worker(&s).await;
    let apps = s.ok("GET", &format!("/jobs/{job}/applications"), Some(&owner), None).await;
    let dbg = s.ok("GET", "/intake/sources", Some(&owner), None).await;
    let jobs = s.ok("GET", "/intake/log", Some(&owner), None).await;
    assert_eq!(apps.as_array().unwrap().len(), 2, "{apps} {dbg} {jobs:?}");
    assert_eq!(f.lock().unwrap().fetched, vec!["m1", "m2"]);
    // Again: nothing new is fetched.
    s.ok("POST", &format!("/intake/sources/{source}/run"), Some(&owner), None).await;
    drain_worker(&s).await;
    assert_eq!(f.lock().unwrap().fetched.len(), 2);
    let list = s.ok("GET", "/intake/sources", Some(&owner), None).await;
    let src = list.as_array().unwrap().iter().find(|x| x["id"] == source.as_str()).unwrap();
    assert_eq!(src["last_status"], "OK: 0 resume(s) read");

    // Access taken back at Google: the status says to connect again.
    f.lock().unwrap().refresh_ok = false;
    s.ok("POST", &format!("/intake/sources/{source}/run"), Some(&owner), None).await;
    drain_worker(&s).await;
    let list = s.ok("GET", "/intake/sources", Some(&owner), None).await;
    let src = list.as_array().unwrap().iter().find(|x| x["id"] == source.as_str()).unwrap();
    assert!(src["last_status"].as_str().unwrap().contains("Connect it again"), "{src}");
}

#[tokio::test]
async fn outlook_reads_a_named_folder_and_keeps_the_newest_token() {
    let _serial = serial().await;
    let (s, f, c) = setup().await;
    let (owner, _) = s.signup("OutCo").await;
    let job = make_job(&s, &owner).await;
    let start = s.ok("POST", "/intake/mail-signin/outlook/start", Some(&owner), Some(json!({"job_id": job, "folder": "Applicants"}))).await;
    let q = query_of(start["url"].as_str().unwrap());
    assert!(q["scope"].contains("Mail.Read") && !q["scope"].contains("ReadWrite") && !q["scope"].contains("Send"));
    f.lock().unwrap().challenge = Some(q["code_challenge"].clone());
    // The person said no at Microsoft.
    let loc = callback(&s, &c, &format!("state={}&error=access_denied", q["state"])).await;
    assert!(loc.ends_with("mail_signin_error=refused"));
    // Try again properly.
    let start = s.ok("POST", "/intake/mail-signin/outlook/start", Some(&owner), Some(json!({"job_id": job, "folder": "Applicants"}))).await;
    let q = query_of(start["url"].as_str().unwrap());
    f.lock().unwrap().challenge = Some(q["code_challenge"].clone());
    // A wrong code (or a stolen state used with another verifier) fails.
    assert!(callback(&s, &c, &format!("state={}&code=wrong", q["state"])).await.ends_with("mail_signin_error=failed"));
    let start = s.ok("POST", "/intake/mail-signin/outlook/start", Some(&owner), Some(json!({"job_id": job, "folder": "Applicants"}))).await;
    let q = query_of(start["url"].as_str().unwrap());
    f.lock().unwrap().challenge = Some(q["code_challenge"].clone());
    let loc = callback(&s, &c, &format!("state={}&code=good-code", q["state"])).await;
    let id = loc.split("mail_signin=").nth(1).unwrap().to_string();
    let done = s.ok("POST", &format!("/intake/mail-signin/{id}/finish"), Some(&owner), None).await;
    assert_eq!(done["account_email"], "hr@contoso.test");
    let source = done["id"].as_str().unwrap().to_string();
    s.ok("POST", &format!("/intake/sources/{source}/run"), Some(&owner), None).await;
    drain_worker(&s).await;
    let apps = s.ok("GET", &format!("/jobs/{job}/applications"), Some(&owner), None).await;
    assert_eq!(apps.as_array().unwrap().len(), 1, "{apps}");
    let (cfg,): (Value,) = sqlx::query_as("SELECT config FROM intake_sources WHERE id=$1").bind(uuid::Uuid::parse_str(&source).unwrap()).fetch_one(&s.pool).await.unwrap();
    let tok = hr_server::crypto::decrypt(&s.st.secret_key, cfg["refresh_token"].as_str().unwrap()).unwrap();
    assert_eq!(tok, "rt-2", "the new refresh token Microsoft gave is kept");
}

#[tokio::test]
async fn sign_in_is_hidden_until_the_server_is_set_up_and_needs_an_admin() {
    let _serial = serial().await;
    let s = start().await;
    let (owner, _) = s.signup("NoSetup").await;
    assert_eq!(s.ok("GET", "/intake/mail-signin/providers", Some(&owner), None).await, json!({"gmail": false, "outlook": false}));
    let (st, _) = s.call("POST", "/intake/mail-signin/gmail/start", Some(&owner), Some(json!({}))).await;
    assert_eq!(st, StatusCode::SERVICE_UNAVAILABLE);
    let rec = add_user(&s, &owner, "recruiter").await;
    let (st, _) = s.call("POST", "/intake/mail-signin/gmail/start", Some(&rec), Some(json!({}))).await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    let (st, _) = s.call("POST", "/intake/mail-signin/yahoo/start", Some(&owner), Some(json!({}))).await;
    assert_eq!(st, StatusCode::NOT_FOUND);
}
