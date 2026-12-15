//! Still pictures from a camera's snapshot URL.
//!
//! The request goes to the address that passed the LAN checks (the name is pinned to it, so
//! DNS can't change it between the check and the request). Basic and digest authentication
//! are answered; redirects are not followed; the picture must be an image and at most
//! [`MAX_BYTES`]. Over HTTPS a camera with its own certificate is trusted when the certificate
//! is the one its plugin pinned ([`SnapshotSource::cert_sha256`]); otherwise the public roots.
//!
//! Snapshot addresses can carry a session token in the query (Reolink), so neither the query
//! nor reqwest's error text (which quotes the URL) reaches a log or an error message.

use bytes::Bytes;
use http_auth::PasswordClient;
use std::net::SocketAddr;
use std::time::Duration;
use url::Url;

pub const MAX_BYTES: usize = 8 << 20;
const TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Clone)]
pub struct SnapshotSource {
    pub url: Url,
    /// Connect here instead of resolving the URL's host.
    pub pin: Option<SocketAddr>,
    pub creds: Option<(String, String)>,
    /// HTTPS: trust exactly this leaf certificate (sha256 hex) instead of the public roots.
    pub cert_sha256: Option<String>,
    /// Sent with the request: a session the owner signed in for, or its API key
    /// (`Authorization`, `Cookie` or `X-API-Key` only, see [`snapshot_header`]). Kept out of
    /// logs like the URL's query.
    pub headers: Vec<(String, String)>,
}

/// The headers an owner may ask the core to send with a snapshot request: credentials only.
pub fn snapshot_header(name: &str) -> bool {
    ["authorization", "cookie", "x-api-key"].iter().any(|h| name.eq_ignore_ascii_case(h))
}

impl std::fmt::Debug for SnapshotSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SnapshotSource").field("url", &redacted(&self.url)).field("pin", &self.pin).finish()
    }
}

pub struct Snapshot {
    pub content_type: String,
    pub body: Bytes,
}

/// The URL without its query or login, for logs.
pub fn redacted(url: &Url) -> String {
    let mut u = url.clone();
    u.set_query(None);
    let _ = u.set_username("");
    let _ = u.set_password(None);
    u.to_string()
}

/// rustls trusting one leaf certificate by its sha256, as the plugin's first-use pin does.
pub(crate) mod pinned {
    use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
    use rustls::crypto::WebPkiSupportedAlgorithms;
    use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
    use rustls::{DigitallySignedStruct, SignatureScheme};
    use sha2::{Digest, Sha256};
    use std::sync::Arc;

    #[derive(Debug)]
    struct Pinned {
        want: String,
        algs: WebPkiSupportedAlgorithms,
    }

    pub fn same(want: &str, der: &[u8]) -> bool {
        let got: String = Sha256::digest(der).iter().map(|x| format!("{x:02x}")).collect();
        let want: String = want.chars().filter(char::is_ascii_hexdigit).collect();
        want.eq_ignore_ascii_case(&got)
    }

    impl ServerCertVerifier for Pinned {
        fn verify_server_cert(
            &self,
            ee: &CertificateDer<'_>,
            _inter: &[CertificateDer<'_>],
            _name: &ServerName<'_>,
            _ocsp: &[u8],
            _now: UnixTime,
        ) -> Result<ServerCertVerified, rustls::Error> {
            if same(&self.want, ee.as_ref()) {
                Ok(ServerCertVerified::assertion())
            } else {
                Err(rustls::Error::General("the camera's certificate changed since it was first trusted".into()))
            }
        }
        fn verify_tls12_signature(
            &self,
            m: &[u8],
            c: &CertificateDer<'_>,
            d: &DigitallySignedStruct,
        ) -> Result<HandshakeSignatureValid, rustls::Error> {
            rustls::crypto::verify_tls12_signature(m, c, d, &self.algs)
        }
        fn verify_tls13_signature(
            &self,
            m: &[u8],
            c: &CertificateDer<'_>,
            d: &DigitallySignedStruct,
        ) -> Result<HandshakeSignatureValid, rustls::Error> {
            rustls::crypto::verify_tls13_signature(m, c, d, &self.algs)
        }
        fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
            self.algs.supported_schemes()
        }
    }

    pub fn config(want: &str) -> Result<rustls::ClientConfig, String> {
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let algs = provider.signature_verification_algorithms;
        Ok(rustls::ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .map_err(|e| e.to_string())?
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(Pinned { want: want.to_owned(), algs }))
            .with_no_client_auth())
    }
}

