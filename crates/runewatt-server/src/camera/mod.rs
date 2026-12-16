//! Cameras: live video and snapshots from `camera.*` entities.
//!
//! A camera entity belongs to an integration (usually a plugin). When someone wants to watch,
//! the core asks the owner, through the hidden `camera.stream_source` service, where the video
//! is: an `rtsp://` URL, an optional snapshot URL, the user name and password, and any `snapshot_headers` (`Authorization`, `Cookie` or `X-API-Key`: a session the owner signed in for, or its API key). That answer
//! never leaves the server. If the owner is a plugin, each address must pass the plugin's own
//! `lan:tcp` / `lan:http` grants (the same checks as the plugin's own connections), and the
//! core connects to the exact address that passed.
//!
//! The core holds one connection per camera and fans it out ([`hub`]):
//! * WebRTC ([`webrtc`]): lowest latency, on the local network;
//! * a WebSocket stream of the same frames, for browsers to decode with WebCodecs, which
//!   works through a reverse proxy and from outside the house;
//! * snapshots (`/api/camera_proxy/{entity_id}`), as HA has.
//!
//! Who may watch: anyone whose token may read the camera entity (`states:read` matching it).

pub mod audio;
pub mod backchannel;
pub mod hub;
pub mod rtsp;
pub mod snapshot;
pub mod talk;
#[cfg(test)]
mod tests;
pub mod token;
pub mod webrtc;

use crate::entity_services::EntityServiceRouter;
use crate::plugins::PluginSystem;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{FromRequestParts, Path, Query, Request, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use hub::{Stream, Viewer};
use parking_lot::Mutex;
use runewatt_api::auth::AuthStore;
use runewatt_api::ext::{WsCommandSpec, WsError, WsExtension, WsFuture, WsRequest};
use runewatt_api::routes::RouteSpec;
use runewatt_api::scope::Need;
use runewatt_api::{AppState, Authed};
use runewatt_core::{EntityId, Runewatt};
use serde_json::{Map, Value, json};
use snapshot::SnapshotSource;
use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};
use tokio::sync::broadcast;
use tokio::task::JoinHandle;
use url::Url;

/// The hidden service the core asks a camera's owner for its addresses.
pub const STREAM_SOURCE: &str = "stream_source";
/// Largest WebRTC offer accepted.
const MAX_OFFER: usize = 64 * 1024;
/// Live WebRTC sessions across all cameras.
const MAX_WEBRTC: usize = 64;
/// How long snapshots keep using an owner's answer to where a camera's pictures are. Dashboards
/// fetch every camera's picture every few seconds; asking the owner each time kept a plugin with
/// many cameras at its limit of calls, so its other work was refused as busy.
const SOURCE_TTL: Duration = Duration::from_secs(30);

#[derive(Debug, Clone)]
pub struct CameraOptions {
    /// Offer WebRTC at all.
    pub webrtc: bool,
    /// The address to offer for WebRTC; `None`: every local address.
    pub webrtc_ip: Option<IpAddr>,
    /// Viewers per camera, over all ways of watching.
    pub max_viewers: usize,
    /// Take the camera's sound along with its video.
    pub audio: bool,
    /// Let people who may call `camera.talk` speak through cameras that have a speaker.
    pub talk: bool,
}

impl Default for CameraOptions {
    fn default() -> Self {
        Self { webrtc: true, webrtc_ip: None, max_viewers: 8, audio: true, talk: true }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CameraError {
    NotFound(String),
    Unavailable(String),
    Denied(String),
    Busy(String),
}

impl std::fmt::Display for CameraError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotFound(m) | Self::Unavailable(m) | Self::Denied(m) | Self::Busy(m) => f.write_str(m),
        }
    }
}

impl From<CameraError> for WsError {
    fn from(e: CameraError) -> Self {
        match e {
            CameraError::NotFound(m) => WsError::not_found(m),
            CameraError::Denied(m) => WsError::new("unauthorized", m),
            CameraError::Unavailable(m) | CameraError::Busy(m) => WsError::new("home_assistant_error", m),
        }
    }
}

/// What the owner said, after the checks.
#[derive(Debug, Clone)]
pub struct Source {
    pub stream: Option<rtsp::StreamSource>,
    pub snapshot: Option<SnapshotSource>,
    pub snapshot_content: bool,
    /// How to reach the camera's speaker, if the owner said.
    pub talk: Option<Talk>,
}

