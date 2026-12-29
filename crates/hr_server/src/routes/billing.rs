//! Subscription billing for the hosted service, through Razorpay (India)
//! and Stripe (elsewhere).
//!
//! The company's owner picks a plan and is sent to the provider's own
//! payment page; ManthanHR never sees card details. The provider's webhook,
//! checked with its signing secret, moves the company onto the plan, and
//! back to the lapsed plan when the subscription ends. Each provider event
//! counts once. Prices and the providers' plan ids are in
//! `config/defaults.toml` under `[billing]`; the server's keys are in its
//! settings. With no keys set, billing is off.

use crate::auth::{CurrentUser, Role};
use crate::error::{ApiError, ApiResult};
use crate::state::AppState;
use crate::audit;
use axum::body::Bytes;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::Json;
use hmac::{Hmac, Mac};
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::Sha256;
use uuid::Uuid;

fn hmac_hex(secret: &str, msg: &[u8]) -> Vec<u8> {
    let mut m = Hmac::<Sha256>::new_from_slice(secret.as_bytes()).expect("hmac takes any key");
    m.update(msg);
    m.finalize().into_bytes().to_vec()
}

/// Razorpay: `X-Razorpay-Signature` is the hex HMAC-SHA256 of the body.
pub fn razorpay_ok(secret: &str, sig: &str, body: &[u8]) -> bool {
    if secret.is_empty() { return false; }
    let Ok(s) = hex::decode(sig.trim()) else { return false };
    let mut m = Hmac::<Sha256>::new_from_slice(secret.as_bytes()).expect("hmac");
    m.update(body);
    m.verify_slice(&s).is_ok()
}

/// Stripe: `Stripe-Signature: t=<unix time>,v1=<hex hmac of "t.body">`,
/// accepted for five minutes.
pub fn stripe_ok(secret: &str, header: &str, body: &[u8], now: i64) -> bool {
    if secret.is_empty() { return false; }
    let mut t = None;
    let mut sigs = vec![];
    for part in header.split(',') {
        let (k, v) = part.split_once('=').unwrap_or(("", ""));
        match k.trim() { "t" => t = v.trim().parse::<i64>().ok(), "v1" => sigs.push(v.trim().to_string()), _ => {} }
    }
    let Some(t) = t else { return false };
    if (now - t).abs() > 300 { return false; }
    let mut msg = t.to_string().into_bytes();
    msg.push(b'.');
    msg.extend_from_slice(body);
    sigs.iter().any(|s| {
        let Ok(s) = hex::decode(s) else { return false };
        let mut m = Hmac::<Sha256>::new_from_slice(secret.as_bytes()).expect("hmac");
        m.update(&msg);
        m.verify_slice(&s).is_ok()
    })
}

fn razorpay_on(st: &AppState) -> bool { !st.settings.razorpay_key_id.is_empty() && !st.settings.razorpay_key_secret.is_empty() }
fn stripe_on(st: &AppState) -> bool { !st.settings.stripe_secret_key.is_empty() }

pub async fn overview(State(st): State<AppState>, me: CurrentUser) -> ApiResult<Json<Value>> {
    me.require(Role::Admin)?;
    let sub: Option<(String, String, String, Option<chrono::DateTime<chrono::Utc>>)> = sqlx::query_as(
        "SELECT provider, plan, status, current_period_end FROM subscriptions WHERE org_id=$1").bind(me.org_id).fetch_optional(&st.pool).await?;
    let licensed = !st.settings.licence_key.is_empty();
    Ok(Json(json!({
        "plan": me.plan,
        "self_hosted_licence": licensed,
        "providers": { "razorpay": razorpay_on(&st) && !licensed, "stripe": stripe_on(&st) && !licensed },
        "catalogue": st.flags.billing.iter().map(|(k, p)| json!({
            "plan": k, "name": p.name, "inr_month": p.inr_month, "usd_month": p.usd_month,
            "razorpay": !p.razorpay_plan_id.is_empty(), "stripe": !p.stripe_price_id.is_empty(),
        })).collect::<Vec<_>>(),
        "subscription": sub.map(|s| json!({ "provider": s.0, "plan": s.1, "status": s.2, "current_period_end": s.3 })),
    })))
}

#[derive(Deserialize)]
pub struct Checkout {
    pub plan: String,
    pub provider: String,
}

