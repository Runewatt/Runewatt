//! Notifications that stay in the web app until someone dismisses them (docs/notifications.md,
//! Notifications in the app): Home Assistant's `persistent_notification`.
//!
//! * `persistent_notification.create`, `.dismiss` and `.dismiss_all`, for automations, scripts
//!   and anything that calls actions.
//! * `persistent_notification/subscribe`: what's there now (`current`), then each change
//!   (`added`, `updated`, `removed`), as Home Assistant's apps take them.
//!   `persistent_notification/get` lists them, for older apps.
//! * `persistent_notifications_updated` goes out on each change, without data, as Home
//!   Assistant once sent it, and [`CHANGE_EVENT`] with the notification and what happened to
//!   it, which `persistent_notification` triggers watch.
//!
//! Unlike Home Assistant, they're kept across restarts: one that says the freezer was left open
//! shouldn't vanish because the server was updated.

use chrono::{DateTime, Utc};
use parking_lot::Mutex;
use rand::RngCore;
use runewatt_api::ext::{EventSink, SubscriptionStarter, WsCommandSpec, WsError, WsExtension, WsFuture, WsRequest};
use runewatt_api::scope::Need;
use runewatt_core::storage::Store;
use runewatt_core::{Context, Runewatt, ServiceCall, ServiceDescription, ServiceError};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::collections::BTreeSet;
use std::path::Path;
use std::sync::Arc;
use tokio::sync::broadcast;

pub const DOMAIN: &str = "persistent_notification";
/// Home Assistant's "they changed, fetch them again" event; it carries no data.
pub const UPDATED_EVENT: &str = "persistent_notifications_updated";
/// `{update_type, notification}` for each one added, updated or removed: what
/// `persistent_notification` triggers watch.
pub const CHANGE_EVENT: &str = runewatt_automation::triggers::PERSISTENT_NOTIFICATION;

const STORE_KEY: &str = "runewatt.persistent_notifications";
/// The most kept at once: past this, the oldest goes when a new one comes.
pub const MAX_KEPT: usize = 200;
/// The longest message, title and id, in characters.
pub const MAX_MESSAGE: usize = 10_000;
pub const MAX_TITLE: usize = 200;
pub const MAX_ID: usize = 255;

/// One notification, as Home Assistant sends it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Note {
    pub notification_id: String,
    pub title: Option<String>,
    /// Markdown.
    pub message: String,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    Added,
    Updated,
    Removed,
}

impl Change {
    pub fn as_str(self) -> &'static str {
        match self {
            Change::Added => "added",
            Change::Updated => "updated",
            Change::Removed => "removed",
        }
    }
}

pub struct Notes {
    runewatt: Runewatt,
    store: Option<Store>,
    /// Oldest first.
    list: Mutex<Vec<Note>>,
    changes: broadcast::Sender<(Change, Vec<Note>)>,
}

fn text(data: &Map<String, Value>, key: &str, max: usize) -> Result<Option<String>, String> {
    match data.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) if s.chars().count() > max => Err(format!("{key} is over {max} characters")),
        Some(Value::String(s)) => Ok(Some(s.clone())),
        // A number or a yes/no from a template is still something to say.
        Some(v @ (Value::Number(_) | Value::Bool(_))) => Ok(Some(v.to_string())),
        Some(_) => Err(format!("{key} must be text")),
    }
}

fn random_id() -> String {
    let mut b = [0u8; 16];
    rand::thread_rng().fill_bytes(&mut b);
    hex::encode(b)
}

/// `{id: note, ...}`, the shape Home Assistant's subscription sends.
fn by_id(notes: &[Note]) -> Value {
    Value::Object(notes.iter().map(|n| (n.notification_id.clone(), json!(n))).collect())
}