/// How sound reaches a camera's speaker ([`talk`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Talk {
    /// The ONVIF RTSP backchannel of its stream.
    Backchannel,
    /// The owner's own `talk_start` / `talk_audio` / `talk_stop` services.
    Plugin,
}

/// An owner's answer for a camera's pictures: who gave it, when, and what it was.
struct Answered {
    owner: Option<String>,
    at: Instant,
    source: Source,
}

pub struct Cameras {
    runewatt: Runewatt,
    router: Arc<EntityServiceRouter>,
    plugins: Option<Arc<PluginSystem>>,
    auth: Option<Arc<AuthStore>>,
    pub tokens: token::Signer,
    streams: Mutex<HashMap<EntityId, Arc<Stream>>>,
    webrtc_sessions: Mutex<Vec<JoinHandle<()>>>,
    talkers: Mutex<talk::Talkers>,
    opts: CameraOptions,
    pictures: Arc<crate::images::Images>,
    /// Each camera's last answer for snapshots, and when it came. The async lock makes pictures
    /// of one camera wait for a single question to its owner instead of each asking.
    sources: Mutex<HashMap<EntityId, Arc<tokio::sync::Mutex<Option<Answered>>>>>,
    me: Weak<Cameras>,
}

/// Credentials from the answer, or else from the URL; the URL loses them either way.
fn take_creds(url: &mut Url, user: Option<&str>, pass: Option<&str>) -> Option<(String, String)> {
    let decode = |s: &str| percent_decode(s);
    let from_url = (!url.username().is_empty()).then(|| (decode(url.username()), decode(url.password().unwrap_or(""))));
    let _ = url.set_username("");
    let _ = url.set_password(None);
    match user.filter(|u| !u.is_empty()) {
        Some(u) => Some((u.to_owned(), pass.unwrap_or("").to_owned())),
        None => from_url,
    }
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && i + 2 < b.len()
            && let Ok(v) = u8::from_str_radix(std::str::from_utf8(&b[i + 1..i + 3]).unwrap_or("zz"), 16)
        {
            out.push(v);
            i += 3;
            continue;
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

impl Cameras {
    pub fn new(
        runewatt: Runewatt,
        router: Arc<EntityServiceRouter>,
        plugins: Option<Arc<PluginSystem>>,
        auth: Option<Arc<AuthStore>>,
        opts: CameraOptions,
    ) -> Arc<Self> {
        let pictures = crate::images::Images::new(runewatt.clone(), router.clone(), plugins.clone());
        let me = Arc::new_cyclic(|me| Self {
            pictures,
            runewatt,
            router,
            plugins,
            auth,
            tokens: token::Signer::new(),
            streams: Mutex::new(HashMap::new()),
            webrtc_sessions: Mutex::new(Vec::new()),
            talkers: Mutex::new(HashMap::new()),
            sources: Mutex::new(HashMap::new()),
            opts,
            me: me.clone(),
        });
        me.watch_removals();
        me
    }

    pub fn options(&self) -> &CameraOptions {
        &self.opts
    }

    /// Close a camera's stream when its entity goes away.
    fn watch_removals(self: &Arc<Self>) {
        let Ok(rt) = tokio::runtime::Handle::try_current() else { return };
        let me = Arc::downgrade(self);
        let mut sub = self.runewatt.bus.subscribe(Some(runewatt_core::event::event_types::STATE_CHANGED));
        rt.spawn(async move {
            while let Some(ev) = sub.recv().await {
                let gone = ev.data.get("new_state").is_none_or(Value::is_null);
                let Some(id) = ev.data.get("entity_id").and_then(Value::as_str) else { continue };
                if gone && id.starts_with("camera.") {
                    let Some(me) = me.upgrade() else { return };
                    let Ok(id) = EntityId::new(id) else { continue };
                    me.sources.lock().remove(&id);
                    if let Some(s) = me.streams.lock().remove(&id) {
                        s.close();
                    }
                }
            }
        });
    }

    fn camera(&self, entity_id: &str) -> Result<EntityId, CameraError> {
        let not_found = || CameraError::NotFound(format!("there is no camera {entity_id}"));
        let id = EntityId::new(entity_id).map_err(|_| not_found())?;
        if id.domain() != "camera" || self.runewatt.states.get(&id).is_none() {
            return Err(not_found());
        }
        Ok(id)
    }

    /// Ask the camera's owner where its video is, and check those addresses.
    pub async fn resolve(&self, id: &EntityId) -> Result<Source, CameraError> {
        let (owner, answer) = self
            .router
            .ask_owner(id, STREAM_SOURCE, Map::new())
            .await
            .map_err(|e| CameraError::Unavailable(format!("{id}: {e}")))?;
        let a = answer.unwrap_or(Value::Null);
        if !a.is_object() {
            return Err(CameraError::Unavailable(format!("{owner} didn't say where {id}'s video is")));
        }
        let s = |k: &str| a.get(k).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty());
        let (user, pass) = (s("username"), a.get("password").and_then(Value::as_str));
        // With plugins on, whoever answers is held to its LAN grants: one that isn't a loaded
        // plugin (unloaded since it answered, for one) has none, so its addresses are refused.
        // Only with plugins off, where no plugin can own a camera, do built-in owners go
        // unchecked.
        let plugin = self.plugins.as_ref();

        let stream = match s("stream_url") {
            None => None,
            Some(raw) => {
                let mut url = Url::parse(raw).map_err(|e| {
                    CameraError::Unavailable(format!("{owner} gave a bad stream address for {id}: {e}"))
                })?;
                if url.scheme() != "rtsp" {
                    return Err(CameraError::Unavailable(format!(
                        "{id}: only rtsp:// streams are supported, not {}://",
                        url.scheme()
                    )));
                }
                let creds = take_creds(&mut url, user, pass);
                let host = url
                    .host_str()
                    .ok_or_else(|| CameraError::Unavailable(format!("{id}: the stream address has no host")))?
                    .to_owned();
                let port = url.port().unwrap_or(554);
                if let Some(p) = plugin {
                    let ip =
                        p.manager.check_lan_target(&owner, "tcp", host.trim_matches(['[', ']']), port).await.map_err(
                            |e| CameraError::Denied(format!("{owner} may not connect to {host}:{port}: {e}")),
                        )?;
                    url.set_ip_host(ip).map_err(|_| CameraError::Unavailable(format!("{id}: can't use {ip}")))?;
                    url.set_port(Some(port)).ok();
                }
                Some(rtsp::StreamSource { url, creds, audio: self.opts.audio })
            }
        };
        let snapshot = match s("snapshot_url") {
            None => None,
            Some(raw) => {
                let mut url = Url::parse(raw).map_err(|e| {
                    CameraError::Unavailable(format!("{owner} gave a bad snapshot address for {id}: {e}"))
                })?;
                if !matches!(url.scheme(), "http" | "https") {
                    return Err(CameraError::Unavailable(format!("{id}: snapshots must be http:// or https://")));
                }
                let creds = take_creds(&mut url, user, pass);
                let host = url
                    .host_str()
                    .ok_or_else(|| CameraError::Unavailable(format!("{id}: the snapshot address has no host")))?
                    .to_owned();
                let port = url.port_or_known_default().unwrap_or(80);
                let (mut pin, mut cert_sha256) = (None, None);
                if let Some(p) = plugin {
                    let ip =
                        p.manager.check_lan_target(&owner, "http", host.trim_matches(['[', ']']), port).await.map_err(
                            |e| CameraError::Denied(format!("{owner} may not connect to {host}:{port}: {e}")),
                        )?;
                    pin = Some(SocketAddr::new(ip, port));
                    // A camera with its own certificate: trusted as far as the plugin trusts it,
                    // the certificate it pinned on first use (no pin: the usual public roots).
                    if url.scheme() == "https" {
                        cert_sha256 = p.manager.lan_pin(&owner, &format!("{host}:{port}"));
                    }
                }
                // A session the owner signed in for, like a login cookie.
                let headers = a
                    .get("snapshot_headers")
                    .and_then(Value::as_object)
                    .into_iter()
                    .flatten()
                    .filter(|(k, _)| snapshot::snapshot_header(k))
                    .filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_owned())))
                    .filter(|(_, v)| !v.contains(['\r', '\n']))
                    .collect();
                Some(SnapshotSource { url, pin, creds, cert_sha256, headers })
            }
        };
        let snapshot_content = a["snapshot_content"] == true;
        if stream.is_none() && snapshot.is_none() && !snapshot_content {
            return Err(CameraError::Unavailable(format!("{owner} has no video or snapshot address for {id}")));
        }
        let talk = match s("talk") {
            Some("backchannel") if stream.is_some() => Some(Talk::Backchannel),
            Some("plugin") => Some(Talk::Plugin),
            _ => None,
        };
        Ok(Source { stream, snapshot, snapshot_content, talk })
    }

    fn stream_for(&self, id: &EntityId) -> Arc<Stream> {
        let mut g = self.streams.lock();
        g.entry(id.clone())
            .or_insert_with(|| {
                let me = self.me.clone();
                let eid = id.clone();
                let source: hub::SourceFn = Arc::new(move || {
                    let (me, eid) = (me.clone(), eid.clone());
                    Box::pin(async move {
                        let me = me.upgrade().ok_or("server stopping")?;
                        match me.resolve(&eid).await {
                            Ok(Source { stream: Some(s), .. }) => Ok(s),
                            Ok(_) => Err(format!("{eid} has no video stream, only snapshots")),
                            Err(e) => Err(e.to_string()),
                        }
                    })
                });
                Stream::new(id.to_string(), source)
            })
            .clone()
    }

    /// Start watching a camera.
    pub fn watch(&self, entity_id: &str) -> Result<Viewer, CameraError> {
        let id = self.camera(entity_id)?;
        if self.snapshot_only(&id) {
            return Err(CameraError::Unavailable("This camera supplies snapshots only".into()));
        }
        let s = self.stream_for(&id);
        if s.viewers() >= self.opts.max_viewers {
            return Err(CameraError::Busy(format!("{id} already has {} viewers", self.opts.max_viewers)));
        }
        Ok(s.join())
    }

    /// Where `id`'s pictures are: the owner's answer of the last [`SOURCE_TTL`], else a new one.
    async fn snapshot_source(&self, id: &EntityId) -> Result<Source, CameraError> {
        let slot = self.sources.lock().entry(id.clone()).or_default().clone();
        let mut held = slot.lock().await;
        // Only from the owner that gave it: an answer outlives no plugin that stopped or changed.
        let owner = self.router.owner_of(id);
        if let Some(a) = held.as_ref()
            && a.at.elapsed() < SOURCE_TTL
            && a.owner == owner
        {
            return Ok(a.source.clone());
        }
        *held = None;
        let source = self.resolve(id).await?;
        *held = Some(Answered { owner, at: Instant::now(), source: source.clone() });
        Ok(source)
    }

    /// Ask the owner again next time, as the answer it gave didn't work (a session expired).
    fn forget_source(&self, id: &EntityId) {
        self.sources.lock().remove(id);
    }

    pub async fn snapshot(&self, entity_id: &str) -> Result<snapshot::Snapshot, CameraError> {
        let id = self.camera(entity_id)?;
        let src = self.snapshot_source(&id).await?;
        if src.snapshot_content {
            return tokio::time::timeout(Duration::from_secs(20), self.pictures.content(&id))
                .await
                .map_err(|_| CameraError::Unavailable("Camera picture timed out".into()))?
                .map(|(picture, _)| picture)
                .map_err(|_| {
                    CameraError::Unavailable("Camera picture is unavailable or changed while loading".into())
                });
        }
        let Some(snap) = src.snapshot else {
            return Err(CameraError::NotFound(format!("{id} has no snapshot address")));
        };
        snapshot::fetch(&snap).await.map_err(|e| {
            self.forget_source(&id);
            CameraError::Unavailable(format!("{id}: {e}"))
        })
    }

    /// Answer a WebRTC offer for a camera; the session ends when `token_id` is revoked.
    pub async fn webrtc(&self, entity_id: &str, offer: &str, token_id: &str) -> Result<String, CameraError> {
        if !self.opts.webrtc {
            return Err(CameraError::Unavailable("WebRTC is turned off in Settings".into()));
        }
        {
            let mut live = self.webrtc_sessions.lock();
            live.retain(|h| !h.is_finished());
            if live.len() >= MAX_WEBRTC {
                return Err(CameraError::Busy(format!("{MAX_WEBRTC} WebRTC viewers are already watching")));
            }
        }
        let viewer = self.watch(entity_id)?;
        let ips = webrtc::candidate_ips(self.opts.webrtc_ip);
        let (answer, task) = webrtc::answer(offer, viewer, ips).await.map_err(CameraError::Unavailable)?;
        let abort = task.abort_handle();
        self.end_on_revoke(token_id, abort.clone());
        self.webrtc_sessions.lock().push(task);
        Ok(answer)
    }

    /// Abort `task` when the API token `token_id` is revoked.
    fn end_on_revoke(&self, token_id: &str, task: tokio::task::AbortHandle) {
        let Some(auth) = self.auth.clone() else { return };
        let mut rx = auth.subscribe_revocations();
        let token_id = token_id.to_owned();
        tokio::spawn(async move {
            loop {
                match rx.recv().await {
                    Ok(t) if t == token_id => break,
                    Ok(_) => {}
                    Err(broadcast::error::RecvError::Lagged(_)) => {
                        if !auth.token_active(&token_id) {
                            break;
                        }
                    }
                    Err(broadcast::error::RecvError::Closed) => return,
                }
                if task.is_finished() {
                    return;
                }
            }
            task.abort();
        });
    }

    fn token_ok(&self, token: &str, entity_id: &str) -> Option<String> {
        let tok = self.tokens.verify(token, entity_id)?;
        match &self.auth {
            Some(a) if !a.token_active(&tok) => None,
            _ => Some(tok),
        }
    }

    fn snapshot_only(&self, id: &EntityId) -> bool {
        self.runewatt.states.get(id).is_some_and(|s| s.attributes.get("snapshot_only") == Some(&json!(true)))
    }

    /// `runewatt/camera/stream`: what the player needs to start.
    /// `can_talk`: the caller may call `camera.talk`.
    fn session(&self, entity_id: &str, token_id: &str, can_talk: bool) -> Result<Value, CameraError> {
        let id = self.camera(entity_id)?;
        let (token, expires) = self.tokens.issue(id.as_str(), token_id);
        let s = self.streams.lock().get(&id).cloned();
        let status = s.as_ref().map(|s| match s.status() {
            hub::Status::Idle => json!({"state": "idle"}),
            hub::Status::Connecting => json!({"state": "connecting"}),
            hub::Status::Live => json!({"state": "live"}),
            hub::Status::Retrying(why) => json!({"state": "retrying", "message": why}),
        });
        let params =
            s.and_then(|s| s.params()).map(|p| json!({"codec": p.codec, "width": p.width, "height": p.height}));
        Ok(json!({
            "entity_id": id.as_str(),
            "token": token,
            "expires_at": expires,
            "stream_path": format!("/api/runewatt/camera/{id}/stream?token={token}"),
            "snapshot_path": format!("/api/camera_proxy/{id}?token={token}"),
            "webrtc": self.opts.webrtc && !self.snapshot_only(&id),
            "snapshot_only": self.snapshot_only(&id),
            // The camera's sound comes along when it has any (WebRTC, and the stream with `audio=1`).
            "audio": self.opts.audio && !self.snapshot_only(&id),
            "talk": can_talk && self.talk_on() && self.has_speaker(&id),
            "status": status.unwrap_or(json!({"state": "idle"})),
            "params": params,
        }))
    }
}

