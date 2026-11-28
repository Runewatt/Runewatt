//! Notifications on phones and computers (docs/notifications.md): the `notify.runewatt` action,
//! which sends a Web Push to the devices of the people it names, and the WebSocket commands the
//! web app turns notifications on and off with. Encryption, signing and the devices themselves
//! are in `runewatt_api::push` and `runewatt_api::auth`.
//!
//! * `runewatt/push/key`: the key browsers subscribe with.
//! * `runewatt/push/subscribe|list|rename|delete`: your own devices.
//! * `runewatt/push/test`: a notification to one of your devices.

use futures::future::join_all;
use runewatt_api::auth::{AuthStore, PushOutcome, PushTargets, TokenError};
use runewatt_api::ext::{WsCommandSpec, WsError, WsExtension, WsFuture, WsRequest};
use runewatt_api::push::PushRequest;
use runewatt_api::scope::Need;
use runewatt_api::tokens::ws_code;
use runewatt_core::{Runewatt, ServiceCall, ServiceDescription, ServiceError, SupportsResponse};
use serde_json::{Map, Value, json};
use std::sync::Arc;
use std::time::Duration;

/// The longest title and message, in characters.
pub const MAX_TITLE: usize = 100;
pub const MAX_MESSAGE: usize = 1000;
/// How long a push service has to answer.
const TIMEOUT: Duration = Duration::from_secs(15);

/// Sends notifications.
pub struct Notifier {
    auth: Arc<AuthStore>,
    runewatt: Runewatt,
    client: reqwest::Client,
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
}

impl Notification {
    /// From an action's data (`message`, `title`, `data: {url, tag}`), as Home Assistant's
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
        if let Some(u) = &url
            && (!u.starts_with('/') || u.starts_with("//") || u.contains('\\') || u.len() > 512)
        {
            return Err("data.url must be a page of Runewatt, starting with /".into());
        }
        let tag = text(extra.and_then(|d| d.get("tag")), "data.tag")?;
        if tag.as_ref().is_some_and(|t| t.len() > 64) {
            return Err("data.tag can be at most 64 characters".into());
        }
        Ok(Self { title, message, url, tag })
    }

    /// What the service worker gets (web/sw.template.js, `push`).
    pub fn payload(&self) -> Vec<u8> {
        json!({ "title": self.title, "body": self.message, "url": self.url, "tag": self.tag }).to_string().into_bytes()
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
    pub fn new(runewatt: Runewatt, auth: Arc<AuthStore>) -> anyhow::Result<Arc<Self>> {
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(TIMEOUT)
            .user_agent(concat!("Runewatt/", env!("CARGO_PKG_VERSION")))
            .build()?;
        Ok(Arc::new(Self { auth, runewatt, client }))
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
        let requests = self.auth.push_requests(to, &n.payload())?;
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
            "data": {"selector": {"object": {}}, "description": "url: the page tapping it opens (\"/dashboards/home\"); tag: a newer notification with the same tag replaces the older one", "example": {"url": "/dashboards/home", "tag": "garage"}},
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
        ]
    }

    fn command(&self, ty: &str, req: WsRequest) -> Option<WsFuture> {
        if !ty.starts_with("runewatt/push/") {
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
                let sub = req.msg.get("subscription").ok_or_else(|| WsError::invalid("subscription is required"))?;
                auth.push_subscribe(&req.user_id, sub, need_str(&req, "name")?).map_err(err)
            }),
            "runewatt/push/list" => Box::pin(async move { Ok(Value::Array(auth.push_devices_of(&req.user_id))) }),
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
                tag: Some("garage".into())
            }
        );
        let p: Value = serde_json::from_slice(&n.payload()).unwrap();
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
            json!({"message": "x", "data": {"tag": "t".repeat(65)}}),
        ] {
            assert!(Notification::from_data(&data(bad.clone()), "Home").is_err(), "{bad}");
        }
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
