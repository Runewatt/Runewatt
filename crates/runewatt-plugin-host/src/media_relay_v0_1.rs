//! Optional media relay (`runewatt:media-relay@0.1.0`): addresses speakers can play a plugin's
//! media from without its credentials. The server side checks and serves them.
use crate::bridge::{BridgeError, BridgeResult, MediaSource};
use crate::runtime::PluginState;

wasmtime::component::bindgen!({
    path: ["../../wit/media-relay/v0.1.0"],
    world: "runewatt:media-relay/imports",
    imports: { default: async },
});

pub(crate) use self::Imports as World;
use self::runewatt::media_relay::media_relay as w;

impl w::Host for PluginState {
    async fn publish(&mut self, source: w::Source, ttl_s: u32, suffix: String) -> Result<String, String> {
        let source = MediaSource { url: source.url, headers: source.headers, local: source.local };
        self.link.media_relay_publish(source, ttl_s, suffix).await.map_err(|e| e.to_string())
    }

    async fn revoke(&mut self, url: String) {
        self.link.media_relay_revoke(url).await;
    }
}

/// The most headers a source carries, and the most bytes of each (name and value together).
const MAX_HEADERS: usize = 8;
const MAX_HEADER_BYTES: usize = 4096;
/// The longest a published address works.
const MAX_TTL_S: u32 = 86_400;

/// The headers a source may carry: credentials only, like camera snapshots'.
fn credential_header(name: &str) -> bool {
    ["authorization", "cookie", "x-api-key"].iter().any(|h| name.eq_ignore_ascii_case(h))
}

/// Check what a plugin asks to publish, without echoing the address (it may hold credentials).
/// Shared with the plugin harness, so its fake relay refuses what the server refuses.
pub fn check(source: &MediaSource, ttl_s: u32, suffix: &str) -> Result<url::Url, BridgeError> {
    let invalid = |m: &str| BridgeError::Invalid(m.into());
    if !(1..=MAX_TTL_S).contains(&ttl_s) {
        return Err(invalid("ttl-s must be 1 to 86400 seconds"));
    }
    if suffix.is_empty() || suffix.len() > 8 || !suffix.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit()) {
        return Err(invalid("suffix must be 1 to 8 lowercase letters or digits"));
    }
    if source.headers.len() > MAX_HEADERS
        || source.headers.iter().any(|(k, v)| k.len() + v.len() > MAX_HEADER_BYTES || v.contains(['\r', '\n', '\0']))
    {
        return Err(invalid("a media source takes at most 8 headers of at most 4 KiB each"));
    }
    if let Some((k, _)) = source.headers.iter().find(|(k, _)| !credential_header(k)) {
        return Err(BridgeError::Invalid(format!(
            "header {k} isn't allowed on a media source (Authorization, Cookie and X-API-Key are)"
        )));
    }
    let url = url::Url::parse(&source.url).map_err(|_| invalid("the media source isn't a valid address"))?;
    if !matches!(url.scheme(), "http" | "https") || url.host_str().is_none() {
        return Err(invalid("the media source must be an http:// or https:// address"));
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(invalid("credentials go in the query or the headers, not before the host"));
    }
    Ok(url)
}

impl crate::runtime::HostSide {
    /// Check the arguments and that the plugin may reach the source now, then ask the server.
    pub(crate) async fn media_relay_publish(
        &self,
        source: MediaSource,
        ttl_s: u32,
        suffix: String,
    ) -> BridgeResult<String> {
        let url = check(&source, ttl_s, &suffix)?;
        if source.local {
            let lan = self.shared.lan.clone().ok_or_else(|| {
                BridgeError::Denied(format!(
                    "a local media source needs \"extensions\": [\"{}\"] and a lan:http grant",
                    runewatt_lan::EXTENSION
                ))
            })?;
            let host = url.host_str().unwrap_or_default().trim_matches(['[', ']']).to_owned();
            let port = url.port_or_known_default().unwrap_or(80);
            // Resolution can block, so it runs off the async runtime.
            tokio::task::spawn_blocking(move || crate::runtime::lock_lan(&lan).check_lan_target("http", &host, port))
                .await
                .map_err(|e| BridgeError::Internal(format!("LAN check failed: {e}")))?
                .map_err(crate::runtime::lan_err)?;
        } else {
            self.shared.http_request("GET".into(), source.url.clone(), vec![], None, Some(1))?;
        }
        let ttl = std::time::Duration::from_secs(u64::from(ttl_s));
        self.shared.bridge.media_relay_publish(&self.shared.id, source, ttl, &suffix).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn src(url: &str, headers: &[(&str, &str)]) -> MediaSource {
        MediaSource {
            url: url.into(),
            headers: headers.iter().map(|(k, v)| ((*k).into(), (*v).into())).collect(),
            local: true,
        }
    }

    #[test]
    fn sources_are_checked_without_echoing_them() {
        let ok = src("http://192.168.1.20:4533/rest/stream?id=1&t=secret", &[("X-API-Key", "k")]);
        assert!(check(&ok, 3600, "mp3").is_ok());
        assert!(check(&ok, 0, "mp3").is_err());
        assert!(check(&ok, MAX_TTL_S + 1, "mp3").is_err());
        assert!(check(&ok, 60, "").is_err());
        assert!(check(&ok, 60, "MP3").is_err());
        assert!(check(&ok, 60, "a/b").is_err());
        assert!(check(&ok, 60, "toolongext").is_err());
        let bad = [
            src("ftp://nas/song.mp3?t=secret", &[]),
            src("http://me:secret@nas/song.mp3", &[]),
            src("not a url secret", &[]),
            src("http://nas/a.mp3?t=secret", &[("Range", "bytes=0-")]),
            src("http://nas/a.mp3?t=secret", &[("Authorization", "a\r\nX: secret")]),
        ];
        for b in &bad {
            let e = check(b, 60, "mp3").unwrap_err().to_string();
            assert!(!e.contains("secret"), "{e}");
        }
        let many: Vec<(&str, &str)> = (0..9).map(|_| ("Cookie", "a=b")).collect();
        assert!(check(&src("http://nas/a.mp3", &many), 60, "mp3").is_err());
    }

    #[test]
    fn a_source_never_shows_in_debug_output() {
        let s = src("http://nas/rest/stream?t=secret", &[("Authorization", "Bearer secret")]);
        assert!(!format!("{s:?}").contains("secret"));
    }
}