// ------------------------------------------------------------------------- WebSocket commands

pub struct CameraExt(pub Arc<Cameras>);

fn entity_param(req: &WsRequest) -> Result<String, WsError> {
    let id = req.str("entity_id").ok_or_else(|| WsError::invalid("entity_id is required"))?.to_owned();
    if !req.scopes.can_read_entity(&id) {
        // Same answer as a camera that doesn't exist.
        return Err(WsError::not_found(format!("there is no camera {id}")));
    }
    Ok(id)
}

/// The token may talk through cameras: it may call `camera.talk`, and it isn't a share link
/// (a guest's link never speaks into the house, whatever its dashboards hold).
fn may_talk(req: &WsRequest) -> bool {
    !req.scopes.is_share() && req.scopes.can_call("camera", "talk")
}

impl WsExtension for CameraExt {
    fn commands(&self) -> Vec<WsCommandSpec> {
        let entity =
            json!({"type": "object", "required": ["entity_id"], "properties": {"entity_id": {"type": "string"}}});
        vec![
            WsCommandSpec::new(
                "runewatt/camera/stream",
                Need::StatesRead,
                "Start watching a camera: a token (5 minutes) for its WebSocket stream and snapshot URLs, and whether WebRTC is on",
            )
            .params(entity.clone()),
            WsCommandSpec::new("runewatt/camera/webrtc", Need::StatesRead, "Answer a WebRTC offer (receive-only video, and audio) for a camera")
                .params(json!({"type": "object", "required": ["entity_id", "offer"], "properties": {
                    "entity_id": {"type": "string"}, "offer": {"type": "string", "description": "SDP offer"}}})),
            WsCommandSpec::new(
                "runewatt/camera/talk",
                Need::ServicesCall,
                "Talk through a camera's speaker: answer a WebRTC offer with one send-only audio track (PCMU or PCMA). Needs services:call for camera.talk",
            )
            .params(json!({"type": "object", "required": ["entity_id", "offer"], "properties": {
                "entity_id": {"type": "string"}, "offer": {"type": "string", "description": "SDP offer"}}})),
        ]
    }

