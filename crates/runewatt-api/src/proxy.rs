//! Behind a reverse proxy (`tailscale serve`, Caddy, nginx), every request arrives from the
//! proxy. Its address is no use for banning wrong passwords, for the activity log, or for
//! telling local webhooks from the rest: one visitor's mistakes would ban everyone, and anyone
//! the proxy lets in would count as local.
//!
//! So for a request from a trusted proxy (Settings › Network › Trusted proxies, `trusted_proxies`
//! in the core config, read at each request), the visitor is the address the proxy put in
//! `X-Forwarded-For`: the rightmost one that isn't itself a trusted proxy. Addresses to its left
//! were sent by the visitor and can't be believed. Requests from anywhere else are left alone,
//! so nobody can claim another address by sending the header themselves.

use axum::extract::{ConnectInfo, Request};
use axum::http::HeaderMap;
use axum::middleware::Next;
use axum::response::Response;
use parking_lot::RwLock;
use runewatt_core::config::CoreConfig;
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;

/// An address or a network (`10.0.0.0/8`, `fd7a:115c:a1e0::/48`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Net {
    addr: IpAddr,
    prefix: u8,
}

impl Net {
    pub fn parse(s: &str) -> Option<Self> {
        let (a, p) = s.trim().split_once('/').map_or((s.trim(), None), |(a, p)| (a, Some(p)));
        let addr: IpAddr = a.parse().ok()?;
        let max = if addr.is_ipv4() { 32 } else { 128 };
        let prefix = match p {
            Some(p) => p.parse::<u8>().ok().filter(|&p| p <= max)?,
            None => max,
        };
        Some(Self { addr, prefix })
    }

    pub fn contains(&self, ip: IpAddr) -> bool {
        let ip = canonical(ip);
        match (canonical(self.addr), ip) {
            (IpAddr::V4(n), IpAddr::V4(i)) => {
                let mask = u32::MAX.checked_shl(32 - u32::from(self.prefix)).unwrap_or(0);
                u32::from(n) & mask == u32::from(i) & mask
            }
            (IpAddr::V6(n), IpAddr::V6(i)) => {
                let mask = u128::MAX.checked_shl(128 - u32::from(self.prefix)).unwrap_or(0);
                u128::from(n) & mask == u128::from(i) & mask
            }
            _ => false,
        }
    }
}

impl std::fmt::Display for Net {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let max = if self.addr.is_ipv4() { 32 } else { 128 };
        if self.prefix == max { write!(f, "{}", self.addr) } else { write!(f, "{}/{}", self.addr, self.prefix) }
    }
}

/// `::ffff:127.0.0.1` is 127.0.0.1.
fn canonical(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V6(v6) => v6.to_ipv4_mapped().map_or(ip, IpAddr::V4),
        v4 => v4,
    }
}

/// The visitor behind `peer`, when `peer` is a trusted proxy that said who it was.
pub fn visitor(peer: IpAddr, headers: &HeaderMap, trusted: &[Net]) -> Option<IpAddr> {
    let trusts = |ip: IpAddr| trusted.iter().any(|n| n.contains(ip));
    if !trusts(peer) {
        return None;
    }
    let mut chain: Vec<IpAddr> = Vec::new();
    for v in headers.get_all("x-forwarded-for") {
        for part in v.to_str().ok()?.split(',') {
            chain.push(forwarded_ip(part.trim())?);
        }
    }
    // Rightmost first: the first address no trusted proxy vouches for is the visitor. If every
    // one is a trusted proxy, the visitor is the first of them.
    chain.iter().rev().copied().find(|ip| !trusts(*ip)).or_else(|| chain.first().copied()).map(canonical)
}

/// An address as proxies write it: `1.2.3.4`, `1.2.3.4:5678`, `2001:db8::1` or `[2001:db8::1]:80`.
fn forwarded_ip(s: &str) -> Option<IpAddr> {
    if let Ok(ip) = s.parse() {
        return Some(ip);
    }
    if let Some(rest) = s.strip_prefix('[') {
        return rest.split_once(']')?.0.parse().ok();
    }
    s.parse::<SocketAddr>().ok().map(|a| a.ip())
}

/// The trusted proxies in the core config; ones that don't parse (the setting checks them) are
/// skipped.
pub fn trusted(config: &CoreConfig) -> Vec<Net> {
    config.trusted_proxies.iter().filter_map(|s| Net::parse(s)).collect()
}

/// The first address on this machine or the local network that sent a request saying it was
/// forwarded for someone else (`X-Forwarded-For`) without being a trusted proxy.
static UNLISTED_PROXY: std::sync::OnceLock<IpAddr> = std::sync::OnceLock::new();

/// A proxy Runewatt seems to be behind that isn't among `trusted`: everyone it lets in is seen
/// at its address, so one stranger's wrong passwords ban everyone, and local-only webhooks
/// take the internet (v0.4 review). Settings › Home › Addresses says so.
pub fn unlisted_proxy(trusted: &[Net]) -> Option<IpAddr> {
    UNLISTED_PROXY.get().copied().filter(|ip| !trusted.iter().any(|n| n.contains(*ip)))
}

