//! Interviewers' Google and Outlook calendars, read for busy times only,
//! against a stand-in for Google's and Microsoft's services.

mod common;
use axum::extract::{Form, State as AxState};
use axum::http::HeaderMap;
use axum::routing::post;
use axum::{Json, Router};
use base64::Engine;
use chrono::{DateTime, Duration, Utc};
use common::*;
use reqwest::{Client, StatusCode};
use serde_json::{json, Value};
use sha2::Digest;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

#[derive(Default)]
struct Fake { challenge: Option<String>, busy: Vec<(DateTime<Utc>, DateTime<Utc>)>, asked: Vec<Value> }
type Shared = Arc<Mutex<Fake>>;

fn authed(h: &HeaderMap) -> bool {
    h.get("authorization").and_then(|v| v.to_str().ok()).map(|v| v.starts_with("Bearer at-")).unwrap_or(false)
}

async fn token(AxState(f): AxState<Shared>, Form(p): Form<HashMap<String, String>>) -> (StatusCode, Json<Value>) {
    let f = f.lock().unwrap();
    if p.get("client_secret").map(String::as_str) != Some("secret") { return (StatusCode::UNAUTHORIZED, Json(json!({"error": "invalid_client"}))); }
    let id_token = format!("h.{}.s", base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(json!({"email": "riya@acme.test", "email_verified": true}).to_string()));
    match p.get("grant_type").map(String::as_str) {
        Some("authorization_code") => {
            let v = p.get("code_verifier").cloned().unwrap_or_default();
            let ch = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(sha2::Sha256::digest(v.as_bytes()));
            assert!(p["redirect_uri"].ends_with("/api/v1/public/calendar-signin/callback"));
            if p.get("code").map(String::as_str) != Some("good-code") || Some(ch) != f.challenge {
                return (StatusCode::BAD_REQUEST, Json(json!({"error": "invalid_grant"})));
            }
            (StatusCode::OK, Json(json!({"access_token": "at-1", "refresh_token": "rt-1", "id_token": id_token})))
        }
        Some("refresh_token") => (StatusCode::OK, Json(json!({"access_token": "at-2"}))),
        _ => (StatusCode::BAD_REQUEST, Json(json!({"error": "unsupported_grant_type"}))),
    }
}

async fn fake_server(f: Shared) -> String {
    let app = Router::new()
        .route("/google/token", post(token))
        .route("/ms/{tenant}/oauth2/v2.0/token", post(|s: AxState<Shared>, f: Form<HashMap<String, String>>| async move { token(s, f).await }))
        .route("/calendar/v3/freeBusy", post(|AxState(f): AxState<Shared>, h: HeaderMap, Json(b): Json<Value>| async move {
            if !authed(&h) { return (StatusCode::UNAUTHORIZED, Json(json!({}))); }
            let mut f = f.lock().unwrap();
            f.asked.push(b.clone());
            let busy: Vec<Value> = f.busy.iter().map(|(s, e)| json!({"start": s.to_rfc3339(), "end": e.to_rfc3339()})).collect();
            (StatusCode::OK, Json(json!({"calendars": {"primary": {"busy": busy}}})))
        }))
        .route("/graph/v1.0/me", axum::routing::get(|h: HeaderMap| async move {
            if !authed(&h) { return (StatusCode::UNAUTHORIZED, Json(json!({}))); }
            (StatusCode::OK, Json(json!({"mail": "dev@contoso.test"})))
        }))
        .route("/graph/v1.0/me/calendar/getSchedule", post(|AxState(f): AxState<Shared>, h: HeaderMap, Json(b): Json<Value>| async move {
            if !authed(&h) { return (StatusCode::UNAUTHORIZED, Json(json!({}))); }
            assert_eq!(b["schedules"][0], "dev@contoso.test");
            let f = f.lock().unwrap();
            let fmt = |d: &DateTime<Utc>| d.naive_utc().format("%Y-%m-%dT%H:%M:%S%.6f0").to_string();
            let mut items: Vec<Value> = f.busy.iter().map(|(s, e)| json!({"status": "busy", "start": {"dateTime": fmt(s), "timeZone": "UTC"}, "end": {"dateTime": fmt(e), "timeZone": "UTC"}})).collect();
            // A "free" item isn't a clash.
            items.push(json!({"status": "free", "start": {"dateTime": "2000-01-01T00:00:00.0000000"}, "end": {"dateTime": "2100-01-01T00:00:00.0000000"}}));
            (StatusCode::OK, Json(json!({"value": [{"scheduleId": "dev@contoso.test", "scheduleItems": items}]})))
        }))
        .with_state(f);
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = l.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    format!("http://{addr}")
}

fn query_of(url: &str) -> HashMap<String, String> {
    url::Url::parse(url).unwrap().query_pairs().map(|(k, v)| (k.into_owned(), v.into_owned())).collect()
}

async fn connect(s: &Srv, f: &Shared, c: &Client, token: &str, provider: &str, want_scope: &str) {
    let url = s.ok("POST", "/calendar/connect", Some(token), Some(json!({"provider": provider}))).await["url"].as_str().unwrap().to_string();
    let q = query_of(&url);
    assert_eq!(q["scope"], want_scope);
    f.lock().unwrap().challenge = Some(q["code_challenge"].clone());
    let r = c.get(format!("{}/public/calendar-signin/callback?state={}&code=good-code", s.base, q["state"])).send().await.unwrap();
    assert_eq!(r.headers()["location"], "https://hire.example.com/settings?calendar=connected");
    // The state works once.
    let r = c.get(format!("{}/public/calendar-signin/callback?state={}&code=good-code", s.base, q["state"])).send().await.unwrap();
    assert!(r.headers()["location"].to_str().unwrap().contains("calendar_error=expired"));
}

