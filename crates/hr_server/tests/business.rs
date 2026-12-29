//! Subscription billing (stand-ins for Razorpay and Stripe), licences,
//! white-label and the hand-over to an HR system.

mod common;
use axum::extract::{Form, State as AxState};
use axum::http::HeaderMap;
use axum::routing::post;
use axum::{Json, Router};
use common::*;
use hmac::{Hmac, Mac};
use reqwest::multipart::{Form as MForm, Part};
use reqwest::StatusCode;
use serde_json::{json, Value};
use sha2::Sha256;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

fn hmac_hex(secret: &str, msg: &[u8]) -> String {
    let mut m = Hmac::<Sha256>::new_from_slice(secret.as_bytes()).unwrap();
    m.update(msg);
    hex::encode(m.finalize().into_bytes())
}

#[derive(Default)]
struct Fake { stripe_forms: Vec<HashMap<String, String>>, hris: Vec<Value> }
type Shared = Arc<Mutex<Fake>>;

async fn fakes(f: Shared) -> String {
    let app = Router::new()
        .route("/rzp/subscriptions", post(|h: HeaderMap, Json(b): Json<Value>| async move {
            assert!(h.get("authorization").unwrap().to_str().unwrap().starts_with("Basic "));
            assert_eq!(b["plan_id"], "plan_RZP_GROWTH");
            Json(json!({"id": format!("sub_{}", &uuid::Uuid::new_v4().simple().to_string()[..12]), "short_url": "https://rzp.io/i/abc"}))
        }))
        .route("/stripe/checkout/sessions", post(|AxState(f): AxState<Shared>, Form(b): Form<HashMap<String, String>>| async move {
            f.lock().unwrap().stripe_forms.push(b);
            Json(json!({"id": "cs_1", "url": "https://checkout.stripe.com/c/pay/cs_1"}))
        }))
        .route("/hris", post(|AxState(f): AxState<Shared>, Json(b): Json<Value>| async move {
            let action = b["action"].as_str().unwrap_or("").to_string();
            f.lock().unwrap().hris.push(b);
            if action == "list_directory" {
                Json(json!({"departments": [{"name": "Engineering"}, "Sales"], "managers": [{"name": "Kavita Rao", "email": "kavita@acme.example"}]}))
            } else {
                Json(json!({"employee_id": "EMP-42"}))
            }
        }))
        .with_state(f);
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = l.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    format!("http://{addr}")
}

/// What the platform operator does with `hr-server flag org <id> <key> <value>`.
async fn set_org_flag(s: &Srv, org: uuid::Uuid, key: &str, v: Value) {
    sqlx::query("INSERT INTO flag_values (scope, scope_id, key, value) VALUES ('org', $1, $2, $3)")
        .bind(org.to_string()).bind(key).bind(v).execute(&s.pool).await.unwrap();
}

async fn org_plan(s: &Srv, token: &str) -> String {
    s.ok("GET", "/bootstrap", Some(token), None).await["org"]["plan"].as_str().unwrap().to_string()
}

