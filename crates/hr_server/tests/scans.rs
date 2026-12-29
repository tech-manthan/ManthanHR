//! Scanned resumes read by text recognition. These tests run only where
//! tesseract and pdftoppm are installed (as in the Docker image).

mod common;
use common::*;
use reqwest::multipart::{Form, Part};

fn have_tools() -> bool {
    hr_server::media::find_program("tesseract").is_ok() && hr_server::media::find_program("pdftoppm").is_ok()
}

fn fixture(name: &str) -> Vec<u8> {
    std::fs::read(std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(name)).unwrap()
}

async fn upload(s: &Srv, token: &str, job: &str, name: &str, bytes: Vec<u8>) -> serde_json::Value {
    let form = Form::new().part("files", Part::bytes(bytes).file_name(name.to_string()));
    let (st, v) = s.multipart(&format!("/jobs/{job}/upload"), Some(token), form).await;
    assert!(st.is_success(), "{v}");
    v
}

#[tokio::test]
async fn photos_and_scanned_pdfs_become_candidates() {
    if !have_tools() { eprintln!("skipped: tesseract or pdftoppm isn't installed"); return; }
    let _serial = serial().await;
    let s = start_with(|c| { c.ocr = true; c.ocr_languages = "eng".into(); }).await;
    let (token, _) = s.signup(&format!("Scan Co {}", uniq())).await;
    let job = make_job(&s, &token).await;

    // A photo of a resume.
    upload(&s, &token, &job, "photo.png", fixture("scanned_resume.png")).await;
    let apps = s.ok("GET", &format!("/jobs/{job}/applications"), Some(&token), None).await;
    let a = apps.as_array().unwrap().iter().find(|a| a["email"] == "asha.scan@example.com").unwrap_or_else(|| panic!("{apps}"));
    assert!(a["name"].as_str().unwrap_or("").contains("Asha"), "{a}");

    // A PDF that is only a picture of the page: same person, so it merges.
    let job2 = make_job(&s, &token).await;
    upload(&s, &token, &job2, "scan.pdf", fixture("scanned_resume.pdf")).await;
    let apps = s.ok("GET", &format!("/jobs/{job2}/applications"), Some(&token), None).await;
    assert!(apps.as_array().unwrap().iter().any(|a| a["email"] == "asha.scan@example.com"), "{apps}");
    let c = s.ok("GET", &format!("/candidates/{}", a["candidate_id"].as_str().unwrap()), Some(&token), None).await;
    let skills = c["candidate"]["skills"].to_string().to_lowercase();
    assert!(skills.contains("rust"), "{c}");
}

#[tokio::test]
async fn pictures_are_refused_when_text_recognition_is_off_or_the_file_lies() {
    let _serial = serial().await;
    let s = start().await;
    let (token, _) = s.signup(&format!("NoScan Co {}", uniq())).await;
    let job = make_job(&s, &token).await;
    let v = upload(&s, &token, &job, "photo.png", fixture("scanned_resume.png")).await;
    assert!(v.to_string().contains("text recognition isn't turned on"), "{v}");

    if !have_tools() { return; }
    let s = start_with(|c| c.ocr = true).await;
    let (token, _) = s.signup(&format!("Liar Co {}", uniq())).await;
    let job = make_job(&s, &token).await;
    // A PDF renamed to .png is not passed to the picture reader.
    let v = upload(&s, &token, &job, "photo.png", fixture("scanned_resume.pdf")).await;
    assert!(v.to_string().contains("isn't a PNG, JPEG, WebP or TIFF"), "{v}");
}
