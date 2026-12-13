//! The backend interface behind a [`LanSession`](crate::LanSession).
//!
//! Capability and safety checks happen in the session *before* a backend is
//! reached; backends receive an already-checked address to connect to. TLS
//! pins are checked by the backend right after the handshake and before any
//! request byte is sent ([`PinCheck`]), so a swapped device never sees the
//! plugin's credentials.

use crate::policy::norm_fp;
use crate::types::{HttpRequest, HttpResponse, LanError, MdnsService, SsdpResponse, TlsOptions};
use sha2::{Digest, Sha256};
use std::net::IpAddr;
use std::time::Duration;

/// A client certificate and key from the host keystore. The key never
/// reaches the plugin; only the backend uses it for the TLS handshake.
#[derive(Clone)]
pub struct Identity {
    pub cert_pem: String,
    pub key_pem: String,
}

/// The server certificate's SHA-256 (hex) a connection observed.
pub type PeerFingerprint = Option<String>;

/// What the presented server certificate must match, checked by the backend
/// after the handshake and before anything is written.
#[derive(Debug, Clone)]
pub enum PinCheck {
    /// No pin: chain/hostname rules of the trust mode only.
    None,
    /// `trust: cert-sha256(want)`.
    Exact { target: String, want: String },
    /// `trust: trust-on-first-use` with an existing pin.
    Pinned { target: String, pinned: String },
}

impl PinCheck {
    pub fn verify(&self, seen: &str) -> Result<(), LanError> {
        match self {
            PinCheck::None => Ok(()),
            PinCheck::Exact { target, want } => {
                if norm_fp(seen) == norm_fp(want) {
                    Ok(())
                } else {
                    Err(LanError::Denied(format!("{target} presented certificate {seen}, expected {want}")))
                }
            }
            PinCheck::Pinned { target, pinned } => {
                if norm_fp(seen) == norm_fp(pinned) {
                    Ok(())
                } else {
                    Err(LanError::Denied(format!(
                        "{target} certificate changed (pinned {}..., got {}...); if you replaced the device, clear its pin",
                        &pinned[..12.min(pinned.len())],
                        &seen[..12.min(seen.len())]
                    )))
                }
            }
        }
    }
}

pub trait Network: Send {
    fn resolve(&mut self, host: &str) -> Result<Vec<IpAddr>, LanError>;
    /// `lan` is Some for http-local.fetch (None = an internet `http.fetch`).
    /// `ip` is the checked address to connect to. `pin` is verified before
    /// the request is sent. Returns the fingerprint seen (https only).
    fn fetch(
        &mut self,
        req: &HttpRequest,
        lan: Option<&TlsOptions>,
        ip: Option<IpAddr>,
        pin: &PinCheck,
    ) -> Result<(HttpResponse, PeerFingerprint), LanError>;
    #[allow(clippy::too_many_arguments, reason = "each connection option is its own argument")]
    fn tcp_connect(
        &mut self,
        host: &str,
        ip: IpAddr,
        port: u16,
        tls: Option<&TlsOptions>,
        identity: Option<&Identity>,
        pin: &PinCheck,
        timeout: Duration,
    ) -> Result<(Box<dyn Stream>, PeerFingerprint), LanError>;
    fn browse_mdns(&mut self, service_type: &str, timeout: Duration) -> Vec<MdnsService>;
    fn search_ssdp(&mut self, search_target: &str, timeout: Duration) -> Vec<SsdpResponse>;
    fn send_wol(&mut self, mac: [u8; 6]) -> Result<(), LanError>;
    /// Bind a listening socket on `port` (all LAN interfaces).
    fn listen(&mut self, _port: u16) -> Result<Box<dyn Acceptor>, LanError> {
        Err(LanError::Unavailable("listening isn't supported by this network backend".into()))
    }
    /// Publish (or replace, by type + instance) an mDNS record. The record's
    /// addresses were filled in by the host.
    fn advertise(&mut self, _record: &MdnsService) -> Result<(), LanError> {
        Ok(())
    }
    fn withdraw(&mut self, _service_type: &str, _instance: &str) {}
    /// This machine's LAN address, for advertisements.
    fn local_ip(&self) -> Option<IpAddr> {
        None
    }
    /// True for in-process simulators that answer synchronously: an empty
    /// read then means nothing more is coming (read-until fails fast).
    fn synchronous(&self) -> bool {
        false
    }
    /// Bind a UDP socket on local `port`, or one of the backend's choosing for 0
    /// (runewatt:udp). A port in use is `Conflict`.
    fn udp_bind(&mut self, _port: u16) -> Result<Box<dyn Datagrams>, LanError> {
        Err(LanError::Unsupported("UDP isn't supported by this network backend".into()))
    }
    fn udp_bind_ipv6(&mut self, _port: u16) -> Result<Box<dyn ScopedDatagrams>, LanError> {
        Err(LanError::Unsupported("scoped IPv6 UDP is not supported by this network backend".into()))
    }
    /// mDNS answers with each IPv6 address's interface scope. Backends that cannot
    /// report scope must fail rather than return unscoped link-local addresses.
    fn browse_mdns_ipv6(
        &mut self,
        _service_type: &str,
        _timeout: Duration,
    ) -> Result<Vec<crate::types::ScopedMdnsService>, LanError> {
        Err(LanError::Unsupported("scoped IPv6 discovery is not supported by this network backend".into()))
    }
    /// Bind a fixed port and join exactly one multicast group. Unsupported backends
    /// must fail explicitly rather than silently offering an unjoined receiver.
    fn udp_bind_multicast(&mut self, _group: std::net::Ipv4Addr, _port: u16) -> Result<Box<dyn Datagrams>, LanError> {
        Err(LanError::Unsupported("Multicast reception isn't supported by this network backend".into()))
    }
}