#[tokio::test]
async fn subscriptions_change_the_plan_from_signed_webhooks() {
    let _serial = serial().await;
    let f: Shared = Default::default();
    let fake = fakes(f.clone()).await;
    let s = start_with(|c| {
        c.razorpay_key_id = "rzp_test".into(); c.razorpay_key_secret = "rzp_secret".into(); c.razorpay_webhook_secret = "rzp_whsec".into();
        c.razorpay_api_url = format!("{fake}/rzp");
        c.stripe_secret_key = "sk_test".into(); c.stripe_webhook_secret = "whsec_test".into(); c.stripe_api_url = format!("{fake}/stripe");
        let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
        let mut d = std::fs::read_to_string(root.join("config/defaults.toml")).unwrap();
        d = d.replace("[billing.growth]\nname = \"Growth\"\ninr_month = 999900\nusd_month = 12900\nrazorpay_plan_id = \"\"\nstripe_price_id = \"\"",
                      "[billing.growth]\nname = \"Growth\"\ninr_month = 999900\nusd_month = 12900\nrazorpay_plan_id = \"plan_RZP_GROWTH\"\nstripe_price_id = \"price_GROWTH\"");
        let p = std::env::temp_dir().join(format!("defaults-{}.toml", uuid::Uuid::new_v4()));
        std::fs::write(&p, d).unwrap();
        c.defaults_file = p;
    }).await;
    let (owner, _) = s.signup("Billing").await;
    let admin = add_user(&s, &owner, "admin").await;
    let o = s.ok("GET", "/billing", Some(&owner), None).await;
    assert_eq!(o["providers"]["razorpay"], true);
    assert!(o["catalogue"].as_array().unwrap().iter().any(|p| p["plan"] == "growth" && p["razorpay"] == true));
    let (st, _) = s.call("POST", "/billing/checkout", Some(&admin), Some(json!({"plan": "growth", "provider": "razorpay"}))).await;
    assert_eq!(st, StatusCode::FORBIDDEN, "only the owner buys");
    let (st, _) = s.call("POST", "/billing/checkout", Some(&owner), Some(json!({"plan": "starter", "provider": "razorpay"}))).await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "starter has no Razorpay plan id");
    let c = s.ok("POST", "/billing/checkout", Some(&owner), Some(json!({"plan": "growth", "provider": "razorpay"}))).await;
    assert_eq!(c["url"], "https://rzp.io/i/abc");
    let org1 = org_of(&s, &owner).await;
    let (sub_id,): (String,) = sqlx::query_as("SELECT provider_subscription_id FROM subscriptions WHERE org_id=$1").bind(org1).fetch_one(&s.pool).await.unwrap();
    assert_eq!(org_plan(&s, &owner).await, "trial", "nothing changes until the provider says it's paid");

    let (e1, e2) = (format!("evt_{}", uniq()), format!("evt_{}", uniq()));
    // A forged or unsigned webhook is refused.
    let body = json!({"event": "subscription.activated", "payload": {"subscription": {"entity": {"id": sub_id, "customer_id": "cust_1", "current_end": 1900000000}}}}).to_string();
    let rzp = |sig: String, body: String, id: &str| s.http.post(format!("{}/public/billing/razorpay", s.base)).header("x-razorpay-signature", sig).header("x-razorpay-event-id", id.to_string()).body(body).send();
    assert_eq!(rzp("00".into(), body.clone(), &e1).await.unwrap().status(), 401);
    assert_eq!(rzp(hmac_hex("rzp_whsec", body.as_bytes()), body.clone(), &e1).await.unwrap().status(), 200);
    assert_eq!(org_plan(&s, &owner).await, "growth");
    // The same event again counts once; a halt drops the plan.
    let halt = json!({"event": "subscription.halted", "payload": {"subscription": {"entity": {"id": sub_id}}}}).to_string();
    assert_eq!(rzp(hmac_hex("rzp_whsec", halt.as_bytes()), halt.clone(), &e2).await.unwrap().status(), 200);
    assert_eq!(org_plan(&s, &owner).await, "trial");
    assert_eq!(rzp(hmac_hex("rzp_whsec", body.as_bytes()), body.clone(), &e1).await.unwrap().status(), 200);
    assert_eq!(org_plan(&s, &owner).await, "trial", "a resent event changes nothing");

    // Stripe: checkout, then signed events with a time.
    let (owner2, _) = s.signup("Billing Stripe").await;
    let c = s.ok("POST", "/billing/checkout", Some(&owner2), Some(json!({"plan": "growth", "provider": "stripe"}))).await;
    assert!(c["url"].as_str().unwrap().starts_with("https://checkout.stripe.com/"));
    let org2 = f.lock().unwrap().stripe_forms[0]["client_reference_id"].clone();
    let now = chrono::Utc::now().timestamp();
    let sub_s = format!("sub_{}", uniq());
    let ev = |id: &str, kind: &str, obj: Value| json!({"id": id, "type": kind, "data": {"object": obj}}).to_string();
    let stripe = |body: String, t: i64, secret: &str| {
        let sig = format!("t={t},v1={}", hmac_hex(secret, format!("{t}.{body}").as_bytes()));
        s.http.post(format!("{}/public/billing/stripe", s.base)).header("stripe-signature", sig).body(body).send()
    };
    let done = ev(&format!("evt_{}", uniq()), "checkout.session.completed", json!({"client_reference_id": org2, "subscription": sub_s, "customer": "cus_1"}));
    assert_eq!(stripe(done.clone(), now - 600, "whsec_test").await.unwrap().status(), 401, "too old");
    assert_eq!(stripe(done.clone(), now, "wrong").await.unwrap().status(), 401);
    assert_eq!(stripe(done, now, "whsec_test").await.unwrap().status(), 200);
    assert_eq!(org_plan(&s, &owner2).await, "growth");
    let gone = ev(&format!("evt_{}", uniq()), "customer.subscription.deleted", json!({"id": sub_s}));
    assert_eq!(stripe(gone, now, "whsec_test").await.unwrap().status(), 200);
    assert_eq!(org_plan(&s, &owner2).await, "trial");
    // A checkout naming a company that never started one changes nothing.
    let (owner3, _) = s.signup("Billing Other").await;
    let org3 = org_of(&s, &owner3).await;
    let sneaky = ev(&format!("evt_{}", uniq()), "checkout.session.completed", json!({"client_reference_id": org3, "subscription": format!("sub_{}", uniq())}));
    assert_eq!(stripe(sneaky, now, "whsec_test").await.unwrap().status(), 200);
    assert_eq!(org_plan(&s, &owner3).await, "trial");
}

