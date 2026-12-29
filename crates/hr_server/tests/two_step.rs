//! Two-step sign-in with an authenticator app and recovery codes.

mod common;
use common::*;
use hr_server::totp;
use serde_json::{json, Value};

fn code(secret: &str, ahead: u64) -> String { totp::code_at(&totp::unbase32(secret).unwrap(), totp::step_now() + ahead) }

async fn login(s: &Srv, email: &str) -> Value {
    s.ok("POST", "/auth/login", None, Some(json!({"email": email, "password": "a long password 1"}))).await
}

async fn email_of(s: &Srv, token: &str) -> String {
    s.ok("GET", "/bootstrap", Some(token), None).await["user"]["email"].as_str().unwrap().to_string()
}

#[tokio::test]
async fn codes_guard_sign_in_and_work_once() {
    let s = start().await;
    let (owner, _) = s.signup(&format!("Two Step {}", uniq())).await;
    let token = add_user(&s, &owner, "recruiter").await;
    let email = email_of(&s, &token).await;
    let other_device = login(&s, &email).await["token"].as_str().unwrap().to_string();

    let set = s.ok("POST", "/auth/two-step/setup", Some(&token), None).await;
    let secret = set["secret"].as_str().unwrap().to_string();
    assert!(set["otpauth_url"].as_str().unwrap().starts_with("otpauth://totp/ManthanHR:"));
    let (st, _) = s.call("POST", "/auth/two-step/confirm", Some(&token), Some(json!({"code": "000000"}))).await;
    assert_eq!(st, 400);
    let on = s.ok("POST", "/auth/two-step/confirm", Some(&token), Some(json!({"code": code(&secret, 0)}))).await;
    let recovery: Vec<String> = on["recovery_codes"].as_array().unwrap().iter().map(|c| c.as_str().unwrap().to_string()).collect();
    assert_eq!(recovery.len(), 10);
    // The other device, signed in with the password alone, is signed out; this one stays.
    assert_eq!(s.call("GET", "/bootstrap", Some(&other_device), None).await.0, 401);
    assert_eq!(s.ok("GET", "/bootstrap", Some(&token), None).await["user"]["two_step"], true);
    // The setup can't be started again over a working one.
    assert_eq!(s.call("POST", "/auth/two-step/setup", Some(&token), None).await.0, 409);

    // The password alone now gives only a challenge, never a session.
    let ch = login(&s, &email).await;
    assert_eq!(ch["two_step"], true);
    assert!(ch.get("token").is_none(), "{ch}");
    let challenge = ch["challenge"].as_str().unwrap().to_string();
    let (st, _) = s.call("POST", "/auth/two-step/verify", None, Some(json!({"challenge": challenge, "code": "123456"}))).await;
    assert_eq!(st, 401);
    // The code used to turn it on can't be used again.
    let (st, _) = s.call("POST", "/auth/two-step/verify", None, Some(json!({"challenge": challenge, "code": code(&secret, 0)}))).await;
    assert_eq!(st, 401);
    let next = code(&secret, 1);
    let v = s.ok("POST", "/auth/two-step/verify", None, Some(json!({"challenge": challenge, "code": next}))).await;
    assert!(v["token"].as_str().unwrap().starts_with("hrs_"));
    // A challenge is used up once it worked.
    assert_eq!(s.call("POST", "/auth/two-step/verify", None, Some(json!({"challenge": challenge, "code": next}))).await.0, 401);

    // A recovery code works once, written any way.
    let ch = login(&s, &email).await["challenge"].as_str().unwrap().to_string();
    let v = s.ok("POST", "/auth/two-step/verify", None, Some(json!({"challenge": ch, "code": recovery[0].to_uppercase().replace('-', " ")}))).await;
    assert_eq!(v["recovery_codes_left"], 9);
    let ch = login(&s, &email).await["challenge"].as_str().unwrap().to_string();
    assert_eq!(s.call("POST", "/auth/two-step/verify", None, Some(json!({"challenge": ch, "code": recovery[0]}))).await.0, 401);

    // Five wrong tries end a challenge, even with the right code after.
    let ch = login(&s, &email).await["challenge"].as_str().unwrap().to_string();
    for _ in 0..5 { s.call("POST", "/auth/two-step/verify", None, Some(json!({"challenge": ch, "code": "999999"}))).await; }
    let (st, _) = s.call("POST", "/auth/two-step/verify", None, Some(json!({"challenge": ch, "code": recovery[1]}))).await;
    assert!(st == 401 || st == 429, "{st}");

    // Turning it off needs the password and a code.
    let t = v["token"].as_str().unwrap().to_string();
    assert_eq!(s.call("POST", "/auth/two-step/off", Some(&t), Some(json!({"password": "wrong", "code": recovery[2]}))).await.0, 400);
    s.ok("POST", "/auth/two-step/off", Some(&t), Some(json!({"password": "a long password 1", "code": recovery[2]}))).await;
    assert!(login(&s, &email).await["token"].is_string());
}