impl Notes {
    /// Read what's kept in `config_dir` (nothing is kept without one).
    pub fn load(runewatt: Runewatt, config_dir: Option<&Path>) -> Arc<Self> {
        let store = Store::new(config_dir, STORE_KEY, 1, 1);
        let list = match store.as_ref().map(Store::load_or_default::<Vec<Note>>) {
            Some(Ok(v)) => v,
            Some(Err(e)) => {
                tracing::warn!("notifications unreadable, starting over: {e}");
                Vec::new()
            }
            None => Vec::new(),
        };
        let (changes, _) = broadcast::channel(64);
        Arc::new(Self { runewatt, store, list: Mutex::new(list), changes })
    }

    /// Every notification, oldest first.
    pub fn all(&self) -> Vec<Note> {
        self.list.lock().clone()
    }

    /// Change the list under its lock, keep it, and tell everyone what changed.
    fn change(&self, context: &Context, f: impl FnOnce(&mut Vec<Note>) -> Vec<(Change, Note)>) {
        let mut list = self.list.lock();
        let done = f(&mut list);
        if done.is_empty() {
            return;
        }
        if let Some(store) = &self.store
            && let Err(e) = store.save(&*list)
        {
            tracing::warn!("couldn't keep notifications: {e}");
        }
        // Each kind in one message, in the order they happened.
        let mut batch: Vec<(Change, Vec<Note>)> = Vec::new();
        for (kind, note) in &done {
            match batch.last_mut() {
                Some((k, notes)) if k == kind => notes.push(note.clone()),
                _ => batch.push((*kind, vec![note.clone()])),
            }
        }
        for b in batch {
            let _ = self.changes.send(b);
        }
        drop(list);
        for (kind, note) in done {
            self.runewatt.bus.fire(
                CHANGE_EVENT,
                json!({"update_type": kind.as_str(), "notification": note}),
                context.clone(),
            );
        }
        self.runewatt.bus.fire(UPDATED_EVENT, json!({}), context.clone());
    }

    /// Add one, or replace the one with the same id. Its id.
    pub fn create(&self, data: &Map<String, Value>, context: &Context) -> Result<String, String> {
        let message = text(data, "message", MAX_MESSAGE)?.ok_or("message is required")?;
        let title = text(data, "title", MAX_TITLE)?.filter(|t| !t.is_empty());
        let id = text(data, "notification_id", MAX_ID)?.filter(|t| !t.is_empty()).unwrap_or_else(random_id);
        let note = Note { notification_id: id.clone(), title, message, created_at: runewatt_core::time::now() };
        self.change(context, |list| {
            let mut done = Vec::new();
            let kind = if let Some(i) = list.iter().position(|n| n.notification_id == id) {
                list.remove(i);
                Change::Updated
            } else {
                Change::Added
            };
            while list.len() >= MAX_KEPT {
                done.push((Change::Removed, list.remove(0)));
            }
            list.push(note.clone());
            done.push((kind, note));
            done
        });
        Ok(id)
    }

    /// Remove the one with this id; one that isn't there is already gone.
    pub fn dismiss(&self, id: &str, context: &Context) {
        self.change(context, |list| {
            let Some(i) = list.iter().position(|n| n.notification_id == id) else { return Vec::new() };
            vec![(Change::Removed, list.remove(i))]
        });
    }

    pub fn dismiss_all(&self, context: &Context) {
        self.change(context, |list| list.drain(..).map(|n| (Change::Removed, n)).collect());
    }

