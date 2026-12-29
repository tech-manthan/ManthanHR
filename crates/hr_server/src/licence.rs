//! Licences for self-hosted servers.
//!
//! A licence is `MHR1.<payload>.<signature>`, both parts base64url. The
//! payload is JSON: who it's for, the plan, and until when. It is signed
//! with an Ed25519 private key that only the seller keeps; each server
//! checks it with the matching public key (`licence_public_key`). Make a
//! key pair with `hr-server licence keygen` and a licence with
//! `hr-server licence sign`.
//!
//! A valid licence puts every company on this server on the licence's
//! plan. An expired or broken one, when `licence_required` is set, puts
//! them on the lapsed plan. Like any software a company runs itself, this
//! is a check an operator with access to the code could remove; it keeps
//! honest customers on the plan they paid for.

use anyhow::{anyhow, bail, Context, Result};
use base64::engine::general_purpose::URL_SAFE_NO_PAD as B64;
use base64::Engine;
use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Licence {
    pub licensee: String,
    pub plan: String,
    /// The last day it works, as YYYY-MM-DD.
    pub expires: chrono::NaiveDate,
    pub issued: chrono::NaiveDate,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub enum Status {
    /// No licence set.
    None,
    Valid(Licence),
    Expired(Licence),
    Invalid(String),
}

pub fn keygen() -> (String, String) {
    let sk = SigningKey::generate(&mut rand::rngs::OsRng);
    (B64.encode(sk.to_bytes()), B64.encode(sk.verifying_key().to_bytes()))
}

pub fn sign(private_key: &str, l: &Licence) -> Result<String> {
    let bytes: [u8; 32] = B64.decode(private_key.trim()).context("the private key isn't base64")?.try_into().map_err(|_| anyhow!("the private key must be 32 bytes"))?;
    let sk = SigningKey::from_bytes(&bytes);
    let payload = B64.encode(serde_json::to_vec(l)?);
    let msg = format!("MHR1.{payload}");
    let sig = sk.sign(msg.as_bytes());
    Ok(format!("{msg}.{}", B64.encode(sig.to_bytes())))
}

pub fn verify(public_key: &str, licence: &str, today: chrono::NaiveDate) -> Status {
    let licence = licence.trim();
    if licence.is_empty() { return Status::None; }
    match check(public_key, licence) {
        Ok(l) if l.expires >= today => Status::Valid(l),
        Ok(l) => Status::Expired(l),
        Err(e) => Status::Invalid(e.to_string()),
    }
}

fn check(public_key: &str, licence: &str) -> Result<Licence> {
    if licence.len() > 4000 { bail!("the licence is too long"); }
    let pk: [u8; 32] = B64.decode(public_key.trim()).context("the server's licence public key isn't set or isn't base64")?
        .try_into().map_err(|_| anyhow!("the licence public key must be 32 bytes"))?;
    let vk = VerifyingKey::from_bytes(&pk).map_err(|_| anyhow!("the licence public key isn't valid"))?;
    let mut parts = licence.split('.');
    let (Some("MHR1"), Some(payload), Some(sig), None) = (parts.next(), parts.next(), parts.next(), parts.next()) else { bail!("this isn't a ManthanHR licence") };
    let sig: [u8; 64] = B64.decode(sig).context("the signature isn't base64")?.try_into().map_err(|_| anyhow!("the signature is the wrong size"))?;
    vk.verify(format!("MHR1.{payload}").as_bytes(), &Signature::from_bytes(&sig)).map_err(|_| anyhow!("the licence's signature doesn't match"))?;
    let l: Licence = serde_json::from_slice(&B64.decode(payload).context("the licence isn't base64")?).context("the licence's contents are unreadable")?;
    Ok(l)
}

pub fn status(s: &crate::config::Settings) -> Status {
    verify(&s.licence_public_key, &s.licence_key, chrono::Utc::now().date_naive())
}

/// Put every company on the plan the licence allows. Runs at start and
/// every few minutes, so an expiry takes effect without a restart.
pub async fn apply(st: &crate::state::AppState) -> Result<()> {
    let plan = match status(&st.settings) {
        Status::Valid(l) => l.plan,
        Status::None if !st.settings.licence_required => return Ok(()),
        Status::None | Status::Expired(_) | Status::Invalid(_) => st.settings.lapsed_plan.clone(),
    };
    sqlx::query("UPDATE orgs SET plan=$1 WHERE plan <> $1").bind(&plan).execute(&st.pool).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn licences_sign_check_and_expire() {
        let (sk, pk) = keygen();
        let l = Licence { licensee: "Acme Pvt Ltd".into(), plan: "growth".into(), expires: "2027-12-31".parse().unwrap(), issued: "2026-12-29".parse().unwrap() };
        let key = sign(&sk, &l).unwrap();
        assert_eq!(verify(&pk, &key, "2027-06-01".parse().unwrap()), Status::Valid(l.clone()));
        assert_eq!(verify(&pk, &key, "2028-01-01".parse().unwrap()), Status::Expired(l.clone()));
        // A changed payload fails, and so does another seller's key.
        let mut bits: Vec<&str> = key.split('.').collect();
        let forged = B64.encode(serde_json::to_vec(&Licence { plan: "enterprise".into(), ..l.clone() }).unwrap());
        bits[1] = &forged;
        assert!(matches!(verify(&pk, &bits.join("."), "2027-06-01".parse().unwrap()), Status::Invalid(_)));
        let (_, other) = keygen();
        assert!(matches!(verify(&other, &key, "2027-06-01".parse().unwrap()), Status::Invalid(_)));
        assert_eq!(verify(&pk, "", "2027-06-01".parse().unwrap()), Status::None);
    }
}
