//! Simple in-memory rate limits for the doors anyone can knock on: login,
//! signup and the careers page. Kept per server process, which is enough for
//! one or a few servers; a shared store can replace it later.

use crate::error::ApiError;
use crate::state::AppState;
use axum::extract::{ConnectInfo, FromRequestParts};
use axum::http::request::Parts;
use std::collections::{HashMap, VecDeque};
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Clone, Default)]
pub struct RateLimiter {
    inner: Arc<Mutex<HashMap<String, VecDeque<Instant>>>>,
}

impl RateLimiter {
    /// Record one try for `key`. Refuses once `max` tries fall inside `window`.
    pub fn hit(&self, key: &str, max: usize, window: Duration) -> Result<(), ApiError> {
        let now = Instant::now();
        let mut m = self.inner.lock().unwrap();
        if m.len() > 100_000 {
            m.retain(|_, q| q.back().map(|t| now.duration_since(*t) < Duration::from_secs(3600)).unwrap_or(false));
        }
        let q = m.entry(key.to_string()).or_default();
        while q.front().map(|t| now.duration_since(*t) >= window).unwrap_or(false) {
            q.pop_front();
        }
        if q.len() >= max {
            return Err(ApiError::new(axum::http::StatusCode::TOO_MANY_REQUESTS, "rate_limited", "Too many tries. Please wait a few minutes and try again."));
        }
        q.push_back(now);
        Ok(())
    }

    pub fn clear(&self, key: &str) {
        self.inner.lock().unwrap().remove(key);
    }
}

/// The caller's address: the socket address, or the first X-Forwarded-For
/// entry when the server is told it sits behind a proxy it trusts.
pub struct ClientIp(pub String);

impl FromRequestParts<AppState> for ClientIp {
    type Rejection = ApiError;
    async fn from_request_parts(parts: &mut Parts, st: &AppState) -> Result<Self, Self::Rejection> {
        if st.settings.trust_proxy_headers {
            if let Some(v) = parts.headers.get("x-forwarded-for").and_then(|v| v.to_str().ok()) {
                if let Some(first) = v.split(',').next().map(str::trim).filter(|s| !s.is_empty()) {
                    return Ok(ClientIp(first.to_string()));
                }
            }
        }
        let ip = parts.extensions.get::<ConnectInfo<SocketAddr>>().map(|c| c.0.ip().to_string()).unwrap_or_else(|| "unknown".into());
        Ok(ClientIp(ip))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn limits_and_clears() {
        let l = RateLimiter::default();
        for _ in 0..3 { l.hit("k", 3, Duration::from_secs(60)).unwrap(); }
        assert!(l.hit("k", 3, Duration::from_secs(60)).is_err());
        assert!(l.hit("other", 3, Duration::from_secs(60)).is_ok());
        l.clear("k");
        assert!(l.hit("k", 3, Duration::from_secs(60)).is_ok());
    }
}
