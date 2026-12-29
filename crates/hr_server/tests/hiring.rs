//! Hiring reports, approvals, offer letters (with a stand-in e-signature
//! service) and referrals.

mod common;
use axum::extract::State as AxState;
use axum::routing::post;
use axum::{Json, Router};
use common::*;
use hmac::{Hmac, Mac};
use reqwest::multipart::{Form, Part};
use reqwest::StatusCode;
use serde_json::{json, Value};
use sha2::Sha256;
use std::sync::{Arc, Mutex};

async fn on(s: &Srv, owner: &str, flag: &str, v: Value) {
    s.ok("PUT", &format!("/flags/{flag}"), Some(owner), Some(json!({ "value": v }))).await;
}

async fn user_id(s: &Srv, tok: &str) -> String {
    s.ok("GET", "/bootstrap", Some(tok), None).await["user"]["id"].as_str().unwrap().to_string()
}

#[tokio::test]
async fn reports_add_up() {
    let _serial = serial().await;
    let s = start().await;
    let (owner, _) = s.signup("Reports").await;
    let job = make_job(&s, &owner).await;
    let (a1, _) = add_resume(&s, &owner, &job, "Asha Rao", &format!("asha-{}@example.com", uniq()), "Rust, PostgreSQL, Docker, 5 years.").await;
    let (a2, _) = add_resume(&s, &owner, &job, "Ben Das", &format!("ben-{}@example.com", uniq()), "Java, 2 years.").await;
    add_resume(&s, &owner, &job, "Cy Iyer", &format!("cy-{}@example.com", uniq()), "Rust, 4 years.").await;
    for st in ["Shortlisted", "Interview", "Offer", "Hired"] {
        s.ok("PUT", &format!("/applications/{a1}/stage"), Some(&owner), Some(json!({"stage": st}))).await;
    }
    s.ok("PUT", &format!("/applications/{a2}/stage"), Some(&owner), Some(json!({"stage": "Rejected"}))).await;
    s.ok("POST", "/hiring-costs", Some(&owner), Some(json!({"source": "upload", "amount": 900000, "spent_on": "2026-12-20", "job_id": job}))).await;
    let (st, _) = s.call("POST", "/hiring-costs", Some(&owner), Some(json!({"source": "x", "amount": -5, "spent_on": "2026-12-20"}))).await;
    assert_eq!(st, StatusCode::BAD_REQUEST);

    let r = s.ok("GET", &format!("/analytics?days=30&job_id={job}"), Some(&owner), None).await;
    assert_eq!(r["applicants"], 3, "{r}");
    assert_eq!(r["hires"], 1);
    let funnel = r["funnel"].as_array().unwrap();
    assert_eq!(funnel[0]["reached"], 3);
    assert_eq!(funnel.iter().find(|f| f["stage"] == "Hired").unwrap()["reached"], 1);
    assert_eq!(funnel.iter().find(|f| f["stage"] == "Shortlisted").unwrap()["reached"], 1);
    assert_eq!(r["turned_down_at"][0]["stage"], "New");
    let up = r["by_source"].as_array().unwrap().iter().find(|x| x["source"] == "upload").unwrap();
    assert_eq!(up["applicants"], 3);
    assert_eq!(up["hired"], 1);
    assert_eq!(up["cost_per_hire"], 900000);
    assert_eq!(r["costs"]["per_hire"], 900000);
    assert!(r["time_to_hire_days"]["median"].as_f64().unwrap() >= 0.0);

    let viewer = add_user(&s, &owner, "viewer").await;
    let (st, _) = s.call("GET", "/analytics", Some(&viewer), None).await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    let (other, _) = s.signup("Other Reports").await;
    let (st, _) = s.call("GET", &format!("/analytics?job_id={job}"), Some(&other), None).await;
    assert_eq!(st, StatusCode::NOT_FOUND);
    let o = s.ok("GET", "/analytics", Some(&other), None).await;
    assert_eq!(o["applicants"], 0, "another company's numbers are its own");
}

#[derive(Default)]
struct Esign { docs: Vec<Value> }

