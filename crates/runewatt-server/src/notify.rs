//! Notifications on phones and computers (docs/notifications.md): the `notify.runewatt` action,
//! which sends a Web Push to the devices of the people it names, and the WebSocket commands the
//! web app turns notifications on and off with. Encryption, signing and the devices themselves
//! are in `runewatt_api::push` and `runewatt_api::auth`.
//!
//! * `runewatt/push/key`: the key browsers subscribe with.
//! * `runewatt/push/subscribe|list|rename|delete`: your own devices.
//! * `runewatt/push/test`: a notification to one of your devices.
//! * `POST /api/runewatt/push/action`: a notification's button was tapped. The service worker
//!   sends the notification's signed answer with it, and Home Assistant's
//!   `mobile_app_notification_action` event goes out for automations to act on.
//! * `runewatt/share`: something shared to the installed app from another app's share sheet
//!   (the manifest's `share_target`). Fires Home Assistant's `mobile_app.share`, as the person.
//! * `runewatt/tag/scanned`: an NFC tag scanned with the app. Fires Home Assistant's
//!   `tag_scanned`, as the person, for `tag` triggers.

use axum::body::Bytes;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD as B64;
use futures::future::join_all;
use hmac::{Hmac, Mac};
use parking_lot::Mutex;
use rand::RngCore;
use runewatt_api::auth::{AuthStore, PushOutcome, PushTargets, TokenError};
use runewatt_api::ext::{WsCommandSpec, WsError, WsExtension, WsFuture, WsRequest};
use runewatt_api::push::PushRequest;
use runewatt_api::routes::RouteSpec;
use runewatt_api::scope::Need;
use runewatt_api::tokens::ws_code;
use runewatt_core::{Context, Runewatt, ServiceCall, ServiceDescription, ServiceError, SupportsResponse};
use serde_json::{Map, Value, json};
use sha2::Sha256;
use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// The longest title and message, in characters.
pub const MAX_TITLE: usize = 100;
pub const MAX_MESSAGE: usize = 1000;
/// How long a push service has to answer.
const TIMEOUT: Duration = Duration::from_secs(15);
/// Buttons on one notification: browsers show at most two.
pub const MAX_ACTIONS: usize = 2;
/// The largest number an app's badge is set to.
pub const MAX_BADGE: u64 = 9999;
/// The longest button label, in characters, and the longest action id.
pub const MAX_ACTION_TITLE: usize = 40;
pub const MAX_ACTION_ID: usize = 64;
/// The event a button fires, the one Home Assistant's phone apps fire, so automations written
/// for those work as they are.
pub const ACTION_EVENT: &str = "mobile_app_notification_action";
/// What sharing to the installed app fires, the event Home Assistant's phone apps fire, with
/// the same `subject`, `text` and `url`.
pub const SHARE_EVENT: &str = "mobile_app.share";
/// The longest shared subject, text and link, in characters.
pub const MAX_SHARE_SUBJECT: usize = 300;
pub const MAX_SHARE_TEXT: usize = 4000;
pub const MAX_SHARE_URL: usize = 2000;
/// What scanning an NFC tag with the app fires, as Home Assistant's phone apps do.
pub const TAG_EVENT: &str = "tag_scanned";
/// The longest tag id, in characters.
pub const MAX_TAG_ID: usize = 128;
/// How long a notification's buttons keep working after it's sent.
pub const ANSWER_TTL: Duration = Duration::from_secs(7 * 24 * 3600);
/// The key answers are signed with, kept in the config directory so buttons still work after a
/// restart.
const ANSWER_KEY_FILE: &str = "push-actions.key";

/// Sends notifications.
pub struct Notifier {
    auth: Arc<AuthStore>,
    runewatt: Runewatt,
    client: reqwest::Client,
    answers: Answers,
}

/// A button on a notification (Home Assistant's `data.actions`).
#[derive(Debug, Clone, PartialEq)]
pub struct NoteAction {
    /// What `mobile_app_notification_action` says was tapped; `URI` only opens `uri`.
    pub action: String,
    pub title: String,
    /// A page of the app it opens.
    pub uri: Option<String>,
}

impl NoteAction {
    /// Opens a page and nothing else (Home Assistant's `URI` action).
    pub fn only_opens(&self) -> bool {
        self.action == "URI"
    }
}

/// A notification, checked.
#[derive(Debug, Clone, PartialEq)]
pub struct Notification {
    pub title: String,
    pub message: String,
    /// Where tapping it goes: a page of the app.
    pub url: Option<String>,
    /// A newer notification with the same tag replaces the older one.
    pub tag: Option<String>,
    /// Its buttons.
    pub actions: Vec<NoteAction>,
    /// The number on the app's icon (`data.push.badge`, as Home Assistant's iPhone app takes
    /// it); 0 clears it. Without one, each notification adds one until the app is opened.
    pub badge: Option<u64>,
}

/// A page of the app: starts with one `/`, no backslashes or control characters (a web address
/// drops tabs and line breaks, so `/<tab>/host` is `//host`, another site), not too long.
fn is_page(u: &str) -> bool {
    u.starts_with('/')
        && !u.starts_with("//")
        && !u.contains('\\')
        && !u.chars().any(char::is_control)
        && u.len() <= 512
}

