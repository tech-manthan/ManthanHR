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