#[tokio::test]
async fn approvals_and_offers() {
    let _serial = serial().await;
    let fake: Arc<Mutex<Esign>> = Default::default();
    let app = Router::new().route("/sign", post(|AxState(f): AxState<Arc<Mutex<Esign>>>, Json(b): Json<Value>| async move {
        f.lock().unwrap().docs.push(b);
        Json(json!({"id": "DOC-77", "sign_url": "https://sign.example/DOC-77"}))
    })).with_state(fake.clone());
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let fake_url = format!("http://{}", l.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });

    let s = start().await;
    let (owner, _) = s.signup("Offers").await;
    let rec = add_user(&s, &owner, "recruiter").await;
    let mgr = add_user(&s, &owner, "interviewer").await;
    let (rec_id, mgr_id, owner_id) = (user_id(&s, &rec).await, user_id(&s, &mgr).await, user_id(&s, &owner).await);

    // Job approvals: a new job starts as a draft and opens only once approved.
    on(&s, &owner, "approvals.jobs", json!(true)).await;
    let j = s.ok("POST", "/jobs", Some(&rec), Some(json!({"title": "Data Engineer", "description": JD, "status": "open"}))).await;
    let job = j["id"].as_str().unwrap().to_string();
    assert_eq!(j["status"], "draft");
    let (st, _) = s.call("PATCH", &format!("/jobs/{job}"), Some(&rec), Some(json!({"status": "open"}))).await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    let (st, _) = s.call("POST", "/approvals", Some(&rec), Some(json!({"kind": "job", "subject_id": job, "approver_ids": [rec_id]}))).await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "no approving your own request");
    let (st, _) = s.call("POST", "/approvals", Some(&rec), Some(json!({"kind": "job", "subject_id": job, "approver_ids": [uuid::Uuid::new_v4()]}))).await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "approvers are on the team");
    let a = s.ok("POST", "/approvals", Some(&rec), Some(json!({"kind": "job", "subject_id": job, "approver_ids": [mgr_id, owner_id], "note": "Budgeted in Q1"}))).await;
    let aid = a["id"].as_str().unwrap();
    // The owner is second, so can't decide yet.
    let (st, _) = s.call("POST", &format!("/approvals/{aid}/decide"), Some(&owner), Some(json!({"approve": true}))).await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    let w = s.ok("GET", "/approvals", Some(&mgr), None).await;
    assert_eq!(w["waiting_on_me"][0]["title"], "Data Engineer");
    s.ok("POST", &format!("/approvals/{aid}/decide"), Some(&mgr), Some(json!({"approve": true, "comment": "ok"}))).await;
    let (st, _) = s.call("PATCH", &format!("/jobs/{job}"), Some(&rec), Some(json!({"status": "open"}))).await;
    assert_eq!(st, StatusCode::FORBIDDEN, "still waiting on the owner");
    let d = s.ok("POST", &format!("/approvals/{aid}/decide"), Some(&owner), Some(json!({"approve": true}))).await;
    assert_eq!(d["status"], "approved");
    s.ok("PATCH", &format!("/jobs/{job}"), Some(&rec), Some(json!({"status": "open", "on_careers_page": true}))).await;

    // Offers.
    let (app_id, _) = add_resume(&s, &owner, &job, "Asha Rao", &format!("asha-{}@example.com", uniq()), "Rust, PostgreSQL, 5 years.").await;
    let (st, _) = s.call("POST", &format!("/applications/{app_id}/offers"), Some(&rec), Some(json!({"letter": "Hi"}))).await;
    assert_eq!(st, StatusCode::FORBIDDEN, "offers are off until turned on");
    on(&s, &owner, "offers.letters", json!(true)).await;
    let t = s.ok("POST", "/offer-templates", Some(&owner), Some(json!({"name": "Standard", "body": "Dear {{candidate_name}},\nWe offer you {{job_title}} at {{company}} with a CTC of Rs {{ctc}} a year, starting {{joining_date}}."}))).await;
    let o = s.ok("POST", &format!("/applications/{app_id}/offers"), Some(&rec), Some(json!({"template_id": t["id"], "fields": {"ctc": "18,00,000"}}))).await;
    let oid = o["id"].as_str().unwrap().to_string();
    assert!(o["letter"].as_str().unwrap().starts_with("Dear Asha Rao,"));
    assert_eq!(o["blanks"], json!(["joining_date"]));
    let (st, _) = s.call("POST", &format!("/offers/{oid}/send"), Some(&rec), None).await;
    assert_eq!(st, StatusCode::CONFLICT, "needs approval first");
    s.ok("PATCH", &format!("/offers/{oid}"), Some(&rec), Some(json!({"fields": {"joining_date": "1 February 2027"}}))).await;
    let a = s.ok("POST", "/approvals", Some(&rec), Some(json!({"kind": "offer", "subject_id": oid, "approver_ids": [mgr_id]}))).await;
    let (st, _) = s.call("PATCH", &format!("/offers/{oid}"), Some(&rec), Some(json!({"fields": {"ctc": "99,00,000"}}))).await;
    assert_eq!(st, StatusCode::CONFLICT, "no changes while it waits for approval");
    s.ok("POST", &format!("/approvals/{}/decide", a["id"].as_str().unwrap()), Some(&mgr), Some(json!({"approve": true}))).await;
    let sent = s.ok("POST", &format!("/offers/{oid}/send"), Some(&rec), None).await;
    assert_eq!(sent["via"], "link");
    let token = sent["link"].as_str().unwrap().split('#').nth(1).unwrap().to_string();

    // The candidate reads it and accepts by typing their name.
    let v = s.ok("POST", "/public/offer", None, Some(json!({"token": token}))).await;
    assert!(v["letter"].as_str().unwrap().contains("1 February 2027"));
    let (st, _) = s.call("POST", "/public/offer", None, Some(json!({"token": "hro_wrong"}))).await;
    assert_eq!(st, StatusCode::NOT_FOUND);
    let (st, _) = s.call("POST", "/public/offer/respond", None, Some(json!({"token": token, "accept": true}))).await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "a name is needed to accept");
    s.ok("POST", "/public/offer/respond", None, Some(json!({"token": token, "accept": true, "full_name": "Asha Rao"}))).await;
    let (st, _) = s.call("POST", "/public/offer/respond", None, Some(json!({"token": token, "accept": false}))).await;
    assert_eq!(st, StatusCode::CONFLICT, "answered once");
    let list = s.ok("GET", &format!("/applications/{app_id}/offers"), Some(&rec), None).await;
    assert_eq!(list["offers"][0]["status"], "accepted");

    // With an e-signature service connected, the letter goes there.
    let c = s.ok("PUT", "/esign", Some(&owner), Some(json!({"provider": "leegality", "endpoint": format!("{fake_url}/sign"), "api_key": "k"}))).await;
    let secret = c["callback_secret"].as_str().unwrap().to_string();
    on(&s, &owner, "approvals.offers", json!(false)).await;
    let o2 = s.ok("POST", &format!("/applications/{app_id}/offers"), Some(&rec), Some(json!({"letter": "Revised offer for {{candidate_name}}."}))).await;
    let oid2 = o2["id"].as_str().unwrap().to_string();
    let sent = s.ok("POST", &format!("/offers/{oid2}/send"), Some(&rec), None).await;
    assert_eq!(sent["via"], "esign");
    assert_eq!(fake.lock().unwrap().docs[0]["signer"]["name"], "Asha Rao");
    let body = json!({"reference": oid2, "id": "DOC-77", "status": "signed"}).to_string();
    let post = |sig: String, body: String| s.http.post(format!("{}/public/esign/callback", s.base)).header("x-signature", sig).header("content-type", "application/json").body(body).send();
    assert_eq!(post("sha256=00".into(), body.clone()).await.unwrap().status(), 401);
    let mut mac = Hmac::<Sha256>::new_from_slice(secret.as_bytes()).unwrap();
    mac.update(body.as_bytes());
    let sig = format!("sha256={}", hex::encode(mac.finalize().into_bytes()));
    assert_eq!(post(sig, body).await.unwrap().status(), 200);
    let list = s.ok("GET", &format!("/applications/{app_id}/offers"), Some(&rec), None).await;
    assert_eq!(list["offers"].as_array().unwrap().iter().find(|o| o["id"] == oid2.as_str()).unwrap()["status"], "signed");

    // Others can't see or touch this company's offers.
    let (other, _) = s.signup("Other Offers").await;
    on(&s, &other, "offers.letters", json!(true)).await;
    let (st, _) = s.call("POST", &format!("/offers/{oid2}/withdraw"), Some(&other), None).await;
    assert_eq!(st, StatusCode::CONFLICT);
    let (st, v) = s.call("GET", &format!("/applications/{app_id}/offers"), Some(&other), None).await;
    assert!(st.is_success() && v["offers"].as_array().unwrap().is_empty() || st == StatusCode::NOT_FOUND, "{v}");
}