fn action_from(v: &Value) -> Result<NoteAction, String> {
    let o = v.as_object().ok_or("each of data.actions must be an object with action and title")?;
    let s = |k: &str| o.get(k).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty());
    let action = s("action").ok_or("each of data.actions needs an action")?.to_string();
    if action.len() > MAX_ACTION_ID
        || !action.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | ':'))
    {
        return Err(format!("an action can be at most {MAX_ACTION_ID} letters, digits and _ - . : (got {action:?})"));
    }
    let title = s("title").ok_or("each of data.actions needs a title")?.to_string();
    if title.chars().count() > MAX_ACTION_TITLE {
        return Err(format!("an action's title can be at most {MAX_ACTION_TITLE} characters"));
    }
    let uri = s("uri").map(str::to_string);
    if uri.as_deref().is_some_and(|u| !is_page(u)) {
        return Err("an action's uri must be a page of Runewatt, starting with /".into());
    }
    let a = NoteAction { action, title, uri };
    if a.only_opens() && a.uri.is_none() {
        return Err("a URI action needs a uri".into());
    }
    Ok(a)
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or_default()
}

/// Signed answers: what a notification's buttons may say, until when. A button the service
/// worker reports comes with its notification's answer, so nobody can fire the event for a
/// notification that wasn't sent, or with an action it didn't have, and each notification is
/// answered once.
struct Answers {
    key: [u8; 32],
    /// Answers already used, until they'd have expired anyway.
    used: Mutex<HashMap<String, u64>>,
}

/// Answers remembered as used, at most (more are refused until old ones expire).
const MAX_USED: usize = 100_000;

impl Answers {
    fn new(key: [u8; 32]) -> Self {
        Self { key, used: Mutex::new(HashMap::new()) }
    }

    /// The key in `config_dir`, made and saved there the first time; a key for this run only
    /// without one.
    fn key(config_dir: Option<&Path>) -> [u8; 32] {
        let mut key = [0u8; 32];
        if let Some(dir) = config_dir {
            let path = dir.join(ANSWER_KEY_FILE);
            if let Ok(s) = std::fs::read_to_string(&path)
                && hex::decode_to_slice(s.trim(), &mut key).is_ok()
            {
                return key;
            }
            rand::thread_rng().fill_bytes(&mut key);
            if let Err(e) = runewatt_api::auth::write_secret_file(&path, &format!("{}\n", hex::encode(key))) {
                tracing::warn!("couldn't save the key for notification buttons; they'll stop working on restart: {e}");
            }
            return key;
        }
        rand::thread_rng().fill_bytes(&mut key);
        key
    }

    fn mac(&self, payload: &[u8]) -> Hmac<Sha256> {
        let mut m = Hmac::<Sha256>::new_from_slice(&self.key).expect("any key length works");
        m.update(payload);
        m
    }

    /// An answer allowing `actions`, for a notification with `tag`.
    fn issue(&self, tag: Option<&str>, actions: &[&str], ttl: Duration) -> String {
        let mut nonce = [0u8; 12];
        rand::thread_rng().fill_bytes(&mut nonce);
        let payload =
            format!("{}|{}|{}|{}", now() + ttl.as_secs(), B64.encode(nonce), actions.join(","), tag.unwrap_or(""));
        let sig = self.mac(payload.as_bytes()).finalize().into_bytes();
        format!("{}.{}", B64.encode(payload.as_bytes()), B64.encode(sig))
    }

    /// If `answer` is good and allows `action`, the notification's tag (if it had one). Each
    /// answer is used once.
    fn redeem(&self, answer: &str, action: &str) -> Result<Option<String>, &'static str> {
        let bad = "not an answer to a notification Runewatt sent";
        let (p, s) = answer.split_once('.').ok_or(bad)?;
        let (payload, sig) = (B64.decode(p).map_err(|_| bad)?, B64.decode(s).map_err(|_| bad)?);
        self.mac(&payload).verify_slice(&sig).map_err(|_| bad)?;
        let payload = String::from_utf8(payload).map_err(|_| bad)?;
        let mut parts = payload.splitn(4, '|');
        let (exp, nonce, actions, tag) =
            (parts.next().ok_or(bad)?, parts.next().ok_or(bad)?, parts.next().ok_or(bad)?, parts.next().ok_or(bad)?);
        let exp: u64 = exp.parse().map_err(|_| bad)?;
        let t = now();
        if exp < t {
            return Err("this notification is too old to answer");
        }
        if !actions.split(',').any(|a| a == action) {
            return Err("this notification has no such action");
        }
        let mut used = self.used.lock();
        used.retain(|_, e| *e >= t);
        if used.contains_key(nonce) {
            return Err("this notification was answered already");
        }
        if used.len() >= MAX_USED {
            return Err("too many answers at once; try again later");
        }
        used.insert(nonce.to_string(), exp);
        Ok(Some(tag.to_string()).filter(|t| !t.is_empty()))
    }
}

