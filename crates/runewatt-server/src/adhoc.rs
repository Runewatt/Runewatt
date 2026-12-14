//! Home Assistant's `execute_script` and `subscribe_trigger` WebSocket commands: actions run once
//! without saving a script, and triggers followed for as long as a subscription lasts.
//!
//! Each runs on an engine of its own whose automations and scripts no one sees (no
//! `automation.*` or `script.*` entities, no traces kept), with the least scopes it needs, which
//! the caller's token must hold, as when saving an automation. Every call a run makes is checked
//! against them again. Changes a run makes are the caller's in the activity log. Share links
//! can't use either.

use parking_lot::RwLock;
use runewatt_api::activity::ActivityLog;
use runewatt_api::auth::Principal;
use runewatt_api::ext::{EventSink, SubscriptionStarter, WsCommandSpec, WsError, WsExtension, WsFuture, WsRequest};
use runewatt_api::rest::check_service_call;
use runewatt_api::scope::{Need, ScopeSet};
use runewatt_automation::{Automation, Engine, EngineError, Hooks, Outcome, Problem, Severity};
use runewatt_core::{Context, Runewatt};
use serde_json::{Map, Value, json};
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

/// Subscriptions one server follows at once.
const MAX_SUBSCRIPTIONS: usize = 200;

/// Who a run is for and what it may do.
struct Grant {
    scopes: ScopeSet,
    principal: Principal,
    /// For `subscribe_trigger`: where each firing goes.
    sink: Option<EventSink>,
}

type Grants = Arc<RwLock<HashMap<String, Grant>>>;

struct AdHocHooks {
    runewatt: Runewatt,
    activity: Arc<ActivityLog>,
    grants: Grants,
}

impl Hooks for AdHocHooks {
    fn check_call(&self, id: &str, domain: &str, service: &str, data: &Map<String, Value>) -> Result<(), String> {
        let g = self.grants.read();
        let grant = g.get(id).ok_or("it has ended")?;
        check_service_call(&self.runewatt, &grant.scopes, domain, service, data, None)
            .map_err(|_| format!("{domain}.{service} on these targets isn't covered by this token's permissions"))
    }

    fn check_fire(&self, id: &str, event_type: &str) -> Result<(), String> {
        let g = self.grants.read();
        let grant = g.get(id).ok_or("it has ended")?;
        if grant.scopes.can_fire(event_type) { Ok(()) } else { Err("not covered by this token's permissions".into()) }
    }

    fn can_read(&self, id: &str, entity_id: &str) -> bool {
        self.grants.read().get(id).is_some_and(|g| g.scopes.can_read_entity(entity_id))
    }

    fn sees_registry(&self, id: &str) -> bool {
        self.grants.read().get(id).is_some_and(|g| g.scopes.reads_registry() || g.scopes.reads_all_entities())
    }

    fn run_context(&self, a: &Automation, parent: Option<&Context>) -> Context {
        let mut ctx = match self.grants.read().get(&a.id) {
            Some(g) => self.activity.context(&g.principal),
            None => Context::new(),
        };
        ctx.parent_id = parent.map(|p| p.id.clone());
        ctx
    }

    fn run_started(&self, id: &str, trigger: &Value, context: &Context) {
        if let Some(sink) = self.grants.read().get(id).and_then(|g| g.sink.clone()) {
            sink(json!({"variables": {"trigger": trigger}, "context": context}));
        }
    }
}

pub struct AdHoc {
    runewatt: Runewatt,
    scripts: Arc<Engine>,
    triggers: Arc<Engine>,
    grants: Grants,
    next: AtomicU64,
}

/// Takes a run's engine slot and grant away when it ends, however it ends.
struct Ends {
    engine: Arc<Engine>,
    grants: Grants,
    id: String,
}

impl Drop for Ends {
    fn drop(&mut self) {
        self.engine.remove(&self.id);
        self.grants.write().remove(&self.id);
    }
}

/// The problems that stop it, as one message.
fn explain(problems: &[Problem]) -> String {
    let errors: Vec<String> = problems
        .iter()
        .filter(|p| p.severity == Severity::Error)
        .map(|p| if p.path.is_empty() { p.message.clone() } else { format!("{}: {}", p.path, p.message) })
        .collect();
    if errors.is_empty() { "it can't run".into() } else { errors.join("; ") }
}

fn variables(msg: &Value) -> Result<Map<String, Value>, WsError> {
    match msg.get("variables") {
        None | Some(Value::Null) => Ok(Map::new()),
        Some(Value::Object(m)) => Ok(m.clone()),
        Some(_) => Err(WsError::invalid("variables must be an object")),
    }
}

impl AdHoc {
    pub fn start(runewatt: &Runewatt, activity: Arc<ActivityLog>) -> Arc<Self> {
        let grants: Grants = Arc::default();
        let hooks = Arc::new(AdHocHooks { runewatt: runewatt.clone(), activity, grants: grants.clone() });
        let scripts = Engine::new_unlisted_scripts(runewatt.clone(), hooks.clone());
        let triggers = Engine::new_unlisted(runewatt.clone(), hooks);
        scripts.start();
        triggers.start();
        Arc::new(Self { runewatt: runewatt.clone(), scripts, triggers, grants, next: AtomicU64::new(1) })
    }

    fn id(&self, kind: &str) -> String {
        format!("{kind}_{}", self.next.fetch_add(1, Ordering::Relaxed))
    }

