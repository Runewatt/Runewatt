//! Two-way talk: the browser's microphone to a camera's speaker.
//!
//! The browser opens a WebRTC session that sends one audio track ([`webrtc::talk_answer`]).
//! The server takes it in the G.711 flavor the camera wants and hands it on, either
//! * over the camera's ONVIF RTSP backchannel ([`backchannel`]), when the owner's
//!   `stream_source` answer says `"talk": "backchannel"`, or
//! * to the owner itself, when it says `"talk": "plugin"`: for cameras with a talk protocol of
//!   their own. The core calls the owner's hidden `talk_start` service (its answer may name
//!   `"codec": "pcmu"` or `"pcma"`), then `talk_audio` with `{"codec", "audio"}` (base64 G.711
//!   at 8 kHz, a fifth of a second each, at most [`PLUGIN_CHUNK`] bytes, one call at a time),
//!   then `talk_stop`. `talk_stop` doesn't come when the session is cut off (its token was
//!   revoked, the server stopped), so an owner should also stop after a few seconds with no
//!   `talk_audio`.
//!
//! One person talks through a camera at a time, at most [`MAX_TALKERS`] at once over all
//! cameras, each for at most [`webrtc::MAX_TALK`].

use super::backchannel::Backchannel;
use super::webrtc::{self, TalkCodec};
use super::{CameraError, Cameras, Source, Talk};
use crate::entity_services::EntityServiceRouter;
use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use runewatt_core::EntityId;
use serde_json::{Map, Value, json};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc;

/// Talk sessions across all cameras.
pub const MAX_TALKERS: usize = 8;
/// Sound sent to a plugin per call: a fifth of a second of G.711.
pub const PLUGIN_CHUNK: usize = 1600;
/// Packets waiting for the camera: about a second.
const QUEUE: usize = 50;
/// An owner gets this long to answer each talk call.
const OWNER_STEP: Duration = Duration::from_secs(5);

/// Who is talking through which camera; `None` while a session starts.
pub(super) type Talkers = std::collections::HashMap<EntityId, Option<tokio::task::AbortHandle>>;

/// Frees a camera's talk slot if starting fails.
struct Slot<'a> {
    cams: &'a Cameras,
    id: EntityId,
    kept: bool,
}

impl Drop for Slot<'_> {
    fn drop(&mut self) {
        if !self.kept {
            self.cams.talkers.lock().remove(&self.id);
        }
    }
}

/// Aborts a task when dropped.
struct AbortOnDrop(tokio::task::JoinHandle<()>);
impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

fn codec_name(c: TalkCodec) -> &'static str {
    match c {
        TalkCodec::Pcmu => "pcmu",
        TalkCodec::Pcma => "pcma",
    }
}

impl Cameras {
    /// Whether this camera says it has a speaker (its `talk` attribute).
    pub(super) fn has_speaker(&self, id: &EntityId) -> bool {
        self.runewatt.states.get(id).is_some_and(|s| s.attributes.get("talk") == Some(&json!(true)))
    }

    /// Whether talking is on and works here (it needs WebRTC).
    pub(super) fn talk_on(&self) -> bool {
        self.opts.talk && self.opts.webrtc
    }

