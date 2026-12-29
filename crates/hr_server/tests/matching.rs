//! Smarter matching: close skills, a meaning match from an embeddings model
//! (a stand-in OpenAI-format service here), and plain-words talent search.

mod common;
use axum::routing::post;
use axum::{Json, Router};
use common::*;
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};

/// A tiny "model": each text becomes counts of three themes.
fn fake_vector(t: &str) -> Vec<f32> {
    let t = t.to_lowercase();
    let n = |ws: &[&str]| ws.iter().map(|w| t.matches(w).count() as f32).sum::<f32>();
    vec![
        n(&["backend", "api", "service", "payment", "server", "rust", "postgres"]) + 0.1,
        n(&["frontend", "react", "css", "design", "ui"]) + 0.1,
        n(&["sales", "marketing", "excel", "customer"]) + 0.1,
    ]
}

async fn fake_embedder(seen: Arc<Mutex<Vec<String>>>, fail: Arc<Mutex<bool>>) -> String {
    let app = Router::new().route("/v1/embeddings", post(move |Json(b): Json<Value>| {
        let seen = seen.clone();
        let fail = fail.clone();
        async move {
            if *fail.lock().unwrap() { return (axum::http::StatusCode::SERVICE_UNAVAILABLE, Json(json!({"error": "down"}))); }
            let inputs: Vec<String> = b["input"].as_array().unwrap().iter().map(|x| x.as_str().unwrap().to_string()).collect();
            seen.lock().unwrap().extend(inputs.clone());
            let data: Vec<Value> = inputs.iter().enumerate().map(|(i, t)| json!({"index": i, "embedding": fake_vector(t)})).collect();
            (axum::http::StatusCode::OK, Json(json!({"data": data, "model": b["model"]})))
        }
    }));
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let a = l.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    format!("http://{a}/v1")
}

