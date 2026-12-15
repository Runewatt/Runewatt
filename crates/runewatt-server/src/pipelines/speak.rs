//! `tts.speak`, as in HA: say a message with a text-to-speech service, on media players. The
//! players fetch it from `/api/tts_proxy/`, at the address Settings › General gives (internal,
//! else external), else at this computer's own address on the network.
//!
//! A token may only speak on players it can read and call `media_player.play_media` on
//! (`runewatt_api::rest::check_service_call`).
//!
//! Without a `tts.*` target it speaks with the preferred voice assistant's engine and voice
//! (Settings › Voice), so the app's Announce and "announce dinner is ready" need no engine named.

use super::Pipelines;
use super::run::MAX_SAY;
use crate::wyoming::{Voice, wav};
use runewatt_core::Runewatt;
use runewatt_core::service::{ServiceCall, ServiceDescription, ServiceError, ServiceResponse};
use serde_json::{Map, Value, json};
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;

/// The media players a call names, in `media_player_entity_id`: one, a list, or comma-separated.
pub fn players(data: &Map<String, Value>) -> Vec<String> {
    let list: Vec<String> = match data.get("media_player_entity_id") {
        Some(Value::String(s)) => s.split(',').map(str::to_owned).collect(),
        Some(Value::Array(a)) => a.iter().filter_map(Value::as_str).map(str::to_owned).collect(),
        _ => Vec::new(),
    };
    list.into_iter().map(|s| s.trim().to_owned()).filter(|s| !s.is_empty()).collect()
}

/// This computer's address on the network. Connecting a UDP socket sends nothing: it only picks
/// the route out, and so the address on it.
fn lan_ip() -> Option<IpAddr> {
    let s = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    s.connect("192.0.2.1:9").ok()?;
    s.local_addr().ok().map(|a| a.ip()).filter(|ip| !ip.is_unspecified())
}

/// The address players fetch from (spoken messages, the media relay): the internal address
/// Settings › General gives, else the external one, else `serving_at` on this computer's own
/// address on the network: `http://192.168.1.5:9288`.
pub fn players_base_url(rw: &Runewatt, serving_at: Option<SocketAddr>) -> Option<String> {
    let c = rw.config.read();
    if let Some(u) = c.internal_url.iter().chain(&c.external_url).map(|u| u.trim()).find(|u| !u.is_empty()) {
        return Some(u.trim_end_matches('/').to_owned());
    }
    drop(c);
    let at = serving_at?;
    let ip = if at.ip().is_unspecified() { lan_ip()? } else { at.ip() };
    Some(format!("http://{}", SocketAddr::new(ip, at.port())))
}

impl Pipelines {
    /// Where the server listens, for the players' address when Settings gives none.
    pub fn serving_at(&self, addr: SocketAddr) {
        let _ = self.serving_at.set(addr);
    }

    /// The address players fetch spoken messages from: `http://192.168.1.5:9288`.
    pub fn base_url(&self, rw: &Runewatt) -> Option<String> {
        players_base_url(rw, self.serving_at.get().copied())
    }

    /// Register `tts.speak`.
    pub fn register_speak(self: &Arc<Self>, rw: Runewatt) {
        let desc = ServiceDescription {
            name: Some("Speak".into()),
            description: Some("Say a message on media players, with a text-to-speech service.".into()),
            fields: json!({
                "media_player_entity_id": {"required": true, "selector": {"entity": {"domain": "media_player", "multiple": true}}},
                "message": {"required": true, "example": "Dinner is ready", "selector": {"text": {}}},
                "cache": {"default": true, "selector": {"boolean": {}}},
                "language": {"example": "en_US", "selector": {"text": {}}},
                "options": {"example": "voice: en_US-lessac-medium", "selector": {"object": {}}},
            })
            .as_object()
            .cloned()
            .unwrap_or_default(),
            target: Some(json!({"entity": [{"domain": "tts"}]})),
            ..Default::default()
        };
        let weak = Arc::downgrade(self);
        let services = rw.services.clone();
        let r = services.register_fn("tts", "speak", desc, move |call: ServiceCall| {
            let (weak, rw) = (weak.clone(), rw.clone());
            async move {
                let me = weak.upgrade().ok_or_else(|| ServiceError::Failed("shutting down".into()))?;
                me.speak(&rw, call).await
            }
        });
        if let Err(e) = r {
            tracing::error!("registering tts.speak: {e}");
        }
    }

    async fn speak(&self, rw: &Runewatt, call: ServiceCall) -> Result<ServiceResponse, ServiceError> {
        let bad = |m: String| Err(ServiceError::Validation(m));
        let message = call.data.get("message").and_then(Value::as_str).unwrap_or("").trim();
        if message.is_empty() || message.chars().count() > MAX_SAY {
            return bad(format!("message is required, up to {MAX_SAY} characters"));
        }
        let players = players(&call.data);
        if players.is_empty() {
            return bad("media_player_entity_id is required".into());
        }
        if let Some(p) = players.iter().find(|p| !p.starts_with("media_player.")) {
            return bad(format!("{p} isn't a media player"));
        }
        let engines: Vec<&str> =
            call.targets().iter().map(runewatt_core::EntityId::as_str).filter(|e| e.starts_with("tts.")).collect();
        // No engine named: the preferred voice assistant's, in its voice (Settings › Voice).
        let preferred = engines.is_empty().then(|| self.get(None)).flatten().filter(|p| p.tts_engine.is_some());
        let engine = match (&engines[..], &preferred) {
            ([one], _) => *one,
            ([], Some(p)) => p.tts_engine.as_deref().unwrap_or_default(),
            ([], None) => {
                return bad(
                    "name a text-to-speech entity (tts.*), or give the voice assistant one in Settings › Voice".into(),
                );
            }
            _ => return bad("name one text-to-speech entity (tts.*)".into()),
        };
        let Some(service) = self.services.for_entity(engine) else {
            return bad(format!("{engine} isn't a text-to-speech service"));
        };
        let Some(base) = self.base_url(rw) else {
            return Err(ServiceError::Failed(
                "media players need Runewatt's address: set the internal address in Settings › General".into(),
            ));
        };
        let options = call.data.get("options").and_then(Value::as_object);
        let text = |m: Option<&Map<String, Value>>, k: &str| {
            m.and_then(|m| m.get(k)).and_then(Value::as_str).map(str::to_owned)
        };
        let voice = Voice {
            name: text(options, "voice").or_else(|| preferred.as_ref().and_then(|p| p.tts_voice.clone())),
            language: text(Some(&call.data), "language")
                .or_else(|| preferred.as_ref().and_then(|p| p.tts_language.clone())),
            speaker: text(options, "speaker"),
        };
        let audio = self
            .services
            .synthesize(&service, message, &voice)
            .await
            .map_err(|e| ServiceError::Failed(format!("{}: {e}", service.name)))?;
        let token = self.spoken.put(wav::encode(&audio));
        let url = format!("{base}/api/tts_proxy/{token}.wav");
        let mut data = Map::new();
        data.insert("media_content_id".into(), json!(url));
        data.insert("media_content_type".into(), json!("music"));
        let mut target = Map::new();
        target.insert("entity_id".into(), json!(players));
        rw.services.call("media_player", "play_media", data, Some(target), call.context.clone(), false).await?;
        Ok(None)
    }
}
