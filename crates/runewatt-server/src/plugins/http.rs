//! Outbound HTTP for plugins.
//!
//! The plugin host has already checked the URL against the plugin's allowlist; this client
//! checks again (defense in depth) and additionally:
//! * never follows redirects (a 3xx goes back to the plugin, so an allowlisted host can't
//!   bounce the request somewhere else);
//! * refuses hosts that resolve to loopback, private, link-local or otherwise non-public
//!   addresses (DNS rebinding / reaching the LAN through an allowlisted name). Environment
//!   proxies (`HTTP_PROXY` etc.) are ignored on purpose: with a proxy the name would be
//!   resolved by the proxy, out of our reach, so the filter would silently stop applying;
//! * caps the response body while streaming it, never trusting `Content-Length`.

use super::bridge::NetPolicy;
use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use runewatt_plugin_host::bridge::{BridgeError, BridgeResult, HttpRequest, HttpResponse};
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

/// Whether `ip` is a globally routable unicast address a plugin may reach (shared with the
/// package fetcher, see [`runewatt_pkg::net::is_public`]).
pub fn is_public(ip: IpAddr) -> bool {
    runewatt_pkg::net::is_public(&ip)
}

/// DNS resolver that only returns public addresses.
struct PublicOnly;

impl Resolve for PublicOnly {
    fn resolve(&self, name: Name) -> Resolving {
        Box::pin(async move {
            let host = name.as_str().to_owned();
            let addrs: Vec<SocketAddr> = tokio::net::lookup_host((host.as_str(), 0)).await?.collect();
            let public: Vec<SocketAddr> = addrs.into_iter().filter(|a| is_public(a.ip())).collect();
            if public.is_empty() {
                return Err(format!("{host} does not resolve to a public address").into());
            }
            Ok(Box::new(public.into_iter()) as Addrs)
        })
    }
}

pub struct HttpClient {
    client: reqwest::Client,
}

pub(super) fn host_allowed(policy: &NetPolicy, host: &str) -> bool {
    let host = host.trim_matches(['[', ']']).trim_end_matches('.').to_ascii_lowercase();
    policy.allow.iter().any(|p| runewatt_pkg::glob_match(&p.to_ascii_lowercase(), &host))
}

impl HttpClient {
    pub fn new() -> anyhow::Result<Self> {
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            // Never pick up HTTP(S)_PROXY / ALL_PROXY: the public-address check lives in our
            // resolver and a proxy would bypass it (review M4).
            .no_proxy()
            .dns_resolver(Arc::new(PublicOnly))
            .user_agent(concat!("Runewatt/", env!("CARGO_PKG_VERSION"), " (plugin)"))
            .connect_timeout(Duration::from_secs(10))
            .build()?;
        Ok(Self { client })
    }

    fn request(&self, policy: &NetPolicy, req: &HttpRequest) -> BridgeResult<reqwest::RequestBuilder> {
        let url = reqwest::Url::parse(&req.url).map_err(|e| BridgeError::Invalid(format!("bad url: {e}")))?;
        match url.scheme() {
            "https" => {}
            "http" if policy.allow_insecure_http => {}
            s => return Err(BridgeError::Denied(format!("scheme {s} not allowed"))),
        }
        let host = url.host_str().ok_or_else(|| BridgeError::Invalid("url has no host".into()))?;
        if !host_allowed(policy, host) {
            return Err(BridgeError::Denied(format!("{host} is not in the plugin's network allowlist")));
        }
        if let Ok(ip) = host.trim_matches(['[', ']']).parse::<IpAddr>()
            && !is_public(ip)
        {
            return Err(BridgeError::Denied(format!("{ip} is not a public address")));
        }
        if !url.username().is_empty() || url.password().is_some() {
            return Err(BridgeError::Invalid("credentials in URLs are not allowed".into()));
        }
        let method = reqwest::Method::from_bytes(req.method.to_ascii_uppercase().as_bytes())
            .map_err(|_| BridgeError::Invalid(format!("bad method {}", req.method)))?;
        let mut rb = self.client.request(method, url);
        for (k, v) in &req.headers {
            let lk = k.to_ascii_lowercase();
            if matches!(lk.as_str(), "host" | "connection" | "proxy-authorization" | "transfer-encoding" | "upgrade") {
                continue;
            }
            rb = rb.header(k, v);
        }
        if let Some(b) = &req.body {
            rb = rb.body(b.clone());
        }
        Ok(rb)
    }

