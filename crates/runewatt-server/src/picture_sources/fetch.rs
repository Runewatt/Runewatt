//! Address sources: one picture fetched from an http(s) address every few minutes (a webcam's
//! still, a weather radar map).
//!
//! Only an admin can add one, and it's fetched the way Runewatt fetches other addresses an
//! admin types in (camera stills, off-site backups): the address may be on your own network or
//! the internet, but it's looked up once per fetch and the connection pinned to the address
//! checked, never to a link-local (cloud metadata), multicast or unspecified address. No
//! redirects are followed and no proxy is used. No user name or password in the address. The
//! answer must say it's an image (not SVG), arrive within [`TIMEOUT`] and be at most
//! [`MAX_BYTES`]; it's then decoded and written fresh like any other picture
//! ([`super::cache::render`]), and only that copy is kept and served.

use std::net::{IpAddr, SocketAddr};
use std::time::Duration;
use url::Url;

/// The largest answer read.
pub const MAX_BYTES: usize = 8 << 20;
/// How long a fetch may take, all told.
pub const TIMEOUT: Duration = Duration::from_secs(15);
/// The longest address taken.
pub const MAX_URL_LEN: usize = 2048;

/// `s` as an address a source may fetch from.
pub fn check_url(s: &str) -> Result<Url, String> {
    let s = s.trim();
    if s.len() > MAX_URL_LEN {
        return Err(format!("an address is at most {MAX_URL_LEN} characters"));
    }
    let url = Url::parse(s).map_err(|_| "not an address (http:// or https://)".to_owned())?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err("only http:// and https:// addresses can be fetched".into());
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err("put no user name or password in the address".into());
    }
    if url.host().is_none() {
        return Err("the address needs a host".into());
    }
    Ok(url)
}

/// Whether a picture may be fetched from `ip`: anything but link-local (where clouds answer
/// with credentials), multicast, broadcast and unspecified addresses.
pub fn allowed(ip: IpAddr) -> bool {
    match ip.to_canonical() {
        IpAddr::V4(v4) => !(v4.is_link_local() || v4.is_multicast() || v4.is_broadcast() || v4.is_unspecified()),
        IpAddr::V6(v6) => !(v6.is_unicast_link_local() || v6.is_multicast() || v6.is_unspecified()),
    }
}

/// The address to connect to for `url`: looked up now, the first that's [`allowed`].
async fn pin(url: &Url) -> Result<SocketAddr, String> {
    let port = url.port_or_known_default().unwrap_or(80);
    let addrs: Vec<SocketAddr> = match url.host() {
        Some(url::Host::Ipv4(ip)) => vec![SocketAddr::new(ip.into(), port)],
        Some(url::Host::Ipv6(ip)) => vec![SocketAddr::new(ip.into(), port)],
        Some(url::Host::Domain(d)) => {
            tokio::net::lookup_host((d, port)).await.map_err(|_| format!("can't find {d}"))?.collect()
        }
        None => Vec::new(),
    };
    addrs.into_iter().find(|a| allowed(a.ip())).ok_or_else(|| "that address can't be fetched from".to_owned())
}

