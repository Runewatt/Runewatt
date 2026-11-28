//! HTTP request builder over `http.fetch` (HTTPS, allowlisted internet
//! hosts) and `http-local.fetch` (`runewatt:lan`: LAN hosts, plain HTTP or custom trust).

use crate::bindings::runewatt::lan::{http_local, tls, types as lt};
use crate::bindings::runewatt::plugin::{http as host_http, types as t};
use crate::util::percent_encode;
use crate::{Error, Result};
use serde::{Serialize, de::DeserializeOwned};
use std::time::Duration;

#[derive(Debug, Clone)]
pub struct Request {
    method: String,
    url: String,
    headers: Vec<(String, String)>,
    body: Option<Vec<u8>>,
    timeout_ms: Option<u32>,
    has_query: bool,
}

impl Request {
    pub fn new(method: &str, url: impl Into<String>) -> Self {
        let url = url.into();
        let has_query = url.contains('?');
        Self { method: method.into(), url, headers: vec![], body: None, timeout_ms: None, has_query }
    }
    pub fn get(url: impl Into<String>) -> Self {
        Self::new("GET", url)
    }
    pub fn post(url: impl Into<String>) -> Self {
        Self::new("POST", url)
    }
    pub fn put(url: impl Into<String>) -> Self {
        Self::new("PUT", url)
    }
    pub fn header(mut self, name: &str, value: impl Into<String>) -> Self {
        self.headers.push((name.into(), value.into()));
        self
    }
    pub fn bearer(self, token: &str) -> Self {
        self.header("Authorization", format!("Bearer {token}"))
    }
    /// Append a percent-encoded query parameter.
    pub fn query(mut self, key: &str, value: impl AsRef<str>) -> Self {
        self.url.push(if self.has_query { '&' } else { '?' });
        self.has_query = true;
        self.url.push_str(&percent_encode(key));
        self.url.push('=');
        self.url.push_str(&percent_encode(value.as_ref()));
        self
    }
    pub fn json<T: Serialize>(mut self, body: &T) -> Result<Self> {
        self.body = Some(serde_json::to_vec(body)?);
        Ok(self.header("Content-Type", "application/json"))
    }
    pub fn form(mut self, fields: &[(&str, &str)]) -> Self {
        let s = fields
            .iter()
            .map(|(k, v)| format!("{}={}", percent_encode(k), percent_encode(v)))
            .collect::<Vec<_>>()
            .join("&");
        self.body = Some(s.into_bytes());
        self.header("Content-Type", "application/x-www-form-urlencoded")
    }
    pub fn body(mut self, bytes: impl Into<Vec<u8>>) -> Self {
        self.body = Some(bytes.into());
        self
    }
    pub fn timeout(mut self, d: Duration) -> Self {
        self.timeout_ms = Some(d.as_millis() as u32);
        self
    }
    pub fn url(&self) -> &str {
        &self.url
    }

    fn into_wit(self) -> t::HttpRequest {
        t::HttpRequest {
            method: self.method,
            url: self.url,
            headers: self.headers,
            body: self.body,
            timeout_ms: self.timeout_ms,
        }
    }

    /// Internet request via v0.1 `http.fetch` (needs `network:http` + network.allow).
    pub fn send(self) -> Result<Response> {
        Ok(Response::from_wit(host_http::fetch(&self.into_wit())?))
    }

    /// LAN request via `http-local.fetch` (needs `lan:http:<target>`).
    pub fn send_lan(self, trust: tls::Trust) -> Result<Response> {
        self.send_lan_with(tls::TlsOptions { trust, server_name: None, verify_hostname: true, client_identity: None })
    }

    /// LAN request with full TLS options (hostname checks off, client identity, ...).
    pub fn send_lan_with(self, tls: tls::TlsOptions) -> Result<Response> {
        let opts = http_local::FetchOptions { tls };
        let r = self.into_wit();
        let req = lt::HttpRequest {
            method: r.method,
            url: r.url,
            headers: r.headers,
            body: r.body,
            timeout_ms: r.timeout_ms,
        };
        let resp = http_local::fetch(&req, &opts)?;
        Ok(Response { status: resp.status, headers: resp.headers, body: resp.body })
    }
}

#[derive(Debug, Clone)]
pub struct Response {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Response {
    fn from_wit(r: t::HttpResponse) -> Self {
        Self { status: r.status, headers: r.headers, body: r.body }
    }
    pub fn ok(&self) -> bool {
        (200..300).contains(&self.status)
    }
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }
    pub fn text(&self) -> Result<String> {
        Ok(String::from_utf8(self.body.clone())?)
    }
    pub fn json<T: DeserializeOwned>(&self) -> Result<T> {
        serde_json::from_slice(&self.body)
            .map_err(|e| Error::msg(format!("bad JSON from server (HTTP {}): {e}", self.status)))
    }
    /// Err for non-2xx, including a snippet of the body.
    pub fn error_for_status(self) -> Result<Self> {
        if self.ok() {
            return Ok(self);
        }
        let snippet: String = String::from_utf8_lossy(&self.body).chars().take(200).collect();
        Err(Error::msg(format!("HTTP {}: {snippet}", self.status)))
    }
}