impl Notification {
    /// From an action's data (`message`, `title`, `data: {url, tag, actions, push: {badge}}`), as Home Assistant's
    /// notify actions take it. `home` is the title when none is given.
    pub fn from_data(data: &Map<String, Value>, home: &str) -> Result<Self, String> {
        let text = |v: Option<&Value>, what: &str| -> Result<Option<String>, String> {
            match v {
                None | Some(Value::Null) => Ok(None),
                Some(Value::String(s)) => Ok(Some(s.trim().to_string()).filter(|s| !s.is_empty())),
                Some(Value::Number(n)) => Ok(Some(n.to_string())),
                Some(_) => Err(format!("{what} must be text")),
            }
        };
        let message = text(data.get("message"), "message")?.ok_or("a notification needs a message")?;
        if message.chars().count() > MAX_MESSAGE {
            return Err(format!("a message can be at most {MAX_MESSAGE} characters"));
        }
        let title = text(data.get("title"), "title")?.unwrap_or_else(|| home.to_string());
        if title.chars().count() > MAX_TITLE {
            return Err(format!("a title can be at most {MAX_TITLE} characters"));
        }
        let extra = data.get("data").and_then(Value::as_object);
        let url = text(extra.and_then(|d| d.get("url")), "data.url")?;
        if url.as_deref().is_some_and(|u| !is_page(u)) {
            return Err("data.url must be a page of Runewatt, starting with /".into());
        }
        let tag = text(extra.and_then(|d| d.get("tag")), "data.tag")?;
        if tag.as_ref().is_some_and(|t| t.len() > 64) {
            return Err("data.tag can be at most 64 characters".into());
        }
        let actions = match extra.and_then(|d| d.get("actions")) {
            None | Some(Value::Null) => vec![],
            Some(Value::Array(a)) => a.iter().map(action_from).collect::<Result<Vec<_>, _>>()?,
            Some(_) => return Err("data.actions must be a list".into()),
        };
        if actions.len() > MAX_ACTIONS {
            return Err(format!("a notification can have at most {MAX_ACTIONS} actions"));
        }
        if actions.iter().enumerate().any(|(i, a)| actions[..i].iter().any(|b| b.action == a.action)) {
            return Err("each of data.actions needs its own action".into());
        }
        let badge = match extra.and_then(|d| d.get("push")).and_then(|p| p.get("badge")) {
            None | Some(Value::Null) => None,
            // A template may hand the number over as text ("3").
            Some(v) => match v.as_u64().or_else(|| v.as_str().and_then(|s| s.trim().parse().ok())) {
                Some(n) if n <= MAX_BADGE => Some(n),
                _ => return Err(format!("data.push.badge must be a whole number from 0 to {MAX_BADGE}")),
            },
        };
        Ok(Self { title, message, url, tag, actions, badge })
    }

    /// The actions a button tap reports back (the ones that don't only open a page).
    fn answerable(&self) -> Vec<&str> {
        self.actions.iter().filter(|a| !a.only_opens()).map(|a| a.action.as_str()).collect()
    }

    /// What the service worker gets (web/sw.template.js, `push`). `answer` goes back with a
    /// tapped button.
    pub fn payload(&self, answer: Option<&str>) -> Vec<u8> {
        let mut p = json!({ "title": self.title, "body": self.message, "url": self.url, "tag": self.tag });
        if let Some(b) = self.badge {
            p["badge"] = json!(b);
        }
        if !self.actions.is_empty() {
            p["actions"] =
                self.actions.iter().map(|a| json!({"action": a.action, "title": a.title, "uri": a.uri})).collect();
            p["answer"] = json!(answer);
        }
        p.to_string().into_bytes()
    }
}

/// `target`: one name or a list of them.
fn targets(v: Option<&Value>) -> Result<PushTargets, String> {
    let names = match v {
        None | Some(Value::Null) => vec![],
        Some(Value::String(s)) => vec![s.clone()],
        Some(Value::Array(a)) => {
            a.iter().map(|x| x.as_str().map(str::to_owned).ok_or("target must be names")).collect::<Result<_, _>>()?
        }
        Some(_) => return Err("target must be a name or a list of names".into()),
    };
    Ok(PushTargets { names })
}

/// How the push services answered, in short.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Delivery {
    pub sent: usize,
    pub failed: usize,
    pub gone: usize,
}

impl Notifier {
    /// `config_dir` keeps the key notification buttons are signed with.
    pub fn new(runewatt: Runewatt, auth: Arc<AuthStore>, config_dir: Option<&Path>) -> anyhow::Result<Arc<Self>> {
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(TIMEOUT)
            .user_agent(concat!("Runewatt/", env!("CARGO_PKG_VERSION")))
            .build()?;
        let answers = Answers::new(Answers::key(config_dir));
        Ok(Arc::new(Self { auth, runewatt, client, answers }))
    }