    /// Answer a talk offer for a camera; the session ends when `token_id` is revoked.
    pub async fn talk(&self, entity_id: &str, offer: &str, token_id: &str) -> Result<String, CameraError> {
        if !self.opts.talk {
            return Err(CameraError::Unavailable("Talking through cameras is turned off in Settings".into()));
        }
        if !self.opts.webrtc {
            return Err(CameraError::Unavailable("Talking needs WebRTC, which is turned off in Settings".into()));
        }
        let id = self.camera(entity_id)?;
        if !self.has_speaker(&id) {
            return Err(CameraError::Unavailable(format!("{id} has no speaker")));
        }
        {
            let mut t = self.talkers.lock();
            t.retain(|_, h| h.as_ref().is_none_or(|h| !h.is_finished()));
            if t.contains_key(&id) {
                return Err(CameraError::Busy(format!("Someone is already talking through {id}")));
            }
            if t.len() >= MAX_TALKERS {
                return Err(CameraError::Busy(format!("{MAX_TALKERS} people are already talking through cameras")));
            }
            t.insert(id.clone(), None);
        }
        let mut slot = Slot { cams: self, id: id.clone(), kept: false };

        let source = self.resolve(&id).await?;
        let unavailable = |e: String| CameraError::Unavailable(format!("{id}: {e}"));
        let (codec, sink): (TalkCodec, Sink) = match source {
            Source { talk: Some(Talk::Backchannel), stream: Some(s), .. } => {
                let b = Backchannel::open(&s).await.map_err(unavailable)?;
                (b.codec, Sink::Backchannel(Box::new(b)))
            }
            Source { talk: Some(Talk::Plugin), .. } => {
                let codec = plugin_start(&self.router, &id).await.map_err(unavailable)?;
                (codec, Sink::Plugin(self.router.clone(), id.clone(), codec))
            }
            _ => return Err(CameraError::Unavailable(format!("{id}'s owner didn't say how to reach its speaker"))),
        };

        let (tx, rx) = mpsc::channel(QUEUE);
        let ips = webrtc::candidate_ips(self.opts.webrtc_ip);
        let (answer, rtc) = webrtc::talk_answer(offer, codec, ips, tx).await.map_err(CameraError::Unavailable)?;
        let rtc = AbortOnDrop(rtc);
        let me = self.me.clone();
        let eid = id.clone();
        let task = tokio::spawn(async move {
            let _rtc = rtc;
            let r = match sink {
                Sink::Backchannel(b) => b.run(rx).await,
                Sink::Plugin(router, id, codec) => plugin_run(&router, &id, codec, rx).await,
            };
            if let Err(e) = r {
                tracing::info!("talking through {eid} ended: {e}");
            }
            if let Some(me) = me.upgrade() {
                me.talkers.lock().remove(&eid);
            }
        });
        let abort = task.abort_handle();
        self.talkers.lock().insert(id, Some(abort.clone()));
        slot.kept = true;
        self.end_on_revoke(token_id, abort);
        Ok(answer)
    }
}

/// Where a talk session's sound goes.
enum Sink {
    Backchannel(Box<Backchannel>),
    Plugin(Arc<EntityServiceRouter>, EntityId, TalkCodec),
}

async fn ask(
    router: &EntityServiceRouter,
    id: &EntityId,
    service: &str,
    data: Map<String, Value>,
) -> Result<Option<Value>, String> {
    tokio::time::timeout(OWNER_STEP, router.ask_owner(id, service, data))
        .await
        .map_err(|_| format!("its owner didn't answer {service} in time"))?
        .map(|(_, a)| a)
        .map_err(|e| e.to_string())
}

/// Ask the owner to get ready; its answer may name the codec it takes.
async fn plugin_start(router: &EntityServiceRouter, id: &EntityId) -> Result<TalkCodec, String> {
    let a = ask(router, id, "talk_start", Map::new()).await?;
    match a.as_ref().and_then(|a| a.get("codec")).and_then(Value::as_str) {
        None | Some("pcmu") => Ok(TalkCodec::Pcmu),
        Some("pcma") => Ok(TalkCodec::Pcma),
        Some(other) => Err(format!("its owner wants {other}; only pcmu and pcma are supported")),
    }
}

/// Hand the sound to the owner a fifth of a second at a time, then say it's over.
async fn plugin_run(
    router: &EntityServiceRouter,
    id: &EntityId,
    codec: TalkCodec,
    mut rx: mpsc::Receiver<Vec<u8>>,
) -> Result<(), String> {
    let mut buf = Vec::with_capacity(PLUGIN_CHUNK);
    let send = async |buf: &mut Vec<u8>| -> Result<(), String> {
        if buf.is_empty() {
            return Ok(());
        }
        let data = json!({"codec": codec_name(codec), "audio": B64.encode(&buf[..])});
        buf.clear();
        let Value::Object(data) = data else { unreachable!() };
        ask(router, id, "talk_audio", data).await.map(drop)
    };
    let result = async {
        loop {
            // Wait for a fifth of a second of sound, or a pause in it.
            match tokio::time::timeout(Duration::from_millis(250), rx.recv()).await {
                Ok(Some(p)) => {
                    buf.extend_from_slice(&p);
                    while buf.len() >= PLUGIN_CHUNK {
                        let rest = buf.split_off(PLUGIN_CHUNK);
                        send(&mut buf).await?;
                        buf = rest;
                    }
                }
                Ok(None) => return send(&mut buf).await,
                Err(_) => send(&mut buf).await?,
            }
        }
    }
    .await;
    let _ = ask(router, id, "talk_stop", Map::new()).await;
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codec_names() {
        assert_eq!(codec_name(TalkCodec::Pcmu), "pcmu");
        assert_eq!(codec_name(TalkCodec::Pcma), "pcma");
    }
}
