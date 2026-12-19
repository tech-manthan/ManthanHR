//! LiveKit access tokens. A token is a JWT signed with the LiveKit API
//! secret that lets one person join one room. The LiveKit server itself runs
//! separately (a VPS or LiveKit Cloud).

use anyhow::{anyhow, Result};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use hmac::{Hmac, Mac};
use serde_json::{json, Value};
use sha2::Sha256;

/// The name the AI agent worker registers with LiveKit. A room is sent the
/// agent only when its interview has one (explicit dispatch).
pub const AGENT_NAME: &str = "hr-interview-agent";

pub struct Grant<'a> {
    pub room: &'a str,
    pub identity: &'a str,
    pub name: &'a str,
    pub metadata: Value,
    pub can_publish: bool,
    pub ttl_secs: i64,
    /// Ask LiveKit to send this agent into the room when it starts.
    pub agent_name: Option<&'a str>,
}

pub fn access_token(api_key: &str, api_secret: &str, g: &Grant) -> Result<String> {
    if api_key.is_empty() || api_secret.is_empty() {
        return Err(anyhow!("LiveKit isn't set up on this server"));
    }
    let now = chrono::Utc::now().timestamp();
    let header = URL_SAFE_NO_PAD.encode(br#"{"alg":"HS256","typ":"JWT"}"#);
    let mut claims = json!({
        "iss": api_key,
        "sub": g.identity,
        "name": g.name,
        "nbf": now - 10,
        "exp": now + g.ttl_secs,
        "metadata": g.metadata.to_string(),
        "video": {
            "room": g.room, "roomJoin": true,
            "canPublish": g.can_publish, "canSubscribe": true, "canPublishData": g.can_publish,
        },
    });
    if let Some(a) = g.agent_name {
        claims["roomConfig"] = json!({ "agents": [{ "agentName": a }] });
    }
    sign(header, &claims, api_secret)
}

fn sign(header: String, claims: &Value, api_secret: &str) -> Result<String> {
    let payload = URL_SAFE_NO_PAD.encode(serde_json::to_vec(claims)?);
    let signing = format!("{header}.{payload}");
    let mut mac = Hmac::<Sha256>::new_from_slice(api_secret.as_bytes())?;
    mac.update(signing.as_bytes());
    let sig = URL_SAFE_NO_PAD.encode(mac.finalize().into_bytes());
    Ok(format!("{signing}.{sig}"))
}

/// A one-minute token that lets this server manage one room (end it or
/// remove someone). It never leaves the server.
pub fn admin_token(api_key: &str, api_secret: &str, room: &str, create: bool) -> Result<String> {
    if api_key.is_empty() || api_secret.is_empty() {
        return Err(anyhow!("LiveKit isn't set up on this server"));
    }
    let now = chrono::Utc::now().timestamp();
    let header = URL_SAFE_NO_PAD.encode(br#"{"alg":"HS256","typ":"JWT"}"#);
    let mut claims = json!({ "iss": api_key, "sub": "manthanhr-server", "nbf": now - 10, "exp": now + 60,
        "video": { "room": room, "roomAdmin": true } });
    if create { claims["video"]["roomCreate"] = json!(true); }
    sign(header, &claims, api_secret)
}

/// The LiveKit API address for a `ws://` or `wss://` call address.
pub fn api_base(ws_url: &str) -> String {
    let u = ws_url.trim_end_matches('/');
    if let Some(r) = u.strip_prefix("wss://") { format!("https://{r}") }
    else if let Some(r) = u.strip_prefix("ws://") { format!("http://{r}") }
    else { u.to_string() }
}

async fn room_call(s: &crate::config::Settings, room: &str, method: &str, body: Value) -> Result<()> {
    let token = admin_token(&s.livekit_api_key, &s.livekit_api_secret, room, matches!(method, "CreateRoom" | "DeleteRoom"))?; // LiveKit asks for roomCreate to delete too
    // LiveKit is set up by whoever runs this server, often on the same
    // machine, so this doesn't use the guarded client for outside addresses.
    let http = reqwest::Client::builder().timeout(std::time::Duration::from_secs(5)).build()?;
    let r = http.post(format!("{}/twirp/livekit.RoomService/{method}", api_base(&s.livekit_url)))
        .bearer_auth(token).json(&body).send().await?;
    // 404 means the room or person is already gone, which is what we want.
    if !r.status().is_success() && r.status() != reqwest::StatusCode::NOT_FOUND {
        return Err(anyhow!("LiveKit answered {}", r.status()));
    }
    Ok(())
}

/// Make sure the room exists before anyone gets a ticket. With LiveKit's
/// `room.auto_create: false` (see the README), only this server can open a
/// room, so an old ticket can't reopen a call that was ended.
pub async fn open_room(s: &crate::config::Settings, room: &str) -> Result<()> {
    room_call(s, room, "CreateRoom", json!({ "name": room, "empty_timeout": 600 })).await
}

/// End a call for everyone in it. Tickets already given out stop working,
/// because the room is gone and joining needs a fresh ticket from us.
pub async fn end_room(s: &crate::config::Settings, room: &str) -> Result<()> {
    room_call(s, room, "DeleteRoom", json!({ "room": room })).await
}

/// Take one person out of a call (their link was replaced).
pub async fn remove_participant(s: &crate::config::Settings, room: &str, identity: &str) -> Result<()> {
    room_call(s, room, "RemoveParticipant", json!({ "room": room, "identity": identity })).await
}

// ---------- Recording with LiveKit Egress ----------

/// A one-minute token that lets this server start and stop recordings.
pub fn record_token(api_key: &str, api_secret: &str) -> Result<String> {
    if api_key.is_empty() || api_secret.is_empty() {
        return Err(anyhow!("LiveKit isn't set up on this server"));
    }
    let now = chrono::Utc::now().timestamp();
    let header = URL_SAFE_NO_PAD.encode(br#"{"alg":"HS256","typ":"JWT"}"#);
    let claims = json!({ "iss": api_key, "sub": "manthanhr-server", "nbf": now - 10, "exp": now + 60, "video": { "roomRecord": true } });
    sign(header, &claims, api_secret)
}

async fn egress_call(s: &crate::config::Settings, method: &str, body: Value) -> Result<Value> {
    let token = record_token(&s.livekit_api_key, &s.livekit_api_secret)?;
    let http = reqwest::Client::builder().timeout(std::time::Duration::from_secs(15)).build()?;
    let r = http.post(format!("{}/twirp/livekit.Egress/{method}", api_base(&s.livekit_url)))
        .bearer_auth(token).json(&body).send().await?;
    let status = r.status();
    let v: Value = r.json().await.unwrap_or(Value::Null);
    if !status.is_success() {
        let msg: String = v["msg"].as_str().unwrap_or("").chars().take(200).collect();
        return Err(anyhow!("LiveKit answered {status} {msg}"));
    }
    Ok(v)
}

/// Where Egress should write the recording: straight into the S3 bucket, or
/// a folder it shares with this server's local storage.
pub fn egress_file_output(s: &crate::config::Settings, key: &str) -> Result<Value> {
    if s.storage == "s3" {
        return Ok(json!({ "file_type": "MP4", "filepath": key, "s3": {
            "access_key": s.s3_access_key, "secret": s.s3_secret_key,
            "region": if s.s3_region.is_empty() { "us-east-1" } else { &s.s3_region },
            "endpoint": s.s3_endpoint, "bucket": s.s3_bucket, "force_path_style": s.s3_path_style,
        }}));
    }
    if s.livekit_egress_dir.trim().is_empty() {
        return Err(anyhow!("Recording calls with local storage needs HR_LIVEKIT_EGRESS_DIR: the folder in the LiveKit Egress container that is this server's data/files folder."));
    }
    Ok(json!({ "file_type": "MP4", "filepath": format!("{}/{key}", s.livekit_egress_dir.trim_end_matches('/')) }))
}

/// Start recording a whole room (everyone in a grid) to one MP4 file.
pub async fn start_recording(s: &crate::config::Settings, room: &str, key: &str) -> Result<String> {
    let out = egress_file_output(s, key)?;
    let v = egress_call(s, "StartRoomCompositeEgress", json!({ "room_name": room, "layout": "grid", "file_outputs": [out] })).await?;
    v["egress_id"].as_str().or(v["egressId"].as_str()).map(String::from).ok_or_else(|| anyhow!("LiveKit gave no recording id"))
}

pub async fn stop_recording(s: &crate::config::Settings, egress_id: &str) -> Result<()> {
    match egress_call(s, "StopEgress", json!({ "egress_id": egress_id })).await {
        Ok(_) => Ok(()),
        // Already finished is fine.
        Err(e) if e.to_string().contains("412") || e.to_string().contains("404") => Ok(()),
        Err(e) => Err(e),
    }
}

/// How a recording stands at LiveKit: (finished, failed, error text).
pub fn egress_state(info: &Value) -> (bool, bool, String) {
    let status = &info["status"];
    let code = status.as_i64().or_else(|| match status.as_str().unwrap_or("") {
        "EGRESS_STARTING" => Some(0), "EGRESS_ACTIVE" => Some(1), "EGRESS_ENDING" => Some(2),
        "EGRESS_COMPLETE" => Some(3), "EGRESS_FAILED" => Some(4), "EGRESS_ABORTED" => Some(5),
        "EGRESS_LIMIT_REACHED" => Some(6), _ => None,
    }).unwrap_or(0);
    let err = info["error"].as_str().unwrap_or("").chars().take(200).collect();
    match code {
        3 | 6 => (true, false, err),
        4 | 5 => (true, true, err),
        _ => (false, false, err),
    }
}

pub async fn recording_info(s: &crate::config::Settings, egress_id: &str) -> Result<Option<Value>> {
    let v = egress_call(s, "ListEgress", json!({ "egress_id": egress_id })).await?;
    Ok(v["items"].as_array().and_then(|a| a.first().cloned()))
}

/// Check a LiveKit webhook: the Authorization header is a JWT signed with
/// our API secret, issued for our API key, holding the body's SHA-256.
pub fn verify_webhook(api_key: &str, api_secret: &str, auth: &str, body: &[u8]) -> Result<()> {
    use base64::engine::general_purpose::STANDARD;
    use sha2::Digest;
    if api_key.is_empty() || api_secret.is_empty() { return Err(anyhow!("LiveKit isn't set up")); }
    let t = auth.trim().strip_prefix("Bearer ").unwrap_or(auth.trim());
    let parts: Vec<&str> = t.split('.').collect();
    if parts.len() != 3 { return Err(anyhow!("not a token")); }
    let head: Value = serde_json::from_slice(&URL_SAFE_NO_PAD.decode(parts[0])?)?;
    if head["alg"] != "HS256" { return Err(anyhow!("wrong signing")); }
    let mut mac = Hmac::<Sha256>::new_from_slice(api_secret.as_bytes())?;
    mac.update(format!("{}.{}", parts[0], parts[1]).as_bytes());
    mac.verify_slice(&URL_SAFE_NO_PAD.decode(parts[2])?).map_err(|_| anyhow!("bad signature"))?;
    let c: Value = serde_json::from_slice(&URL_SAFE_NO_PAD.decode(parts[1])?)?;
    let now = chrono::Utc::now().timestamp();
    if c["iss"] != api_key { return Err(anyhow!("wrong key")); }
    if c["exp"].as_i64().map(|e| e < now - 30).unwrap_or(true) { return Err(anyhow!("expired")); }
    if c["nbf"].as_i64().map(|n| n > now + 30).unwrap_or(false) { return Err(anyhow!("not yet valid")); }
    let want = STANDARD.encode(Sha256::digest(body));
    if c["sha256"].as_str() != Some(want.as_str()) { return Err(anyhow!("body was changed")); }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn admin_tokens_are_short_and_for_one_room() {
        let t = admin_token("key", "secret", "iv-1", false).unwrap();
        let c: Value = serde_json::from_slice(&URL_SAFE_NO_PAD.decode(t.split('.').nth(1).unwrap()).unwrap()).unwrap();
        assert_eq!(c["video"]["room"], "iv-1");
        assert_eq!(c["video"]["roomAdmin"], true);
        assert!(c["video"].get("roomCreate").is_none() && c["video"].get("roomList").is_none());
        assert!(c["exp"].as_i64().unwrap() - chrono::Utc::now().timestamp() <= 60);
        let t = admin_token("key", "secret", "iv-1", true).unwrap();
        let c: Value = serde_json::from_slice(&URL_SAFE_NO_PAD.decode(t.split('.').nth(1).unwrap()).unwrap()).unwrap();
        assert_eq!(c["video"]["roomCreate"], true);
        assert_eq!(api_base("wss://lk.example.com/"), "https://lk.example.com");
        assert_eq!(api_base("ws://127.0.0.1:7880"), "http://127.0.0.1:7880");
    }
    #[test]
    fn webhooks_must_be_signed_by_our_livekit() {
        use base64::engine::general_purpose::STANDARD;
        use sha2::Digest;
        let body = br#"{"event":"egress_ended"}"#;
        let make = |secret: &str, iss: &str, body: &[u8], exp: i64| {
            let header = URL_SAFE_NO_PAD.encode(br#"{"alg":"HS256","typ":"JWT"}"#);
            let c = json!({ "iss": iss, "exp": chrono::Utc::now().timestamp() + exp, "sha256": STANDARD.encode(Sha256::digest(body)) });
            sign(header, &c, secret).unwrap()
        };
        assert!(verify_webhook("key", "secret", &make("secret", "key", body, 60), body).is_ok());
        assert!(verify_webhook("key", "secret", &make("other", "key", body, 60), body).is_err(), "wrong secret");
        assert!(verify_webhook("key", "secret", &make("secret", "nope", body, 60), body).is_err(), "wrong key");
        assert!(verify_webhook("key", "secret", &make("secret", "key", body, -600), body).is_err(), "old");
        assert!(verify_webhook("key", "secret", &make("secret", "key", b"other", 60), body).is_err(), "changed body");
        assert!(verify_webhook("key", "secret", "x.y", body).is_err());
        let (done, failed, _) = egress_state(&json!({ "status": "EGRESS_COMPLETE" }));
        assert!(done && !failed);
        assert_eq!(egress_state(&json!({ "status": 4 })).1, true);
        assert_eq!(egress_state(&json!({ "status": "EGRESS_ACTIVE" })).0, false);
    }

    #[test]
    fn signs_a_valid_jwt() {
        let t = access_token("key", "secret", &Grant { room: "r1", identity: "p1", name: "Asha", metadata: json!({"role": "candidate"}), can_publish: true, ttl_secs: 600, agent_name: Some(AGENT_NAME) }).unwrap();
        let parts: Vec<&str> = t.split('.').collect();
        assert_eq!(parts.len(), 3);
        let claims: Value = serde_json::from_slice(&URL_SAFE_NO_PAD.decode(parts[1]).unwrap()).unwrap();
        assert_eq!(claims["video"]["room"], "r1");
        assert_eq!(claims["iss"], "key");
        assert_eq!(claims["roomConfig"]["agents"][0]["agentName"], AGENT_NAME);
        let mut mac = Hmac::<Sha256>::new_from_slice(b"secret").unwrap();
        mac.update(format!("{}.{}", parts[0], parts[1]).as_bytes());
        mac.verify_slice(&URL_SAFE_NO_PAD.decode(parts[2]).unwrap()).unwrap();
        assert!(access_token("", "", &Grant { room: "r", identity: "i", name: "n", metadata: json!({}), can_publish: true, ttl_secs: 1, agent_name: None }).is_err());
    }
}