pub async fn fetch(src: &SnapshotSource) -> Result<Snapshot, String> {
    let mut b = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .no_proxy()
        .timeout(TIMEOUT)
        .user_agent(concat!("Runewatt/", env!("CARGO_PKG_VERSION")));
    if let (Some(pin), Some(host)) = (src.pin, src.url.host_str()) {
        b = b.resolve(host, pin);
    }
    if let Some(want) = src.cert_sha256.as_deref().filter(|_| src.url.scheme() == "https") {
        b = b.tls_backend_preconfigured(pinned::config(want)?);
    }
    let client = b.build().map_err(|e| e.to_string())?;
    let mut req = client.get(src.url.clone());
    for (k, v) in &src.headers {
        req = req.header(k.as_str(), v.as_str());
    }
    let mut resp = req.send().await.map_err(|e| format!("the camera didn't answer: {}", e.without_url()))?;
    if resp.status() == reqwest::StatusCode::UNAUTHORIZED
        && let Some((user, pass)) = &src.creds
    {
        let challenges: Vec<String> = resp
            .headers()
            .get_all(reqwest::header::WWW_AUTHENTICATE)
            .iter()
            .filter_map(|v| v.to_str().ok().map(str::to_owned))
            .collect();
        let mut pc = PasswordClient::builder();
        for c in &challenges {
            pc = pc.challenges(c);
        }
        let mut pc = pc.build().map_err(|e| format!("can't answer the camera's login: {e}"))?;
        let uri = match src.url.query() {
            Some(q) => format!("{}?{q}", src.url.path()),
            None => src.url.path().to_owned(),
        };
        let auth = pc
            .respond(&http_auth::PasswordParams {
                username: user,
                password: pass,
                uri: &uri,
                method: "GET",
                body: Some(&[]),
            })
            .map_err(|e| format!("can't answer the camera's login: {e}"))?;
        resp = client
            .get(src.url.clone())
            .header(reqwest::header::AUTHORIZATION, auth)
            .send()
            .await
            .map_err(|e| format!("the camera didn't answer: {}", e.without_url()))?;
    }
    if !resp.status().is_success() {
        return Err(match resp.status().as_u16() {
            401 | 403 => "the camera refused the user name or password".to_owned(),
            s => format!("the camera answered {s}"),
        });
    }
    let content_type = resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_ascii_lowercase();
    let content_type = content_type.split(';').next().unwrap_or("").trim().to_owned();
    if !content_type.starts_with("image/") || content_type.contains("svg") {
        return Err(format!(
            "the camera sent {} instead of a picture",
            if content_type.is_empty() { "something" } else { &content_type }
        ));
    }
    let mut body = Vec::new();
    while let Some(chunk) = resp.chunk().await.map_err(|e| e.without_url().to_string())? {
        if body.len() + chunk.len() > MAX_BYTES {
            return Err(format!("the picture is over {} MiB", MAX_BYTES >> 20));
        }
        body.extend_from_slice(&chunk);
    }
    Ok(Snapshot { content_type, body: body.into() })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn logs_never_carry_the_query_or_login() {
        let u = Url::parse("https://u:p@192.168.1.40/cgi-bin/api.cgi?cmd=Snap&channel=0&token=abc").unwrap();
        assert_eq!(redacted(&u), "https://192.168.1.40/cgi-bin/api.cgi");
        let src = SnapshotSource { url: u, pin: None, creds: None, cert_sha256: None, headers: vec![] };
        assert!(!format!("{src:?}").contains("abc"));
    }

    #[test]
    fn only_session_headers_are_sent() {
        assert!(snapshot_header("Cookie") && snapshot_header("authorization") && snapshot_header("X-API-KEY"));
        assert!(!snapshot_header("Host") && !snapshot_header("X-Forwarded-For"));
    }

    #[test]
    fn pins_match_by_sha256() {
        let der = b"certificate";
        let hex: String = <sha2::Sha256 as sha2::Digest>::digest(der).iter().map(|x| format!("{x:02x}")).collect();
        assert!(pinned::same(&hex, der));
        assert!(pinned::same(&hex.to_uppercase(), der));
        assert!(!pinned::same(&hex, b"another"));
        assert!(pinned::config(&hex).is_ok());
    }
}