    /// A tapped button, from the service worker: `{answer, action}`. Fires
    /// `mobile_app_notification_action` with the action (and the notification's tag).
    fn answer(&self, body: &[u8]) -> Response {
        #[derive(serde::Deserialize)]
        struct Tap {
            answer: String,
            action: String,
        }
        let Ok(tap) = serde_json::from_slice::<Tap>(body) else {
            return (StatusCode::BAD_REQUEST, "send {\"answer\": ..., \"action\": ...}").into_response();
        };
        match self.answers.redeem(&tap.answer, &tap.action) {
            Ok(tag) => {
                let mut data = json!({ "action": tap.action });
                if let Some(t) = tag {
                    data["tag"] = json!(t);
                }
                self.runewatt.bus.fire(ACTION_EVENT, data, Context::new());
                StatusCode::NO_CONTENT.into_response()
            }
            Err(why) => (StatusCode::FORBIDDEN, why).into_response(),
        }
    }

    async fn post(&self, r: PushRequest) -> PushOutcome {
        let mut req = self.client.post(&r.endpoint).body(r.body);
        for (k, v) in r.headers {
            req = req.header(k, v);
        }
        match req.send().await {
            Ok(resp) if resp.status().is_success() => PushOutcome::Sent,
            Ok(resp) if matches!(resp.status().as_u16(), 404 | 410) => PushOutcome::Gone,
            Ok(resp) => {
                tracing::warn!(status = %resp.status(), "a push service refused a notification");
                PushOutcome::Failed
            }
            Err(e) => {
                tracing::warn!("couldn't reach a push service: {e}");
                PushOutcome::Failed
            }
        }
    }

    /// Send `n` to every device of the people `to` names.
    pub async fn send(&self, n: &Notification, to: &PushTargets) -> Result<Delivery, TokenError> {
        let answerable = n.answerable();
        let answer = (!answerable.is_empty()).then(|| self.answers.issue(n.tag.as_deref(), &answerable, ANSWER_TTL));
        let requests = self.auth.push_requests(to, &n.payload(answer.as_deref()))?;
        let ids: Vec<String> = requests.iter().map(|(id, _)| id.clone()).collect();
        let outcomes = join_all(requests.into_iter().map(|(_, r)| self.post(r))).await;
        let results: Vec<(String, PushOutcome)> = ids.into_iter().zip(outcomes).collect();
        self.auth.push_delivered(&results);
        let count = |o: PushOutcome| results.iter().filter(|(_, x)| *x == o).count();
        Ok(Delivery {
            sent: count(PushOutcome::Sent),
            failed: count(PushOutcome::Failed),
            gone: count(PushOutcome::Gone),
        })
    }

    fn home(&self) -> String {
        self.runewatt.config.read().location_name.clone()
    }

    /// Offer `notify.runewatt`.
    pub fn register(self: &Arc<Self>) {
        let fields = json!({
            "message": {"required": true, "selector": {"text": {"multiline": true}}, "description": format!("What it says (at most {MAX_MESSAGE} characters)"), "example": "The garage door has been open for 10 minutes."},
            "title": {"selector": {"text": {}}, "description": "Its heading; the home's name when left out", "example": "Garage"},
            "target": {"selector": {"text": {"multiple": true}}, "description": "Who gets it: names, usernames, or device ids. Everyone with notifications on when left out", "example": ["sam"]},
            "data": {"selector": {"object": {}}, "description": "url: the page tapping it opens (\"/dashboards/home\"); tag: a newer notification with the same tag replaces the older one; actions: up to two buttons, each {action, title}, that fire mobile_app_notification_action without opening the app ({action: URI, title, uri} opens a page instead); push: {badge: N} sets the number on the app's icon, 0 clears it", "example": {"url": "/dashboards/home", "tag": "garage", "actions": [{"action": "CLOSE_GARAGE", "title": "Close it"}]}},
        });
        let desc = ServiceDescription {
            name: Some("Send a notification".into()),
            description: Some("Send a notification to the Runewatt app on people's phones and computers (Settings › This device turns them on).".into()),
            fields: fields.as_object().cloned().unwrap_or_default(),
            supports_response: SupportsResponse::Optional,
            ..Default::default()
        };
        let weak = Arc::downgrade(self);
        let r = self.runewatt.services.register_fn("notify", "runewatt", desc, move |call: ServiceCall| {
            let weak = weak.clone();
            async move {
                let me =
                    weak.upgrade().ok_or_else(|| ServiceError::Failed("notifications are shutting down".into()))?;
                let n = Notification::from_data(&call.data, &me.home()).map_err(ServiceError::Validation)?;
                let to = targets(call.data.get("target")).map_err(ServiceError::Validation)?;
                let named = !to.names.is_empty();
                let d = me.send(&n, &to).await.map_err(|e| ServiceError::Failed(e.to_string()))?;
                if named && d.sent + d.failed + d.gone == 0 {
                    return Err(ServiceError::Validation(
                        "nobody named has notifications on: turn them on in Settings › This device".into(),
                    ));
                }
                Ok(call.return_response.then(|| json!({ "sent": d.sent, "failed": d.failed, "forgotten": d.gone })))
            }
        });
        if let Err(e) = r {
            tracing::error!("registering notify.runewatt: {e}");
        }
    }
}

