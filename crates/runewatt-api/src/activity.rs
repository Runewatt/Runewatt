//! The activity log: who changed what, through which door.
//!
//! Every change made through the API (REST, WebSocket or MCP) gets a fresh [`Context`] whose id
//! is registered here with the person, token and transport behind it. A follower task watches
//! the event bus and:
//!
//! * records `call_service`, `state_changed` and fired events whose context was registered;
//! * passes attribution down the causal chain: an event whose `parent_id` is attributed makes
//!   its own context attributed too, so a light a plugin turns on while handling an agent's
//!   service call (or a service the plugin calls in turn) is still "by *Claude*, via MCP".
//!
//! That is what lets the UI and agents answer "who turned the heating on at 2 am?" and lets an
//! owner see everything an agent token did (SPEC.md "AI agents", the Hoard `OVER_MCP` idea).
//!
//! In memory and bounded, like the recorder: at most [`MAX_ENTRIES`] entries and
//! [`MAX_CONTEXTS`] known contexts, oldest dropped first; strings are clipped.

use crate::auth::Principal;
use crate::scope::ScopeSet;
use chrono::{DateTime, Utc};
use parking_lot::Mutex;
use runewatt_core::event::event_types::{CALL_SERVICE, STATE_CHANGED};
use runewatt_core::{Context, Event, Subscription};
use serde_json::{Value, json};
use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Weak};

pub const MAX_ENTRIES: usize = 4000;
pub const MAX_CONTEXTS: usize = 16_384;
/// Entity ids listed per service-call entry.
const MAX_TARGETS: usize = 32;
/// Longest string kept in an entry (states, names, event types).
const MAX_STR: usize = 128;

/// How a change reached the server.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Via {
    #[default]
    Rest,
    WebSocket,
    /// Through `/api/mcp` (`run_api` / `call_api`), i.e. an AI agent.
    Mcp,
    /// An automation run (the actor's token fields name the automation).
    Automation,
}

impl Via {
    pub fn as_str(self) -> &'static str {
        match self {
            Via::Rest => "rest",
            Via::WebSocket => "websocket",
            Via::Mcp => "mcp",
            Via::Automation => "automation",
        }
    }
}

/// Who made a change.
#[derive(Debug, Clone, PartialEq)]
pub struct Actor {
    pub user_id: String,
    pub user_name: String,
    pub token_id: String,
    pub token_name: String,
    /// `user`, `mcp` or `card` (the token's kind).
    pub token_kind: &'static str,
    pub via: Via,
}

impl Actor {
    pub fn of(p: &Principal) -> Self {
        Self {
            user_id: p.user.id.clone(),
            // A share link acts for whoever has the link, not the person who made it.
            user_name: if p.kind == crate::auth::TokenKind::Share { "Guest link".into() } else { clip(&p.user.name) },
            token_id: p.token_id.clone(),
            token_name: clip(&p.token_name),
            token_kind: p.kind.as_str(),
            via: p.via,
        }
    }

    /// An automation run: `token_id` is `automation.<id>`, `token_name` its alias, and the user
    /// is whoever last saved it.
    pub fn automation(id: &str, alias: &str, saved_by_id: &str, saved_by_name: &str) -> Self {
        Self {
            user_id: saved_by_id.to_owned(),
            user_name: clip(saved_by_name),
            token_id: format!("automation.{id}"),
            token_name: clip(if alias.is_empty() { id } else { alias }),
            token_kind: "automation",
            via: Via::Automation,
        }
    }

    /// The actor as shown to `viewer`: other tokens' names and ids only to admins (an
    /// automation's id and name aren't secret).
    fn json_for(&self, viewer: &Principal) -> Value {
        let mut v = json!({"user_name": self.user_name, "token_kind": self.token_kind, "via": self.via.as_str()});
        if self.via == Via::Automation {
            v["token_id"] = json!(self.token_id);
            v["token_name"] = json!(self.token_name);
        }
        if viewer.is_admin() || viewer.token_id == self.token_id {
            v["user_id"] = json!(self.user_id);
            v["token_id"] = json!(self.token_id);
            v["token_name"] = json!(self.token_name);
        }
        v
    }
}

/// One thing that happened.
#[derive(Debug, Clone)]
struct Entry {
    time: DateTime<Utc>,
    context_id: String,
    actor: Arc<Actor>,
    /// True when the change was made by the actor's request itself, false when it followed
    /// from it (a plugin acting on the call, an automation it triggered, ...).
    direct: bool,
    what: What,
}