/// The owner picks a plan; the answer is the provider's payment page.
pub async fn checkout(State(st): State<AppState>, me: CurrentUser, Json(b): Json<Checkout>) -> ApiResult<Json<Value>> {
    me.require(Role::Owner)?;
    if !st.settings.licence_key.is_empty() { return Err(ApiError::bad_request("This server runs on a licence, so plans aren't bought here.")); }
    let p = st.flags.billing.get(&b.plan).ok_or_else(|| ApiError::bad_request("Pick one of the listed plans."))?;
    st.limits.hit(&format!("checkout:{}", me.org_id), 20, std::time::Duration::from_secs(3600))?;
    let base = st.settings.public_url.trim_end_matches('/');
    let fail = |e: &str| ApiError::new(StatusCode::BAD_GATEWAY, "billing_failed", e.to_string());
    let (url, sub_id) = match b.provider.as_str() {
        "razorpay" if razorpay_on(&st) && !p.razorpay_plan_id.is_empty() => {
            let r = st.http.post(format!("{}/subscriptions", st.settings.razorpay_api_url.trim_end_matches('/')))
                .basic_auth(&st.settings.razorpay_key_id, Some(&st.settings.razorpay_key_secret))
                .timeout(std::time::Duration::from_secs(20))
                .json(&json!({ "plan_id": p.razorpay_plan_id, "total_count": 120, "quantity": 1, "customer_notify": 1,
                                "notes": { "org_id": me.org_id, "plan": b.plan } }))
                .send().await.map_err(|_| fail("Couldn't reach Razorpay."))?;
            if !r.status().is_success() { return Err(fail(&format!("Razorpay answered {}.", r.status()))); }
            let v: Value = r.json().await.map_err(|_| fail("Razorpay's answer was unreadable."))?;
            let url = v["short_url"].as_str().filter(|u| u.starts_with("https://")).ok_or_else(|| fail("Razorpay gave no payment page."))?.to_string();
            (url, v["id"].as_str().map(String::from))
        }
        "stripe" if stripe_on(&st) && !p.stripe_price_id.is_empty() => {
            let org = me.org_id.to_string();
            let form = [
                ("mode", "subscription"), ("line_items[0][price]", p.stripe_price_id.as_str()), ("line_items[0][quantity]", "1"),
                ("client_reference_id", org.as_str()), ("metadata[org_id]", org.as_str()), ("metadata[plan]", b.plan.as_str()),
                ("subscription_data[metadata][org_id]", org.as_str()), ("subscription_data[metadata][plan]", b.plan.as_str()),
            ];
            let success = format!("{base}/billing?paid=1");
            let cancel = format!("{base}/billing");
            let mut form: Vec<(&str, &str)> = form.to_vec();
            form.push(("success_url", success.as_str()));
            form.push(("cancel_url", cancel.as_str()));
            let r = st.http.post(format!("{}/checkout/sessions", st.settings.stripe_api_url.trim_end_matches('/')))
                .bearer_auth(&st.settings.stripe_secret_key).timeout(std::time::Duration::from_secs(20)).form(&form)
                .send().await.map_err(|_| fail("Couldn't reach Stripe."))?;
            if !r.status().is_success() { return Err(fail(&format!("Stripe answered {}.", r.status()))); }
            let v: Value = r.json().await.map_err(|_| fail("Stripe's answer was unreadable."))?;
            let url = v["url"].as_str().filter(|u| u.starts_with("https://")).ok_or_else(|| fail("Stripe gave no payment page."))?.to_string();
            (url, None)
        }
        _ => return Err(ApiError::bad_request("That way of paying isn't set up for this plan.")),
    };
    sqlx::query("INSERT INTO subscriptions (org_id, provider, plan, status, provider_subscription_id) VALUES ($1,$2,$3,'created',$4)
                 ON CONFLICT (org_id) DO UPDATE SET provider=EXCLUDED.provider, plan=EXCLUDED.plan,
                   status=CASE WHEN subscriptions.status='active' THEN 'active' ELSE 'created' END,
                   provider_subscription_id=COALESCE(EXCLUDED.provider_subscription_id, subscriptions.provider_subscription_id), updated_at=now()")
        .bind(me.org_id).bind(&b.provider).bind(&b.plan).bind(sub_id).execute(&st.pool).await?;
    audit::log(&st.pool, me.org_id, Some(me.id), "billing.checkout_started", "org", None, json!({ "plan": b.plan, "provider": b.provider })).await?;
    Ok(Json(json!({ "url": url })))
}

/// Ask the provider to end the subscription at the end of the period.
pub async fn cancel(State(st): State<AppState>, me: CurrentUser) -> ApiResult<Json<Value>> {
    me.require(Role::Owner)?;
    let sub: Option<(String, Option<String>)> = sqlx::query_as("SELECT provider, provider_subscription_id FROM subscriptions WHERE org_id=$1 AND status IN ('active','past_due')")
        .bind(me.org_id).fetch_optional(&st.pool).await?;
    let (provider, Some(id)) = sub.ok_or_else(|| ApiError::bad_request("There's no running subscription."))? else {
        return Err(ApiError::bad_request("There's no running subscription."));
    };
    if id.is_empty() || id.len() > 100 || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') { return Err(ApiError::bad_request("Odd subscription id.")); }
    let r = match provider.as_str() {
        "razorpay" => st.http.post(format!("{}/subscriptions/{id}/cancel", st.settings.razorpay_api_url.trim_end_matches('/')))
            .basic_auth(&st.settings.razorpay_key_id, Some(&st.settings.razorpay_key_secret)).json(&json!({ "cancel_at_cycle_end": 1 })).send().await,
        _ => st.http.post(format!("{}/subscriptions/{id}", st.settings.stripe_api_url.trim_end_matches('/')))
            .bearer_auth(&st.settings.stripe_secret_key).form(&[("cancel_at_period_end", "true")]).send().await,
    };
    match r {
        Ok(r) if r.status().is_success() => {}
        _ => return Err(ApiError::new(StatusCode::BAD_GATEWAY, "billing_failed", "The payment provider didn't take the cancellation. Try again.")),
    }
    audit::log(&st.pool, me.org_id, Some(me.id), "billing.cancel_asked", "org", None, json!({})).await?;
    Ok(Json(json!({ "ok": true, "message": "Your plan stays until the end of the period you paid for." })))
}

async fn first_time(st: &AppState, provider: &str, event: &str, org: Option<Uuid>, kind: &str) -> ApiResult<bool> {
    let r = sqlx::query("INSERT INTO billing_events (provider, event_id, org_id, kind) VALUES ($1,$2,$3,$4) ON CONFLICT DO NOTHING")
        .bind(provider).bind(event).bind(org).bind(kind).execute(&st.pool).await?;
    Ok(r.rows_affected() == 1)
}

async fn set_plan(st: &AppState, org: Uuid, plan: &str, status: &str, sub_id: Option<&str>, customer: Option<&str>, period_end: Option<i64>) -> ApiResult<()> {
    if !st.flags.billing.contains_key(plan) && plan != st.settings.lapsed_plan { return Err(ApiError::bad_request("Unknown plan.")); }
    let end = period_end.and_then(|t| chrono::DateTime::from_timestamp(t, 0));
    sqlx::query("UPDATE subscriptions SET status=$2, plan=CASE WHEN $2='active' THEN $3 ELSE plan END,
                 provider_subscription_id=COALESCE($4, provider_subscription_id), provider_customer_id=COALESCE($5, provider_customer_id),
                 current_period_end=COALESCE($6, current_period_end), updated_at=now() WHERE org_id=$1")
        .bind(org).bind(status).bind(plan).bind(sub_id).bind(customer).bind(end).execute(&st.pool).await?;
    let new_plan = match status { "active" | "past_due" => plan.to_string(), _ => st.settings.lapsed_plan.clone() };
    sqlx::query("UPDATE orgs SET plan=$2 WHERE id=$1").bind(org).bind(&new_plan).execute(&st.pool).await?;
    audit::log(&st.pool, org, None, "billing.plan_changed", "org", None, json!({ "plan": new_plan, "status": status })).await?;
    Ok(())
}

pub async fn razorpay_webhook(State(st): State<AppState>, headers: HeaderMap, body: Bytes) -> ApiResult<Json<Value>> {
    let sig = headers.get("x-razorpay-signature").and_then(|v| v.to_str().ok()).unwrap_or("");
    if !razorpay_ok(&st.settings.razorpay_webhook_secret, sig, &body) { return Err(ApiError::unauthorized()); }
    let v: Value = serde_json::from_slice(&body).map_err(|_| ApiError::bad_request("Not JSON."))?;
    let event = v["event"].as_str().unwrap_or("");
    let s = &v["payload"]["subscription"]["entity"];
    let Some(sub_id) = s["id"].as_str() else { return Ok(Json(json!({ "ok": true }))) };
    // The company comes from our own record of the subscription, not from the body's notes alone.
    let row: Option<(Uuid, String)> = sqlx::query_as("SELECT org_id, plan FROM subscriptions WHERE provider='razorpay' AND provider_subscription_id=$1")
        .bind(sub_id).fetch_optional(&st.pool).await?;
    let Some((org, plan)) = row else { return Ok(Json(json!({ "ok": true }))) };
    let event_id = headers.get("x-razorpay-event-id").and_then(|v| v.to_str().ok()).map(String::from)
        .unwrap_or_else(|| hex::encode(hmac_hex("event", &body)));
    if !first_time(&st, "razorpay", &event_id, Some(org), event).await? { return Ok(Json(json!({ "ok": true, "repeat": true }))); }
    let status = match event {
        "subscription.activated" | "subscription.charged" | "subscription.resumed" => "active",
        "subscription.pending" => "past_due",
        "subscription.halted" => "halted",
        "subscription.cancelled" | "subscription.completed" => "cancelled",
        _ => return Ok(Json(json!({ "ok": true }))),
    };
    set_plan(&st, org, &plan, status, Some(sub_id), s["customer_id"].as_str(), s["current_end"].as_i64()).await?;
    Ok(Json(json!({ "ok": true })))
}

pub async fn stripe_webhook(State(st): State<AppState>, headers: HeaderMap, body: Bytes) -> ApiResult<Json<Value>> {
    let sig = headers.get("stripe-signature").and_then(|v| v.to_str().ok()).unwrap_or("");
    if !stripe_ok(&st.settings.stripe_webhook_secret, sig, &body, chrono::Utc::now().timestamp()) { return Err(ApiError::unauthorized()); }
    let v: Value = serde_json::from_slice(&body).map_err(|_| ApiError::bad_request("Not JSON."))?;
    let kind = v["type"].as_str().unwrap_or("");
    let obj = &v["data"]["object"];
    let event_id = v["id"].as_str().unwrap_or("").chars().take(100).collect::<String>();
    if event_id.is_empty() { return Err(ApiError::bad_request("No event id.")); }
    // Find the company: by our record of the subscription, or for a new
    // checkout by the reference we put on it (and only while we're waiting for it).
    let (org, plan, sub_id): (Uuid, String, Option<String>) = match kind {
        "checkout.session.completed" => {
            let Some(org) = obj["client_reference_id"].as_str().and_then(|s| s.parse::<Uuid>().ok()) else { return Ok(Json(json!({ "ok": true }))) };
            let row: Option<(String,)> = sqlx::query_as("SELECT plan FROM subscriptions WHERE org_id=$1 AND provider='stripe'").bind(org).fetch_optional(&st.pool).await?;
            let Some((plan,)) = row else { return Ok(Json(json!({ "ok": true }))) };
            (org, plan, obj["subscription"].as_str().map(String::from))
        }
        _ => {
            let sid = obj["subscription"].as_str().or(if kind.starts_with("customer.subscription.") { obj["id"].as_str() } else { None });
            let Some(sid) = sid else { return Ok(Json(json!({ "ok": true }))) };
            let row: Option<(Uuid, String)> = sqlx::query_as("SELECT org_id, plan FROM subscriptions WHERE provider='stripe' AND provider_subscription_id=$1").bind(sid).fetch_optional(&st.pool).await?;
            let Some((org, plan)) = row else { return Ok(Json(json!({ "ok": true }))) };
            (org, plan, Some(sid.to_string()))
        }
    };
    if !first_time(&st, "stripe", &event_id, Some(org), kind).await? { return Ok(Json(json!({ "ok": true, "repeat": true }))); }
    let status = match kind {
        "checkout.session.completed" | "invoice.paid" => "active",
        "invoice.payment_failed" => "past_due",
        "customer.subscription.deleted" => "cancelled",
        "customer.subscription.updated" => match obj["status"].as_str() {
            Some("active") | Some("trialing") => "active",
            Some("past_due") | Some("unpaid") => "past_due",
            Some("canceled") | Some("incomplete_expired") => "cancelled",
            _ => return Ok(Json(json!({ "ok": true }))),
        },
        _ => return Ok(Json(json!({ "ok": true }))),
    };
    set_plan(&st, org, &plan, status, sub_id.as_deref(), obj["customer"].as_str(), obj["current_period_end"].as_i64()).await?;
    Ok(Json(json!({ "ok": true })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stripe_signatures_and_their_time() {
        let body = br#"{"id":"evt_1"}"#;
        let mut msg = b"1700000000.".to_vec();
        msg.extend_from_slice(body);
        let sig = hex::encode(hmac_hex("whsec", &msg));
        let h = format!("t=1700000000,v1={sig}");
        assert!(stripe_ok("whsec", &h, body, 1700000100));
        assert!(!stripe_ok("whsec", &h, body, 1700000400), "too old");
        assert!(!stripe_ok("other", &h, body, 1700000100));
        assert!(!stripe_ok("", &h, body, 1700000100));
    }

    #[test]
    fn razorpay_signatures() {
        let body = br#"{"event":"x"}"#;
        let sig = hex::encode(hmac_hex("rzp", body));
        assert!(razorpay_ok("rzp", &sig, body));
        assert!(!razorpay_ok("rzp", &sig, b"{}"));
        assert!(!razorpay_ok("", &sig, body));
    }
}
