//! A closer look at one host the network scan found, for working out how to talk to it: which
//! common ports answer, what a web server on them says about itself, and the greeting a
//! line-based service sends (`runewatt/plugins/inspect_device`). And one request of the asker's
//! own to it, over HTTP, TCP or UDP (`runewatt/plugins/probe_device`), so a person or an AI
//! agent can try a device's protocol out before writing a plugin for it.
//!
//! Only hosts the last network scan listed, never this machine, and only when an admin asks.
//! Requests and answers are small and time out quickly.

use serde::Serialize;
use serde_json::{Value, json};
use std::io::{Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpStream, UdpSocket};
use std::time::{Duration, Instant};

const CONNECT: Duration = Duration::from_millis(600);
const BANNER_WAIT: Duration = Duration::from_millis(800);
const HTTP_WAIT: Duration = Duration::from_secs(3);
const PROBE_WAIT_MAX: Duration = Duration::from_secs(8);
const MAX_ANSWER: usize = 64 * 1024;
const MAX_REQUEST: usize = 16 * 1024;
const MAX_TITLE: usize = 120;

/// Ports homes' devices answer on, and what usually listens there.
pub const PORTS: [(u16, &str); 44] = [
    (21, "FTP"),
    (22, "SSH"),
    (23, "Telnet"),
    (53, "DNS"),
    (80, "HTTP"),
    (139, "NetBIOS"),
    (443, "HTTPS"),
    (445, "SMB"),
    (554, "RTSP (cameras)"),
    (631, "IPP (printing)"),
    (1400, "Sonos"),
    (1883, "MQTT"),
    (1925, "Philips TV (JointSpace)"),
    (1926, "Philips TV (JointSpace, TLS)"),
    (3000, "webOS TV / web app"),
    (3001, "webOS TV (TLS)"),
    (3689, "DAAP / Apple remote"),
    (4998, "Global Caché iTach (IR)"),
    (5000, "UPnP / web app"),
    (5001, "web app (TLS)"),
    (6053, "ESPHome native API"),
    (6466, "Android TV remote"),
    (6467, "Android TV pairing"),
    (6668, "Tuya local"),
    (7000, "AirPlay"),
    (8000, "web app"),
    (8001, "Samsung TV remote"),
    (8002, "Samsung TV remote (TLS)"),
    (8008, "Chromecast"),
    (8009, "Chromecast (TLS)"),
    (8060, "Roku ECP"),
    (8080, "HTTP (alternate)"),
    (8081, "HTTP (alternate)"),
    (8123, "Home Assistant"),
    (8443, "HTTPS (alternate)"),
    (8883, "MQTT (TLS)"),
    (8888, "HTTP (alternate)"),
    (9000, "web app"),
    (9100, "Printer (raw)"),
    (9123, "Elgato"),
    (9295, "PlayStation Remote Play"),
    (49152, "UPnP"),
    (49153, "UPnP"),
    (55443, "Yeelight"),
];

/// Ports where the service greets first: read what it says without sending anything.
const GREETS: [u16; 4] = [21, 22, 23, 4998];
/// Ports asked for `GET /` over plain HTTP, and over TLS.
const HTTP: [u16; 13] = [80, 1400, 3000, 5000, 8000, 8008, 8060, 8080, 8081, 8123, 8888, 9000, 49152];
const HTTPS: [u16; 7] = [443, 1926, 3001, 5001, 8002, 8443, 8009];

/// A port that accepted a connection.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(rename = "OpenPort"))]
pub struct Port {
    pub port: u16,
    /// What usually listens there (`HTTP`, `Telnet`).
    pub usually: &'static str,
    /// What the service said first (printable, at most 200 characters).
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub greeting: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub http: Option<Http>,
}

/// What a web server on an open port answered to `GET /`.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(rename = "PortHttp"))]
pub struct Http {
    pub url: String,
    pub status: u16,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub server: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub title: Option<String>,
    /// `WWW-Authenticate`: it wants a login.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub auth: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub location: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub content_type: Option<String>,
}

/// Printable text, whitespace folded, at most `max` characters.
pub fn printable(bytes: &[u8], max: usize) -> String {
    let s = String::from_utf8_lossy(bytes);
    let s: String = s.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    match s.char_indices().nth(max) {
        Some((i, _)) => format!("{}…", &s[..i]),
        None => s,
    }
}