    pub async fn fetch(&self, policy: &NetPolicy, req: HttpRequest) -> BridgeResult<HttpResponse> {
        let rb = self.request(policy, &req)?.timeout(Duration::from_millis(u64::from(req.timeout_ms.max(1))));
        let mut resp = rb.send().await.map_err(|e| BridgeError::Unavailable(format!("request failed: {e}")))?;
        let status = resp.status().as_u16();
        let headers = resp
            .headers()
            .iter()
            .filter_map(|(k, v)| v.to_str().ok().map(|v| (k.as_str().to_owned(), v.to_owned())))
            .collect();
        let mut body = Vec::new();
        while let Some(chunk) =
            resp.chunk().await.map_err(|e| BridgeError::Unavailable(format!("reading body: {e}")))?
        {
            if body.len() + chunk.len() > req.max_response_bytes {
                return Err(BridgeError::LimitExceeded(format!("response body over {} bytes", req.max_response_bytes)));
            }
            body.extend_from_slice(&chunk);
        }
        Ok(HttpResponse { status, headers, body })
    }
    /// A GET whose body is read as it arrives: only opening is bounded (by `timeout_ms`).
    /// The errors never quote the URL.
    pub async fn response(&self, policy: &NetPolicy, req: &HttpRequest) -> BridgeResult<reqwest::Response> {
        if req.method != "GET" || req.body.is_some() {
            return Err(BridgeError::Invalid("HTTP streams are GET-only".into()));
        }
        // No total request timeout: only opening and individual reads are bounded.
        tokio::time::timeout(Duration::from_millis(u64::from(req.timeout_ms.max(1))), self.request(policy, req)?.send())
            .await
            .map_err(|_| BridgeError::Timeout("HTTP stream open timed out".into()))?
            .map_err(|_| BridgeError::Unavailable("HTTP stream connection failed".into()))
    }

    pub async fn open_stream(
        &self,
        policy: &NetPolicy,
        req: HttpRequest,
    ) -> BridgeResult<(HttpResponse, Box<dyn runewatt_plugin_host::bridge::HttpStream>)> {
        let response = self.response(policy, &req).await?;
        let head = HttpResponse {
            status: response.status().as_u16(),
            headers: response
                .headers()
                .iter()
                .filter_map(|(k, v)| v.to_str().ok().map(|v| (k.as_str().into(), v.into())))
                .collect(),
            body: vec![],
        };
        Ok((
            head,
            Box::new(ResponseStream { response, pending: Vec::new(), consumed: 0, limit: req.max_response_bytes }),
        ))
    }
}