    /// Offer the three actions.
    pub fn register(self: &Arc<Self>) {
        let services = [
            (
                "create",
                "Show a notification",
                "Show a notification in the Runewatt app that stays until someone dismisses it.",
                json!({
                    "message": {"required": true, "selector": {"text": {"multiline": true}}, "description": format!("What it says, in Markdown (at most {MAX_MESSAGE} characters)"), "example": "The freezer door has been open for 10 minutes."},
                    "title": {"selector": {"text": {}}, "description": "Its heading", "example": "Freezer"},
                    "notification_id": {"selector": {"text": {}}, "description": "Name it to replace it later, or dismiss it from an automation. A new one with the same id replaces the old", "example": "freezer_open"},
                }),
            ),
            (
                "dismiss",
                "Dismiss a notification",
                "Remove a notification from the Runewatt app.",
                json!({"notification_id": {"required": true, "selector": {"text": {}}, "description": "The id it was shown with", "example": "freezer_open"}}),
            ),
            ("dismiss_all", "Dismiss all notifications", "Remove every notification from the Runewatt app.", json!({})),
        ];
        for (service, name, description, fields) in services {
            let desc = ServiceDescription {
                name: Some(name.into()),
                description: Some(description.into()),
                fields: fields.as_object().cloned().unwrap_or_default(),
                ..Default::default()
            };
            let weak = Arc::downgrade(self);
            let r = self.runewatt.services.register_fn(DOMAIN, service, desc, move |call: ServiceCall| {
                let weak = weak.clone();
                async move {
                    let me = weak.upgrade().ok_or_else(|| ServiceError::Failed("shutting down".into()))?;
                    match call.service.as_str() {
                        "create" => {
                            me.create(&call.data, &call.context).map_err(ServiceError::Validation)?;
                        }
                        "dismiss" => {
                            let id = text(&call.data, "notification_id", MAX_ID)
                                .map_err(ServiceError::Validation)?
                                .ok_or_else(|| ServiceError::Validation("notification_id is required".into()))?;
                            me.dismiss(&id, &call.context);
                        }
                        _ => me.dismiss_all(&call.context),
                    }
                    Ok(None)
                }
            });
            if let Err(e) = r {
                tracing::error!("registering {DOMAIN}.{service}: {e}");
            }
        }
    }
}

pub struct NotesExt(pub Arc<Notes>);

/// A share link shows its dashboards and nothing else of the home.
fn not_a_share_link(req: &WsRequest) -> Result<(), WsError> {
    if req.scopes.share().is_some() { Err(WsError::unauthorized()) } else { Ok(()) }
}

impl WsExtension for NotesExt {
    fn commands(&self) -> Vec<WsCommandSpec> {
        vec![
            WsCommandSpec::new(
                "persistent_notification/subscribe",
                Need::Authenticated,
                "The notifications shown in the app: what's there now (type current), then each change (added, updated, removed)",
            )
            .subscription(),
            WsCommandSpec::new("persistent_notification/get", Need::Authenticated, "The notifications shown in the app, oldest first")
                .result(json!({"type": "array", "items": {"type": "object"}})),
        ]
    }

    fn command(&self, ty: &str, req: WsRequest) -> Option<WsFuture> {
        if ty != "persistent_notification/get" {
            return None;
        }
        let notes = self.0.clone();
        Some(Box::pin(async move {
            not_a_share_link(&req)?;
            let list: Vec<Value> = notes
                .all()
                .into_iter()
                .map(|n| {
                    let mut v = json!(n);
                    v["status"] = json!("unread");
                    v
                })
                .collect();
            Ok(Value::Array(list))
        }))
    }