/// An HTML page's `<title>`, without a parser.
pub fn html_title(body: &str) -> Option<String> {
    let lower = body.to_ascii_lowercase();
    let start = lower.find("<title")?;
    let open_end = lower[start..].find('>')? + start + 1;
    let end = lower[open_end..].find("</title")? + open_end;
    let t = body.get(open_end..end)?;
    let t =
        t.replace("&amp;", "&").replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&#39;", "'");
    let t = printable(t.as_bytes(), MAX_TITLE);
    (!t.is_empty()).then_some(t)
}

/// Which of [`PORTS`] accept a connection, all at once.
fn open_ports(ip: Ipv4Addr) -> Vec<(u16, &'static str)> {
    std::thread::scope(|s| {
        let handles: Vec<_> = PORTS
            .iter()
            .map(|&(port, usually)| {
                s.spawn(move || {
                    TcpStream::connect_timeout(&SocketAddr::from((ip, port)), CONNECT).ok().map(|_| (port, usually))
                })
            })
            .collect();
        handles.into_iter().filter_map(|h| h.join().ok().flatten()).collect()
    })
}

fn greeting(ip: Ipv4Addr, port: u16) -> Option<String> {
    let mut s = TcpStream::connect_timeout(&SocketAddr::from((ip, port)), CONNECT).ok()?;
    s.set_read_timeout(Some(BANNER_WAIT)).ok()?;
    if port == 4998 {
        // Global Caché answers getversion; it doesn't greet.
        s.write_all(b"getversion\r").ok()?;
    }
    let mut buf = [0u8; 512];
    let n = s.read(&mut buf).ok()?;
    let g = printable(&buf[..n], 200);
    (!g.is_empty()).then_some(g)
}

fn client() -> Option<reqwest::Client> {
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .no_proxy()
        .timeout(HTTP_WAIT)
        // Devices serve self-signed certificates; this only reads what they say about themselves.
        .tls_danger_accept_invalid_certs(true)
        .tls_danger_accept_invalid_hostnames(true)
        .build()
        .ok()
}

async fn read_capped(mut resp: reqwest::Response, cap: usize) -> Vec<u8> {
    let mut body = Vec::new();
    while let Ok(Some(chunk)) = resp.chunk().await {
        body.extend_from_slice(&chunk);
        if body.len() >= cap {
            body.truncate(cap);
            break;
        }
    }
    body
}

async fn http(client: &reqwest::Client, url: String) -> Option<Http> {
    let resp = client.get(&url).send().await.ok()?;
    let header = |n: &str| resp.headers().get(n).and_then(|v| v.to_str().ok()).map(|v| printable(v.as_bytes(), 160));
    let mut out = Http {
        url,
        status: resp.status().as_u16(),
        server: header("server"),
        auth: header("www-authenticate"),
        location: header("location"),
        content_type: header("content-type"),
        title: None,
    };
    let body = read_capped(resp, 32 * 1024).await;
    out.title = html_title(&String::from_utf8_lossy(&body));
    Some(out)
}

/// Look at one host: its open ports, each one's greeting or web page.
pub async fn inspect(ip: Ipv4Addr) -> Vec<Port> {
    let open = tokio::task::spawn_blocking(move || open_ports(ip)).await.unwrap_or_default();
    let greeted: Vec<(u16, Option<String>)> = {
        let ports: Vec<u16> = open.iter().map(|p| p.0).filter(|p| GREETS.contains(p)).collect();
        tokio::task::spawn_blocking(move || ports.into_iter().map(|p| (p, greeting(ip, p))).collect())
            .await
            .unwrap_or_default()
    };
    let client = client();
    let mut out = Vec::new();
    for (port, usually) in open {
        let mut p = Port { port, usually, ..Port::default() };
        p.greeting = greeted.iter().find(|g| g.0 == port).and_then(|g| g.1.clone());
        if let Some(c) = &client {
            if HTTP.contains(&port) {
                p.http = http(c, format!("http://{ip}:{port}/")).await;
            } else if HTTPS.contains(&port) {
                p.http = http(c, format!("https://{ip}:{port}/")).await;
            }
        }
        out.push(p);
    }
    out
}