#[tokio::test]
async fn a_company_can_require_it_and_admins_can_reset_it() {
    let s = start().await;
    let (owner, _) = s.signup(&format!("Must Two Step {}", uniq())).await;
    let token = add_user(&s, &owner, "recruiter").await;
    let org = org_of(&s, &owner).await;
    sqlx::query("INSERT INTO flag_values (scope, scope_id, key, value) VALUES ('org', $1, 'security.two_step_required', 'true')")
        .bind(org.to_string()).execute(&s.pool).await.unwrap();

    // Without it set up, only the setup screens answer.
    let (st, v) = s.call("GET", "/jobs", Some(&token), None).await;
    assert_eq!((st.as_u16(), v["code"].as_str()), (403, Some("two_step_setup_needed")), "{v}");
    assert_eq!(s.ok("GET", "/bootstrap", Some(&token), None).await["user"]["two_step_setup_needed"], true);
    let secret = s.ok("POST", "/auth/two-step/setup", Some(&token), None).await["secret"].as_str().unwrap().to_string();
    let rec = s.ok("POST", "/auth/two-step/confirm", Some(&token), Some(json!({"code": code(&secret, 0)}))).await["recovery_codes"][0].as_str().unwrap().to_string();
    assert_eq!(s.call("GET", "/jobs", Some(&token), None).await.0, 200);
    // It can't be turned off while required.
    assert_eq!(s.call("POST", "/auth/two-step/off", Some(&token), Some(json!({"password": "a long password 1", "code": rec}))).await.0, 403);

    // The owner has to set it up too before doing anything else.
    assert_eq!(s.call("GET", "/users", Some(&owner), None).await.0, 403);
    let os = s.ok("POST", "/auth/two-step/setup", Some(&owner), None).await["secret"].as_str().unwrap().to_string();
    s.ok("POST", "/auth/two-step/confirm", Some(&owner), Some(json!({"code": code(&os, 0)}))).await;
    // A recruiter can't reset someone else's; an admin can, which signs them out.
    let users = s.ok("GET", "/users", Some(&owner), None).await;
    let me_id = users.as_array().unwrap().iter().find(|u| u["role"] == "recruiter").unwrap()["id"].as_str().unwrap().to_string();
    let owner_id = users.as_array().unwrap().iter().find(|u| u["role"] == "owner").unwrap()["id"].as_str().unwrap().to_string();
    assert!(users.as_array().unwrap().iter().all(|u| u["two_step"] == true), "{users}");
    assert_eq!(s.call("POST", &format!("/users/{owner_id}/two-step/reset"), Some(&token), None).await.0, 403);
    s.ok("POST", &format!("/users/{me_id}/two-step/reset"), Some(&owner), None).await;
    assert_eq!(s.call("GET", "/bootstrap", Some(&token), None).await.0, 401);
    let audit: i64 = sqlx::query_scalar("SELECT count(*) FROM audit_log WHERE org_id=$1 AND action='user.two_step.reset_by_admin'").bind(org).fetch_one(&s.pool).await.unwrap();
    assert_eq!(audit, 1);
}
