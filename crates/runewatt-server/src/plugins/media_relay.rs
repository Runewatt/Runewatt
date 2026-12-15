//! The media relay (`runewatt:media-relay`, `wit/media-relay/v0.1.0`): addresses speakers can
//! play a plugin's media from without seeing where it comes from.
//!
//! A plugin publishes a source (an http(s) address plus credential headers) and gets back
//! `{base}/api/media_relay/<token>.<suffix>`, where `base` is the address players fetch from
//! (Settings › General, as for spoken messages). The 128-bit random token is the only
//! credential: the route needs no sign-in, and tokens are compared in constant time. Each
//! fetch goes to the source under the plugin's grants as they are at that moment: a LAN
//! source through the same checks as the plugin's own `lan:http` connections (pinned to the
//! address that passed, and to the certificate the plugin pinned over HTTPS), an internet
//! source through the plugin's own client and `network:http` allowlist (public addresses only).
//!
//! Redirects are never followed. `Range` goes to the source; only an `audio/*` or `image/*`
//! answer (not SVG or a playlist) comes back, with only its `Content-Type`, `Content-Length`,
//! `Content-Range` and `Accept-Ranges`. Neither the source's address nor its headers reach
//! a log or an error. Per plugin: at most [`MAX_TOKENS`] addresses (publishing more drops the
//! oldest), [`MAX_STREAMS`] streams at once, each address living at most [`MAX_TTL`]. All of
//! a plugin's addresses stop when it stops, is reconfigured or is removed, and streams in
//! progress end with them.

use super::PluginSystem;
use axum::http::{HeaderMap, HeaderName, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use bytes::Bytes;
use parking_lot::Mutex;
use runewatt_api::routes::RouteSpec;
use runewatt_api::scope::Need;
use runewatt_plugin_host::PluginStatus;
use runewatt_plugin_host::bridge::MediaSource;
use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};
use url::Url;

/// Addresses one plugin may have at once.
pub const MAX_TOKENS: usize = 64;
/// Streams of one plugin's addresses at once.
pub const MAX_STREAMS: usize = 8;
/// The longest an address lives.
pub const MAX_TTL: Duration = Duration::from_secs(24 * 60 * 60);
/// Connecting to the source and getting its answer.
const OPEN: Duration = Duration::from_secs(10);
/// The longest the source may go quiet in the middle of a stream.
const IDLE: Duration = Duration::from_secs(30);
/// The most a stream passes on.
const MAX_BYTES: usize = 1 << 31;

struct Entry {
    token: String,
    plugin: String,
    source: MediaSource,
    suffix: String,
    until: Instant,
    revoked: Arc<AtomicBool>,
}

/// What an address plays, found by [`MediaRelay::find`].
pub struct Found {
    pub plugin: String,
    pub source: MediaSource,
    /// Set when the address is revoked, ending its streams.
    pub revoked: Arc<AtomicBool>,
}

#[derive(Default)]
pub struct MediaRelay {
    entries: Mutex<Vec<Entry>>,
    streams: Arc<Mutex<HashMap<String, usize>>>,
    serving_at: OnceLock<SocketAddr>,
}

/// One of a plugin's [`MAX_STREAMS`], given back when dropped.
pub struct Slot {
    streams: Arc<Mutex<HashMap<String, usize>>>,
    plugin: String,
}

impl Drop for Slot {
    fn drop(&mut self) {
        let mut streams = self.streams.lock();
        if let Some(n) = streams.get_mut(&self.plugin) {
            *n -= 1;
            if *n == 0 {
                streams.remove(&self.plugin);
            }
        }
    }
}