#[derive(Debug, Clone)]
enum What {
    ServiceCall { domain: String, service: String, entity_ids: Vec<String> },
    StateChanged { entity_id: String, from: Option<String>, to: Option<String> },
    Event { event_type: String },
}

#[derive(Default)]
struct Inner {
    origins: HashMap<String, (Arc<Actor>, bool)>,
    order: VecDeque<String>,
    entries: VecDeque<Entry>,
}

impl Inner {
    fn remember(&mut self, id: String, actor: Arc<Actor>, direct: bool) {
        if self.origins.insert(id.clone(), (actor, direct)).is_none() {
            self.order.push_back(id);
            while self.order.len() > MAX_CONTEXTS {
                if let Some(old) = self.order.pop_front() {
                    self.origins.remove(&old);
                }
            }
        }
    }

    /// Who is behind this context, inheriting from its parent when needed.
    fn attribute(&mut self, ctx: &Context) -> Option<(Arc<Actor>, bool)> {
        if let Some(a) = self.origins.get(&ctx.id) {
            return Some(a.clone());
        }
        let (actor, _) = self.origins.get(ctx.parent_id.as_deref()?)?.clone();
        self.remember(ctx.id.clone(), actor.clone(), false);
        Some((actor, false))
    }
}

/// See the module docs.
#[derive(Default)]
pub struct ActivityLog {
    inner: Mutex<Inner>,
}

impl std::fmt::Debug for ActivityLog {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let g = self.inner.lock();
        f.debug_struct("ActivityLog").field("entries", &g.entries.len()).field("contexts", &g.origins.len()).finish()
    }
}

fn clip(s: &str) -> String {
    if s.len() <= MAX_STR {
        return s.to_owned();
    }
    let mut end = MAX_STR;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}…", &s[..end])
}

impl ActivityLog {
    /// A new context for a change `p` is about to make, registered as theirs.
    pub fn context(&self, p: &Principal) -> Context {
        let ctx = Context::with_user(&p.user.id);
        self.inner.lock().remember(ctx.id.clone(), Arc::new(Actor::of(p)), true);
        ctx
    }

    /// Register a context created elsewhere (an automation run) as `actor`'s.
    pub fn register(&self, ctx: &Context, actor: Actor) {
        self.inner.lock().remember(ctx.id.clone(), Arc::new(actor), true);
    }

    /// Who is behind a context, if anyone known.
    pub fn actor_of(&self, context_id: &str) -> Option<Arc<Actor>> {
        self.inner.lock().origins.get(context_id).map(|(a, _)| a.clone())
    }

    /// Record from `sub` (a match-all subscription taken before any change can be made) until
    /// the log is dropped or the bus closes. Spawned by [`crate::AppState::new`].
    pub async fn follow(log: Weak<Self>, mut sub: Subscription) {
        while let Some(ev) = sub.recv().await {
            let Some(log) = log.upgrade() else { return };
            log.observe(&ev);
        }
    }

    /// Record one event if it is attributable (public for tests and for callers without a runtime).
    pub fn observe(&self, ev: &Event) {
        let mut g = self.inner.lock();
        let Some((actor, direct)) = g.attribute(&ev.context) else { return };
        let what = match ev.event_type.as_str() {
            CALL_SERVICE => {
                let s = |k: &str| clip(ev.data.get(k).and_then(Value::as_str).unwrap_or_default());
                let entity_ids = match &ev.resolved_targets {
                    Some(t) => t.iter().take(MAX_TARGETS).map(ToString::to_string).collect(),
                    None => Vec::new(),
                };
                What::ServiceCall { domain: s("domain"), service: s("service"), entity_ids }
            }
            STATE_CHANGED => {
                let state = |k: &str| ev.data.get(k).and_then(|s| s.get("state")).and_then(Value::as_str).map(clip);
                let entity_id = clip(ev.data.get("entity_id").and_then(Value::as_str).unwrap_or_default());
                let (from, to) = (state("old_state"), state("new_state"));
                // Attribute-only updates aren't activity worth listing.
                if from.is_some() && from == to {
                    return;
                }
                What::StateChanged { entity_id, from, to }
            }
            // Bookkeeping the core fires on its own account.
            "service_registered" | "service_removed" | "component_loaded" | "state_reported" => return,
            other => What::Event { event_type: clip(other) },
        };
        g.entries.push_back(Entry { time: ev.time_fired, context_id: ev.context.id.clone(), actor, direct, what });
        while g.entries.len() > MAX_ENTRIES {
            g.entries.pop_front();
        }
    }

