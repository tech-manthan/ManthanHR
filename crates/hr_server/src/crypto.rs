//! Encryption for secrets stored in the database (inbox passwords and the
//! like), with AES-256-GCM and the server's secret key.

use aes_gcm::aead::{Aead, KeyInit, OsRng};
use aes_gcm::{AeadCore, Aes256Gcm, Key, Nonce};
use anyhow::{anyhow, Result};
use base64::{engine::general_purpose::STANDARD as B64, Engine};

pub fn encrypt(key: &[u8; 32], plain: &str) -> Result<String> {
    let cipher = Aes256Gcm::new(Key::<Aes256Gcm>::from_slice(key));
    let nonce = Aes256Gcm::generate_nonce(&mut OsRng);
    let ct = cipher.encrypt(&nonce, plain.as_bytes()).map_err(|_| anyhow!("encrypt failed"))?;
    let mut out = nonce.to_vec();
    out.extend(ct);
    Ok(format!("enc:v1:{}", B64.encode(out)))
}

pub fn decrypt(key: &[u8; 32], sealed: &str) -> Result<String> {
    let raw = sealed.strip_prefix("enc:v1:").ok_or_else(|| anyhow!("not an encrypted value"))?;
    let bytes = B64.decode(raw)?;
    if bytes.len() < 13 {
        return Err(anyhow!("encrypted value too short"));
    }
    let (nonce, ct) = bytes.split_at(12);
    let cipher = Aes256Gcm::new(Key::<Aes256Gcm>::from_slice(key));
    let plain = cipher.decrypt(Nonce::from_slice(nonce), ct).map_err(|_| anyhow!("decrypt failed (wrong key?)"))?;
    Ok(String::from_utf8(plain)?)
}

#[cfg(test)]
mod tests {
    #[test]
    fn round_trip() {
        let key = [7u8; 32];
        let s = super::encrypt(&key, "app-password").unwrap();
        assert!(s.starts_with("enc:v1:") && !s.contains("app-password"));
        assert_eq!(super::decrypt(&key, &s).unwrap(), "app-password");
        assert!(super::decrypt(&[8u8; 32], &s).is_err());
    }
}
