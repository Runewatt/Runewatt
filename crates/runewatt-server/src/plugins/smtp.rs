//! Connections to internet mail servers for plugins (`runewatt:smtp`).
//!
//! The plugin host has already checked the server against the plugin's grant and allowlist,
//! as for an HTTPS request to it, and runs the SMTP session (TLS included) itself. This
//! connector applies the plugin HTTP client's address rules again, in the same way:
//! * the host must be in `network.allow`; an IP literal must be public;
//! * the name must resolve to public addresses only, and the connection goes to one of the
//!   addresses that passed (so DNS can't rebind it to the LAN between check and connect);
//!   no environment proxy.
//!
//! Certificates are checked with the platform verifier ([`SmtpConnector::tls`]), as plugin
//! HTTPS and WebSockets are.

use super::bridge::NetPolicy;
use super::http::{host_allowed, is_public};
use runewatt_plugin_host::bridge::{BridgeError, BridgeResult, SmtpStream};
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

pub struct SmtpConnector {
    tls: Arc<rustls::ClientConfig>,
    /// Tests only: where a name resolves, instead of DNS and the public-address filter.
    #[cfg(test)]
    resolve: Option<(String, SocketAddr)>,
}

impl SmtpConnector {
    pub fn new() -> anyhow::Result<Self> {
        use rustls_platform_verifier::BuilderVerifierExt;
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let tls = rustls::ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()?
            .with_platform_verifier()?
            .with_no_client_auth();
        Ok(Self {
            tls: Arc::new(tls),
            #[cfg(test)]
            resolve: None,
        })
    }

    pub fn tls(&self) -> Arc<rustls::ClientConfig> {
        self.tls.clone()
    }

    #[cfg(test)]
    fn pinned_for_test(&self, host: &str) -> Option<SocketAddr> {
        self.resolve.as_ref().filter(|(name, _)| name == host).map(|(_, addr)| *addr)
    }
    #[cfg(not(test))]
    fn pinned_for_test(&self, _: &str) -> Option<SocketAddr> {
        None
    }

    /// The addresses the plugin may reach for `host`: public ones only.
    async fn addresses(&self, host: &str, port: u16) -> BridgeResult<Vec<SocketAddr>> {
        if let Some(addr) = self.pinned_for_test(host) {
            return Ok(vec![addr]);
        }
        let found = tokio::net::lookup_host((host, port))
            .await
            .map_err(|_| BridgeError::Unavailable(format!("{host} could not be resolved")))?;
        let public: Vec<SocketAddr> = found.filter(|a| is_public(a.ip())).collect();
        if public.is_empty() {
            return Err(BridgeError::Denied(format!(
                "{host} does not resolve to a public address; use the server's LAN address instead"
            )));
        }
        Ok(public)
    }

    /// A blocking TCP stream to `host:port`, at an address that passed the checks.
    pub async fn connect(
        &self,
        policy: &NetPolicy,
        host: &str,
        port: u16,
        timeout: Duration,
    ) -> BridgeResult<Box<dyn SmtpStream>> {
        let host = host.trim_matches(['[', ']']);
        if !host_allowed(policy, host) {
            return Err(BridgeError::Denied(format!("{host} is not in the plugin's network allowlist")));
        }
        if let Ok(ip) = host.parse::<IpAddr>()
            && !is_public(ip)
        {
            return Err(BridgeError::Denied(format!("{ip} is not a public address")));
        }
        let open = async {
            let mut last = None;
            for addr in self.addresses(host, port).await? {
                match tokio::net::TcpStream::connect(addr).await {
                    Ok(s) => return Ok(s),
                    Err(e) => last = Some(e),
                }
            }
            Err(BridgeError::Unavailable(format!(
                "the connection to {host} failed{}",
                last.map(|e| format!(": {}", e.kind())).unwrap_or_default()
            )))
        };
        let tcp = tokio::time::timeout(timeout, open)
            .await
            .map_err(|_| BridgeError::Timeout(format!("connecting to {host} timed out")))??;
        let _ = tcp.set_nodelay(true);
        let std = tcp.into_std().map_err(|e| BridgeError::Unavailable(format!("connection failed: {}", e.kind())))?;
        std.set_nonblocking(false).map_err(|e| BridgeError::Unavailable(format!("connection failed: {}", e.kind())))?;
        Ok(Box::new(std))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};

    fn policy() -> NetPolicy {
        NetPolicy {
            allow: vec!["smtp.example.com".into(), "127.0.0.1".into(), "::1".into(), "localhost".into()],
            allow_insecure_http: true,
        }
    }

    #[tokio::test]
    async fn destinations_follow_the_http_rules() {
        let _ = rustls::crypto::ring::default_provider().install_default();
        let c = SmtpConnector::new().unwrap();
        let t = Duration::from_secs(2);
        for host in ["evil.example", "127.0.0.1", "[::1]", "10.0.0.5"] {
            let r = c.connect(&policy(), host, 587, t).await;
            assert!(matches!(r, Err(BridgeError::Denied(_))), "{host}: {:?}", r.err().map(|e| e.to_string()));
        }
        // A name that resolves to a private address is refused before connecting.
        let r = c.connect(&policy(), "localhost", 587, t).await;
        assert!(matches!(r, Err(BridgeError::Denied(_) | BridgeError::Unavailable(_))), "{:?}", r.err());
    }

    #[tokio::test]
    async fn the_stream_reaches_the_pinned_address_and_blocks_with_a_timeout() {
        let _ = rustls::crypto::ring::default_provider().install_default();
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            let (mut tcp, _) = listener.accept().unwrap();
            tcp.write_all(b"220 mail.example.com ready\r\n").unwrap();
            let mut buf = [0u8; 64];
            let n = tcp.read(&mut buf).unwrap();
            String::from_utf8_lossy(&buf[..n]).into_owned()
        });
        let mut c = SmtpConnector::new().unwrap();
        c.resolve = Some(("smtp.example.com".into(), addr));
        let mut stream = c.connect(&policy(), "smtp.example.com", 587, Duration::from_secs(2)).await.unwrap();
        tokio::task::spawn_blocking(move || {
            stream.set_timeout(Some(Duration::from_secs(2))).unwrap();
            let mut buf = [0u8; 64];
            let n = stream.read(&mut buf).unwrap();
            assert_eq!(&buf[..n], b"220 mail.example.com ready\r\n");
            stream.write_all(b"QUIT\r\n").unwrap();
        })
        .await
        .unwrap();
        assert_eq!(server.join().unwrap(), "QUIT\r\n");
    }
}
