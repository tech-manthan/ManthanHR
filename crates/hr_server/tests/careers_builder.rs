//! The careers page built from blocks, and questions on the apply form.

mod common;
use common::*;
use reqwest::multipart::{Form, Part};
use reqwest::StatusCode;
use serde_json::json;

fn apply(email: &str, answers: &[(&str, &str)]) -> Form {
    let mut f = Form::new().text("name", "Meera Iyer").text("email", email.to_string()).text("consent", "true")
        .part("resume", Part::bytes(format!("Meera Iyer\n{email}\nChennai\nRust and PostgreSQL engineer, 6 years building APIs with Docker.\n").into_bytes()).file_name("meera.txt"));
    for (k, v) in answers { f = f.text(format!("q_{k}"), v.to_string()); }
    f
}

#[tokio::test]
async fn companies_build_their_page_and_ask_their_own_questions() {
    let s = start().await;
    let (owner, slug) = s.signup("Builder Co").await;
    let recruiter = add_user(&s, &owner, "recruiter").await;
    let job = make_job(&s, &owner).await;
    let page = json!({
        "blocks": [
            {"type": "heading", "text": "Build with us"},
            {"type": "text", "text": "<script>alert(1)</script> We ship every week."},
            {"type": "stats", "items": [{"value": "120", "label": "people"}]},
            {"type": "video", "url": "https://www.youtube.com/watch?v=abc", "title": "A day here"},
            {"type": "jobs", "title": "Open roles"}
        ],
        "questions": [
            {"id": "notice", "label": "Notice period", "kind": "choice", "options": ["Now", "30 days", "60 days"], "required": true},
            {"id": "relocate", "label": "Can you move to Pune?", "kind": "yesno"}
        ]
    });
    assert_eq!(s.call("PUT", "/careers-page", Some(&recruiter), Some(page.clone())).await.0, StatusCode::FORBIDDEN);
    let (st, v) = s.call("PUT", "/careers-page", Some(&owner), Some(json!({"blocks": [{"type": "video", "url": "https://evil.test/x"}], "questions": []}))).await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{v}");
    s.ok("PUT", "/careers-page", Some(&owner), Some(page)).await;

    let public = s.ok("GET", &format!("/public/careers/{slug}"), None, None).await;
    assert_eq!(public["blocks"].as_array().unwrap().len(), 5);
    // Text is kept as text; the web app never draws it as markup.
    assert_eq!(public["blocks"][1]["text"], "<script>alert(1)</script> We ship every week.");
    let jp = s.ok("GET", &format!("/public/careers/{slug}/jobs/{job}"), None, None).await;
    assert_eq!(jp["questions"].as_array().unwrap().len(), 2);

    let path = format!("/public/careers/{slug}/jobs/{job}/apply");
    let email = format!("meera-{}@example.com", uniq());
    let (st, v) = s.multipart(&path, None, apply(&email, &[])).await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "a required answer is missing: {v}");
    let (st, _) = s.multipart(&path, None, apply(&email, &[("notice", "Tomorrow")])).await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "only the offered choices");
    let (st, v) = s.multipart(&path, None, apply(&email, &[("notice", "30 days"), ("relocate", "yes")])).await;
    assert!(st.is_success(), "{v}");
    let apps = s.ok("GET", &format!("/jobs/{job}/applications"), Some(&owner), None).await;
    let cid = apps.as_array().unwrap().iter().find(|a| a["email"] == email.as_str()).unwrap()["candidate_id"].as_str().unwrap().to_string();
    let c = s.ok("GET", &format!("/candidates/{cid}"), Some(&recruiter), None).await;
    assert_eq!(c["applications"][0]["answers"], json!([
        {"id": "notice", "question": "Notice period", "answer": "30 days"},
        {"id": "relocate", "question": "Can you move to Pune?", "answer": "yes"}
    ]));

    // One job can ask its own questions instead, and go back to the company's.
    let v = s.ok("PUT", &format!("/jobs/{job}/questions"), Some(&recruiter), Some(json!({"questions": [{"label": "GitHub profile", "kind": "short"}]}))).await;
    assert_eq!(v["effective"].as_array().unwrap().len(), 1);
    let jp = s.ok("GET", &format!("/public/careers/{slug}/jobs/{job}"), None, None).await;
    assert_eq!(jp["questions"][0]["label"], "GitHub profile");
    let v = s.ok("PUT", &format!("/jobs/{job}/questions"), Some(&recruiter), Some(json!({"questions": null}))).await;
    assert_eq!(v["uses_company_questions"], true);

    // Another company can't touch this job's questions.
    let (other, _) = s.signup("Other Co").await;
    assert_eq!(s.call("PUT", &format!("/jobs/{job}/questions"), Some(&other), Some(json!({"questions": []}))).await.0, StatusCode::NOT_FOUND);
}
