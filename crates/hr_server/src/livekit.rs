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
            "canPublish": g.can_publish, "canSubscribe": true, "canPublishData": true,
        },
    });
    if let Some(a) = g.agent_name {
        claims["roomConfig"] = json!({ "agents": [{ "agentName": a }] });
    }
    let payload = URL_SAFE_NO_PAD.encode(serde_json::to_vec(&claims)?);
    let signing = format!("{header}.{payload}");
    let mut mac = Hmac::<Sha256>::new_from_slice(api_secret.as_bytes())?;
    mac.update(signing.as_bytes());
    let sig = URL_SAFE_NO_PAD.encode(mac.finalize().into_bytes());
    Ok(format!("{signing}.{sig}"))
}

#[cfg(test)]
mod tests {
    use super::*;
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