/// `POST /api/runewatt/push/action`: no token, the notification's signed answer is the key.
pub fn routes(n: Arc<Notifier>) -> Vec<RouteSpec> {
    vec![
        RouteSpec::post(
            "/api/runewatt/push/action",
            "push_action",
            "notifications",
            Need::Public,
            "A notification's button was tapped (sent by the app's service worker)",
            move || {
                let n = n.clone();
                axum::routing::post(move |body: Bytes| {
                    let n = n.clone();
                    async move { n.answer(&body) }
                })
            },
        )
        .describe(
            "Body: {answer, action}, the answer the notification came with and the action of the button. \
             Fires mobile_app_notification_action with {action, tag}. Answers 204, or 403 for an answer that \
             isn't good (forged, too old, used already, or without that action).",
        )
        .body(json!({"type": "object", "required": ["answer", "action"], "properties": {
            "answer": {"type": "string"}, "action": {"type": "string"}}}))
        .response(json!({"type": "object"}))
        .not_for_agents(),
    ]
}

/// The event data for something shared: `subject`, `text` and `url` as the share sheet gave
/// them (trimmed, empty ones left out). Text that is only a link is the link: Android's share
/// sheet often sends a page that way.
pub fn share_data(msg: &Value) -> Result<Map<String, Value>, String> {
    let mut out = Map::new();
    for (key, max) in [("subject", MAX_SHARE_SUBJECT), ("text", MAX_SHARE_TEXT), ("url", MAX_SHARE_URL)] {
        let Some(v) = msg.get(key).filter(|v| !v.is_null()) else { continue };
        let Some(s) = v.as_str() else { return Err(format!("{key} must be text")) };
        let s = s.trim();
        if s.chars().count() > max {
            return Err(format!("{key} is longer than {max} characters"));
        }
        if !s.is_empty() {
            out.insert(key.to_string(), json!(s));
        }
    }
    let only_link =
        |s: &str| (s.starts_with("https://") || s.starts_with("http://")) && !s.contains(char::is_whitespace);
    if !out.contains_key("url")
        && let Some(text) = out.get("text").and_then(Value::as_str).filter(|t| only_link(t) && t.len() <= MAX_SHARE_URL)
    {
        let url = text.to_string();
        out.remove("text");
        out.insert("url".into(), json!(url));
    }
    if !out.contains_key("text") && !out.contains_key("url") {
        return Err("Nothing to share: give text or url".into());
    }
    Ok(out)
}

/// A scanned tag's id: as written on the tag, trimmed, without control characters.
pub fn tag_id(msg: &Value) -> Result<String, String> {
    let id = msg.get("tag_id").and_then(Value::as_str).map(str::trim).unwrap_or_default();
    if id.is_empty() {
        return Err("tag_id is required".into());
    }
    if id.chars().count() > MAX_TAG_ID || id.chars().any(char::is_control) {
        return Err(format!("tag_id must be at most {MAX_TAG_ID} characters, on one line"));
    }
    Ok(id.to_string())
}

/// `device_id` and `device_name` for event data, when `device` is one of `user`'s devices
/// (the phone apps say which device an event came from); someone else's is ignored.
fn from_device(auth: &AuthStore, user: &str, device: Option<&str>, data: &mut Map<String, Value>) {
    let Some(device) = device.filter(|d| auth.owns_push_device(user, d)) else { return };
    let name = auth
        .push_devices_of(user)
        .into_iter()
        .find(|d| d["id"] == device)
        .and_then(|d| d["name"].as_str().map(str::to_string));
    data.insert("device_id".into(), json!(device));
    if let Some(n) = name {
        data.insert("device_name".into(), json!(n));
    }
}

pub struct NotifyExt(pub Arc<Notifier>);

fn err(e: TokenError) -> WsError {
    WsError::new(ws_code(&e), e.to_string())
}

fn need_str<'a>(req: &'a WsRequest, k: &str) -> Result<&'a str, WsError> {
    req.str(k).ok_or_else(|| WsError::invalid(format!("{k} is required")))
}