fn same(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// The token in an address or file name: `.../<token>.<suffix>`.
fn split(file: &str) -> Option<(&str, &str)> {
    let file = file.rsplit('/').next()?;
    let (token, suffix) = file.split_once('.')?;
    (token.len() == 32 && token.bytes().all(|b| b.is_ascii_hexdigit())).then_some((token, suffix))
}

impl MediaRelay {
    /// Where the server listens, for the players' address when Settings gives none.
    pub fn serving_at(&self, addr: SocketAddr) {
        let _ = self.serving_at.set(addr);
    }

    pub fn listening(&self) -> Option<SocketAddr> {
        self.serving_at.get().copied()
    }

    /// A new address for `plugin` playing `source`, at `base`.
    pub fn publish(&self, base: &str, plugin: &str, source: MediaSource, ttl: Duration, suffix: &str) -> String {
        self.publish_at(Instant::now(), base, plugin, source, ttl, suffix)
    }

    fn publish_at(
        &self,
        now: Instant,
        base: &str,
        plugin: &str,
        source: MediaSource,
        ttl: Duration,
        suffix: &str,
    ) -> String {
        let token = hex::encode(rand::random::<[u8; 16]>());
        let mut entries = self.entries.lock();
        entries.retain(|e| e.until > now && !e.revoked.load(Ordering::Relaxed));
        while entries.iter().filter(|e| e.plugin == plugin).count() >= MAX_TOKENS {
            let Some(i) = entries.iter().position(|e| e.plugin == plugin) else { break };
            entries.remove(i).revoked.store(true, Ordering::Relaxed);
        }
        entries.push(Entry {
            token: token.clone(),
            plugin: plugin.to_owned(),
            source,
            suffix: suffix.to_owned(),
            until: now + ttl.min(MAX_TTL),
            revoked: Arc::default(),
        });
        format!("{}/api/media_relay/{token}.{suffix}", base.trim_end_matches('/'))
    }

    /// Stop serving `plugin`'s address `url`, or all of its addresses.
    pub fn revoke(&self, plugin: &str, url: Option<&str>) {
        let token = url.map(|u| split(u).map(|(t, _)| t));
        if token == Some(None) {
            return;
        }
        self.entries.lock().retain(|e| {
            let hit = e.plugin == plugin && token.flatten().is_none_or(|t| same(t.as_bytes(), e.token.as_bytes()));
            if hit {
                e.revoked.store(true, Ordering::Relaxed);
            }
            !hit
        });
    }

    /// What `<token>.<suffix>` plays, while it's live.
    pub fn find(&self, file: &str) -> Option<Found> {
        self.find_at(Instant::now(), file)
    }

    fn find_at(&self, now: Instant, file: &str) -> Option<Found> {
        let (token, suffix) = split(file)?;
        let mut entries = self.entries.lock();
        entries.retain(|e| e.until > now && !e.revoked.load(Ordering::Relaxed));
        // Every live token is compared, in constant time each.
        let mut hit = None;
        for e in entries.iter() {
            if same(e.token.as_bytes(), token.as_bytes()) {
                hit = Some(e);
            }
        }
        let e = hit.filter(|e| e.suffix == suffix)?;
        Some(Found { plugin: e.plugin.clone(), source: e.source.clone(), revoked: e.revoked.clone() })
    }

    /// One of `plugin`'s stream slots, unless all [`MAX_STREAMS`] are in use.
    pub fn slot(&self, plugin: &str) -> Option<Slot> {
        let mut streams = self.streams.lock();
        let n = streams.entry(plugin.to_owned()).or_default();
        if *n >= MAX_STREAMS {
            return None;
        }
        *n += 1;
        Some(Slot { streams: self.streams.clone(), plugin: plugin.to_owned() })
    }
}

/// The media type of an answer the relay passes on: `audio/*` or `image/*`, lowercase and
/// without parameters, except SVG (it can carry scripts) and playlists (they point elsewhere).
pub fn media_type(content_type: &str) -> Option<String> {
    let t = content_type.split(';').next().unwrap_or("").trim().to_ascii_lowercase();
    let (kind, sub) = t.split_once('/')?;
    let token = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"+-.".contains(&b));
    let playlist = sub.contains("mpegurl") || sub.contains("scpls") || sub.contains("x-ms-asx");
    (matches!(kind, "audio" | "image") && token(sub) && !sub.contains("svg") && !playlist).then_some(t)
}

/// The `Range` a player asked for, if it's a plain byte range worth passing on.
pub fn range(headers: &HeaderMap) -> Option<String> {
    let r = headers.get(header::RANGE)?.to_str().ok()?.trim();
    let spec = r.strip_prefix("bytes=")?;
    (r.len() <= 128 && !spec.is_empty() && spec.bytes().all(|b| b.is_ascii_digit() || b",- ".contains(&b)))
        .then(|| r.to_owned())
}

fn header<'a>(headers: &'a [(String, String)], name: &str) -> Option<&'a str> {
    headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.trim())
}