/// One datagram as the backend saw it: sender address, sender port, bytes.
pub type Received = (IpAddr, u16, Vec<u8>);

pub type ScopedReceived = (std::net::SocketAddrV6, Vec<u8>);

/// IPv6-only backend; peer scopes and packet boundaries must remain intact.
pub trait ScopedDatagrams: Send {
    fn local_port(&self) -> u16;
    fn send_to(&mut self, destination: std::net::SocketAddrV6, data: &[u8]) -> Result<(), LanError>;
    fn recv(&mut self, timeout: Duration) -> Result<Option<ScopedReceived>, LanError>;
}

/// A bound UDP socket. The session checks every address before calling it and
/// filters what it receives.
pub trait Datagrams: Send {
    fn local_port(&self) -> u16;
    fn send_to(&mut self, ip: IpAddr, port: u16, data: &[u8]) -> Result<(), LanError>;
    /// Send to `port` at the local segment's broadcast address.
    fn broadcast(&mut self, port: u16, data: &[u8]) -> Result<(), LanError>;
    /// Send to multicast `group`:`port` with a TTL of 1 (the local segment only).
    fn multicast(&mut self, group: std::net::Ipv4Addr, port: u16, data: &[u8]) -> Result<(), LanError>;
    /// The next datagram within `timeout` (zero = only one already waiting), whoever sent it.
    fn recv(&mut self, timeout: Duration) -> Result<Option<Received>, LanError>;
}

/// An accepted connection and the client's address.
pub type Accepted = (Box<dyn Stream>, IpAddr);

/// A listening socket: hands out accepted connections with the peer address.
pub trait Acceptor: Send {
    fn accept(&mut self, timeout: Duration) -> Result<Option<Accepted>, LanError>;
    /// A connection is waiting (non-blocking check).
    fn pending(&mut self) -> bool {
        false
    }
}

pub trait Stream: Send {
    fn write(&mut self, data: &[u8]) -> Result<(), LanError>;
    /// Empty Vec = timeout with no data. Err(Unavailable) = closed.
    fn read(&mut self, max: usize, timeout: Duration) -> Result<Vec<u8>, LanError>;
    /// Data (or a close) is waiting to be read (non-blocking check).
    fn readable(&mut self) -> bool {
        false
    }
}

pub fn sha256_hex(b: &[u8]) -> String {
    Sha256::digest(b).iter().map(|x| format!("{x:02x}")).collect()
}

pub fn parse_mac(s: &str) -> Option<[u8; 6]> {
    let hex: String = s.chars().filter(char::is_ascii_hexdigit).collect();
    if hex.len() != 12 {
        return None;
    }
    let mut out = [0u8; 6];
    for i in 0..6 {
        out[i] = u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).ok()?;
    }
    Some(out)
}

/// `(scheme, host)` of an absolute URL, both lowercased; IPv6 brackets removed.
pub fn url_host(url: &str) -> Option<(String, String)> {
    let (scheme, rest) = url.split_once("://")?;
    let authority = rest.split(['/', '?', '#']).next()?;
    let authority = authority.rsplit('@').next()?;
    let host = if authority.starts_with('[') {
        authority.split(']').next()?.trim_start_matches('[').to_string()
    } else {
        runewatt_pkg::lan::strip_port(authority).to_string()
    };
    if host.is_empty() {
        return None;
    }
    Some((scheme.to_ascii_lowercase(), host.to_ascii_lowercase()))
}

/// Explicit port of an absolute URL, or the scheme default.
pub fn url_port(url: &str) -> u16 {
    let https = url.get(..8).is_some_and(|s| s.eq_ignore_ascii_case("https://"));
    let default = if https { 443 } else { 80 };
    let Some((_, rest)) = url.split_once("://") else { return default };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let authority = authority.rsplit('@').next().unwrap_or("");
    let port = if authority.starts_with('[') {
        authority.split_once("]:").map(|x| x.1)
    } else {
        authority.rsplit_once(':').map(|x| x.1)
    };
    port.and_then(|p| p.parse().ok()).unwrap_or(default)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn urls() {
        assert_eq!(url_host("http://Hue.local/api"), Some(("http".into(), "hue.local".into())));
        assert_eq!(url_host("https://[fe80::1]:8443/x"), Some(("https".into(), "fe80::1".into())));
        assert_eq!(url_port("https://a.local/x"), 443);
        assert_eq!(url_port("http://a.local:8080/x"), 8080);
        assert_eq!(url_port("https://[fe80::1]:8443/x"), 8443);
        assert_eq!(url_port("http://[fe80::1]/x"), 80);
    }
    #[test]
    fn pins() {
        let p = PinCheck::Exact { target: "t:1".into(), want: "AB:CD".into() };
        assert!(p.verify("abcd").is_ok());
        assert!(p.verify("abce").is_err());
    }
}