    /// Newest first, as `viewer` may see them.
    ///
    /// Admins see everything. Others see an entry when it is about entities they can read (every
    /// target, for a service call; a call without targets if they may make it), or an event type
    /// they may subscribe to, or when their own token made it.
    pub fn list(&self, viewer: &Principal, filter: &Filter) -> Vec<Value> {
        // Share links get history for their sparklines, never who did what.
        if viewer.scopes.is_share() {
            return Vec::new();
        }
        let g = self.inner.lock();
        let scopes: &ScopeSet = &viewer.scopes;
        g.entries
            .iter()
            .rev()
            .filter(|e| filter.since.is_none_or(|t| e.time >= t))
            .filter(|e| filter.token_id.as_deref().is_none_or(|t| e.actor.token_id == t))
            .filter(|e| filter.via.is_none_or(|v| e.actor.via == v))
            .filter(|e| match (&filter.entity_id, &e.what) {
                (None, _) => true,
                (Some(id), What::StateChanged { entity_id, .. }) => entity_id == id,
                (Some(id), What::ServiceCall { entity_ids, .. }) => entity_ids.contains(id),
                (Some(_), What::Event { .. }) => false,
            })
            .filter(|e| {
                viewer.is_admin()
                    || e.actor.token_id == viewer.token_id
                    || match &e.what {
                        What::StateChanged { entity_id, .. } => scopes.can_read_entity(entity_id),
                        // A call with no entity targets (notify.phone, a domain service): shown
                        // to tokens that may make that call themselves.
                        What::ServiceCall { domain, service, entity_ids } if entity_ids.is_empty() => {
                            scopes.can_call(domain, service)
                        }
                        What::ServiceCall { entity_ids, .. } => entity_ids.iter().all(|id| scopes.can_read_entity(id)),
                        What::Event { event_type } => scopes.can_subscribe(event_type),
                    }
            })
            .take(filter.limit)
            .map(|e| {
                let mut v = json!({
                    "time": e.time.to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
                    "context_id": e.context_id,
                    "direct": e.direct,
                    "actor": e.actor.json_for(viewer),
                });
                match &e.what {
                    What::ServiceCall { domain, service, entity_ids } => {
                        v["kind"] = json!("service_call");
                        v["domain"] = json!(domain);
                        v["service"] = json!(service);
                        v["entity_ids"] = json!(entity_ids);
                    }
                    What::StateChanged { entity_id, from, to } => {
                        v["kind"] = json!("state_changed");
                        v["entity_id"] = json!(entity_id);
                        v["from"] = json!(from);
                        v["to"] = json!(to);
                    }
                    What::Event { event_type } => {
                        v["kind"] = json!("event");
                        v["event_type"] = json!(event_type);
                    }
                }
                v
            })
            .collect()
    }
}

/// What [`ActivityLog::list`] returns.
#[derive(Debug, Clone)]
pub struct Filter {
    pub entity_id: Option<String>,
    pub token_id: Option<String>,
    pub via: Option<Via>,
    pub since: Option<DateTime<Utc>>,
    pub limit: usize,
}

impl Default for Filter {
    fn default() -> Self {
        Self { entity_id: None, token_id: None, via: None, since: None, limit: 100 }
    }
}