/// A licence changes every company on a server, so these run in a
/// database of their own.
async fn own_database() -> String {
    let base = std::env::var("TEST_DATABASE_URL").unwrap_or_else(|_| "postgres://postgres@localhost:5432/hr_test".into());
    let name = format!("hr_test_licence_{}", uniq());
    let admin = sqlx::PgPool::connect(&base).await.unwrap();
    sqlx::query(&format!("CREATE DATABASE {name}")).execute(&admin).await.unwrap();
    let (prefix, _) = base.rsplit_once('/').unwrap();
    format!("{prefix}/{name}")
}

#[tokio::test]
async fn a_licence_sets_the_plan() {
    let _serial = serial().await;
    let (sk, pk) = hr_server::licence::keygen();
    let good = hr_server::licence::sign(&sk, &hr_server::licence::Licence { licensee: "Acme".into(), plan: "growth".into(),
        expires: (chrono::Utc::now() + chrono::Duration::days(30)).date_naive(), issued: chrono::Utc::now().date_naive() }).unwrap();
    let db = own_database().await;
    let s = start_with(|c| { c.licence_key = good.clone(); c.licence_public_key = pk.clone(); c.database_url = db.clone(); }).await;
    let (owner, _) = s.signup("Licensed").await;
    hr_server::licence::apply(&s.st).await.unwrap();
    assert_eq!(org_plan(&s, &owner).await, "growth");
    let l = s.ok("GET", "/licence", Some(&owner), None).await;
    assert_eq!(l["state"], "valid");
    let (st, _) = s.call("POST", "/billing/checkout", Some(&owner), Some(json!({"plan": "growth", "provider": "stripe"}))).await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "licensed servers don't buy plans here");

    // An expired licence, when one is required, drops to the lapsed plan.
    let old = hr_server::licence::sign(&sk, &hr_server::licence::Licence { licensee: "Acme".into(), plan: "growth".into(),
        expires: "2020-01-01".parse().unwrap(), issued: "2019-01-01".parse().unwrap() }).unwrap();
    let db2 = own_database().await;
    let s2 = start_with(|c| { c.licence_key = old; c.licence_public_key = pk.clone(); c.licence_required = true; c.database_url = db2.clone(); }).await;
    hr_server::licence::apply(&s2.st).await.unwrap();
    let (o2, _) = s2.signup("Expired").await;
    hr_server::licence::apply(&s2.st).await.unwrap();
    assert_eq!(org_plan(&s2, &o2).await, "trial");
    assert_eq!(s2.ok("GET", "/licence", Some(&o2), None).await["state"], "expired");
}