#[tokio::test]
async fn offered_times_skip_meetings_on_connected_calendars() {
    let _serial = serial().await;
    let f: Shared = Arc::new(Mutex::new(Fake::default()));
    let base = fake_server(f.clone()).await;
    let s = start_with(|c| {
        c.google_client_id = "gid".into(); c.google_client_secret = "secret".into();
        c.microsoft_client_id = "mid".into(); c.microsoft_client_secret = "secret".into();
        c.google_auth_url = format!("{base}/google/auth"); c.google_token_url = format!("{base}/google/token");
        c.google_calendar_api_url = base.clone(); c.microsoft_login_url = format!("{base}/ms"); c.graph_api_url = format!("{base}/graph");
        c.public_url = "https://hire.example.com".into();
    }).await;
    let c = Client::builder().redirect(reqwest::redirect::Policy::none()).build().unwrap();
    let (owner, _) = s.signup(&format!("Cal Co {}", uniq())).await;
    s.ok("PUT", "/flags/interviews.self_booking", Some(&owner), Some(json!({"value": true}))).await;
    let dev = add_user(&s, &owner, "interviewer").await;

    connect(&s, &f, &c, &owner, "google", "openid email https://www.googleapis.com/auth/calendar.freebusy").await;
    connect(&s, &f, &c, &dev, "microsoft", "offline_access https://graph.microsoft.com/Calendars.ReadBasic https://graph.microsoft.com/User.Read").await;
    let mine = s.ok("GET", "/calendar", Some(&owner), None).await;
    assert_eq!(mine["connected"]["account_email"], "riya@acme.test");
    assert_eq!(s.ok("GET", "/calendar", Some(&dev), None).await["connected"]["account_email"], "dev@contoso.test");
    // Access to calendars is kept encrypted.
    let stored: String = sqlx::query_scalar("SELECT refresh_token FROM user_calendars WHERE account_email='riya@acme.test'").fetch_one(&s.pool).await.unwrap();
    assert!(!stored.contains("rt-1"));

    let job = make_job(&s, &owner).await;
    let (app, _) = add_resume(&s, &owner, &job, "Kiran Das", &format!("kiran-{}@example.com", uniq()), "Rust, 4 years.").await;
    let t1 = DateTime::from_timestamp((Utc::now() + Duration::days(3)).timestamp(), 0).unwrap();
    let t2 = t1 + Duration::hours(2);
    let t3 = t1 + Duration::hours(4);
    // A meeting covers t1.
    f.lock().unwrap().busy = vec![(t1 - Duration::minutes(10), t1 + Duration::minutes(20))];
    let users = s.ok("GET", "/users", Some(&owner), None).await;
    let dev_id = users.as_array().unwrap().iter().find(|u| u["role"] == "interviewer").unwrap()["id"].as_str().unwrap().to_string();
    let b = s.ok("POST", &format!("/applications/{app}/booking"), Some(&owner), Some(json!({"slots": [t1, t2, t3], "mode": "phone", "duration_min": 30, "interviewer_ids": [dev_id]}))).await;
    assert_eq!((b["left_out"].as_i64(), b["calendar_busy"].as_i64()), (Some(1), Some(1)), "{b}");
    // Google was asked about the right window, and only for busy times.
    let asked = f.lock().unwrap().asked.last().cloned().unwrap();
    assert_eq!(asked["items"], json!([{"id": "primary"}]));

    // The scheduling screen sees busy blocks, never what the meetings are.
    let v = s.ok("POST", "/calendar/busy", Some(&owner), Some(json!({"user_ids": [dev_id], "from": t1 - Duration::hours(1), "to": t3 + Duration::hours(1)}))).await;
    assert_eq!(v["people"][0]["busy"].as_array().unwrap().len(), 1, "{v}");
    assert!(v["people"][0]["busy"][0].get("title").is_none());
    assert_eq!(s.call("POST", "/calendar/busy", Some(&dev), Some(json!({"user_ids": [], "from": t1, "to": t2}))).await.0, StatusCode::FORBIDDEN);

    // A meeting added after the times went out stops that pick.
    let token = b["link"].as_str().unwrap().split('#').nth(1).unwrap().to_string();
    let page = s.ok("POST", "/public/book", None, Some(json!({"token": token}))).await;
    let slots = page["slots"].as_array().unwrap().clone();
    assert_eq!(slots.len(), 2);
    f.lock().unwrap().busy.push((t2, t2 + Duration::minutes(30)));
    let first = slots.iter().find(|x| x["starts_at"].as_str().unwrap().parse::<DateTime<Utc>>().unwrap() == t2).unwrap()["id"].as_str().unwrap().to_string();
    let (st, _) = s.call("POST", "/public/book/pick", None, Some(json!({"token": token, "slot_id": first}))).await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    let other = slots.iter().map(|x| x["id"].as_str().unwrap().to_string()).find(|id| *id != first).unwrap();
    s.ok("POST", "/public/book/pick", None, Some(json!({"token": token, "slot_id": other}))).await;

    // Disconnecting forgets the access.
    s.ok("DELETE", "/calendar", Some(&dev), None).await;
    assert!(s.ok("GET", "/calendar", Some(&dev), None).await["connected"].is_null());
}