#[tokio::test]
async fn a_meaning_match_is_blended_in_and_resumes_are_redacted_first() {
    let _serial = serial().await;
    let seen = Arc::new(Mutex::new(vec![]));
    let fail = Arc::new(Mutex::new(false));
    let url = fake_embedder(seen.clone(), fail.clone()).await;
    let s = start().await;
    let (owner, _) = s.signup("Meaning").await;
    let job = make_job(&s, &owner).await;
    let tag = uniq();
    let (_, backend) = add_resume(&s, &owner, &job, "Priya Nair", &format!("priya-{tag}@example.com"), "Built payment services and APIs on a server team for 5 years.").await;
    let (_, sales) = add_resume(&s, &owner, &job, "Sunil Mehta", &format!("sunil-{tag}@example.com"), "Sales and marketing lead, Excel reports for customers, 6 years.").await;

    // Nothing changes until the company turns it on and adds a model.
    hr_server::routes::matching::schedule(&s.st).await.unwrap();
    drain_worker(&s).await;
    assert!(seen.lock().unwrap().is_empty());

    s.ok("POST", "/ai/providers", Some(&owner), Some(json!({"name": "Embeddings", "kind": "openai_compatible", "purpose": "embed", "base_url": url, "api_key": "sk-test", "models": ["text-embedding-test"]}))).await;
    s.ok("PUT", "/flags/matching.embeddings", Some(&owner), Some(json!({"value": true}))).await;
    hr_server::routes::matching::schedule(&s.st).await.unwrap();
    drain_worker(&s).await;

    let apps = s.ok("GET", &format!("/jobs/{job}/applications"), Some(&owner), None).await;
    let row = |cid: &str| apps.as_array().unwrap().iter().find(|a| a["candidate_id"] == cid).unwrap().clone();
    let (b, sl) = (row(&backend), row(&sales));
    let jobs: Vec<(String, String, Option<String>)> = sqlx::query_as("SELECT kind, status, last_error FROM background_jobs WHERE kind='semantic_score' ORDER BY created_at DESC LIMIT 3").fetch_all(&s.pool).await.unwrap();
    assert!(b["score_detail"]["semantic"].is_object(), "{b} {jobs:?}");
    assert!(b["score_detail"]["semantic"]["percent"].as_f64().unwrap() > sl["score_detail"]["semantic"]["percent"].as_f64().unwrap(), "{b} {sl}");
    assert!(b["score_detail"]["reasons"].as_array().unwrap().iter().any(|r| r.as_str().unwrap().starts_with("Meaning match with the job")));
    // The model never saw names or contact details.
    let sent = seen.lock().unwrap().join("\n");
    assert!(!sent.contains("Priya") && !sent.contains("priya-") && !sent.contains("98765"), "{sent}");
    let calls = seen.lock().unwrap().len();
    // Nothing is sent again when nothing changed.
    s.ok("POST", &format!("/jobs/{job}/rescore"), Some(&owner), None).await;
    hr_server::routes::matching::schedule(&s.st).await.unwrap();
    drain_worker(&s).await;
    assert_eq!(seen.lock().unwrap().len(), calls, "embeddings are kept and reused");
    let apps = s.ok("GET", &format!("/jobs/{job}/applications"), Some(&owner), None).await;
    assert!(apps[0]["score_detail"]["semantic"].is_object(), "rescored with the meaning match again");

    // The model is down: the rule score stands and the reason is kept.
    *fail.lock().unwrap() = true;
    let (_, _) = add_resume(&s, &owner, &job, "Ravi Das", &format!("ravi-{tag}@example.com"), "React and CSS frontend engineer.").await;
    hr_server::routes::matching::schedule(&s.st).await.unwrap();
    drain_worker(&s).await;
    let apps = s.ok("GET", &format!("/jobs/{job}/applications"), Some(&owner), None).await;
    let ravi = apps.as_array().unwrap().iter().find(|a| a["name"] == "Ravi Das").unwrap();
    assert!(ravi["score_detail"]["semantic_error"].as_str().unwrap().contains("503"), "{ravi}");
    assert!(ravi["score"].as_f64().unwrap() >= 0.0);
    // Local-only companies can't use a paid service.
    s.ok("PUT", "/flags/ai.local_models_only", Some(&owner), Some(json!({"value": true}))).await;
    *fail.lock().unwrap() = false;
    let before = seen.lock().unwrap().len();
    add_resume(&s, &owner, &job, "Lata Sen", &format!("lata-{tag}@example.com"), "Backend APIs.").await;
    hr_server::routes::matching::schedule(&s.st).await.unwrap();
    drain_worker(&s).await;
    let apps = s.ok("GET", &format!("/jobs/{job}/applications"), Some(&owner), None).await;
    let lata = apps.as_array().unwrap().iter().find(|a| a["name"] == "Lata Sen").unwrap();
    assert!(lata["score_detail"]["semantic_error"].as_str().unwrap().contains("only local models"), "{lata}");
    assert_eq!(seen.lock().unwrap().len(), before, "no resume text went to the paid service");
}

#[tokio::test]
async fn talent_search_reads_plain_words_and_stays_in_the_company() {
    let _serial = serial().await;
    let s = start().await;
    let (owner, _) = s.signup("Search").await;
    let (other, _) = s.signup("Elsewhere").await;
    let job = make_job(&s, &owner).await;
    let job2 = make_job(&s, &other).await;
    let tag = uniq();
    add_resume(&s, &owner, &job, "Kavya Iyer", &format!("kavya-{tag}@example.com"), "Kafka and Rust backend engineer in Pune, 6 years of experience.").await;
    add_resume(&s, &owner, &job, "Manoj Rao", &format!("manoj-{tag}@example.com"), "Excel and sales in Delhi, 2 years of experience.").await;
    add_resume(&s, &other, &job2, "Other Kafka", &format!("okafka-{tag}@example.com"), "Kafka and Rust backend engineer in Pune, 9 years of experience.").await;
    let r = s.ok("GET", "/talent/search?q=backend%20people%20in%20Pune%20with%20Kafka%20and%20Rust,%203%2B%20years", Some(&owner), None).await;
    assert!(r["understood"]["skills"].as_array().unwrap().iter().any(|x| x == "kafka"), "{r}");
    let names: Vec<&str> = r["results"].as_array().unwrap().iter().map(|x| x["name"].as_str().unwrap()).collect();
    assert_eq!(names.first(), Some(&"Kavya Iyer"), "{r}");
    assert!(!names.contains(&"Other Kafka"), "another company's people never show");
    let (st, _) = s.call("GET", "/talent/search?q=x", Some(&owner), None).await;
    assert_eq!(st, reqwest::StatusCode::BAD_REQUEST);
}