/// Whether `peer` sending `X-Forwarded-For` looks like a proxy: it's on this machine or the
/// local network (anywhere else, a header anyone can send says nothing).
fn proxy_like(peer: IpAddr) -> bool {
    match canonical(peer) {
        IpAddr::V4(v4) => v4.is_loopback() || v4.is_private() || v4.is_link_local(),
        IpAddr::V6(v6) => v6.is_loopback() || v6.is_unique_local() || v6.is_unicast_link_local(),
    }
}

/// Middleware: a request through a trusted proxy is seen as coming from its visitor.
pub async fn from_visitor(config: Arc<RwLock<CoreConfig>>, mut req: Request, next: Next) -> Response {
    let peer = req.extensions().get::<ConnectInfo<SocketAddr>>().map(|c| c.0);
    if let Some(peer) = peer {
        let nets = trusted(&config.read());
        if !nets.is_empty()
            && let Some(ip) = visitor(peer.ip(), req.headers(), &nets)
        {
            req.extensions_mut().insert(ConnectInfo(SocketAddr::new(ip, peer.port())));
        } else if UNLISTED_PROXY.get().is_none()
            && req.headers().contains_key("x-forwarded-for")
            && proxy_like(peer.ip())
            && !nets.iter().any(|n| n.contains(peer.ip()))
            && UNLISTED_PROXY.set(canonical(peer.ip())).is_ok()
        {
            let ip = canonical(peer.ip());
            tracing::warn!(
                proxy = %ip,
                "requests are being forwarded through {ip}, which isn't among Trusted proxies: until you add {ip} \
                 under Settings › Home › Addresses, everyone it lets in counts as being at {ip}"
            );
        }
    }
    next.run(req).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderValue;

    fn nets(s: &[&str]) -> Vec<Net> {
        s.iter().map(|n| Net::parse(n).unwrap()).collect()
    }

    fn xff(values: &[&str]) -> HeaderMap {
        let mut h = HeaderMap::new();
        for v in values {
            h.append("x-forwarded-for", HeaderValue::from_str(v).unwrap());
        }
        h
    }

    fn ip(s: &str) -> IpAddr {
        s.parse().unwrap()
    }

    #[test]
    fn networks() {
        let n = Net::parse("172.18.0.0/16").unwrap();
        assert!(n.contains(ip("172.18.5.9")));
        assert!(!n.contains(ip("172.19.0.1")));
        assert!(Net::parse("127.0.0.1").unwrap().contains(ip("::ffff:127.0.0.1")));
        assert!(Net::parse("fd7a:115c:a1e0::/48").unwrap().contains(ip("fd7a:115c:a1e0::53")));
        assert!(Net::parse("0.0.0.0/0").unwrap().contains(ip("8.8.8.8")));
        assert!(!Net::parse("0.0.0.0/0").unwrap().contains(ip("::1")));
        assert_eq!(Net::parse("10.0.0.0/33"), None);
        assert_eq!(Net::parse("nope"), None);
        assert_eq!(Net::parse("10.1.0.0/16").unwrap().to_string(), "10.1.0.0/16");
        assert_eq!(Net::parse("::1").unwrap().to_string(), "::1");
    }

    #[test]
    fn the_visitor_is_who_the_trusted_proxy_says() {
        let t = nets(&["127.0.0.1", "::1"]);
        assert_eq!(visitor(ip("127.0.0.1"), &xff(&["100.101.102.103"]), &t), Some(ip("100.101.102.103")));
        assert_eq!(visitor(ip("::1"), &xff(&["[fd7a:115c:a1e0::9]:51234"]), &t), Some(ip("fd7a:115c:a1e0::9")));
        // What the visitor wrote themselves is to the left, and isn't believed.
        assert_eq!(visitor(ip("127.0.0.1"), &xff(&["10.9.9.9, 100.64.0.7"]), &t), Some(ip("100.64.0.7")));
        assert_eq!(visitor(ip("127.0.0.1"), &xff(&["10.9.9.9", "100.64.0.7"]), &t), Some(ip("100.64.0.7")));
        // Proxies in a row.
        let two = nets(&["127.0.0.1", "172.18.0.0/16"]);
        assert_eq!(visitor(ip("127.0.0.1"), &xff(&["203.0.113.5, 172.18.0.4"]), &two), Some(ip("203.0.113.5")));
    }

    #[test]
    fn only_nearby_senders_look_like_proxies() {
        for p in ["127.0.0.1", "::1", "::ffff:127.0.0.1", "172.17.0.1", "192.168.1.2", "fd7a:115c:a1e0::1"] {
            assert!(proxy_like(ip(p)), "{p}");
        }
        for p in ["8.8.8.8", "2001:db8::1"] {
            assert!(!proxy_like(ip(p)), "{p}");
        }
    }

    #[test]
    fn nobody_else_can_claim_an_address() {
        let t = nets(&["127.0.0.1"]);
        assert_eq!(visitor(ip("192.168.1.50"), &xff(&["127.0.0.1"]), &t), None);
        assert_eq!(visitor(ip("192.168.1.50"), &xff(&["10.0.0.1"]), &[]), None);
        // A proxy that didn't say, or said nonsense: the proxy it stays.
        assert_eq!(visitor(ip("127.0.0.1"), &HeaderMap::new(), &t), None);
        assert_eq!(visitor(ip("127.0.0.1"), &xff(&["unknown"]), &t), None);
    }
}