#[tokio::test]
async fn white_label_and_the_hr_system() {
    let _serial = serial().await;
    let f: Shared = Default::default();
    let fake = fakes(f.clone()).await;
    let s = start().await;
    let (owner, slug) = s.signup("Brand").await;
    let (st, _) = s.call("PUT", "/branding", Some(&owner), Some(json!({"careers_domain": "careers.brand.example"}))).await;
    assert_eq!(st, StatusCode::FORBIDDEN, "white-label comes with the plan");
    let org = org_of(&s, &owner).await;
    set_org_flag(&s, org, "branding.white_label", json!(true)).await;
    let tag = uniq();
    let domain = format!("careers-{tag}.brand.example");
    s.ok("PUT", "/branding", Some(&owner), Some(json!({"careers_domain": domain.to_uppercase(), "hide_powered_by": true}))).await;
    let (st, _) = s.call("PUT", "/branding", Some(&owner), Some(json!({"careers_domain": "localhost"}))).await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    let (other, _) = s.signup("Brand Two").await;
    let org2 = org_of(&s, &other).await;
    set_org_flag(&s, org2, "branding.white_label", json!(true)).await;
    let (st, _) = s.call("PUT", "/branding", Some(&other), Some(json!({"careers_domain": domain}))).await;
    assert_eq!(st, StatusCode::CONFLICT, "one company per address");
    let ok = s.http.get(format!("{}/public/domain-check?domain={domain}", s.base)).send().await.unwrap();
    assert_eq!(ok.status(), 200);
    let no = s.http.get(format!("{}/public/domain-check?domain=evil.example", s.base)).send().await.unwrap();
    assert_eq!(no.status(), 404);
    let d = s.http.get(format!("{}/public/domain", s.base)).header("host", format!("{domain}:443")).send().await.unwrap().json::<Value>().await.unwrap();
    assert_eq!(d["slug"], slug.as_str());

    // Logos: pictures only, checked by their bytes, served safely.
    let svg = MForm::new().part("logo", Part::bytes(b"<svg xmlns='http://www.w3.org/2000/svg' onload='alert(1)'/>".to_vec()).file_name("logo.png"));
    let (st, _) = s.multipart("/branding/logo", Some(&owner), svg).await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    let png = [b"\x89PNG\r\n\x1a\n".as_slice(), &[0u8; 64]].concat();
    let (st, v) = s.multipart("/branding/logo", Some(&owner), MForm::new().part("logo", Part::bytes(png.clone()).file_name("logo.png"))).await;
    assert!(st.is_success(), "{v}");
    let r = s.http.get(format!("{}/public/logo/{slug}", s.base)).send().await.unwrap();
    assert_eq!(r.headers()["content-type"], "image/png");
    assert_eq!(r.headers()["x-content-type-options"], "nosniff");
    assert_eq!(r.bytes().await.unwrap().to_vec(), png);
    let c = s.ok("GET", &format!("/public/careers/{slug}"), None, None).await;
    assert_eq!(c["company"]["hide_powered_by"], true);
    assert!(c["company"]["logo_url"].as_str().unwrap().ends_with(&slug));

    // HR system: a hire is handed over, and departments come back.
    s.ok("PUT", "/flags/integrations.hris", Some(&owner), Some(json!({"value": true}))).await;
    let (st, _) = s.call("PUT", "/hris", Some(&owner), Some(json!({"provider": "keka", "endpoint": "ftp://x"}))).await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    s.ok("PUT", "/hris", Some(&owner), Some(json!({"provider": "keka", "endpoint": format!("{fake}/hris"), "api_key": "k"}))).await;
    let sync = s.ok("POST", "/hris/sync", Some(&owner), None).await;
    assert_eq!(sync["items"], 3);
    let dir = s.ok("GET", "/hris/directory", Some(&owner), None).await;
    assert_eq!(dir["departments"], json!(["Engineering", "Sales"]));
    let job = make_job(&s, &owner).await;
    let (app, _) = add_resume(&s, &owner, &job, "Hema Pillai", &format!("hema-{}@example.com", uniq()), "Rust, 5 years.").await;
    s.ok("PUT", &format!("/applications/{app}/stage"), Some(&owner), Some(json!({"stage": "Hired"}))).await;
    drain_worker(&s).await;
    let sent = f.lock().unwrap().hris.iter().find(|b| b["action"] == "create_employee").cloned().unwrap();
    assert_eq!(sent["person"]["name"], "Hema Pillai");
    assert_eq!(sent["provider"], "keka");
    let h = s.ok("GET", "/hris", Some(&owner), None).await;
    assert_eq!(h["sent"][0]["status"], "sent");
}