/// One request of the asker's own: `{"kind": "http", "method", "path", "headers", "body", "tls"}`,
/// `{"kind": "tcp", "port", "send", "hex"}` or `{"kind": "udp", "port", "send", "hex"}`
/// (`send` is text, or hex digits when `hex`). `wait_ms` (at most 8000) is how long to listen.
pub async fn probe(ip: Ipv4Addr, req: &Value) -> Result<Value, String> {
    let wait = Duration::from_millis(req["wait_ms"].as_u64().unwrap_or(2000)).min(PROBE_WAIT_MAX);
    let kind = req["kind"].as_str().unwrap_or("http");
    let port =
        req["port"].as_u64().map(|p| u16::try_from(p).map_err(|_| "port is 1 to 65535".to_string())).transpose()?;
    let payload = |req: &Value| -> Result<Vec<u8>, String> {
        let send = req["send"].as_str().unwrap_or("");
        let bytes = if req["hex"].as_bool().unwrap_or(false) { from_hex(send)? } else { unescape(send) };
        if bytes.len() > MAX_REQUEST {
            return Err(format!("at most {MAX_REQUEST} bytes"));
        }
        Ok(bytes)
    };
    match kind {
        "http" => {
            let tls = req["tls"].as_bool().unwrap_or(false);
            let port = port.unwrap_or(if tls { 443 } else { 80 });
            let path = req["path"].as_str().unwrap_or("/");
            if !path.starts_with('/') {
                return Err("path starts with /".into());
            }
            let method = reqwest::Method::from_bytes(req["method"].as_str().unwrap_or("GET").as_bytes())
                .map_err(|_| "method is an HTTP method".to_string())?;
            let url = format!("{}://{ip}:{port}{path}", if tls { "https" } else { "http" });
            let client = reqwest::Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .no_proxy()
                .timeout(wait.max(Duration::from_secs(1)))
                .tls_danger_accept_invalid_certs(true)
                .tls_danger_accept_invalid_hostnames(true)
                .build()
                .map_err(|e| e.to_string())?;
            let mut r = client.request(method, &url);
            if let Some(h) = req["headers"].as_object() {
                for (k, v) in h.iter().take(32) {
                    if let Some(v) = v.as_str() {
                        r = r.header(k.as_str(), v);
                    }
                }
            }
            if let Some(b) = req.get("body") {
                let body = match b {
                    Value::String(s) => s.clone().into_bytes(),
                    Value::Null => vec![],
                    other => other.to_string().into_bytes(),
                };
                if body.len() > MAX_REQUEST {
                    return Err(format!("at most {MAX_REQUEST} bytes"));
                }
                r = r.body(body);
            }
            let started = Instant::now();
            let resp = r.send().await.map_err(|e| e.to_string())?;
            let status = resp.status().as_u16();
            let headers: Vec<Value> = resp
                .headers()
                .iter()
                .take(48)
                .map(|(k, v)| json!([k.as_str(), printable(v.as_bytes(), 300)]))
                .collect();
            let body = read_capped(resp, MAX_ANSWER).await;
            Ok(
                json!({"url": url, "status": status, "headers": headers, "ms": started.elapsed().as_millis() as u64, "body": answer(&body)}),
            )
        }
        "tcp" => {
            let port = port.ok_or("port is required")?;
            let data = payload(req)?;
            tokio::task::spawn_blocking(move || -> Result<Value, String> {
                let mut s =
                    TcpStream::connect_timeout(&SocketAddr::from((ip, port)), CONNECT).map_err(|e| e.to_string())?;
                s.write_all(&data).map_err(|e| e.to_string())?;
                let got = read_until(wait, |buf| {
                    s.set_read_timeout(Some(Duration::from_millis(100))).ok();
                    s.read(buf)
                });
                Ok(json!({"received": answer(&got)}))
            })
            .await
            .map_err(|e| e.to_string())?
        }
        "udp" => {
            let port = port.ok_or("port is required")?;
            let data = payload(req)?;
            tokio::task::spawn_blocking(move || -> Result<Value, String> {
                let s = UdpSocket::bind("0.0.0.0:0").map_err(|e| e.to_string())?;
                s.send_to(&data, (ip, port)).map_err(|e| e.to_string())?;
                s.set_read_timeout(Some(Duration::from_millis(100))).ok();
                let deadline = Instant::now() + wait;
                let mut answers = Vec::new();
                let mut buf = vec![0u8; 9000];
                let mut total = 0;
                while Instant::now() < deadline && answers.len() < 16 && total < MAX_ANSWER {
                    if let Ok((n, from)) = s.recv_from(&mut buf)
                        && from.ip() == std::net::IpAddr::V4(ip)
                    {
                        total += n;
                        answers.push(json!({"from_port": from.port(), "data": answer(&buf[..n])}));
                    }
                }
                Ok(json!({"answers": answers}))
            })
            .await
            .map_err(|e| e.to_string())?
        }
        _ => Err("kind is http, tcp or udp".into()),
    }
}