#[tokio::test]
async fn referrals_credit_new_people_and_track_the_bonus() {
    let _serial = serial().await;
    let s = start().await;
    let (owner, slug) = s.signup("Referrals").await;
    let job = make_job(&s, &owner).await;
    let emp = add_user(&s, &owner, "viewer").await;
    let (st, _) = s.call("GET", "/referrals/me", Some(&emp), None).await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    on(&s, &owner, "referrals.program", json!(true)).await;
    on(&s, &owner, "referrals.bonus_amount", json!(2500000)).await;
    on(&s, &owner, "referrals.bonus_after_days", json!(0)).await;
    let me = s.ok("GET", "/referrals/me", Some(&emp), None).await;
    let code = me["code"].as_str().unwrap().to_string();
    assert!(me["careers_link"].as_str().unwrap().ends_with(&format!("?ref={code}")));

    // A new person applies through the link.
    let email = format!("neha-{}@example.com", uniq());
    let form = Form::new().text("name", "Neha Kapoor").text("email", email.clone()).text("consent", "true").text("ref", code.clone())
        .part("resume", Part::bytes(b"Neha Kapoor\nRust engineer, 4 years.".to_vec()).file_name("cv.txt"));
    let (st, v) = s.multipart(&format!("/public/careers/{slug}/jobs/{job}/apply"), None, form).await;
    assert!(st.is_success(), "{v}");
    // A person already known doesn't count.
    let (_, known) = add_resume(&s, &owner, &job, "Old Friend", &format!("old-{}@example.com", uniq()), "Rust, 3 years.").await;
    let known_email: (String,) = sqlx::query_as("SELECT email FROM candidates WHERE id=$1::uuid").bind(&known).fetch_one(&s.pool).await.unwrap();
    let form = Form::new().text("job_id", job.clone()).text("name", "Old Friend").text("email", known_email.0).text("candidate_agreed", "true")
        .part("resume", Part::bytes(b"Old Friend\nRust.".to_vec()).file_name("cv.txt"));
    let (_, v) = s.multipart("/referrals/refer", Some(&emp), form).await;
    assert_eq!(v["status"], "already_known");
    // Uploading a friend needs their agreement.
    let form = Form::new().text("job_id", job.clone()).text("name", "Ravi").text("email", format!("ravi-{}@example.com", uniq()))
        .part("resume", Part::bytes(b"Ravi\nGo.".to_vec()).file_name("cv.txt"));
    let (st, _) = s.multipart("/referrals/refer", Some(&emp), form).await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    let form = Form::new().text("job_id", job.clone()).text("name", "Ravi Menon").text("email", format!("ravi-{}@example.com", uniq())).text("candidate_agreed", "true")
        .part("resume", Part::bytes(b"Ravi Menon\nGo and Kafka, 6 years.".to_vec()).file_name("cv.txt"));
    let (_, v) = s.multipart("/referrals/refer", Some(&emp), form).await;
    assert_eq!(v["status"], "referred");

    let me = s.ok("GET", "/referrals/me", Some(&emp), None).await;
    assert_eq!(me["referrals"].as_array().unwrap().len(), 2, "{me}");

    // Hire Neha: the bonus starts waiting, then becomes due.
    let apps = s.ok("GET", &format!("/jobs/{job}/applications"), Some(&owner), None).await;
    let neha = apps.as_array().unwrap().iter().find(|a| a["email"] == email.as_str()).unwrap()["application_id"].as_str().unwrap().to_string();
    s.ok("PUT", &format!("/applications/{neha}/stage"), Some(&owner), Some(json!({"stage": "Hired"}))).await;
    hr_server::routes::referrals::schedule(&s.st).await.unwrap();
    let all = s.ok("GET", "/referrals", Some(&owner), None).await;
    let r = all["referrals"].as_array().unwrap().iter().find(|r| r["candidate"] == "Neha Kapoor").unwrap().clone();
    assert_eq!(r["bonus_status"], "due", "{r}");
    assert_eq!(r["bonus_amount"], 2500000);
    let (st, _) = s.call("POST", &format!("/referrals/{}/paid", r["id"].as_str().unwrap()), Some(&emp), None).await;
    assert_eq!(st, StatusCode::FORBIDDEN, "only an admin marks a bonus paid");
    s.ok("POST", &format!("/referrals/{}/paid", r["id"].as_str().unwrap()), Some(&owner), None).await;
    let (st, _) = s.call("POST", &format!("/referrals/{}/paid", r["id"].as_str().unwrap()), Some(&owner), None).await;
    assert_eq!(st, StatusCode::CONFLICT, "paid once");

    // A bad referral code is ignored.
    let form = Form::new().text("name", "Zed").text("email", format!("zed-{}@example.com", uniq())).text("consent", "true").text("ref", "nope' OR 1=1")
        .part("resume", Part::bytes(b"Zed Khan\nRust and Docker engineer, 3 years of APIs.".to_vec()).file_name("cv.txt"));
    let (st, v) = s.multipart(&format!("/public/careers/{slug}/jobs/{job}/apply"), None, form).await;
    assert!(st.is_success(), "{v}");
    let all = s.ok("GET", "/referrals", Some(&owner), None).await;
    assert_eq!(all["referrals"].as_array().unwrap().len(), 2);
}