    fn command(&self, ty: &str, req: WsRequest) -> Option<WsFuture> {
        let cams = self.0.clone();
        match ty {
            "runewatt/camera/stream" => Some(Box::pin(async move {
                let id = entity_param(&req)?;
                let can_talk = may_talk(&req);
                cams.session(&id, &req.token_id, can_talk).map_err(Into::into)
            })),
            "runewatt/camera/webrtc" => Some(Box::pin(async move {
                let id = entity_param(&req)?;
                let offer = req.str("offer").ok_or_else(|| WsError::invalid("offer is required"))?;
                if offer.len() > MAX_OFFER {
                    return Err(WsError::invalid("the offer is too big"));
                }
                let answer = cams.webrtc(&id, offer, &req.token_id).await?;
                Ok(json!({"answer": answer}))
            })),
            "runewatt/camera/talk" => Some(Box::pin(async move {
                let id = entity_param(&req)?;
                if !may_talk(&req) {
                    return Err(WsError::new("unauthorized", "this token may not call camera.talk"));
                }
                let offer = req.str("offer").ok_or_else(|| WsError::invalid("offer is required"))?;
                if offer.len() > MAX_OFFER {
                    return Err(WsError::invalid("the offer is too big"));
                }
                // Who talked through which camera, for the activity log.
                let r = cams.talk(&id, offer, &req.token_id).await;
                let outcome = r.as_ref().map(drop).map_err(ToString::to_string);
                req.activity.change(
                    &req.principal,
                    "runewatt/camera/talk",
                    &json!({"entity_id": id}),
                    outcome.as_ref().map(|_| ()).map_err(String::as_str),
                );
                Ok(json!({"answer": r?}))
            })),
            _ => None,
        }
    }
}