/// What the relay answers for the source's `status` and `headers`: the status and the
/// headers passed on, or the status to answer with instead (a redirect is a bad gateway).
pub fn answer(
    status: u16,
    headers: &[(String, String)],
) -> Result<(StatusCode, Vec<(HeaderName, String)>), StatusCode> {
    let content_range = header(headers, "content-range")
        .filter(|v| {
            v.len() <= 100
                && v.strip_prefix("bytes ")
                    .is_some_and(|r| r.bytes().all(|b| b.is_ascii_digit() || b"-/*".contains(&b)))
        })
        .map(|v| (header::CONTENT_RANGE, v.to_owned()));
    match status {
        200 | 206 => {
            let t = header(headers, "content-type").and_then(media_type).ok_or(StatusCode::BAD_GATEWAY)?;
            let mut out = vec![(header::CONTENT_TYPE, t)];
            if let Some(n) =
                header(headers, "content-length").filter(|v| !v.is_empty() && v.bytes().all(|b| b.is_ascii_digit()))
            {
                out.push((header::CONTENT_LENGTH, n.to_owned()));
            }
            out.extend(content_range);
            if let Some(a) = header(headers, "accept-ranges").filter(|v| matches!(*v, "bytes" | "none")) {
                out.push((header::ACCEPT_RANGES, a.to_owned()));
            }
            Ok((StatusCode::from_u16(status).map_err(|_| StatusCode::BAD_GATEWAY)?, out))
        }
        416 => Ok((StatusCode::RANGE_NOT_SATISFIABLE, content_range.into_iter().collect())),
        404 | 410 => Err(StatusCode::NOT_FOUND),
        _ => Err(StatusCode::BAD_GATEWAY),
    }
}

/// A GET to a LAN source at `pin` (the address that passed the plugin's grants), trusting
/// `cert` (the leaf the plugin pinned) over HTTPS when there is one. No redirects or proxies.
async fn fetch_local(
    url: &Url,
    pin: SocketAddr,
    cert: Option<&str>,
    headers: &[(String, String)],
) -> Result<reqwest::Response, StatusCode> {
    let host = url.host_str().ok_or(StatusCode::BAD_GATEWAY)?;
    let mut b = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .no_proxy()
        .connect_timeout(OPEN)
        .user_agent(concat!("Runewatt/", env!("CARGO_PKG_VERSION")))
        .resolve(host, pin);
    if let Some(want) = cert.filter(|_| url.scheme() == "https") {
        let tls = crate::camera::snapshot::pinned::config(want).map_err(|_| StatusCode::BAD_GATEWAY)?;
        b = b.tls_backend_preconfigured(tls);
    }
    let client = b.build().map_err(|_| StatusCode::BAD_GATEWAY)?;
    let mut req = client.get(url.clone());
    for (k, v) in headers {
        req = req.header(k.as_str(), v.as_str());
    }
    tokio::time::timeout(OPEN, req.send())
        .await
        .map_err(|_| StatusCode::GATEWAY_TIMEOUT)?
        .map_err(|_| StatusCode::BAD_GATEWAY)
}

/// The source's answer, fetched under `plugin`'s grants as they are now.
async fn open(
    sys: &PluginSystem,
    plugin: &str,
    src: &MediaSource,
    range: Option<String>,
) -> Result<reqwest::Response, StatusCode> {
    let mut headers = src.headers.clone();
    headers.extend(range.map(|r| ("Range".to_owned(), r)));
    if !src.local {
        return sys.bridge.relay_response(plugin, &src.url, headers).await.map_err(|_| StatusCode::BAD_GATEWAY);
    }
    let url = Url::parse(&src.url).map_err(|_| StatusCode::BAD_GATEWAY)?;
    let host = url.host_str().ok_or(StatusCode::BAD_GATEWAY)?.to_owned();
    let port = url.port_or_known_default().ok_or(StatusCode::BAD_GATEWAY)?;
    let ip = sys
        .manager
        .check_lan_target(plugin, "http", host.trim_matches(['[', ']']), port)
        .await
        .map_err(|_| StatusCode::FORBIDDEN)?;
    let cert = if url.scheme() == "https" { sys.manager.lan_pin(plugin, &format!("{host}:{port}")) } else { None };
    fetch_local(&url, SocketAddr::new(ip, port), cert.as_deref(), &headers).await
}