    fn subscribe(&self, ty: &str, req: &WsRequest) -> Option<Result<SubscriptionStarter, WsError>> {
        if ty != "persistent_notification/subscribe" {
            return None;
        }
        if let Err(e) = not_a_share_link(req) {
            return Some(Err(e));
        }
        let notes = self.0.clone();
        Some(Ok(Box::new(move |sink: EventSink| {
            // Subscribe before reading the list, so nothing falls between the two.
            let mut rx = notes.changes.subscribe();
            tokio::spawn(async move {
                let now = notes.all();
                let mut shown: BTreeSet<String> = now.iter().map(|n| n.notification_id.clone()).collect();
                if !sink(json!({"type": "current", "notifications": by_id(&now)})) {
                    return;
                }
                loop {
                    let msg = match rx.recv().await {
                        Ok((kind, list)) => {
                            for n in &list {
                                if kind == Change::Removed {
                                    shown.remove(&n.notification_id);
                                } else {
                                    shown.insert(n.notification_id.clone());
                                }
                            }
                            json!({"type": kind.as_str(), "notifications": by_id(&list)})
                        }
                        // Fell behind: take away what's gone, then send what's there.
                        Err(broadcast::error::RecvError::Lagged(_)) => {
                            let now = notes.all();
                            let ids: BTreeSet<String> = now.iter().map(|n| n.notification_id.clone()).collect();
                            let gone: Map<String, Value> =
                                shown.difference(&ids).map(|id| (id.clone(), json!({"notification_id": id}))).collect();
                            shown = ids;
                            if !gone.is_empty() && !sink(json!({"type": "removed", "notifications": gone})) {
                                break;
                            }
                            json!({"type": "current", "notifications": by_id(&now)})
                        }
                        Err(broadcast::error::RecvError::Closed) => break,
                    };
                    if !sink(msg) {
                        break;
                    }
                }
            })
        })))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn data(v: Value) -> Map<String, Value> {
        v.as_object().cloned().unwrap()
    }

    async fn call(h: &Runewatt, service: &str, v: Value) -> Result<(), ServiceError> {
        h.services.call(DOMAIN, service, data(v), None, Context::new(), false).await.map(|_| ())
    }

    #[tokio::test]
    async fn create_replace_dismiss_and_keep_across_restarts() {
        let dir = tempfile::tempdir().unwrap();
        let h = Runewatt::new_in_memory();
        let notes = Notes::load(h.clone(), Some(dir.path()));
        notes.register();
        let mut events = h.bus.subscribe(Some(CHANGE_EVENT));
        let mut rx = notes.changes.subscribe();

        call(&h, "create", json!({"message": "Freezer open", "title": "Kitchen", "notification_id": "freezer"}))
            .await
            .unwrap();
        call(&h, "create", json!({"message": 42})).await.unwrap();
        assert!(call(&h, "create", json!({"title": "no message"})).await.is_err());
        assert!(call(&h, "create", json!({"message": "x".repeat(MAX_MESSAGE + 1)})).await.is_err());
        let all = notes.all();
        assert_eq!(all.len(), 2);
        assert_eq!(all[0].title.as_deref(), Some("Kitchen"));
        assert_eq!(all[1].message, "42");
        assert_eq!(all[1].notification_id.len(), 32, "an id is made up when none is given");

        let (kind, list) = rx.recv().await.unwrap();
        assert_eq!((kind, list[0].notification_id.as_str()), (Change::Added, "freezer"));
        let ev = events.recv().await.unwrap();
        assert_eq!(ev.data["update_type"], "added");
        assert_eq!(ev.data["notification"]["message"], "Freezer open");

        call(&h, "create", json!({"message": "Freezer still open", "notification_id": "freezer"})).await.unwrap();
        let all = notes.all();
        assert_eq!(all.len(), 2, "the same id replaces it");
        assert_eq!(all[1].message, "Freezer still open", "and puts it last");
        assert_eq!(all[1].title, None);

        let again = Notes::load(Runewatt::new_in_memory(), Some(dir.path()));
        assert_eq!(again.all(), notes.all(), "kept across restarts");

        call(&h, "dismiss", json!({"notification_id": "freezer"})).await.unwrap();
        call(&h, "dismiss", json!({"notification_id": "not-there"})).await.unwrap();
        assert!(call(&h, "dismiss", json!({})).await.is_err());
        assert_eq!(notes.all().len(), 1);
        call(&h, "dismiss_all", json!({})).await.unwrap();
        assert!(notes.all().is_empty());
        assert!(Notes::load(Runewatt::new_in_memory(), Some(dir.path())).all().is_empty());
    }

    #[test]
    fn the_oldest_goes_past_the_limit() {
        let h = Runewatt::new_in_memory();
        let notes = Notes::load(h, None);
        for i in 0..=MAX_KEPT {
            notes.create(&data(json!({"message": "m", "notification_id": format!("n{i}")})), &Context::new()).unwrap();
        }
        let all = notes.all();
        assert_eq!(all.len(), MAX_KEPT);
        assert_eq!(all[0].notification_id, "n1");
    }
}