// ------------------------------------------------------------------------------- HTTP routes

fn plain(status: StatusCode, msg: impl Into<String>) -> Response {
    (status, msg.into()).into_response()
}

fn error_response(e: CameraError) -> Response {
    match e {
        CameraError::NotFound(m) => plain(StatusCode::NOT_FOUND, m),
        CameraError::Denied(m) => plain(StatusCode::FORBIDDEN, m),
        CameraError::Busy(m) => plain(StatusCode::TOO_MANY_REQUESTS, m),
        CameraError::Unavailable(m) => plain(StatusCode::BAD_GATEWAY, m),
    }
}

/// The caller may see this camera: a camera token for it, or a bearer token that may read it.
async fn allowed(
    cams: &Cameras,
    state: &AppState,
    entity_id: &str,
    token: Option<&str>,
    parts: &mut axum::http::request::Parts,
) -> Option<String> {
    if let Some(t) = token {
        return cams.token_ok(t, entity_id);
    }
    match Authed::from_request_parts(parts, state).await {
        Ok(Authed(p)) if p.scopes.can_read_entity(entity_id) && state.auth.token_active(&p.token_id) => {
            Some(p.token_id.clone())
        }
        _ => None,
    }
}

async fn camera_proxy(
    cams: Arc<Cameras>,
    state: AppState,
    entity_id: String,
    q: HashMap<String, String>,
    req: Request,
) -> Response {
    let (mut parts, _) = req.into_parts();
    if allowed(&cams, &state, &entity_id, q.get("token").map(String::as_str), &mut parts).await.is_none() {
        return plain(StatusCode::UNAUTHORIZED, "a camera token or a token that may read this camera is required");
    }
    let picture = cams.snapshot(&entity_id).await;
    // A provider read can take time. Revocation also applies to a frame already loading.
    if allowed(&cams, &state, &entity_id, q.get("token").map(String::as_str), &mut parts).await.is_none() {
        return plain(StatusCode::UNAUTHORIZED, "camera access is no longer available");
    }
    match picture {
        Ok(s) => (
            [
                (header::CONTENT_TYPE, s.content_type),
                (header::CACHE_CONTROL, "no-store".to_owned()),
                (header::X_CONTENT_TYPE_OPTIONS, "nosniff".to_owned()),
                (header::CONTENT_SECURITY_POLICY, "default-src 'none'; sandbox".to_owned()),
            ],
            s.body,
        )
            .into_response(),
        Err(e) => error_response(e),
    }
}

