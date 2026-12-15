//! Cover art for media players (`runewatt/media/art`).
//!
//! Plugins put a player's artwork in `entity_picture` (or `media_image_url`), usually an
//! address on the speaker or media server. The web app may only load pictures from its own
//! server, so it asks here: the picture is fetched from the address only if the plugin that
//! owns the player may reach it itself, and only if it's a PNG, JPEG or WebP picture of at
//! most [`MAX_BYTES`]; it comes back as a `data:` URL. A LAN address must pass the plugin's LAN
//! grants (and the fetch is pinned to the address that passed, as camera snapshots are). A
//! cloud service's picture (Spotify's cover art) must be an HTTPS address on the plugin's
//! granted `network:http` allowlist, and is fetched with the plugin's own internet client,
//! which reaches public addresses only and follows no redirects. The last few pictures are
//! kept, keyed by the owner, the address and where it led, and found again only after the
//! same checks pass.

use crate::camera::snapshot::{self, SnapshotSource};
use crate::entity_services::EntityServiceRouter;
use crate::plugins::PluginSystem;
use base64::Engine;
use parking_lot::Mutex;
use runewatt_api::ext::{WsCommandSpec, WsError, WsExtension, WsFuture, WsRequest};
use runewatt_api::scope::Need;
use runewatt_core::{EntityId, Runewatt};
use serde_json::{Value, json};
use std::collections::VecDeque;
use std::net::SocketAddr;
use std::sync::Arc;
use url::Url;

/// The largest picture passed on.
pub const MAX_BYTES: usize = 2 << 20;
/// How many pictures are kept.
const KEEP: usize = 24;

/// What a kept picture was fetched for: a player owned by `.0`, from address `.1`, reached at
/// `.2` on the LAN, or `None` from the internet under the owner's allowlist.
type Kept = (String, String, Option<SocketAddr>);

pub struct MediaArt {
    runewatt: Runewatt,
    router: Arc<EntityServiceRouter>,
    plugins: Option<Arc<PluginSystem>>,
    /// (owner, address, where it led; data URL), newest last.
    kept: Mutex<VecDeque<(Kept, Arc<str>)>>,
}

/// Where a player's picture is: the attribute's value, if it's one this can fetch.
pub fn picture_url(attrs: &serde_json::Map<String, Value>) -> Option<Url> {
    let raw = ["entity_picture", "media_image_url"].iter().find_map(|k| attrs.get(*k).and_then(Value::as_str))?;
    let url = Url::parse(raw.trim()).ok()?;
    (matches!(url.scheme(), "http" | "https") && url.host_str().is_some() && url.username().is_empty()).then_some(url)
}

/// A response's media type, without parameters, lowercased.
fn content_type(headers: &[(String, String)]) -> String {
    let raw = headers.iter().find(|(k, _)| k.eq_ignore_ascii_case("content-type")).map_or("", |(_, v)| v.as_str());
    raw.split(';').next().unwrap_or("").trim().to_ascii_lowercase()
}

/// The `data:` URL for a picture, if it's a kind the web app shows.
pub fn data_url(content_type: &str, body: &[u8]) -> Result<String, String> {
    if !matches!(content_type, "image/png" | "image/jpeg" | "image/webp") {
        return Err(format!("{content_type} isn't a picture the app shows"));
    }
    if body.len() > MAX_BYTES {
        return Err(format!("the picture is over {} MiB", MAX_BYTES >> 20));
    }
    Ok(format!("data:{content_type};base64,{}", base64::engine::general_purpose::STANDARD.encode(body)))
}

impl MediaArt {
    pub fn new(runewatt: Runewatt, router: Arc<EntityServiceRouter>, plugins: Option<Arc<PluginSystem>>) -> Arc<Self> {
        Arc::new(Self { runewatt, router, plugins, kept: Mutex::new(VecDeque::new()) })
    }

    async fn art(&self, entity_id: &str) -> Result<Value, WsError> {
        let none = || WsError::not_found(format!("{entity_id} has no picture"));
        let id = EntityId::new(entity_id).map_err(|_| none())?;
        if id.domain() != "media_player" {
            return Err(none());
        }
        let state = self.runewatt.states.get(&id).ok_or_else(none)?;
        let url = picture_url(&state.attributes).ok_or_else(none)?;
        let owner = self.router.owner_of(&id).ok_or_else(none)?;
        let plugins = self.plugins.as_ref().filter(|p| p.manager.status(&owner).is_some()).ok_or_else(none)?;
        if plugins.bridge.may_fetch_picture(&owner, &url) {
            let key: Kept = (owner, url.to_string(), None);
            if let Some(d) = self.find(&key) {
                return Ok(json!({ "url": d.as_ref() }));
            }
            let fail = |e: String| WsError::new("unavailable", format!("{entity_id}: {e}"));
            let resp = plugins.bridge.fetch_picture(&key.0, &url, MAX_BYTES).await.map_err(|e| fail(e.to_string()))?;
            if resp.status != 200 {
                return Err(fail(format!("the picture's address answered {}", resp.status)));
            }
            let d = data_url(&content_type(&resp.headers), &resp.body).map_err(fail)?;
            return Ok(json!({ "url": self.keep(key, d.into()).as_ref() }));
        }
        let host = url.host_str().ok_or_else(none)?.trim_matches(['[', ']']).to_owned();
        let port = url.port_or_known_default().unwrap_or(80);
        let ip = plugins
            .manager
            .check_lan_target(&owner, "http", &host, port)
            .await
            .map_err(|e| WsError::new("unauthorized", format!("{owner} may not reach {host}:{port}: {e}")))?;
        // Kept for this owner and address only: another player naming the same address gets
        // it only once its own plugin passes the same check.
        let pin = SocketAddr::new(ip, port);
        let key: Kept = (owner, url.to_string(), Some(pin));
        if let Some(d) = self.find(&key) {
            return Ok(json!({ "url": d.as_ref() }));
        }
        let src = SnapshotSource { url, pin: Some(pin), creds: None, cert_sha256: None, headers: vec![] };
        let pic = snapshot::fetch(&src).await.map_err(|e| WsError::new("unavailable", format!("{entity_id}: {e}")))?;
        let d = data_url(&pic.content_type, &pic.body)
            .map_err(|e| WsError::new("unavailable", format!("{entity_id}: {e}")))?;
        Ok(json!({ "url": self.keep(key, d.into()).as_ref() }))
    }

