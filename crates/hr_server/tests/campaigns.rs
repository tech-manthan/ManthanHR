//! Talent pool emails: drafted for HR to send themselves, never sent by the app.

mod common;
use common::*;
use reqwest::multipart::{Form, Part};
use reqwest::StatusCode;
use serde_json::{json, Value};

async fn apply(s: &Srv, slug: &str, job: &str, name: &str, email: &str) -> Value {
    let f = Form::new().text("name", name.to_string()).text("email", email.to_string()).text("consent", "true")
        .part("resume", Part::bytes(format!("{name}\n{email}\nBengaluru\nBackend engineer with Rust, PostgreSQL and Docker, 5 years of APIs.\n").into_bytes()).file_name("cv.txt"));
    let (st, v) = s.multipart(&format!("/public/careers/{slug}/jobs/{job}/apply"), None, f).await;
    assert!(st.is_success(), "{v}");
    v
}

#[tokio::test]
async fn past_applicants_get_drafted_emails_that_hr_sends() {
    let s = start().await;
    let (owner, slug) = s.signup("Pool Co").await;
    s.ok("PUT", "/flags/candidates.self_service", Some(&owner), Some(json!({"value": true}))).await;
    let viewer = add_user(&s, &owner, "interviewer").await;
    let first = make_job(&s, &owner).await;
    let tag = uniq();
    let emails: Vec<String> = (0..3).map(|i| format!("pool{i}-{tag}@example.com")).collect();
    let mut links = vec![];
    for (i, e) in emails.iter().enumerate() {
        links.push(apply(&s, &slug, &first, &format!("Person {i} Kumar"), e).await["status_link"].as_str().unwrap().to_string());
    }
    // Someone uploaded by HR, with no say in being kept on file, is never in the pool.
    add_resume(&s, &owner, &first, "Uploaded Only", &format!("upl-{tag}@example.com"), "Rust, PostgreSQL, Docker, 6 years.").await;
    // One person says not to email them about other jobs.
    let t2 = links[2].split('#').nth(1).unwrap();
    s.ok("POST", "/public/me/other-jobs", None, Some(json!({"token": t2, "ok": false}))).await;
    assert_eq!(s.ok("POST", "/public/me", None, Some(json!({"token": t2}))).await["other_jobs"], false);

    let second = make_job(&s, &owner).await;
    assert_eq!(s.call("GET", &format!("/jobs/{second}/talent-pool"), Some(&viewer), None).await.0, StatusCode::FORBIDDEN);
    let p = s.ok("GET", &format!("/jobs/{second}/talent-pool?min_score=0"), Some(&owner), None).await;
    let names: Vec<&str> = p["people"].as_array().unwrap().iter().map(|x| x["name"].as_str().unwrap()).collect();
    assert_eq!(names.len(), 2, "{p}");
    assert!(!names.contains(&"Person 2 Kumar") && !names.contains(&"Uploaded Only"));

    let ids: Vec<Value> = p["people"].as_array().unwrap().iter().map(|x| x["candidate_id"].clone()).collect();
    // Asking for the opted-out person too: they're left out on the server, not trusted from the request.
    let all_ids: Vec<String> = sqlx::query_scalar("SELECT id::text FROM candidates WHERE email = ANY($1)").bind(&emails).fetch_all(&s.pool).await.unwrap();
    let c = s.ok("POST", &format!("/jobs/{second}/campaigns"), Some(&owner), Some(json!({"candidate_ids": all_ids, "subject": "New {{job_title}} role", "body": "Hi {{first_name}}, apply here: {{job_link}}"}))).await;
    assert_eq!(c["left_out"], 1);
    let drafts = c["drafts"].as_array().unwrap();
    assert_eq!(drafts.len(), 2);
    assert!(drafts[0]["body"].as_str().unwrap().contains(&format!("/careers/{slug}/jobs/{second}")), "{c}");
    assert!(drafts[0]["mailto"].as_str().unwrap().starts_with("mailto:pool"));
    assert!(ids.contains(&drafts[0]["candidate_id"]));

    // Marked sent by HR, who sent it from their own mailbox.
    let cid = c["id"].as_str().unwrap();
    let who = drafts[0]["candidate_id"].as_str().unwrap();
    s.ok("PUT", &format!("/campaigns/{cid}/people/{who}"), Some(&owner), Some(json!({"status": "sent"}))).await;
    let shown = s.ok("GET", &format!("/campaigns/{cid}"), Some(&owner), None).await;
    assert!(shown["drafts"].as_array().unwrap().iter().any(|d| d["status"] == "sent"));
    // Emailed people rest for a while before another job's email.
    let third = make_job(&s, &owner).await;
    let p = s.ok("GET", &format!("/jobs/{third}/talent-pool?min_score=0"), Some(&owner), None).await;
    assert_eq!(p["people"].as_array().unwrap().len(), 1);
    assert_eq!(s.ok("GET", &format!("/jobs/{second}/campaigns"), Some(&owner), None).await[0]["sent"], 1);

    // Another company sees none of it.
    let (other, _) = s.signup("Other Pool").await;
    assert_eq!(s.call("GET", &format!("/campaigns/{cid}"), Some(&other), None).await.0, StatusCode::NOT_FOUND);
    assert_eq!(s.call("PUT", &format!("/campaigns/{cid}/people/{who}"), Some(&other), Some(json!({"status": "skipped"}))).await.0, StatusCode::NOT_FOUND);
}