async fn stream_ws(
    cams: Arc<Cameras>,
    entity_id: String,
    q: HashMap<String, String>,
    ws: WebSocketUpgrade,
) -> Response {
    let Some(token_id) = q.get("token").and_then(|t| cams.token_ok(t, &entity_id)) else {
        return plain(StatusCode::UNAUTHORIZED, "a camera token is required (from runewatt/camera/stream)");
    };
    let viewer = match cams.watch(&entity_id) {
        Ok(v) => v,
        Err(e) => return error_response(e),
    };
    let me = cams.clone();
    // Sound only when asked for, so players that know nothing of it get none.
    let audio = cams.opts.audio && q.get("audio").is_some_and(|a| a == "1");
    ws.max_message_size(4096).on_upgrade(move |socket| async move {
        let task = tokio::spawn(send_frames(socket, viewer, audio));
        me.end_on_revoke(&token_id, task.abort_handle());
        let _ = task.await;
    })
}

/// The WebSocket stream: a text `params` message (codec, size) whenever they change, then one
/// binary message per frame: a flags byte (bit 0: key frame), the 90 kHz timestamp as 8 bytes
/// big-endian, then the frame in Annex B form. While nothing is coming, a text `status`
/// message every 2 seconds says why. With `audio`, the camera's sound comes too: a text
/// `audio` message (codec, rate, channels, AAC's config) whenever it changes, then binary
/// messages with flags bit 1 set and the frame as the camera sent it.
async fn send_frames(mut socket: WebSocket, mut viewer: Viewer, audio: bool) {
    let mut params: Option<Arc<rtsp::Params>> = None;
    let mut audio_params: Option<Arc<audio::AudioParams>> = None;
    let mut need_key = true;
    let backlog = std::mem::take(&mut viewer.backlog);
    let mut quiet = tokio::time::interval(Duration::from_secs(2));
    quiet.reset();
    let mut sent_since_tick = !backlog.is_empty();
    for f in backlog {
        if !send_one(&mut socket, &mut params, &mut need_key, &f).await {
            return;
        }
    }
    loop {
        tokio::select! {
            r = viewer.audio_rx.recv(), if audio => match r {
                Ok(f) => {
                    if !send_audio(&mut socket, &mut audio_params, &f).await {
                        return;
                    }
                }
                // Behind: what was missed is gone; carry on from now.
                Err(broadcast::error::RecvError::Lagged(_)) => {}
                Err(broadcast::error::RecvError::Closed) => return,
            },
            r = viewer.rx.recv() => match r {
                Ok(f) => {
                    if !send_one(&mut socket, &mut params, &mut need_key, &f).await {
                        return;
                    }
                    sent_since_tick = true;
                }
                Err(broadcast::error::RecvError::Lagged(_)) => need_key = true,
                Err(broadcast::error::RecvError::Closed) => return,
            },
            m = socket.recv() => match m {
                // The client only ever closes.
                None | Some(Err(_) | Ok(Message::Close(_))) => return,
                Some(Ok(_)) => {}
            },
            _ = quiet.tick() => {
                if !std::mem::take(&mut sent_since_tick) {
                    let st = match viewer.stream().status() {
                        hub::Status::Retrying(why) => json!({"type": "status", "state": "retrying", "message": why}),
                        hub::Status::Live => json!({"type": "status", "state": "waiting"}),
                        _ => json!({"type": "status", "state": "connecting"}),
                    };
                    if socket.send(Message::Text(st.to_string().into())).await.is_err() {
                        return;
                    }
                }
            }
        }
    }
}