impl WsExtension for NotifyExt {
    fn commands(&self) -> Vec<WsCommandSpec> {
        let id = |k: &str| json!({"type": "object", "required": [k], "properties": {k: {"type": "string"}}});
        vec![
            WsCommandSpec::new(
                "runewatt/push/key",
                Need::Authenticated,
                "The key browsers subscribe to notifications with (applicationServerKey)",
            )
            .result(json!({"type": "object", "properties": {"public_key": {"type": "string"}}})),
            WsCommandSpec::new("runewatt/push/subscribe", Need::Authenticated, "Send notifications to this browser")
                .params(json!({"type": "object", "required": ["subscription", "name"], "properties": {
                    "subscription": {"type": "object", "description": "PushSubscription.toJSON(): endpoint and keys"},
                    "name": {"type": "string", "description": "What to call this device"},
                }})),
            WsCommandSpec::new("runewatt/push/list", Need::Authenticated, "The devices you get notifications on")
                .result(json!({"type": "array"})),
            WsCommandSpec::new("runewatt/push/rename", Need::Authenticated, "Rename one of your devices").params(
                json!({"type": "object", "required": ["device_id", "name"], "properties": {
                    "device_id": {"type": "string"}, "name": {"type": "string"},
                }}),
            ),
            WsCommandSpec::new(
                "runewatt/push/delete",
                Need::Authenticated,
                "Stop notifications on one of your devices (by id, or its subscription's endpoint)",
            )
            .params(id("device_id")),
            WsCommandSpec::new(
                "runewatt/push/test",
                Need::Authenticated,
                "Send a test notification to one of your devices",
            )
            .params(id("device_id")),
            // A token that can't act on the home (a wall tablet's, read only) can't share to it.
            WsCommandSpec::new(
                "runewatt/share",
                Need::ServicesCall,
                "Something shared to the app from another app: fires mobile_app.share for automations",
            )
            .params(json!({"type": "object", "properties": {
                "subject": {"type": "string", "description": "The shared page's title"},
                "text": {"type": "string"},
                "url": {"type": "string"},
                "device_id": {"type": "string", "description": "This device, if it gets notifications (runewatt/push/list)"},
            }}))
            .result(json!({"type": "object", "properties": {"context": {"type": "object"}}})),
            WsCommandSpec::new(
                "runewatt/tag/scanned",
                Need::ServicesCall,
                "An NFC tag scanned with the app: fires tag_scanned for tag triggers",
            )
            .params(json!({"type": "object", "required": ["tag_id"], "properties": {
                "tag_id": {"type": "string"},
                "device_id": {"type": "string", "description": "This device, if it gets notifications (runewatt/push/list)"},
            }}))
            .result(json!({"type": "object", "properties": {"context": {"type": "object"}}})),
        ]
    }