struct ResponseStream {
    response: reqwest::Response,
    pending: Vec<u8>,
    consumed: usize,
    limit: usize,
}
#[async_trait::async_trait]
impl runewatt_plugin_host::bridge::HttpStream for ResponseStream {
    async fn read(&mut self, max: usize, timeout: Duration) -> BridgeResult<Option<Vec<u8>>> {
        if self.pending.is_empty() {
            let chunk = match tokio::time::timeout(timeout, self.response.chunk()).await {
                Err(_) => return Ok(Some(vec![])),
                Ok(Err(_)) => return Err(BridgeError::Unavailable("HTTP stream body read failed".into())),
                Ok(Ok(None)) => return Ok(None),
                Ok(Ok(Some(chunk))) => chunk,
            };
            if chunk.len() > self.limit.saturating_sub(self.consumed) {
                return Err(BridgeError::LimitExceeded("HTTP stream response body exceeds its limit".into()));
            }
            self.consumed += chunk.len();
            self.pending.extend_from_slice(&chunk);
        }
        let len = max.min(self.pending.len());
        Ok(Some(self.pending.drain(..len).collect()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    // DNS override exists only in this fixture. Production always uses PublicOnly.
    async fn stream_fixture(
        status: &str,
        limit: usize,
    ) -> (HttpClient, NetPolicy, HttpRequest, tokio::sync::mpsc::Sender<&'static [u8]>, tokio::task::JoinHandle<()>)
    {
        let _ = rustls::crypto::ring::default_provider().install_default();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let client = HttpClient {
            client: reqwest::Client::builder()
                .no_proxy()
                .redirect(reqwest::redirect::Policy::none())
                .resolve("api.example.com", address)
                .build()
                .unwrap(),
        };
        let policy = NetPolicy { allow: vec!["api.example.com".into()], allow_insecure_http: true };
        let request = HttpRequest {
            method: "GET".into(),
            url: format!("http://api.example.com:{}/events", address.port()),
            headers: vec![],
            body: None,
            timeout_ms: 1000,
            max_response_bytes: limit,
        };
        let (send, mut receive) = tokio::sync::mpsc::channel::<&'static [u8]>(4);
        let head = format!(
            "HTTP/1.1 {status}\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\nLocation: http://127.0.0.1/private\r\n\r\n"
        );
        let task = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut request = vec![];
            while !request.ends_with(b"\r\n\r\n") {
                let mut byte = [0];
                socket.read_exact(&mut byte).await.unwrap();
                request.extend(byte);
            }
            socket.write_all(head.as_bytes()).await.unwrap();
            while let Some(chunk) = receive.recv().await {
                let frame = format!("{:x}\r\n", chunk.len());
                if socket.write_all(frame.as_bytes()).await.is_err() {
                    return;
                }
                if socket.write_all(chunk).await.is_err() {
                    return;
                }
                if socket.write_all(b"\r\n").await.is_err() {
                    return;
                }
            }
            let _ = socket.write_all(b"0\r\n\r\n").await;
        });
        (client, policy, request, send, task)
    }

    #[tokio::test]
    async fn stream_reads_incrementally_and_idle_cancellation_preserves_next_chunk() {
        let (client, policy, request, send, task) = stream_fixture("200 OK", 64).await;
        let (head, mut body) = client.open_stream(&policy, request).await.unwrap();
        assert_eq!(head.status, 200); // Opening must not wait for the endless body.
        assert_eq!(body.read(2, Duration::from_millis(5)).await.unwrap(), Some(vec![]));
        send.send(b"hello").await.unwrap();
        assert_eq!(body.read(2, Duration::from_secs(1)).await.unwrap(), Some(b"he".to_vec()));
        assert_eq!(body.read(64, Duration::from_secs(1)).await.unwrap(), Some(b"llo".to_vec()));
        let pending = body.read(64, Duration::from_secs(1));
        assert!(tokio::time::timeout(Duration::from_millis(5), pending).await.is_err());
        send.send(b"later").await.unwrap();
        assert_eq!(body.read(64, Duration::from_secs(1)).await.unwrap(), Some(b"later".to_vec()));
        drop(send);
        assert_eq!(body.read(64, Duration::from_secs(1)).await.unwrap(), None);
        task.await.unwrap();
    }

    #[tokio::test]
    async fn stream_rejects_oversize_body_and_returns_redirect_without_following_it() {
        let (client, policy, request, send, task) = stream_fixture("302 Found", 3).await;
        let (head, mut body) = client.open_stream(&policy, request).await.unwrap();
        assert_eq!(head.status, 302);
        send.send(b"four").await.unwrap();
        assert!(matches!(body.read(64, Duration::from_secs(1)).await, Err(BridgeError::LimitExceeded(_))));
        drop(body);
        drop(send);
        task.await.unwrap();
    }

    #[tokio::test]
    async fn stream_policy_rejects_private_addresses_credentials_and_foreign_hosts() {
        let _ = rustls::crypto::ring::default_provider().install_default();
        let client = HttpClient::new().unwrap();
        let policy = NetPolicy {
            allow: vec!["api.example.com".into(), "127.0.0.1".into(), "::1".into()],
            allow_insecure_http: false,
        };
        for url in [
            "https://127.0.0.1/events",
            "https://[::1]/events",
            "https://evil.example/events",
            "https://name:secret@api.example.com/events",
            "http://api.example.com/events",
        ] {
            let request = HttpRequest {
                method: "GET".into(),
                url: url.into(),
                headers: vec![],
                body: None,
                timeout_ms: 10,
                max_response_bytes: 64,
            };
            assert!(
                matches!(
                    client.open_stream(&policy, request).await,
                    Err(BridgeError::Denied(_) | BridgeError::Invalid(_))
                ),
                "{url}"
            );
        }
    }

    #[test]
    fn public_addresses() {
        for ip in [
            "127.0.0.1",
            "10.1.2.3",
            "192.168.1.10",
            "169.254.169.254",
            "100.64.0.1",
            "::1",
            "fd00::1",
            "fe80::1",
            "::ffff:127.0.0.1",
            "240.0.0.1",
            "255.255.255.255",
            "192.0.0.8",
            "192.88.99.1",
            "198.18.0.1",
            // embedded-IPv4 forms (review L1)
            "64:ff9b::a00:1",
            "64:ff9b::7f00:1",
            "64:ff9b:1::1",
            "2002:c0a8:0101::1",
            "2002:7f00:1::1",
            "::10.0.0.1",
            "fec0::1",
            "100::1",
            "2001::1",
            "2001:db8::1",
            "3fff::1",
        ] {
            assert!(!is_public(ip.parse().unwrap()), "{ip}");
        }
        for ip in ["1.1.1.1", "93.184.216.34", "2606:4700::1111", "64:ff9b::101:101", "2002:0101:0101::1"] {
            assert!(is_public(ip.parse().unwrap()), "{ip}");
        }
    }

    #[test]
    fn allowlist_globs() {
        let p = NetPolicy { allow: vec!["api.example.com".into(), "*.weather.gov".into()], allow_insecure_http: false };
        assert!(host_allowed(&p, "api.example.com"));
        assert!(host_allowed(&p, "API.example.com."));
        assert!(host_allowed(&p, "api.weather.gov"));
        assert!(!host_allowed(&p, "evil.example.net"));
        assert!(!host_allowed(&p, "api.example.com.evil.net"));
        let ipv6 = NetPolicy { allow: vec!["2001:4860:4860::8888".into()], allow_insecure_http: false };
        assert!(host_allowed(&ipv6, "[2001:4860:4860::8888]"));
        assert!(!host_allowed(&ipv6, "[::1]"));
    }
}
