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
            let o = v.octets();
            v.is_private() || v.is_loopback() || v.is_link_local() || v.is_unspecified() || v.is_broadcast()
                || v.is_multicast()
                || o[0] == 0
                || o[0] == 100 && (64..128).contains(&o[1]) // carrier-grade NAT
                || o[0] == 192 && o[1] == 0 && o[2] == 0 // IETF protocol assignments
                || o[0] == 198 && (o[1] == 18 || o[1] == 19) // network benchmarking
                || o[0] >= 240 // reserved
        }
        IpAddr::V6(v) => {
            let s = v.segments();
            v.is_loopback() || v.is_unspecified() || v.is_multicast()
                || (s[0] & 0xfe00) == 0xfc00 // unique local
                || (s[0] & 0xffc0) == 0xfe80 // link local
                || (s[0] & 0xffc0) == 0xfec0 // old site local
                || v.to_ipv4_mapped().map(|m| is_private(IpAddr::V4(m))).unwrap_or(false)
                // An IPv4 address hidden inside IPv6: NAT64 (64:ff9b::/96),
                // 6to4 (2002::/16) and the old "compatible" form (::a.b.c.d).
                || (s[0] == 0x64 && s[1] == 0xff9b && s[2..6] == [0, 0, 0, 0])
                    && is_private(IpAddr::V4(std::net::Ipv4Addr::new((s[6] >> 8) as u8, s[6] as u8, (s[7] >> 8) as u8, s[7] as u8)))
                || s[0] == 0x2002 && is_private(IpAddr::V4(std::net::Ipv4Addr::new((s[1] >> 8) as u8, s[1] as u8, (s[2] >> 8) as u8, s[2] as u8)))
                || (s[0..6] == [0, 0, 0, 0, 0, 0])
                    && is_private(IpAddr::V4(std::net::Ipv4Addr::new((s[6] >> 8) as u8, s[6] as u8, (s[7] >> 8) as u8, s[7] as u8)))
        }
    }
}

/// Look `host` up once, refuse private addresses unless allowed, and give
/// back the address to connect to. Connecting to exactly this address (not
/// the name again) means DNS can't switch it to an internal one in between.
pub async fn resolve_checked(host: &str, port: u16, allow_private: bool) -> Result<std::net::SocketAddr> {
    let host = host.trim_start_matches('[').trim_end_matches(']');
    let addrs: Vec<std::net::SocketAddr> = tokio::net::lookup_host((host, port)).await.map_err(|e| anyhow!("can't find {host}: {e}"))?.collect();
    if addrs.is_empty() {
        return Err(anyhow!("can't find {host}"));
    }
    if !allow_private && addrs.iter().any(|a| is_private(a.ip())) {
        return Err(anyhow!("{host} is a private network address, which this server doesn't connect to"));
    }
    Ok(addrs[0])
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
    fn odd_ways_of_writing_internal_addresses_are_caught() {
        for a in ["127.0.0.1", "0.0.0.0", "169.254.169.254", "100.64.0.1", "198.18.0.1", "224.0.0.1", "255.255.255.255", "240.0.0.1",
                  "::1", "::", "fd00::1", "fe80::1", "fec0::1", "ff02::1", "::ffff:127.0.0.1", "::ffff:10.0.0.1",
                  "64:ff9b::7f00:1", "2002:7f00:1::", "2002:a9fe:a9fe::", "::127.0.0.1"] {
            assert!(is_private(a.parse().unwrap()), "{a}");
        }
        for a in ["8.8.8.8", "1.1.1.1", "2606:4700:4700::1111", "64:ff9b::808:808", "2002:808:808::"] {
            assert!(!is_private(a.parse().unwrap()), "{a}");
        }
    }

    #[tokio::test]
    async fn number_tricks_for_localhost_are_refused() {
        // These all mean 127.0.0.1 to the system's address lookup.
        for h in ["2130706433", "0x7f000001", "0177.0.0.1", "127.1", "0x7f.1"] {
            assert!(resolve_checked(h, 80, false).await.is_err(), "{h}");
        }
        assert!(resolve_checked("127.0.0.1", 80, true).await.is_ok());
    }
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