/// The body of `resp`, ending when the address is revoked or the source goes quiet for
/// [`IDLE`]; holds `slot` until it ends.
fn body(resp: reqwest::Response, revoked: Arc<AtomicBool>, slot: Slot) -> axum::body::Body {
    let fail = || std::io::Error::other("the media source stopped");
    let state = Some((resp, 0usize, slot));
    axum::body::Body::from_stream(futures::stream::unfold(state, move |state| {
        let revoked = revoked.clone();
        async move {
            let (mut resp, sent, slot) = state?;
            if revoked.load(Ordering::Relaxed) {
                return Some((Err(fail()), None));
            }
            match tokio::time::timeout(IDLE, resp.chunk()).await {
                Ok(Ok(Some(b))) if b.len() <= MAX_BYTES - sent => {
                    let sent = sent + b.len();
                    Some((Ok::<Bytes, std::io::Error>(b), Some((resp, sent, slot))))
                }
                Ok(Ok(None)) => None,
                _ => Some((Err(fail()), None)),
            }
        }
    }))
}

async fn serve(sys: Arc<PluginSystem>, file: String, asked: HeaderMap) -> Response {
    let relay = &sys.bridge.media_relay;
    let Some(found) = relay.find(&file) else { return StatusCode::NOT_FOUND.into_response() };
    if !matches!(sys.manager.status(&found.plugin), Some(PluginStatus::Running)) {
        return StatusCode::NOT_FOUND.into_response();
    }
    let Some(slot) = relay.slot(&found.plugin) else {
        return (StatusCode::SERVICE_UNAVAILABLE, [(header::RETRY_AFTER, "5")]).into_response();
    };
    let resp = match open(&sys, &found.plugin, &found.source, range(&asked)).await {
        Ok(r) => r,
        Err(s) => return s.into_response(),
    };
    let headers: Vec<(String, String)> = resp
        .headers()
        .iter()
        .filter_map(|(k, v)| v.to_str().ok().map(|v| (k.as_str().to_owned(), v.to_owned())))
        .collect();
    let (status, pass) = match answer(resp.status().as_u16(), &headers) {
        Ok(a) => a,
        Err(s) => return s.into_response(),
    };
    let mut out = Response::new(if status == StatusCode::RANGE_NOT_SATISFIABLE {
        axum::body::Body::empty()
    } else {
        body(resp, found.revoked, slot)
    });
    *out.status_mut() = status;
    let h = out.headers_mut();
    for (k, v) in pass {
        if let Ok(v) = HeaderValue::from_str(&v) {
            h.insert(k, v);
        }
    }
    h.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    h.insert(header::CONTENT_SECURITY_POLICY, HeaderValue::from_static("sandbox"));
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("private, no-store"));
    out
}