    fn find(&self, key: &Kept) -> Option<Arc<str>> {
        self.kept.lock().iter().find(|(k, _)| k == key).map(|(_, d)| d.clone())
    }

    fn keep(&self, key: Kept, d: Arc<str>) -> Arc<str> {
        let mut kept = self.kept.lock();
        kept.push_back((key, d.clone()));
        while kept.len() > KEEP {
            kept.pop_front();
        }
        d
    }
}

pub struct MediaArtExt(pub Arc<MediaArt>);

impl WsExtension for MediaArtExt {
    fn commands(&self) -> Vec<WsCommandSpec> {
        vec![
            WsCommandSpec::new(
                "runewatt/media/art",
                Need::StatesRead,
                "A media player's cover art as a data: URL, fetched from the address its plugin gave if the plugin may reach it",
            )
            .params(json!({"type": "object", "required": ["entity_id"], "properties": {"entity_id": {"type": "string"}}})),
        ]
    }

    fn command(&self, ty: &str, req: WsRequest) -> Option<WsFuture> {
        if ty != "runewatt/media/art" {
            return None;
        }
        let me = self.0.clone();
        Some(Box::pin(async move {
            let id = req.str("entity_id").ok_or_else(|| WsError::invalid("entity_id is required"))?.to_owned();
            if !req.scopes.can_read_entity(&id) {
                return Err(WsError::not_found(format!("{id} has no picture")));
            }
            me.art(&id).await
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn attrs(v: Value) -> serde_json::Map<String, Value> {
        v.as_object().unwrap().clone()
    }

    #[test]
    fn takes_lan_addresses_only_in_the_known_attributes() {
        let u = picture_url(&attrs(json!({ "entity_picture": "http://192.168.1.20:1400/getaa?s=1&u=x" }))).unwrap();
        assert_eq!(u.port(), Some(1400));
        assert!(picture_url(&attrs(json!({ "media_image_url": "https://jf.lan/Items/1/Images/Primary" }))).is_some());
        assert!(picture_url(&attrs(json!({ "entity_picture": "/api/media_player_proxy/x" }))).is_none());
        assert!(picture_url(&attrs(json!({ "entity_picture": "file:///etc/passwd" }))).is_none());
        assert!(picture_url(&attrs(json!({ "entity_picture": "http://user:pw@nas/a.jpg" }))).is_none());
        assert!(picture_url(&attrs(json!({ "media_title": "x" }))).is_none());
    }

    #[test]
    fn reads_the_media_type_without_parameters() {
        let h = |v: &str| vec![("Content-Type".to_owned(), v.to_owned())];
        assert_eq!(content_type(&h("image/JPEG; charset=binary")), "image/jpeg");
        assert_eq!(content_type(&h("image/webp")), "image/webp");
        assert_eq!(content_type(&[]), "");
    }

    #[test]
    fn passes_on_raster_pictures_only() {
        assert_eq!(data_url("image/png", b"\x89PNG").unwrap(), "data:image/png;base64,iVBORw==");
        assert!(data_url("image/svg+xml", b"<svg/>").is_err());
        assert!(data_url("text/html", b"<p>").is_err());
        assert!(data_url("image/jpeg", &vec![0; MAX_BYTES + 1]).is_err());
    }

    /// A picture kept for one player isn't handed out for another naming the same address
    /// before that player's own plugin passes the checks.
    #[tokio::test]
    async fn kept_pictures_need_the_checks_too() {
        let rw = Runewatt::new_in_memory();
        let router = EntityServiceRouter::new(rw.clone());
        let art = MediaArt::new(rw.clone(), router.clone(), None);
        let url = "http://192.168.1.20:1400/art.jpg";
        let id: EntityId = "media_player.den".parse().unwrap();
        let mut a = serde_json::Map::new();
        a.insert("entity_picture".into(), json!(url));
        rw.states.set(id.clone(), "playing", a, Default::default()).unwrap();
        router.claim(id, "other", Arc::new(|_| Box::pin(async { Ok(None) })));
        let kept = ("speakers".to_owned(), url.to_owned(), Some("192.168.1.20:1400".parse().unwrap()));
        art.kept.lock().push_back((kept, "data:image/jpeg;base64,AA==".into()));
        assert!(art.art("media_player.den").await.is_err());
    }
}
