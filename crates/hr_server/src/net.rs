//! Guards for addresses the server connects to on a company's behalf
//! (webhooks, inboxes). On the hosted service a company must not be able to
//! point the server at its own internal network, so private and loopback
//! addresses are refused unless `allow_private_network` is set, which a
//! self-hosted install may want (for n8n on the same machine, say).

use anyhow::{anyhow, Result};
use std::net::IpAddr;

pub fn is_private(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v) => {
            v.is_private() || v.is_loopback() || v.is_link_local() || v.is_unspecified() || v.is_broadcast()
                || v.octets()[0] == 100 && (64..128).contains(&v.octets()[1]) // carrier-grade NAT
                || v.octets()[0] == 0
        }
        IpAddr::V6(v) => {
            v.is_loopback() || v.is_unspecified()
                || (v.segments()[0] & 0xfe00) == 0xfc00 // unique local
                || (v.segments()[0] & 0xffc0) == 0xfe80 // link local
                || v.to_ipv4_mapped().map(|m| is_private(IpAddr::V4(m))).unwrap_or(false)
        }
    }
}

/// Resolve `host` and refuse it if any address is private, unless allowed.
pub async fn check_host(host: &str, port: u16, allow_private: bool) -> Result<()> {
    if allow_private {
        return Ok(());
    }
    let host = host.trim_start_matches('[').trim_end_matches(']');
    let addrs: Vec<_> = tokio::net::lookup_host((host, port)).await.map_err(|e| anyhow!("can't find {host}: {e}"))?.collect();
    if addrs.is_empty() {
        return Err(anyhow!("can't find {host}"));
    }
    if addrs.iter().any(|a| is_private(a.ip())) {
        return Err(anyhow!("{host} is a private network address, which this server doesn't connect to"));
    }
    Ok(())
}

/// A DNS resolver for the server's outgoing web requests that refuses
/// private addresses at the moment of connecting. Checking a host name once
/// and connecting later is not enough: a hostile DNS server can answer with
/// a public address for the check and 127.0.0.1 a second later.
pub struct GuardedResolver {
    pub allow_private: bool,
}

impl reqwest::dns::Resolve for GuardedResolver {
    fn resolve(&self, name: reqwest::dns::Name) -> reqwest::dns::Resolving {
        let allow = self.allow_private;
        let host = name.as_str().to_string();
        Box::pin(async move {
            let addrs: Vec<std::net::SocketAddr> = tokio::net::lookup_host((host.as_str(), 0)).await?.collect();
            let ok: Vec<std::net::SocketAddr> = addrs.into_iter().filter(|a| allow || !is_private(a.ip())).collect();
            if ok.is_empty() {
                return Err(format!("{host} is a private network address, which this server doesn't connect to").into());
            }
            Ok(Box::new(ok.into_iter()) as reqwest::dns::Addrs)
        })
    }
}

/// Host and port of an http(s) URL.
pub fn url_host(url: &str) -> Result<(String, u16)> {
    let (scheme, rest) = url.split_once("://").ok_or_else(|| anyhow!("not a web address"))?;
    let default = match scheme { "https" => 443, "http" => 80, _ => return Err(anyhow!("address must start with http:// or https://")) };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.contains('@') {
        return Err(anyhow!("address must not contain a user name"));
    }
    let (host, port) = if let Some(end) = authority.strip_prefix('[').and_then(|a| a.find(']').map(|i| (a, i))) {
        let (a, i) = end;
        let port = a[i + 1..].strip_prefix(':').and_then(|p| p.parse().ok()).unwrap_or(default);
        (a[..i].to_string(), port)
    } else if let Some((h, p)) = authority.rsplit_once(':') {
        (h.to_string(), p.parse().map_err(|_| anyhow!("bad port"))?)
    } else {
        (authority.to_string(), default)
    };
    if host.is_empty() {
        return Err(anyhow!("address has no host"));
    }
    Ok((host, port))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn private_ranges() {
        for ip in ["127.0.0.1", "10.1.2.3", "192.168.0.5", "172.16.9.9", "169.254.169.254", "100.64.0.1", "::1", "fd00::1", "::ffff:10.0.0.1"] {
            assert!(is_private(ip.parse().unwrap()), "{ip}");
        }
        for ip in ["8.8.8.8", "1.1.1.1", "2606:4700::1111"] {
            assert!(!is_private(ip.parse().unwrap()), "{ip}");
        }
    }
    #[test]
    fn hosts() {
        assert_eq!(url_host("https://hooks.example.com/x?y").unwrap(), ("hooks.example.com".into(), 443));
        assert_eq!(url_host("http://n8n.local:5678/webhook/1").unwrap(), ("n8n.local".into(), 5678));
        assert_eq!(url_host("http://[::1]:8080/").unwrap(), ("::1".into(), 8080));
        assert!(url_host("ftp://x").is_err());
        assert!(url_host("https://user@evil.com").is_err());
    }
    #[tokio::test]
    async fn resolver_refuses_private_addresses_at_connect_time() {
        // A web server on this machine that the guarded client must not reach.
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = l.local_addr().unwrap().port();
        tokio::spawn(async move { loop { let _ = l.accept().await; } });
        let guarded = reqwest::Client::builder().dns_resolver(std::sync::Arc::new(GuardedResolver { allow_private: false })).build().unwrap();
        let err = guarded.get(format!("http://localhost:{port}/")).timeout(std::time::Duration::from_secs(3)).send().await.unwrap_err();
        assert!(format!("{err:?}").contains("private network"), "{err:?}");
        let open = reqwest::Client::builder().dns_resolver(std::sync::Arc::new(GuardedResolver { allow_private: true })).build().unwrap();
        let r = open.get(format!("http://localhost:{port}/")).timeout(std::time::Duration::from_millis(300)).send().await;
        assert!(!format!("{r:?}").contains("private network"));
    }

    #[tokio::test]
    async fn refuses_loopback() {
        assert!(check_host("localhost", 80, false).await.is_err());
        assert!(check_host("localhost", 80, true).await.is_ok());
    }
}