/// `GET /api/runewatt/activity`.
pub fn routes() -> Vec<crate::routes::RouteSpec> {
    use crate::routes::RouteSpec;
    use crate::scope::Need;
    let entry = json!({"type": "object", "required": ["time", "kind", "actor", "context_id", "direct"], "properties": {
        "time": {"type": "string", "format": "date-time"},
        "kind": {"type": "string", "enum": ["service_call", "state_changed", "event"]},
        "actor": {"type": "object", "description": "user_name, token_kind (user | mcp | card), via (rest | websocket | mcp); user_id, token_id and token_name for your own token, or to admins",
            "properties": {"user_name": {"type": "string"}, "token_kind": {"type": "string"}, "via": {"type": "string"},
                           "user_id": {"type": "string"}, "token_id": {"type": "string"}, "token_name": {"type": "string"}}},
        "context_id": {"type": "string"},
        "direct": {"type": "boolean", "description": "true: the request itself; false: something that followed from it (a plugin handling the call, a service it called in turn)"},
        "domain": {"type": "string"}, "service": {"type": "string"},
        "entity_ids": {"type": "array", "items": {"type": "string"}},
        "entity_id": {"type": "string"},
        "from": {"type": ["string", "null"]}, "to": {"type": ["string", "null"]},
        "event_type": {"type": "string"}
    }});
    vec![
        RouteSpec::get("/api/runewatt/activity", "get_activity", "history", Need::HistoryRead, "Who changed what: recent changes made through the API, with the person, token and transport (REST, WebSocket, MCP) behind each", || axum::routing::get(get_activity))
            .describe("Newest first. Service calls, state changes and events made through the API, plus the state changes that followed from them (a plugin handling the call). Lists what this token may read; other tokens' names and ids are shown only to admins. In memory: the latest few thousand entries since the server started.")
            .query("entity_id", false, "Only entries about this entity", json!({"type": "string"}))
            .query("token_id", false, "Only changes made with this token", json!({"type": "string"}))
            .query("via", false, "Only changes made through this transport", json!({"type": "string", "enum": ["rest", "websocket", "mcp", "automation"]}))
            .query("since", false, "Only entries at or after this time (RFC 3339)", json!({"type": "string", "format": "date-time"}))
            .query("limit", false, "At most this many entries (default 100, max 500)", json!({"type": "integer", "minimum": 1, "maximum": 500}))
            .response(json!({"type": "array", "items": entry})),
    ]
}

async fn get_activity(
    crate::Authed(p): crate::Authed,
    axum::extract::State(s): axum::extract::State<crate::AppState>,
    axum::extract::Query(q): axum::extract::Query<HashMap<String, String>>,
) -> axum::response::Response {
    use axum::response::IntoResponse;
    match Filter::parse(|k| q.get(k).cloned()) {
        Ok(filter) => axum::Json(s.activity.list(&p, &filter)).into_response(),
        Err(m) => crate::rest::message(axum::http::StatusCode::BAD_REQUEST, m),
    }
}

impl Filter {
    /// From query parameters or WebSocket fields (all strings; `limit` may be a number).
    fn parse(get: impl Fn(&str) -> Option<String>) -> Result<Self, String> {
        let via = match get("via").as_deref() {
            None => None,
            Some("rest") => Some(Via::Rest),
            Some("websocket") => Some(Via::WebSocket),
            Some("mcp") => Some(Via::Mcp),
            Some("automation") => Some(Via::Automation),
            Some(_) => return Err("via must be rest, websocket, mcp or automation".into()),
        };
        let since = match get("since").map(|t| DateTime::parse_from_rfc3339(&t)) {
            None => None,
            Some(Ok(t)) => Some(t.with_timezone(&Utc)),
            Some(Err(_)) => return Err("since must be an RFC 3339 date-time".into()),
        };
        let limit = match get("limit").map(|l| l.parse::<usize>()) {
            None => 100,
            Some(Ok(n)) if (1..=500).contains(&n) => n,
            Some(_) => return Err("limit must be between 1 and 500".into()),
        };
        Ok(Filter { entity_id: get("entity_id"), token_id: get("token_id"), via, since, limit })
    }
}

/// `runewatt/activity/list` over the WebSocket, for the web app.
pub struct ActivityExt;

impl crate::ext::WsExtension for ActivityExt {
    fn commands(&self) -> Vec<crate::ext::WsCommandSpec> {
        vec![
            crate::ext::WsCommandSpec::new(
                "runewatt/activity/list",
                crate::scope::Need::HistoryRead,
                "Who changed what (same as GET /api/runewatt/activity)",
            )
            .params(json!({"type": "object", "properties": {
                "entity_id": {"type": "string"}, "token_id": {"type": "string"},
                "via": {"type": "string", "enum": ["rest", "websocket", "mcp", "automation"]},
                "since": {"type": "string", "format": "date-time"},
                "limit": {"type": "integer", "minimum": 1, "maximum": 500}
            }}))
            .result(json!({"type": "array", "items": {"type": "object"}})),
        ]
    }