/// Read until `wait` passes or [`MAX_ANSWER`] bytes came.
fn read_until(wait: Duration, mut read: impl FnMut(&mut [u8]) -> std::io::Result<usize>) -> Vec<u8> {
    let deadline = Instant::now() + wait;
    let mut got = Vec::new();
    let mut buf = [0u8; 4096];
    while Instant::now() < deadline && got.len() < MAX_ANSWER {
        match read(&mut buf) {
            Ok(0) => break,
            Ok(n) => got.extend_from_slice(&buf[..n]),
            Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {}
            Err(_) => break,
        }
    }
    got.truncate(MAX_ANSWER);
    got
}

/// Bytes as `{"text"}` when they're UTF-8 text, else `{"hex"}`, with their length.
pub fn answer(bytes: &[u8]) -> Value {
    match std::str::from_utf8(bytes) {
        Ok(s) if !s.chars().any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t')) => {
            json!({"length": bytes.len(), "text": s})
        }
        _ => json!({"length": bytes.len(), "hex": bytes.iter().map(|b| format!("{b:02x}")).collect::<String>()}),
    }
}

/// Hex digits, spaces and colons between them allowed.
pub fn from_hex(s: &str) -> Result<Vec<u8>, String> {
    let digits: String = s.chars().filter(|c| !matches!(c, ' ' | ':' | '-' | '\n')).collect();
    if !digits.len().is_multiple_of(2) {
        return Err("hex needs an even number of digits".into());
    }
    (0..digits.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&digits[i..i + 2], 16).map_err(|_| "not hex".to_string()))
        .collect()
}

/// Text with `\r`, `\n`, `\t` and `\\` escapes, so a line protocol's endings can be typed.
pub fn unescape(s: &str) -> Vec<u8> {
    let mut out = Vec::new();
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('r') => out.push(b'\r'),
                Some('n') => out.push(b'\n'),
                Some('t') => out.push(b'\t'),
                Some('\\') => out.push(b'\\'),
                Some(o) => {
                    out.push(b'\\');
                    let mut b = [0; 4];
                    out.extend_from_slice(o.encode_utf8(&mut b).as_bytes());
                }
                None => out.push(b'\\'),
            }
        } else {
            let mut b = [0; 4];
            out.extend_from_slice(c.encode_utf8(&mut b).as_bytes());
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn titles_and_text() {
        assert_eq!(html_title("<html><head><TITLE>Tasmota &amp; co\n</title>").as_deref(), Some("Tasmota & co"));
        assert_eq!(html_title("<title></title>"), None);
        assert_eq!(html_title("no title"), None);
        assert_eq!(printable(b"SSH-2.0-dropbear\r\n", 200), "SSH-2.0-dropbear");
    }

    #[test]
    fn payloads_and_answers() {
        assert_eq!(from_hex("de ad:be-ef").unwrap(), [0xde, 0xad, 0xbe, 0xef]);
        assert!(from_hex("abc").is_err());
        assert!(from_hex("zz").is_err());
        assert_eq!(unescape(r"getversion\r"), b"getversion\r");
        assert_eq!(unescape(r"a\\b\x"), b"a\\b\\x");
        assert_eq!(answer(b"ok\r\n"), json!({"length": 4, "text": "ok\r\n"}));
        assert_eq!(answer(&[0, 1, 0xff]), json!({"length": 3, "hex": "0001ff"}));
    }

    #[test]
    fn port_lists_agree() {
        for p in GREETS.iter().chain(&HTTP).chain(&HTTPS) {
            assert!(PORTS.iter().any(|(q, _)| q == p), "{p} isn't in PORTS");
        }
    }

    #[tokio::test]
    async fn probe_checks_its_request() {
        let ip = Ipv4Addr::LOCALHOST;
        assert!(probe(ip, &json!({"kind": "gopher"})).await.is_err());
        assert!(probe(ip, &json!({"kind": "tcp"})).await.unwrap_err().contains("port"));
        assert!(probe(ip, &json!({"kind": "http", "path": "x"})).await.unwrap_err().contains("path"));
        assert!(probe(ip, &json!({"kind": "udp", "port": 9, "send": "zz", "hex": true})).await.is_err());
    }
}
