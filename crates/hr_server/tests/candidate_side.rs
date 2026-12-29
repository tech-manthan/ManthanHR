//! The candidate's own page, data requests, picking an interview time,
//! tests, references and background checks (with a stand-in partner).

mod common;
use axum::routing::post;
use axum::{Json, Router};
use common::*;
use hmac::{Hmac, Mac};
use reqwest::multipart::{Form, Part};
use reqwest::StatusCode;
use serde_json::{json, Value};
use sha2::Sha256;

async fn on(s: &Srv, owner: &str, flag: &str) {
    s.ok("PUT", &format!("/flags/{flag}"), Some(owner), Some(json!({ "value": true }))).await;
}
fn token_of(link: &Value) -> String { link.as_str().unwrap().split('#').nth(1).unwrap().to_string() }

#[tokio::test]
async fn candidates_follow_their_applications_and_ask_about_their_data() {
    let _serial = serial().await;
    let s = start().await;
    let (owner, slug) = s.signup("Self Service").await;
    let job = make_job(&s, &owner).await;
    on(&s, &owner, "candidates.self_service").await;
    let email = format!("priya-{}@example.com", uniq());
    let form = Form::new().text("name", "Priya Nair").text("email", email.clone()).text("phone", "+91 99887 76655").text("consent", "true")
        .part("resume", Part::bytes(b"Priya Nair\nJava engineer, 3 years.".to_vec()).file_name("cv.txt"));
    let (st, v) = s.multipart(&format!("/public/careers/{slug}/jobs/{job}/apply"), None, form).await;
    assert!(st.is_success(), "{v}");
    let token = token_of(&v["status_link"]);

    let me = s.ok("POST", "/public/me", None, Some(json!({"token": token}))).await;
    assert_eq!(me["name"], "Priya Nair");
    assert_eq!(me["applications"][0]["status"], "Received");
    assert!(me["applications"][0].get("score").is_none(), "no scores for the candidate");
    let (st, _) = s.call("POST", "/public/me", None, Some(json!({"token": "hrc_nope"}))).await;
    assert_eq!(st, StatusCode::NOT_FOUND);

    // A newer resume updates their own profile and score.
    let apps = s.ok("GET", &format!("/jobs/{job}/applications"), Some(&owner), None).await;
    let before = apps[0]["score"].as_f64().unwrap();
    let form = Form::new().text("token", token.clone())
        .part("resume", Part::bytes(format!("Priya Nair\n{email}\nRust, PostgreSQL and Docker engineer, 6 years building APIs in Bengaluru.").into_bytes()).file_name("new.txt"));
    let (st, v) = s.multipart("/public/me/resume", None, form).await;
    assert!(st.is_success(), "{v}");
    let apps = s.ok("GET", &format!("/jobs/{job}/applications"), Some(&owner), None).await;
    assert_eq!(apps.as_array().unwrap().len(), 1, "still one person");
    assert!(apps[0]["score"].as_f64().unwrap() > before, "{apps}");

    // Data requests reach HR, and the answer shows on the person's page.
    let (st, _) = s.call("POST", "/public/me/request", None, Some(json!({"token": token, "kind": "sell"}))).await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    s.ok("POST", "/public/me/request", None, Some(json!({"token": token, "kind": "export"}))).await;
    let reqs = s.ok("GET", "/data-requests", Some(&owner), None).await;
    let r = &reqs["requests"][0];
    assert_eq!(r["kind"], "export");
    let cand = r["candidate_id"].as_str().unwrap().to_string();
    let data = s.ok("GET", &format!("/candidates/{cand}/export-data"), Some(&owner), None).await;
    assert_eq!(data["profile"]["name"], "Priya Nair");
    assert!(data["profile"].get("notes").is_none(), "HR's private notes aren't in the export");
    s.ok("POST", &format!("/data-requests/{}", r["id"].as_str().unwrap()), Some(&owner), Some(json!({"status": "done", "reply": "Sent to your email."}))).await;
    let me = s.ok("POST", "/public/me", None, Some(json!({"token": token}))).await;
    assert_eq!(me["requests"][0]["status"], "done");

    // Another company can't see the requests; turning the feature off closes the page.
    let (other, _) = s.signup("Other SS").await;
    let o = s.ok("GET", "/data-requests", Some(&other), None).await;
    assert!(o["requests"].as_array().unwrap().is_empty());
    let (st, _) = s.call("GET", &format!("/candidates/{cand}/export-data"), Some(&other), None).await;
    assert_eq!(st, StatusCode::NOT_FOUND);
    s.ok("PUT", "/flags/candidates.self_service", Some(&owner), Some(json!({"value": false}))).await;
    let (st, _) = s.call("POST", "/public/me", None, Some(json!({"token": token}))).await;
    assert_eq!(st, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn candidates_pick_an_interview_time() {
    let _serial = serial().await;
    let s = start().await;
    let (owner, _) = s.signup("Booking").await;
    let job = make_job(&s, &owner).await;
    let (app, _) = add_resume(&s, &owner, &job, "Arjun Sen", &format!("arjun-{}@example.com", uniq()), "Rust, 5 years.").await;
    on(&s, &owner, "interviews.self_booking").await;
    let t1 = chrono::Utc::now() + chrono::Duration::days(2);
    let t2 = t1 + chrono::Duration::hours(3);
    // Book something at t1 first, so that time is left out.
    let (_, other_cand) = add_resume(&s, &owner, &job, "Busy Slot", &format!("busy-{}@example.com", uniq()), "Go, 2 years.").await;
    let apps = s.ok("GET", &format!("/jobs/{job}/applications"), Some(&owner), None).await;
    let busy_app = apps.as_array().unwrap().iter().find(|a| a["candidate_id"] == other_cand.as_str()).unwrap()["application_id"].as_str().unwrap().to_string();
    s.ok("POST", "/interviews", Some(&owner), Some(json!({"application_id": busy_app, "starts_at": t1, "duration_min": 30, "mode": "phone"}))).await;

    let (st, _) = s.call("POST", &format!("/applications/{app}/booking"), Some(&owner), Some(json!({"slots": [chrono::Utc::now() - chrono::Duration::hours(1)], "mode": "phone"}))).await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "no times in the past");
    let b = s.ok("POST", &format!("/applications/{app}/booking"), Some(&owner), Some(json!({"slots": [t1, t2], "mode": "phone", "duration_min": 30}))).await;
    assert_eq!(b["left_out"], 1, "the busy time is left out: {b}");
    let token = token_of(&b["link"]);
    let page = s.ok("POST", "/public/book", None, Some(json!({"token": token}))).await;
    assert_eq!(page["slots"].as_array().unwrap().len(), 1);
    let slot = page["slots"][0]["id"].as_str().unwrap().to_string();
    let (st, _) = s.call("POST", "/public/book/pick", None, Some(json!({"token": token, "slot_id": uuid::Uuid::new_v4()}))).await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    let picked = s.ok("POST", "/public/book/pick", None, Some(json!({"token": token, "slot_id": slot}))).await;
    assert!(picked["join_link"].as_str().unwrap_or("").contains("/interview/"), "{picked}");
    let (st, _) = s.call("POST", "/public/book/pick", None, Some(json!({"token": token, "slot_id": slot}))).await;
    assert_eq!(st, StatusCode::NOT_FOUND, "a booking link works once");
    let ivs = s.ok("GET", &format!("/interviews?application_id={app}"), Some(&owner), None).await;
    assert_eq!(ivs.as_array().map(|a| a.len()).unwrap_or(0), 1, "{ivs}");
}

#[tokio::test]
async fn tests_are_marked_and_reviewed() {
    let _serial = serial().await;
    let s = start().await;
    let (owner, _) = s.signup("Tests").await;
    let job = make_job(&s, &owner).await;
    let (app, _) = add_resume(&s, &owner, &job, "Lata Bose", &format!("lata-{}@example.com", uniq()), "Rust, 5 years.").await;
    on(&s, &owner, "assessments.tests").await;
    let questions = json!([
        {"id": "q1", "kind": "choice", "text": "Which keeps memory safe without a garbage collector?", "options": ["Go", "Rust", "Java"], "answer": [1], "points": 2},
        {"id": "q2", "kind": "multi", "text": "Which are SQL databases?", "options": ["PostgreSQL", "Redis", "MySQL"], "answer": [0, 2], "points": 2},
        {"id": "q3", "kind": "short", "text": "Explain an index in one line.", "points": 4}
    ]);
    let t = s.ok("POST", "/assessments", Some(&owner), Some(json!({"name": "Backend basics", "time_limit_min": 20, "pass_percent": 50, "questions": questions}))).await;
    let sent = s.ok("POST", &format!("/applications/{app}/assessments"), Some(&owner), Some(json!({"assessment_id": t["id"]}))).await;
    let token = token_of(&sent["link"]);
    let v = s.ok("POST", "/public/test", None, Some(json!({"token": token}))).await;
    assert_eq!(v["questions"].as_array().unwrap().len(), 0, "questions show only after Start");
    let (st, _) = s.call("POST", "/public/test/submit", None, Some(json!({"token": token, "answers": {}}))).await;
    assert_eq!(st, StatusCode::CONFLICT);
    let started = s.ok("POST", "/public/test/start", None, Some(json!({"token": token}))).await;
    let blob = started.to_string();
    assert!(!blob.contains("\"answer\""), "the right answers never reach the person: {blob}");
    s.ok("POST", "/public/test/submit", None, Some(json!({"token": token, "answers": {"q1": 1, "q2": [2, 0], "q3": "A sorted lookup that speeds up reads."}}))).await;
    let (st, _) = s.call("POST", "/public/test/submit", None, Some(json!({"token": token, "answers": {"q1": 0}}))).await;
    assert_eq!(st, StatusCode::CONFLICT, "handed in once");
    let r = s.ok("GET", &format!("/applications/{app}/assessments"), Some(&owner), None).await;
    assert_eq!(r["results"][0]["score"], 4.0);
    assert_eq!(r["results"][0]["max_score"], 8.0);
    assert_eq!(r["results"][0]["passed"], true);
    let rid = r["results"][0]["id"].as_str().unwrap();
    let (st, _) = s.call("POST", &format!("/assessment-results/{rid}/review"), Some(&owner), Some(json!({"points": {"q3": 9}}))).await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "no more than the question's points");
    let (st, _) = s.call("POST", &format!("/assessment-results/{rid}/review"), Some(&owner), Some(json!({"points": {"q1": 0}}))).await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "choices are marked by the app");
    let v = s.ok("POST", &format!("/assessment-results/{rid}/review"), Some(&owner), Some(json!({"points": {"q3": 3}}))).await;
    assert_eq!(v["score"], 7.0);
    let (other, _) = s.signup("Other Tests").await;
    let (st, _) = s.call("POST", &format!("/assessment-results/{rid}/review"), Some(&other), Some(json!({"points": {"q3": 4}}))).await;
    assert_eq!(st, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn references_and_background_checks() {
    let _serial = serial().await;
    let app_srv = Router::new().route("/bgv", post(|Json(b): Json<Value>| async move {
        assert!(b["consent"].as_str().unwrap().len() > 4);
        Json(json!({"id": "AB-1"}))
    }));
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let fake = format!("http://{}", l.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(l, app_srv).await.unwrap() });

    let s = start().await;
    let (owner, _) = s.signup("Checks").await;
    let job = make_job(&s, &owner).await;
    let (app, _) = add_resume(&s, &owner, &job, "Dev Malhotra", &format!("dev-{}@example.com", uniq()), "Rust, 5 years.").await;
    on(&s, &owner, "checks.references").await;
    let (st, _) = s.call("POST", &format!("/applications/{app}/references"), Some(&owner), Some(json!({"referee_name": "Mona", "candidate_agreed": false}))).await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "the candidate's agreement comes first");
    let r = s.ok("POST", &format!("/applications/{app}/references"), Some(&owner), Some(json!({"referee_name": "Mona Shah", "referee_email": "mona@example.com", "relationship": "Former manager", "candidate_agreed": true}))).await;
    let token = token_of(&r["link"]);
    let form = s.ok("POST", "/public/reference", None, Some(json!({"token": token}))).await;
    assert_eq!(form["candidate"], "Dev Malhotra");
    assert_eq!(form["questions"].as_array().unwrap().len(), 5);
    let (st, _) = s.call("POST", "/public/reference/answer", None, Some(json!({"token": token, "answers": {"0": "Two years"}}))).await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "the referee agrees to share first");
    s.ok("POST", "/public/reference/answer", None, Some(json!({"token": token, "agree": true, "answers": {"0": "Two years as my report", "2": "Careful with data"}}))).await;
    let c = s.ok("GET", &format!("/applications/{app}/checks"), Some(&owner), None).await;
    assert_eq!(c["references"][0]["status"], "answered");
    assert_eq!(c["references"][0]["answers"]["2"]["answer"], "Careful with data");

    on(&s, &owner, "checks.background").await;
    let (st, _) = s.call("POST", &format!("/applications/{app}/background-check"), Some(&owner), Some(json!({"checks": ["employment"], "consent_note": "Signed consent form on 2 Jan"}))).await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "needs a partner first");
    let p = s.ok("PUT", "/background-checks/partner", Some(&owner), Some(json!({"provider": "authbridge", "endpoint": format!("{fake}/bgv"), "api_key": "k"}))).await;
    let secret = p["callback_secret"].as_str().unwrap().to_string();
    let (st, _) = s.call("POST", &format!("/applications/{app}/background-check"), Some(&owner), Some(json!({"checks": ["employment"], "consent_note": ""}))).await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "consent is recorded first");
    let b = s.ok("POST", &format!("/applications/{app}/background-check"), Some(&owner), Some(json!({"checks": ["employment", "education", "astrology"], "consent_note": "Signed consent form on 2 Jan"}))).await;
    let id = b["id"].as_str().unwrap().to_string();
    let body = json!({"reference": id, "status": "clear", "summary": "Employment and education confirmed.", "report_url": "https://partner.example/r/1"}).to_string();
    let post = |sig: String, body: String| s.http.post(format!("{}/public/checks/callback", s.base)).header("x-signature", sig).header("content-type", "application/json").body(body).send();
    assert_eq!(post("sha256=00".into(), body.clone()).await.unwrap().status(), 401);
    let mut mac = Hmac::<Sha256>::new_from_slice(secret.as_bytes()).unwrap();
    mac.update(body.as_bytes());
    assert_eq!(post(format!("sha256={}", hex::encode(mac.finalize().into_bytes())), body).await.unwrap().status(), 200);
    let c = s.ok("GET", &format!("/applications/{app}/checks"), Some(&owner), None).await;
    assert_eq!(c["background"][0]["status"], "clear");
    assert_eq!(c["background"][0]["checks"], json!(["education", "employment"]));
    let rec = add_user(&s, &owner, "recruiter").await;
    let (st, _) = s.call("POST", &format!("/applications/{app}/background-check"), Some(&rec), Some(json!({"checks": ["identity"], "consent_note": "Signed form"}))).await;
    assert_eq!(st, StatusCode::FORBIDDEN, "only admins start background checks");
}