    fn command(&self, ty: &str, req: crate::ext::WsRequest) -> Option<crate::ext::WsFuture> {
        if ty != "runewatt/activity/list" {
            return None;
        }
        Some(Box::pin(async move {
            let filter = Filter::parse(|k| match req.msg.get(k)? {
                Value::String(s) => Some(s.clone()),
                Value::Number(n) => Some(n.to_string()),
                _ => None,
            })
            .map_err(crate::ext::WsError::invalid)?;
            Ok(Value::Array(req.activity.list(&req.principal, &filter)))
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::{TokenKind, User};

    fn principal(token: &str, scopes: &[&str], admin: bool, via: Via) -> Principal {
        Principal {
            user: User {
                id: format!("u-{token}"),
                name: format!("User {token}"),
                is_owner: admin,
                is_admin: admin,
                system_generated: false,
                is_active: true,
            },
            token_id: token.into(),
            token_name: format!("{token} name"),
            kind: TokenKind::Mcp,
            scopes: Arc::new(ScopeSet::parse_all(scopes).unwrap()),
            expires_at: None,
            via,
        }
    }

    fn changed(entity: &str, from: &str, to: &str, ctx: Context) -> Event {
        Event::new(
            STATE_CHANGED,
            json!({"entity_id": entity, "old_state": {"state": from}, "new_state": {"state": to}}),
            ctx,
        )
    }

    #[test]
    fn attribution_follows_the_causal_chain() {
        let log = ActivityLog::default();
        let agent = principal("agent", &["states:read:*"], false, Via::Mcp);
        let owner = principal("owner", &["admin"], true, Via::WebSocket);
        let call = log.context(&agent);
        // A plugin handles the call and calls another service (a child context), which changes
        // a second entity (a grandchild).
        let child = call.child();
        let grandchild = child.child();
        log.observe(&changed("light.a", "off", "on", call.clone()));
        log.observe(&Event::new(CALL_SERVICE, json!({"domain": "switch", "service": "turn_on"}), child.clone()));
        log.observe(&changed("switch.b", "off", "on", grandchild));
        // Unattributed: the plugin's own timer, and an attribute-only update.
        log.observe(&changed("sensor.c", "1", "2", Context::new()));
        log.observe(&changed("light.a", "on", "on", call.clone()));

        let all = log.list(&owner, &Filter::default());
        assert_eq!(all.len(), 3, "{all:?}");
        assert!(all.iter().all(|e| e["actor"]["via"] == "mcp" && e["actor"]["token_name"] == "agent name"));
        assert_eq!(all[0]["entity_id"], "switch.b");
        assert_eq!(all[0]["direct"], false);
        assert_eq!(all[2]["entity_id"], "light.a");
        assert_eq!(all[2]["direct"], true);
        assert_eq!(log.actor_of(&child.id).unwrap().token_id, "agent");
    }

    #[test]
    fn viewers_see_only_what_they_may_read() {
        let log = ActivityLog::default();
        let agent = principal("agent", &["states:read:*"], false, Via::Mcp);
        let narrow = principal("narrow", &["history:read", "states:read:light.*"], false, Via::Rest);
        let ctx = log.context(&agent);
        log.observe(&changed("light.a", "off", "on", ctx.clone()));
        log.observe(&changed("lock.door", "locked", "unlocked", ctx.clone()));
        let mut call = Event::new(CALL_SERVICE, json!({"domain": "light", "service": "turn_on"}), ctx.clone());
        call.resolved_targets = Some(vec![
            runewatt_core::EntityId::new("light.a").unwrap(),
            runewatt_core::EntityId::new("lock.door").unwrap(),
        ]);
        log.observe(&call);
        log.observe(&Event::new("garage_opened", json!({}), ctx));

        let seen = log.list(&narrow, &Filter::default());
        assert_eq!(seen.len(), 1, "only the light's change: {seen:?}");
        assert_eq!(seen[0]["entity_id"], "light.a");
        assert!(seen[0]["actor"].get("token_name").is_none());
        // Its own token's changes are always visible, with names.
        assert_eq!(log.list(&agent, &Filter::default()).len(), 4);
        assert_eq!(log.list(&agent, &Filter::default())[0]["actor"]["token_name"], "agent name");
    }

    #[test]
    fn bounded() {
        let log = ActivityLog::default();
        let owner = principal("owner", &["admin"], true, Via::Rest);
        for i in 0..(MAX_CONTEXTS + 10) {
            let ctx = log.context(&owner);
            if i % 4 == 0 {
                log.observe(&changed("light.a", "off", &"x".repeat(1000), ctx));
            }
        }
        let g = log.inner.lock();
        assert!(g.origins.len() <= MAX_CONTEXTS && g.order.len() <= MAX_CONTEXTS);
        assert!(g.entries.len() <= MAX_ENTRIES);
        match &g.entries.back().unwrap().what {
            What::StateChanged { to, .. } => assert!(to.as_ref().unwrap().len() <= MAX_STR + '…'.len_utf8()),
            other => panic!("{other:?}"),
        }
    }
}