    /// Hand `p`'s run the scopes it needs, if `p` holds them.
    fn grant(
        &self,
        engine: &Arc<Engine>,
        p: &Principal,
        auto: Automation,
        scopes: ScopeSet,
        sink: Option<EventSink>,
    ) -> Result<Ends, WsError> {
        p.scopes.covers_all(&scopes).map_err(|missing| {
            WsError::new("unauthorized", format!("this needs {missing}, which this token doesn't have"))
        })?;
        let id = auto.id.clone();
        self.grants.write().insert(id.clone(), Grant { scopes, principal: p.clone(), sink });
        engine.set(auto, true);
        Ok(Ends { engine: engine.clone(), grants: self.grants.clone(), id })
    }

    /// `execute_script`: run `sequence` once and wait for it to end.
    async fn execute(&self, req: &WsRequest) -> Result<Value, WsError> {
        let sequence = req.msg.get("sequence").ok_or_else(|| WsError::invalid("sequence is required"))?;
        let vars = variables(&req.msg)?;
        let id = self.id("execute_script");
        let doc = json!({"id": id, "alias": "execute_script", "sequence": sequence});
        let (auto, scopes) =
            crate::scripts::checked(&self.runewatt, &doc).map_err(|p| WsError::invalid(explain(&p)))?;
        let _ends = self.grant(&self.scripts, &req.principal, auto, scopes, None)?;
        let ctx = req.context();
        let run = match self.scripts.run_with(&id, vars, Some(ctx.clone())) {
            Ok(run) => run,
            Err(EngineError::Skipped(why) | EngineError::Refused(why)) => {
                return Err(WsError::new("home_assistant_error", why));
            }
            Err(EngineError::NotFound) => return Err(WsError::new("home_assistant_error", "it has ended")),
        };
        match self.scripts.wait(&id, &run).await {
            Some(t) if t.outcome == Outcome::Error => {
                Err(WsError::new("home_assistant_error", t.message.unwrap_or_else(|| "the actions failed".into())))
            }
            _ => Ok(json!({"context": ctx, "response": null})),
        }
    }

    /// `subscribe_trigger`: checked, ready to follow until the subscription ends.
    fn subscribe_trigger(self: &Arc<Self>, req: &WsRequest) -> Result<SubscriptionStarter, WsError> {
        let trigger = match req.msg.get("trigger") {
            Some(t @ Value::Object(_)) => json!([t]),
            Some(t @ Value::Array(_)) => t.clone(),
            _ => return Err(WsError::invalid("trigger is required: a trigger or a list of them")),
        };
        if self.grants.read().values().filter(|g| g.sink.is_some()).count() >= MAX_SUBSCRIPTIONS {
            return Err(WsError::new("home_assistant_error", format!("at most {MAX_SUBSCRIPTIONS} at once")));
        }
        let vars = variables(&req.msg)?;
        let id = self.id("subscribe_trigger");
        let doc = json!({
            "id": id, "alias": "subscribe_trigger", "mode": "parallel", "max": 10,
            "triggers": trigger, "variables": vars, "actions": [{"variables": {}}],
        });
        let (auto, scopes) = crate::automations::checked(&self.runewatt, &doc).map_err(|p| {
            // Problem paths point into the document built here.
            let p: Vec<Problem> = p
                .into_iter()
                .map(|mut x| {
                    x.path = x.path.replace("/triggers", "/trigger");
                    x
                })
                .collect();
            WsError::invalid(explain(&p))
        })?;
        // Checked now, so a missing scope fails the command rather than the subscription.
        req.principal.scopes.covers_all(&scopes).map_err(|missing| {
            WsError::new("unauthorized", format!("this needs {missing}, which this token doesn't have"))
        })?;
        let me = self.clone();
        let principal = req.principal.clone();
        Ok(Box::new(move |sink: EventSink| {
            let ends = me.grant(&me.triggers, &principal, auto, scopes, Some(sink));
            tokio::spawn(async move {
                let _ends = ends;
                std::future::pending::<()>().await;
            })
        }))
    }
}

pub struct AdHocExt(pub Arc<AdHoc>);

impl WsExtension for AdHocExt {
    fn commands(&self) -> Vec<WsCommandSpec> {
        vec![
            WsCommandSpec::new(
                "execute_script",
                Need::Authenticated,
                "Run actions once (a script's sequence) and wait for them to end; the token must hold the scopes they need",
            )
            .params(json!({"type": "object", "required": ["sequence"], "properties": {
                "sequence": {"type": ["array", "object"]}, "variables": {"type": "object"}}}))
            .result(json!({"type": "object", "properties": {
                "context": {"$ref": "#/components/schemas/Context"}, "response": {}}})),
            WsCommandSpec::new(
                "subscribe_trigger",
                Need::Authenticated,
                "An event each time a trigger fires, until unsubscribed; the token must hold the scopes it needs to read",
            )
            .params(json!({"type": "object", "required": ["trigger"], "properties": {
                "trigger": {"type": ["array", "object"]}, "variables": {"type": "object"}}}))
            .result(json!({"type": "object", "properties": {
                "variables": {"type": "object"}, "context": {"$ref": "#/components/schemas/Context"}}}))
            .subscription(),
        ]
    }

    fn command(&self, ty: &str, req: WsRequest) -> Option<WsFuture> {
        if ty != "execute_script" {
            return None;
        }
        let a = self.0.clone();
        Some(Box::pin(async move {
            if req.scopes.is_share() {
                return Err(WsError::unauthorized());
            }
            a.execute(&req).await
        }))
    }

    fn subscribe(&self, ty: &str, req: &WsRequest) -> Option<Result<SubscriptionStarter, WsError>> {
        if ty != "subscribe_trigger" {
            return None;
        }
        if req.scopes.is_share() {
            return Some(Err(WsError::unauthorized()));
        }
        Some(self.0.subscribe_trigger(req))
    }
}
