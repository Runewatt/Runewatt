//! Still pictures from a camera's snapshot URL.
//!
//! The request goes to the address that passed the LAN checks (the name is pinned to it, so
//! DNS can't change it between the check and the request). Basic and digest authentication
//! are answered; redirects are not followed; the picture must be an image and at most
//! [`MAX_BYTES`].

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
}

impl std::fmt::Debug for SnapshotSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SnapshotSource").field("url", &self.url.as_str()).field("pin", &self.pin).finish()
    }
}

pub struct Snapshot {
    pub content_type: String,
    pub body: Bytes,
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
    let client = b.build().map_err(|e| e.to_string())?;
    let mut resp = client.get(src.url.clone()).send().await.map_err(|e| format!("the camera didn't answer: {e}"))?;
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
            .map_err(|e| format!("the camera didn't answer: {e}"))?;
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
    while let Some(chunk) = resp.chunk().await.map_err(|e| e.to_string())? {
        if body.len() + chunk.len() > MAX_BYTES {
            return Err(format!("the picture is over {} MiB", MAX_BYTES >> 20));
        }
        body.extend_from_slice(&chunk);
    }
    Ok(Snapshot { content_type, body: body.into() })
}