async fn send_one(
    socket: &mut WebSocket,
    params: &mut Option<Arc<rtsp::Params>>,
    need_key: &mut bool,
    f: &hub::Frame,
) -> bool {
    if *need_key && !f.key {
        return true;
    }
    *need_key = false;
    if params.as_ref().is_none_or(|p| !Arc::ptr_eq(p, &f.params)) {
        let p = json!({"type": "params", "codec": f.params.codec, "width": f.params.width, "height": f.params.height});
        if socket.send(Message::Text(p.to_string().into())).await.is_err() {
            return false;
        }
        *params = Some(f.params.clone());
    }
    let mut buf = Vec::with_capacity(9 + f.data.len());
    buf.push(u8::from(f.key));
    buf.extend_from_slice(&f.ts.to_be_bytes());
    buf.extend_from_slice(&f.data);
    socket.send(Message::Binary(buf.into())).await.is_ok()
}

async fn send_audio(socket: &mut WebSocket, params: &mut Option<Arc<audio::AudioParams>>, f: &hub::AudioFrame) -> bool {
    use base64::Engine;
    if params.as_ref().is_none_or(|p| !Arc::ptr_eq(p, &f.params)) {
        let p = &f.params;
        let mut m =
            json!({"type": "audio", "codec": p.webcodecs(), "sample_rate": p.sample_rate, "channels": p.channels});
        if !p.config.is_empty() {
            m["description"] = json!(base64::engine::general_purpose::STANDARD.encode(&p.config));
        }
        if socket.send(Message::Text(m.to_string().into())).await.is_err() {
            return false;
        }
        *params = Some(f.params.clone());
    }
    let mut buf = Vec::with_capacity(9 + f.data.len());
    buf.push(2);
    buf.extend_from_slice(&f.ts.to_be_bytes());
    buf.extend_from_slice(&f.data);
    socket.send(Message::Binary(buf.into())).await.is_ok()
}

