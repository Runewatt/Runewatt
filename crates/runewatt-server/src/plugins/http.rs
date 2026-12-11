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

fn host_allowed(policy: &NetPolicy, host: &str) -> bool {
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

    pub async fn fetch(&self, policy: &NetPolicy, req: HttpRequest) -> BridgeResult<HttpResponse> {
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
        let mut rb = self.client.request(method, url).timeout(Duration::from_millis(u64::from(req.timeout_ms.max(1))));
        for (k, v) in &req.headers {
            let lk = k.to_ascii_lowercase();
            if matches!(lk.as_str(), "host" | "connection" | "proxy-authorization" | "transfer-encoding" | "upgrade") {
                continue;
            }
            rb = rb.header(k, v);
        }
        if let Some(b) = req.body {
            rb = rb.body(b);
        }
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
}

#[cfg(test)]
mod tests {
    use super::*;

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