/// `GET /api/media_relay/<token>.<suffix>`: what a plugin published for speakers.
pub fn routes(sys: &Arc<PluginSystem>) -> Vec<RouteSpec> {
    let sys = sys.clone();
    vec![
        RouteSpec::get(
            "/api/media_relay/{file}",
            "media_relay",
            "plugins",
            Need::Public,
            "Media a plugin published for speakers, by the token it was given (for at most a day)",
            move || {
                let sys = sys.clone();
                axum::routing::get(move |axum::extract::Path(file): axum::extract::Path<String>, asked: HeaderMap| {
                    serve(sys.clone(), file, asked)
                })
            },
        )
        .not_for_agents(),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    fn src() -> MediaSource {
        MediaSource { url: "http://music.lan:4533/rest/stream?id=1".into(), headers: vec![], local: true }
    }

    fn file(url: &str) -> &str {
        url.rsplit('/').next().unwrap()
    }

    #[test]
    fn addresses_expire_and_can_be_revoked() {
        let r = MediaRelay::default();
        let now = Instant::now();
        let url = r.publish_at(now, "http://rw:9288/", "a.b", src(), Duration::from_secs(60), "mp3");
        assert!(url.starts_with("http://rw:9288/api/media_relay/") && url.ends_with(".mp3"), "{url}");
        let f = file(&url);
        let found = r.find_at(now + Duration::from_secs(59), f).unwrap();
        assert_eq!((found.plugin.as_str(), found.source), ("a.b", src()));
        assert!(r.find_at(now + Duration::from_secs(60), f).is_none(), "expired");

        let url = r.publish_at(now, "http://rw:9288", "a.b", src(), Duration::from_secs(60), "mp3");
        let live = r.find_at(now, file(&url)).unwrap().revoked;
        // Another plugin can't revoke it, and a wrong suffix or token finds nothing.
        r.revoke("c.d", Some(&url));
        assert!(r.find_at(now, &file(&url).replace(".mp3", ".flac")).is_none());
        assert!(r.find_at(now, &format!("{}.mp3", "0".repeat(32))).is_none());
        assert!(r.find_at(now, "../etc.mp3").is_none());
        assert!(r.find_at(now, file(&url)).is_some());
        r.revoke("a.b", Some(&url));
        assert!(r.find_at(now, file(&url)).is_none());
        assert!(live.load(Ordering::Relaxed), "streams in progress end");

        // Revoking everything (stop, reconfigure, removal) leaves other plugins' addresses.
        let mine = r.publish_at(now, "http://rw", "a.b", src(), Duration::from_secs(60), "mp3");
        let theirs = r.publish_at(now, "http://rw", "c.d", src(), Duration::from_secs(60), "mp3");
        r.revoke("a.b", None);
        assert!(r.find_at(now, file(&mine)).is_none());
        assert!(r.find_at(now, file(&theirs)).is_some());
    }

    #[test]
    fn addresses_and_streams_are_capped_per_plugin() {
        let r = MediaRelay::default();
        let now = Instant::now();
        let long = r.publish_at(now, "http://rw", "a.b", src(), Duration::from_secs(7 * 86400), "mp3");
        assert!(r.find_at(now + MAX_TTL - Duration::from_secs(1), file(&long)).is_some());
        assert!(r.find_at(now + MAX_TTL, file(&long)).is_none(), "a day at most");

        let urls: Vec<String> = (0..MAX_TOKENS + 1)
            .map(|_| r.publish_at(now, "http://rw", "a.b", src(), Duration::from_secs(60), "mp3"))
            .collect();
        let other = r.publish_at(now, "http://rw", "c.d", src(), Duration::from_secs(60), "mp3");
        assert!(r.find_at(now, file(&urls[0])).is_none(), "the oldest is dropped");
        assert!(urls[1..].iter().all(|u| r.find_at(now, file(u)).is_some()));
        assert!(r.find_at(now, file(&other)).is_some());

        let slots: Vec<Slot> = (0..MAX_STREAMS).map(|_| r.slot("a.b").unwrap()).collect();
        assert!(r.slot("a.b").is_none());
        assert!(r.slot("c.d").is_some(), "per plugin");
        drop(slots);
        assert!(r.slot("a.b").is_some());
    }

    #[test]
    fn only_audio_and_pictures_come_back() {
        assert_eq!(media_type("audio/mpeg").as_deref(), Some("audio/mpeg"));
        assert_eq!(media_type("Audio/FLAC; charset=x").as_deref(), Some("audio/flac"));
        assert_eq!(media_type("image/jpeg").as_deref(), Some("image/jpeg"));
        for bad in [
            "text/html",
            "application/json",
            "image/svg+xml",
            "audio/x-mpegurl",
            "audio/x-scpls",
            "audio/",
            "audio",
            "",
            "audio/a b",
        ] {
            assert_eq!(media_type(bad), None, "{bad}");
        }
        let h = |t: &str| vec![("Content-Type".to_owned(), t.to_owned())];
        assert_eq!(answer(200, &h("text/html; charset=utf-8")), Err(StatusCode::BAD_GATEWAY));
        assert_eq!(answer(200, &[]), Err(StatusCode::BAD_GATEWAY));
        // Only the listed headers pass, checked.
        let (s, out) = answer(
            200,
            &[
                ("content-type".into(), "audio/mpeg".into()),
                ("content-length".into(), "1234".into()),
                ("accept-ranges".into(), "bytes".into()),
                ("set-cookie".into(), "session=x".into()),
                ("x-subsonic-token".into(), "t".into()),
                ("location".into(), "http://elsewhere".into()),
            ],
        )
        .unwrap();
        assert_eq!(s, StatusCode::OK);
        assert_eq!(
            out,
            vec![
                (header::CONTENT_TYPE, "audio/mpeg".into()),
                (header::CONTENT_LENGTH, "1234".into()),
                (header::ACCEPT_RANGES, "bytes".into()),
            ]
        );
    }

    #[test]
    fn redirects_are_not_passed_on() {
        for s in [301, 302, 303, 307, 308] {
            let h = vec![
                ("location".to_owned(), "http://elsewhere/".to_owned()),
                ("content-type".into(), "audio/mpeg".into()),
            ];
            assert_eq!(answer(s, &h), Err(StatusCode::BAD_GATEWAY), "{s}");
        }
        assert_eq!(answer(401, &[]), Err(StatusCode::BAD_GATEWAY));
        assert_eq!(answer(404, &[]), Err(StatusCode::NOT_FOUND));
        assert_eq!(answer(500, &[]), Err(StatusCode::BAD_GATEWAY));
    }

    #[test]
    fn ranges_pass_both_ways() {
        let mut asked = HeaderMap::new();
        asked.insert(header::RANGE, HeaderValue::from_static("bytes=100-"));
        assert_eq!(range(&asked).as_deref(), Some("bytes=100-"));
        asked.insert(header::RANGE, HeaderValue::from_static("bytes=0-1,5-9"));
        assert_eq!(range(&asked).as_deref(), Some("bytes=0-1,5-9"));
        for bad in ["items=0-1", "bytes=", "bytes=0-1\tx", "bytes=a-b"] {
            asked.insert(header::RANGE, HeaderValue::from_str(bad).unwrap());
            assert_eq!(range(&asked), None, "{bad}");
        }
        assert_eq!(range(&HeaderMap::new()), None);
        let (s, out) = answer(
            206,
            &[("content-type".into(), "audio/flac".into()), ("content-range".into(), "bytes 100-199/1000".into())],
        )
        .unwrap();
        assert_eq!(s, StatusCode::PARTIAL_CONTENT);
        assert!(out.contains(&(header::CONTENT_RANGE, "bytes 100-199/1000".into())));
        let (s, out) = answer(416, &[("content-range".into(), "bytes */1000".into())]).unwrap();
        assert_eq!((s, out), (StatusCode::RANGE_NOT_SATISFIABLE, vec![(header::CONTENT_RANGE, "bytes */1000".into())]));
    }

    /// A one-request HTTP server on loopback answering `reply`; gives back what it was asked.
    async fn source(reply: &'static str) -> (SocketAddr, tokio::task::JoinHandle<String>) {
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let at = l.local_addr().unwrap();
        let task = tokio::spawn(async move {
            let (mut c, _) = l.accept().await.unwrap();
            let mut got = Vec::new();
            let mut buf = [0u8; 1024];
            while !got.windows(4).any(|w| w == b"\r\n\r\n") {
                let n = c.read(&mut buf).await.unwrap();
                if n == 0 {
                    break;
                }
                got.extend_from_slice(&buf[..n]);
            }
            c.write_all(reply.as_bytes()).await.unwrap();
            String::from_utf8_lossy(&got).into_owned()
        });
        (at, task)
    }

    #[tokio::test]
    async fn a_local_source_gets_the_range_and_its_redirects_are_not_followed() {
        let _ = rustls::crypto::ring::default_provider().install_default();
        let (at, asked) =
            source("HTTP/1.1 206 Partial Content\r\nContent-Type: audio/mpeg\r\nContent-Range: bytes 2-3/4\r\nContent-Length: 2\r\n\r\nab")
                .await;
        let url = Url::parse("http://music.lan/rest/stream?id=1").unwrap();
        let headers =
            vec![("Authorization".to_owned(), "Basic eA==".to_owned()), ("Range".to_owned(), "bytes=2-".to_owned())];
        let resp = fetch_local(&url, at, None, &headers).await.unwrap();
        let asked = asked.await.unwrap().to_ascii_lowercase();
        assert!(asked.contains("range: bytes=2-") && asked.contains("authorization: basic ea=="), "{asked}");
        assert!(asked.contains("host: music.lan"), "{asked}");
        assert_eq!(resp.status().as_u16(), 206);
        assert_eq!(resp.headers()["content-range"], "bytes 2-3/4");

        let (at, _) = source("HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:1/x\r\nContent-Length: 0\r\n\r\n").await;
        let resp = fetch_local(&url, at, None, &[]).await.unwrap();
        assert_eq!(resp.status().as_u16(), 302, "not followed");
        let headers: Vec<(String, String)> =
            resp.headers().iter().map(|(k, v)| (k.to_string(), v.to_str().unwrap().to_owned())).collect();
        assert_eq!(answer(302, &headers), Err(StatusCode::BAD_GATEWAY));
    }
}