pub fn routes(cams: Arc<Cameras>) -> Vec<RouteSpec> {
    let c1 = cams.clone();
    let proxy = RouteSpec::get(
        "/api/camera_proxy/{entity_id}",
        "camera_proxy",
        "cameras",
        Need::Public,
        "A still picture from a camera (as HA): ?token= from runewatt/camera/stream, or a bearer token that may read the camera",
        move || {
            let c = c1.clone();
            axum::routing::get(move |State(s): State<AppState>, Path(id): Path<String>, Query(q): Query<HashMap<String, String>>, req: Request| {
                camera_proxy(c.clone(), s, id, q, req)
            })
        },
    )
    .path_param("entity_id", "The camera entity")
    .query("token", false, "A camera token from runewatt/camera/stream", json!({"type": "string"}))
    .not_for_agents();
    let c2 = cams.clone();
    let stream = RouteSpec::get(
        "/api/runewatt/camera/{entity_id}/stream",
        "camera_stream",
        "cameras",
        Need::Public,
        "A camera's live video over a WebSocket (H.264 or H.265, Annex B), for decoding with WebCodecs",
        move || {
            let c = c2.clone();
            axum::routing::get(move |Path(id): Path<String>, Query(q): Query<HashMap<String, String>>, ws: WebSocketUpgrade| {
                stream_ws(c.clone(), id, q, ws)
            })
        },
    )
    .path_param("entity_id", "The camera entity")
    .query("token", true, "A camera token from runewatt/camera/stream", json!({"type": "string"}))
    .query("audio", false, "1: send the camera's sound too", json!({"type": "string", "enum": ["1"]}))
    .describe(
        "Text messages: {\"type\":\"params\",\"codec\",\"width\",\"height\"} when the stream starts or changes, and \
         {\"type\":\"status\",\"state\",\"message\"} while no video is coming. Binary messages: one per frame, a flags byte \
         (bit 0: key frame), the 90 kHz timestamp (8 bytes, big-endian), then the frame (Annex B, parameter sets before \
         each key frame). The first frame is always a key frame. With audio=1, also {\"type\":\"audio\",\"codec\" \
         (WebCodecs: mp4a.40.2, ulaw, alaw, opus),\"sample_rate\",\"channels\",\"description\" (AAC's config, base64)} \
         when the sound starts or changes, and binary messages with flags bit 1 set: one audio frame as the camera sent it.",
    )
    .not_for_agents();
    vec![proxy, stream]
}