    fn command(&self, ty: &str, req: WsRequest) -> Option<WsFuture> {
        if !ty.starts_with("runewatt/push/") && ty != "runewatt/share" && ty != "runewatt/tag/scanned" {
            return None;
        }
        let me = self.0.clone();
        let auth = me.auth.clone();
        // Your own devices: not for share links.
        if req.scopes.share().is_some() {
            return Some(Box::pin(async { Err(WsError::unauthorized()) }));
        }
        let fut: WsFuture = match ty {
            "runewatt/push/key" => {
                Box::pin(async move { Ok(json!({ "public_key": auth.push_public_key().map_err(err)? })) })
            }
            "runewatt/push/subscribe" => Box::pin(async move {
                if !req.principal.is_the_person() {
                    return Err(WsError::new(
                        "unauthorized",
                        "Sign in with your password or a passkey to turn on notifications here",
                    ));
                }
                let sub = req.msg.get("subscription").ok_or_else(|| WsError::invalid("subscription is required"))?;
                auth.push_subscribe(&req.user_id, sub, need_str(&req, "name")?).map_err(err)
            }),
            "runewatt/push/list" => Box::pin(async move { Ok(Value::Array(auth.push_devices_of(&req.user_id))) }),
            "runewatt/share" => Box::pin(async move {
                let mut data = share_data(&req.msg).map_err(WsError::invalid)?;
                from_device(&auth, &req.user_id, req.str("device_id"), &mut data);
                let context = req.context();
                me.runewatt.bus.fire(SHARE_EVENT, Value::Object(data), context.clone());
                Ok(json!({ "context": context }))
            }),
            "runewatt/tag/scanned" => Box::pin(async move {
                let mut data = Map::new();
                data.insert("tag_id".into(), json!(tag_id(&req.msg).map_err(WsError::invalid)?));
                from_device(&auth, &req.user_id, req.str("device_id"), &mut data);
                let context = req.context();
                me.runewatt.bus.fire(TAG_EVENT, Value::Object(data), context.clone());
                Ok(json!({ "context": context }))
            }),
            "runewatt/push/rename" => Box::pin(async move {
                auth.rename_push_device(&req.user_id, need_str(&req, "device_id")?, need_str(&req, "name")?)
                    .map_err(err)
            }),
            "runewatt/push/delete" => Box::pin(async move {
                auth.delete_push_device(&req.user_id, need_str(&req, "device_id")?).map_err(err)?;
                Ok(Value::Null)
            }),
            "runewatt/push/test" => Box::pin(async move {
                let device = need_str(&req, "device_id")?.to_string();
                if !auth.owns_push_device(&req.user_id, &device) {
                    return Err(err(TokenError::NotFound));
                }
                let n = Notification {
                    title: me.home(),
                    message: "Notifications work on this device.".into(),
                    url: Some("/settings/device".into()),
                    tag: Some("runewatt-test".into()),
                    actions: vec![],
                    badge: None,
                };
                let d = me.send(&n, &PushTargets { names: vec![device] }).await.map_err(err)?;
                match d {
                    Delivery { sent: 1, .. } => Ok(json!({ "sent": true })),
                    Delivery { gone: 1, .. } => Err(WsError::new(
                        "not_found",
                        "This device's notifications were turned off in the browser, so it's been removed. Turn them on again.",
                    )),
                    _ => Err(WsError::new(
                        "unknown_error",
                        "The push service didn't take the notification. Try again in a moment.",
                    )),
                }
            }),
            _ => return None,
        };
        Some(fut)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn data(v: Value) -> Map<String, Value> {
        v.as_object().cloned().unwrap()
    }

    #[test]
    fn notifications_take_home_assistants_notify_fields() {
        let n = Notification::from_data(
            &data(json!({"message": " Door open ", "title": "Garage", "data": {"url": "/dashboards/home", "tag": "garage"}})),
            "Home",
        )
        .unwrap();
        assert_eq!(
            n,
            Notification {
                title: "Garage".into(),
                message: "Door open".into(),
                url: Some("/dashboards/home".into()),
                tag: Some("garage".into()),
                actions: vec![],
                badge: None,
            }
        );
        let p: Value = serde_json::from_slice(&n.payload(None)).unwrap();
        assert_eq!(p, json!({"title": "Garage", "body": "Door open", "url": "/dashboards/home", "tag": "garage"}));
        assert_eq!(Notification::from_data(&data(json!({"message": 42})), "Cabin").unwrap().title, "Cabin");

        for bad in [
            json!({}),
            json!({"message": "  "}),
            json!({"message": ["x"]}),
            json!({"message": "x".repeat(MAX_MESSAGE + 1)}),
            json!({"message": "x", "title": "t".repeat(MAX_TITLE + 1)}),
            json!({"message": "x", "data": {"url": "https://evil.example/"}}),
            json!({"message": "x", "data": {"url": "//evil.example/"}}),
            json!({"message": "x", "data": {"url": "/\\evil.example"}}),
            json!({"message": "x", "data": {"url": "/\t/evil.example"}}),
            json!({"message": "x", "data": {"url": "/\n/evil.example"}}),
            json!({"message": "x", "data": {"actions": [{"action": "URI", "title": "Open", "uri": "/\r/evil.example"}]}}),
            json!({"message": "x", "data": {"tag": "t".repeat(65)}}),
            json!({"message": "x", "data": {"push": {"badge": -1}}}),
            json!({"message": "x", "data": {"push": {"badge": 1.5}}}),
            json!({"message": "x", "data": {"push": {"badge": "three"}}}),
            json!({"message": "x", "data": {"push": {"badge": MAX_BADGE + 1}}}),
            json!({"message": "x", "data": {"actions": {"action": "A", "title": "a"}}}),
            json!({"message": "x", "data": {"actions": [{"action": "A"}]}}),
            json!({"message": "x", "data": {"actions": [{"title": "a"}]}}),
            json!({"message": "x", "data": {"actions": [{"action": "A,B", "title": "a"}]}}),
            json!({"message": "x", "data": {"actions": [{"action": "A|B", "title": "a"}]}}),
            json!({"message": "x", "data": {"actions": [{"action": "A", "title": "t".repeat(MAX_ACTION_TITLE + 1)}]}}),
            json!({"message": "x", "data": {"actions": [{"action": "A", "title": "a"}, {"action": "A", "title": "b"}]}}),
            json!({"message": "x", "data": {"actions": [{"action": "A", "title": "a"}, {"action": "B", "title": "b"}, {"action": "C", "title": "c"}]}}),
            json!({"message": "x", "data": {"actions": [{"action": "URI", "title": "Open"}]}}),
            json!({"message": "x", "data": {"actions": [{"action": "URI", "title": "Open", "uri": "https://evil.example/"}]}}),
        ] {
            assert!(Notification::from_data(&data(bad.clone()), "Home").is_err(), "{bad}");
        }
    }

    /// The app's badge, as Home Assistant's iPhone app takes it: a number, or 0 to clear it.
    #[test]
    fn a_badge_number_goes_to_the_app() {
        let n =
            Notification::from_data(&data(json!({"message": "x", "data": {"push": {"badge": 3}}})), "Home").unwrap();
        assert_eq!(n.badge, Some(3));
        let p: Value = serde_json::from_slice(&n.payload(None)).unwrap();
        assert_eq!(p["badge"], 3);
        let clear =
            Notification::from_data(&data(json!({"message": "x", "data": {"push": {"badge": 0}}})), "Home").unwrap();
        assert_eq!(clear.badge, Some(0));
        let text = Notification::from_data(&data(json!({"message": "x", "data": {"push": {"badge": " 4 "}}})), "Home")
            .unwrap();
        assert_eq!(text.badge, Some(4));
        let none = Notification::from_data(&data(json!({"message": "x"})), "Home").unwrap();
        assert_eq!(none.badge, None);
        let p: Value = serde_json::from_slice(&none.payload(None)).unwrap();
        assert!(p.get("badge").is_none());
    }

    /// Buttons as Home Assistant's phone apps take them: each fires its action back, except a
    /// URI one, which only opens a page.
    #[test]
    fn buttons_go_to_the_app_with_an_answer() {
        let n = Notification::from_data(
            &data(json!({"message": "Garage open", "data": {"tag": "garage", "actions": [
                {"action": "CLOSE_GARAGE", "title": "Close it"},
                {"action": "URI", "title": "Show", "uri": "/dashboards/home"}]}})),
            "Home",
        )
        .unwrap();
        assert_eq!(n.answerable(), ["CLOSE_GARAGE"]);
        let p: Value = serde_json::from_slice(&n.payload(Some("signed"))).unwrap();
        assert_eq!(
            p["actions"],
            json!([{"action": "CLOSE_GARAGE", "title": "Close it", "uri": null},
                   {"action": "URI", "title": "Show", "uri": "/dashboards/home"}])
        );
        assert_eq!(p["answer"], "signed");
    }

    /// An answer is what lets a tap fire the event: it must be one Runewatt signed, not
    /// expired, for an action the notification had, and used once.
    #[test]
    fn answers_are_signed_scoped_and_used_once() {
        let a = Answers::new([7; 32]);
        let ans = a.issue(Some("garage"), &["CLOSE_GARAGE", "SNOOZE"], ANSWER_TTL);
        assert_eq!(a.redeem(&ans, "OPEN_GARAGE"), Err("this notification has no such action"));
        assert_eq!(a.redeem(&ans, "CLOSE_GARAGE"), Ok(Some("garage".into())));
        assert_eq!(a.redeem(&ans, "SNOOZE"), Err("this notification was answered already"));

        let untagged = a.issue(None, &["GO"], ANSWER_TTL);
        assert_eq!(a.redeem(&untagged, "GO"), Ok(None));

        // Another server's key, a changed payload, an expired answer, junk.
        let other = Answers::new([8; 32]).issue(None, &["GO"], ANSWER_TTL);
        assert!(a.redeem(&other, "GO").is_err());
        let (p, s) =
            a.issue(None, &["GO"], ANSWER_TTL).split_once('.').map(|(p, s)| (p.to_owned(), s.to_owned())).unwrap();
        let forged = String::from_utf8(B64.decode(&p).unwrap()).unwrap().replace("GO", "GO,OPEN");
        assert!(a.redeem(&format!("{}.{s}", B64.encode(forged)), "OPEN").is_err());
        let old = a.issue(None, &["GO"], Duration::ZERO);
        // Issued with no time to live: good for this second at most.
        std::thread::sleep(Duration::from_millis(1100));
        assert_eq!(a.redeem(&old, "GO"), Err("this notification is too old to answer"));
        for junk in ["", ".", "abc", "abc.def"] {
            assert!(a.redeem(junk, "GO").is_err(), "{junk}");
        }
    }

    /// Shared text, links and titles become `mobile_app.share`'s data, as the phone apps send it.
    #[test]
    fn shares_become_the_phone_apps_event_data() {
        let ok = |v: Value| Value::Object(share_data(&v).unwrap());
        assert_eq!(
            ok(json!({"subject": " Soup ", "text": "Try this", "url": "https://example.com/soup"})),
            json!({"subject": "Soup", "text": "Try this", "url": "https://example.com/soup"})
        );
        // A link sent as text is the link.
        assert_eq!(ok(json!({"text": " https://example.com/a "})), json!({"url": "https://example.com/a"}));
        assert_eq!(ok(json!({"text": "see https://example.com/a"})), json!({"text": "see https://example.com/a"}));
        assert_eq!(
            ok(json!({"text": "https://example.com/a", "url": "https://example.com/b"})),
            json!({"text": "https://example.com/a", "url": "https://example.com/b"})
        );
        assert_eq!(ok(json!({"subject": "", "text": "hi", "url": null})), json!({"text": "hi"}));
        for bad in [
            json!({}),
            json!({"subject": "only a title"}),
            json!({"text": "  "}),
            json!({"text": 3}),
            json!({"text": "x".repeat(MAX_SHARE_TEXT + 1)}),
            json!({"url": "x".repeat(MAX_SHARE_URL + 1)}),
            json!({"text": "x", "subject": "s".repeat(MAX_SHARE_SUBJECT + 1)}),
        ] {
            assert!(share_data(&bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn tag_ids_are_one_line_and_not_too_long() {
        assert_eq!(tag_id(&json!({"tag_id": " kitchen-door "})).unwrap(), "kitchen-door");
        assert_eq!(tag_id(&json!({"tag_id": "8c2e6f7a-1b3d-4e5f-9a0b-1c2d3e4f5a6b"})).unwrap().len(), 36);
        for bad in [
            json!({}),
            json!({"tag_id": " "}),
            json!({"tag_id": 7}),
            json!({"tag_id": "a\nb"}),
            json!({"tag_id": "x".repeat(MAX_TAG_ID + 1)}),
        ] {
            assert!(tag_id(&bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn the_answer_key_is_kept() {
        let dir = tempfile::tempdir().unwrap();
        let k = Answers::key(Some(dir.path()));
        assert_eq!(Answers::key(Some(dir.path())), k);
        assert_ne!(Answers::key(None), k);
    }

    #[test]
    fn targets_are_a_name_or_a_list() {
        assert!(targets(None).unwrap().names.is_empty());
        assert_eq!(targets(Some(&json!("sam"))).unwrap().names, ["sam"]);
        assert_eq!(targets(Some(&json!(["sam", "alex"]))).unwrap().names, ["sam", "alex"]);
        assert!(targets(Some(&json!([1]))).is_err());
        assert!(targets(Some(&json!({"a": 1}))).is_err());
    }
}