/// The picture at `url`, as it came (not yet decoded).
pub async fn fetch(url: &Url) -> Result<Vec<u8>, String> {
    let at = pin(url).await?;
    // reqwest wants a TLS provider before it builds a client (start-up installs it; tests don't).
    let _ = rustls::crypto::ring::default_provider().install_default();
    let mut b = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .no_proxy()
        .timeout(TIMEOUT)
        .user_agent(concat!("Runewatt/", env!("CARGO_PKG_VERSION")));
    if let Some(url::Host::Domain(d)) = url.host() {
        b = b.resolve(d, at);
    }
    let client = b.build().map_err(|e| e.to_string())?;
    let mut resp = client.get(url.clone()).send().await.map_err(|e| format!("no answer: {}", e.without_url()))?;
    if !resp.status().is_success() {
        return Err(format!("the address answered {}", resp.status().as_u16()));
    }
    let kind = resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .to_ascii_lowercase();
    if !kind.starts_with("image/") || kind.contains("svg") {
        return Err("the address didn't answer with a picture".into());
    }
    if resp.content_length().is_some_and(|n| n > MAX_BYTES as u64) {
        return Err(format!("the picture is bigger than {} MiB", MAX_BYTES >> 20));
    }
    let mut out = Vec::new();
    while let Some(chunk) = resp.chunk().await.map_err(|e| format!("the answer broke off: {}", e.without_url()))? {
        if out.len() + chunk.len() > MAX_BYTES {
            return Err(format!("the picture is bigger than {} MiB", MAX_BYTES >> 20));
        }
        out.extend_from_slice(&chunk);
    }
    Ok(out)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    /// A one-request-at-a-time HTTP server on loopback answering every request with `head`
    /// and `body`; its address.
    pub async fn serve(head: &'static str, body: Vec<u8>) -> SocketAddr {
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let at = l.local_addr().unwrap();
        tokio::spawn(async move {
            while let Ok((mut s, _)) = l.accept().await {
                let mut buf = [0u8; 2048];
                let _ = s.read(&mut buf).await;
                let _ = s
                    .write_all(
                        format!("{head}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len()).as_bytes(),
                    )
                    .await;
                let _ = s.write_all(&body).await;
                let _ = s.shutdown().await;
            }
        });
        at
    }

    #[test]
    fn addresses_are_checked() {
        assert!(check_url("https://example.com/cam.jpg").is_ok());
        assert!(check_url("http://192.168.1.20/snap.jpg").is_ok());
        for bad in ["ftp://example.com/x.jpg", "file:///etc/passwd", "https://user:pw@example.com/x", "nonsense", ""] {
            assert!(check_url(bad).is_err(), "{bad}");
        }
        assert!(check_url(&format!("https://example.com/{}", "a".repeat(MAX_URL_LEN))).is_err());
        assert!(!allowed("169.254.169.254".parse().unwrap()), "cloud metadata");
        assert!(!allowed("::ffff:169.254.169.254".parse().unwrap()));
        assert!(!allowed("fe80::1".parse().unwrap()));
        assert!(!allowed("0.0.0.0".parse().unwrap()));
        assert!(!allowed("224.0.0.1".parse().unwrap()));
        assert!(allowed("192.168.1.20".parse().unwrap()), "a camera on your network");
        assert!(allowed("127.0.0.1".parse().unwrap()));
        assert!(allowed("8.8.8.8".parse().unwrap()));
    }

    #[tokio::test]
    async fn fetches_pictures_within_limits() {
        let ok = serve("HTTP/1.1 200 OK\r\nContent-Type: image/jpeg", b"\xFF\xD8\xFFpicture".to_vec()).await;
        let got = fetch(&check_url(&format!("http://{ok}/cam.jpg")).unwrap()).await.unwrap();
        assert_eq!(got, b"\xFF\xD8\xFFpicture");

        let svg = serve("HTTP/1.1 200 OK\r\nContent-Type: image/svg+xml", b"<svg/>".to_vec()).await;
        assert!(fetch(&check_url(&format!("http://{svg}/x")).unwrap()).await.is_err());
        let html = serve("HTTP/1.1 200 OK\r\nContent-Type: text/html", b"<html>".to_vec()).await;
        assert!(fetch(&check_url(&format!("http://{html}/x")).unwrap()).await.is_err());
        let moved =
            serve("HTTP/1.1 302 Found\r\nLocation: http://169.254.169.254/\r\nContent-Type: image/jpeg", vec![]).await;
        let e = fetch(&check_url(&format!("http://{moved}/x")).unwrap()).await.unwrap_err();
        assert!(e.contains("302"), "redirects aren't followed: {e}");
        let big = serve("HTTP/1.1 200 OK\r\nContent-Type: image/jpeg", vec![0xFF; MAX_BYTES + 1]).await;
        assert!(fetch(&check_url(&format!("http://{big}/x")).unwrap()).await.unwrap_err().contains("bigger"));
        assert!(fetch(&check_url("http://169.254.169.254/latest").unwrap()).await.is_err(), "never link-local");
    }
}
