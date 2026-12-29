//! Time-based one-time codes (RFC 6238 with HMAC-SHA1, 6 digits, 30 seconds),
//! the kind Google Authenticator, Microsoft Authenticator and 1Password show.

use hmac::{Hmac, Mac};
use rand::RngCore;
use sha1::Sha1;

const ALPHABET: &[u8; 32] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";

pub fn base32(bytes: &[u8]) -> String {
    let mut out = String::new();
    let (mut buf, mut bits) = (0u32, 0u32);
    for &b in bytes {
        buf = (buf << 8) | b as u32;
        bits += 8;
        while bits >= 5 {
            out.push(ALPHABET[((buf >> (bits - 5)) & 31) as usize] as char);
            bits -= 5;
        }
    }
    if bits > 0 { out.push(ALPHABET[((buf << (5 - bits)) & 31) as usize] as char); }
    out
}

pub fn unbase32(s: &str) -> Option<Vec<u8>> {
    let mut out = vec![];
    let (mut buf, mut bits) = (0u32, 0u32);
    for c in s.chars().filter(|c| !c.is_whitespace() && *c != '=') {
        let v = ALPHABET.iter().position(|&a| a as char == c.to_ascii_uppercase())? as u32;
        buf = (buf << 5) | v;
        bits += 5;
        if bits >= 8 {
            out.push((buf >> (bits - 8)) as u8);
            bits -= 8;
        }
    }
    Some(out)
}

/// A new 160-bit secret, as base32.
pub fn new_secret() -> String {
    let mut b = [0u8; 20];
    rand::thread_rng().fill_bytes(&mut b);
    base32(&b)
}

pub fn step_now() -> u64 { (chrono::Utc::now().timestamp().max(0) as u64) / 30 }

pub fn code_at(secret: &[u8], step: u64) -> String {
    let mut mac = Hmac::<Sha1>::new_from_slice(secret).expect("any key length");
    mac.update(&step.to_be_bytes());
    let h = mac.finalize().into_bytes();
    let off = (h[19] & 0x0f) as usize;
    let n = u32::from_be_bytes([h[off] & 0x7f, h[off + 1], h[off + 2], h[off + 3]]) % 1_000_000;
    format!("{n:06}")
}

/// The step a code belongs to, allowing one step of clock drift either way,
/// and never a step at or before `last_used` (so a code works only once).
pub fn check(secret_b32: &str, code: &str, now: u64, last_used: u64) -> Option<u64> {
    let code: String = code.chars().filter(|c| c.is_ascii_digit()).collect();
    if code.len() != 6 { return None; }
    let secret = unbase32(secret_b32)?;
    let mut found = None;
    for step in [now.saturating_sub(1), now, now + 1] {
        // Compare every candidate so the time taken doesn't depend on which matched.
        let ok = constant_eq(code_at(&secret, step).as_bytes(), code.as_bytes());
        if ok && step > last_used && found.is_none() { found = Some(step); }
    }
    found
}

fn constant_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// The link an authenticator app reads from a QR code.
pub fn otpauth_url(issuer: &str, account: &str, secret_b32: &str) -> String {
    let enc = |s: &str| url::form_urlencoded::byte_serialize(s.as_bytes()).collect::<String>().replace('+', "%20");
    format!("otpauth://totp/{}:{}?secret={secret_b32}&issuer={}&algorithm=SHA1&digits=6&period=30", enc(issuer), enc(account), enc(issuer))
}

/// Ten recovery codes like "k7qm-3xvp-tn", each usable once.
pub fn recovery_codes() -> Vec<String> {
    const A: &[u8] = b"abcdefghjkmnpqrstuvwxyz23456789";
    let mut rng = rand::thread_rng();
    (0..10).map(|_| {
        let s: String = (0..10).map(|_| A[(rng.next_u32() as usize) % A.len()] as char).collect();
        format!("{}-{}-{}", &s[0..4], &s[4..8], &s[8..10])
    }).collect()
}

pub fn normalise_recovery(c: &str) -> String {
    c.chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>().to_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rfc_6238_vectors() {
        // RFC 6238 appendix B, SHA-1 key "12345678901234567890", last 6 digits.
        let k = b"12345678901234567890";
        assert_eq!(code_at(k, 59 / 30), "287082");
        assert_eq!(code_at(k, 1111111109 / 30), "081804");
        assert_eq!(code_at(k, 1234567890 / 30), "005924");
        assert_eq!(code_at(k, 2000000000 / 30), "279037");
    }

    #[test]
    fn codes_work_once_and_near_now_only() {
        let s = new_secret();
        assert_eq!(unbase32(&s).unwrap().len(), 20);
        let now = 1_000_000;
        let c = code_at(&unbase32(&s).unwrap(), now);
        assert_eq!(check(&s, &c, now, 0), Some(now));
        assert_eq!(check(&s, &format!("{} {}", &c[..3], &c[3..]), now, 0), Some(now));
        assert_eq!(check(&s, &c, now, now), None, "already used");
        assert_eq!(check(&s, &c, now + 5, 0), None, "too old");
        assert_eq!(check(&s, "12345", now, 0), None);
        assert!(otpauth_url("ManthanHR", "a b@x.com", &s).starts_with("otpauth://totp/ManthanHR:a%20b%40x.com?secret="));
        let r = recovery_codes();
        assert_eq!(r.len(), 10);
        assert_eq!(normalise_recovery(&r[0].to_uppercase()).len(), 10);
    }
}
