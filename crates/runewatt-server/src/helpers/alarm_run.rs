//! Running alarm helpers: their services, countdowns, sensors, and their state kept across
//! restarts (in `.storage/alarm_state`, written on every change, so an armed alarm is still
//! armed after a crash or power cut).
//!
//! The disarm path is treated like a login. Whoever calls `alarm_control_panel.alarm_disarm`
//! (an admin, an automation, a token with the service's scope) must give the code when the
//! alarm has one; arming asks for it too unless `code_arm_required` is off. Codes are checked
//! one at a time, and wrong ones count towards a lock (see `alarm_code`) and are recorded as an
//! `alarm_control_panel.wrong_code` event, which never carries the code.

use super::alarm::{self, Mode, Phase, Refusal, Run, Settings};
use super::alarm_code;
use super::{Helpers, Inner, Item, item_id};
use chrono::{DateTime, Utc};
use runewatt_core::storage::Store;
use runewatt_core::{Context, EntityId, ServiceCall, ServiceError};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

/// Where the alarms' states are kept.
const STATE_FILE: &str = "alarm_state";
/// Fired for each wrong (or missing) code, with the call's context so it shows who gave it.
pub(super) const WRONG_CODE: &str = "alarm_control_panel.wrong_code";

#[derive(Clone, Copy, Debug, PartialEq)]
enum Action {
    Arm(Mode),
    Disarm,
    Trigger,
}

fn action(service: &str) -> Option<Action> {
    match service {
        "alarm_disarm" => Some(Action::Disarm),
        "alarm_trigger" => Some(Action::Trigger),
        s => Mode::from_key(s.strip_prefix("alarm_arm_")?).map(Action::Arm),
    }
}

/// The alarms' states as last kept.
pub(super) fn load_runs(dir: Option<&Path>) -> HashMap<String, Run> {
    let Some(store) = Store::new(dir, STATE_FILE, 1, 1) else { return HashMap::new() };
    match store.load_or_default::<HashMap<String, Value>>() {
        Ok(m) => m
            .into_iter()
            .filter_map(|(id, v)| match serde_json::from_value::<Run>(v) {
                Ok(r) => Some((id, r)),
                Err(e) => {
                    tracing::warn!(alarm = %id, "the alarm's last state can't be read, so it starts disarmed: {e}");
                    None
                }
            })
            .collect(),
        Err(e) => {
            tracing::error!("the alarms' last states can't be read, so they start disarmed: {e}");
            HashMap::new()
        }
    }
}

impl Helpers {
    /// An alarm's id and its settings, by its entity.
    fn alarm_of(inner: &Inner, eid: &EntityId) -> Option<(String, Item)> {
        let (domain, id) = inner.entities.get(eid)?;
        if *domain != "alarm" {
            return None;
        }
        Some((id.clone(), inner.item("alarm", id)?.clone()))
    }

    /// Whether a sensor is open now (one that isn't there, or is unavailable, isn't).
    fn sensor_open(&self, entity_id: &str) -> bool {
        self.runewatt.states.get_str(entity_id).is_some_and(|s| alarm::tripped(&s.state))
    }

    fn friendly(&self, entity_id: &str) -> String {
        self.runewatt
            .states
            .get_str(entity_id)
            .and_then(|s| s.attributes.get("friendly_name").and_then(Value::as_str).map(str::to_owned))
            .unwrap_or_else(|| entity_id.to_owned())
    }

    /// `alarm_control_panel.*` services for alarm helpers.
    pub(super) async fn alarm_call(self: Arc<Self>, call: ServiceCall) -> Result<Option<Value>, ServiceError> {
        let act = action(&call.service)
            .ok_or_else(|| ServiceError::Validation(format!("an alarm has no service {}", call.service)))?;
        let force = call.data.get("force").and_then(Value::as_bool).unwrap_or(false);
        let given = alarm_code::given(call.data.get("code"));
        for eid in call.targets() {
            let Some((id, item)) = Self::alarm_of(&self.inner.lock(), eid) else { continue };
            let s = Settings::of(&item);
            let hash = item.get("code_hash").and_then(Value::as_str).map(str::to_owned);
            let needed = match act {
                Action::Disarm => true,
                Action::Arm(_) => s.code_arm_required,
                // Setting it off is a panic button: no code.
                Action::Trigger => false,
            };
            if let Some(hash) = hash.filter(|_| needed) {
                self.check_code(eid, &id, hash, given.clone(), &call).await?;
            }
            self.alarm_act(eid, &id, act, force, &call.context)?;
        }
        Ok(None)
    }

    /// Check a code given for an alarm, counting a wrong one.
    async fn check_code(
        &self,
        eid: &EntityId,
        id: &str,
        hash: String,
        given: Option<String>,
        call: &ServiceCall,
    ) -> Result<(), ServiceError> {
        // One check at a time, so guesses can't be made in parallel past the count.
        let _gate = self.alarm_gate.lock().await;
        let now = Utc::now();
        if let Some(until) = self.inner.lock().alarm_codes.get(id).and_then(|a| a.locked(now)) {
            return Err(ServiceError::Validation(format!(
                "{eid}: too many wrong codes; try again in {}",
                alarm_code::wait_text(until, now)
            )));
        }
        let Some(given) = given else {
            return Err(ServiceError::Validation(format!("{eid}: the alarm's code is needed")));
        };
        let ok = tokio::task::spawn_blocking(move || alarm_code::matches(&hash, &given)).await.unwrap_or(false);
        let (failures, locked) = {
            let mut inner = self.inner.lock();
            if ok {
                if inner.alarm_codes.remove(id).is_some_and(|a| a.locked(now).is_some()) {
                    self.alarm_show(&inner, id, None);
                }
                return Ok(());
            }
            let a = inner.alarm_codes.entry(id.to_owned()).or_default();
            a.failed(now);
            let shown = (a.failures, a.locked(now));
            self.alarm_show(&inner, id, None);
            shown
        };
        tracing::warn!(entity_id = %eid, failures, "a wrong alarm code was given");
        let until = locked.map(|t| runewatt_core::time::isoformat(&t));
        self.runewatt.bus.fire(
            WRONG_CODE,
            json!({"entity_id": eid, "service": call.service, "failures": failures, "locked_until": until}),
            call.context.clone(),
        );
        Err(ServiceError::Validation(match locked {
            Some(t) => {
                format!("{eid}: wrong code; too many wrong codes, so try again in {}", alarm_code::wait_text(t, now))
            }
            None => format!("{eid}: wrong code"),
        }))
    }

    /// Arm, disarm or set off an alarm whose code (if needed) was right.
    fn alarm_act(
        self: &Arc<Self>,
        eid: &EntityId,
        id: &str,
        act: Action,
        force: bool,
        ctx: &Context,
    ) -> Result<(), ServiceError> {
        let now = Utc::now();
        let mut inner = self.inner.lock();
        let Some((_, item)) = Self::alarm_of(&inner, eid) else { return Ok(()) };
        let s = Settings::of(&item);
        let mut run = inner.alarms.get(id).cloned().unwrap_or_default();
        match act {
            Action::Arm(mode) => {
                if let Err(r) = run.arm(&s, mode, force, &|e| self.sensor_open(e), now) {
                    return Err(ServiceError::Validation(match r {
                        Refusal::Open(open) => {
                            let names: Vec<String> = open.iter().map(|e| self.friendly(e)).collect();
                            let verb = if names.len() == 1 { "is" } else { "are" };
                            format!(
                                "{eid}: can't arm while {} {verb} open. Close it first, or arm anyway (force: true) to leave it out until it closes",
                                names.join(", ")
                            )
                        }
                        Refusal::Not(why) => format!("{eid}: {why}"),
                    }));
                }
            }
            Action::Disarm => run.disarm(),
            Action::Trigger => run.trigger(&s, now),
        }
        self.alarm_set(&mut inner, id, run, Some(ctx.clone()));
        Ok(())
    }

    /// An alarm's new state: shown, kept, and its countdown (if any) set going.
    fn alarm_set(self: &Arc<Self>, inner: &mut Inner, id: &str, run: Run, ctx: Option<Context>) {
        if let Some(t) = inner.alarm_tasks.remove(id) {
            t.abort();
        }
        if let Some(ends) = run.ends() {
            let weak = Arc::downgrade(self);
            let key = id.to_owned();
            let wait = (ends - Utc::now()).to_std().unwrap_or_default();
            let task = tokio::spawn(async move {
                tokio::time::sleep(wait).await;
                if let Some(h) = weak.upgrade() {
                    runewatt_core::guard::guard("moving an alarm on", || h.alarm_due(&key, ends));
                }
            });
            inner.alarm_tasks.insert(id.to_owned(), task.abort_handle());
        }
        let changed = inner.alarms.get(id) != Some(&run);
        inner.alarms.insert(id.to_owned(), run);
        if changed {
            self.save_runs(inner);
        }
        self.alarm_show(inner, id, ctx);
    }

    fn alarm_show(&self, inner: &Inner, id: &str, ctx: Option<Context>) {
        let Some(eid) = inner.entity_of("alarm", id) else { return };
        let Some(item) = inner.item("alarm", id).cloned() else { return };
        self.publish_locked(inner, &eid, "alarm", &item, String::new(), ctx);
    }

    fn save_runs(&self, inner: &Inner) {
        let Some(store) = Store::new(self.config_dir.as_deref(), STATE_FILE, 1, 1) else { return };
        let kept: HashMap<&String, &Run> = inner
            .alarms
            .iter()
            .filter(|(id, r)| r.phase != Phase::Disarmed && inner.item("alarm", id).is_some())
            .collect();
        if let Err(e) = store.save(&kept) {
            tracing::error!("the alarms' states couldn't be saved, so a restart may lose them: {e}");
        }
    }

    /// An alarm's countdown ran out (unless it changed since).
    fn alarm_due(self: &Arc<Self>, id: &str, ends: DateTime<Utc>) {
        let mut inner = self.inner.lock();
        let Some(mut run) = inner.alarms.get(id).cloned().filter(|r| r.ends() == Some(ends)) else { return };
        inner.alarm_tasks.remove(id);
        let Some(item) = inner.item("alarm", id).cloned() else { return };
        run.tick(&Settings::of(&item), ends.max(Utc::now()), &|e| self.sensor_open(e));
        self.alarm_set(&mut inner, id, run, None);
    }

    /// Pick each alarm up where it was before the restart (its state was read at setup).
    pub(super) fn resume_alarms(self: &Arc<Self>) {
        let mut inner = self.inner.lock();
        let ids: Vec<String> = inner.alarms.keys().cloned().collect();
        for id in ids {
            let Some(item) = inner.item("alarm", &id).cloned() else {
                inner.alarms.remove(&id);
                continue;
            };
            let mut run = inner.alarms.get(&id).cloned().unwrap_or_default();
            run.resume(&Settings::of(&item), Utc::now(), &|e| self.sensor_open(e));
            if run.phase != Phase::Disarmed {
                tracing::info!(alarm = %id, state = run.state(), "the alarm carries on as it was");
            }
            self.alarm_set(&mut inner, &id, run, None);
        }
    }

    /// A state changed: an alarm watching it may go off, or may start watching it again.
    pub(super) fn alarm_sensor(self: &Arc<Self>, data: &Value) {
        let Some(e) = data["entity_id"].as_str() else { return };
        let open = |k: &str| data[k]["state"].as_str().is_some_and(alarm::tripped);
        let (was, now_open) = (open("old_state"), open("new_state"));
        // Only openings and closings count, not a sensor's attributes changing.
        if was == now_open && !data["old_state"].is_null() {
            return;
        }
        let mut inner = self.inner.lock();
        let watching: Vec<(String, Settings)> = inner
            .items
            .get("alarm")
            .into_iter()
            .flatten()
            .map(|i| (item_id(i).to_owned(), Settings::of(i)))
            .filter(|(_, s)| s.modes.iter().any(|(_, m)| m.sensors.iter().any(|x| x == e)))
            .collect();
        let now = Utc::now();
        for (id, s) in watching {
            let Some(mut run) = inner.alarms.get(&id).cloned() else { continue };
            if run.sensor(&s, e, now_open, now) {
                self.alarm_set(&mut inner, &id, run, None);
            }
        }
    }

    /// An alarm that's armed (or going off) can't be changed or deleted, so a token that can
    /// change helpers but doesn't know the code can't quietly disarm it.
    pub(super) fn alarm_busy(&self, id: &str) -> Option<&'static str> {
        self.inner.lock().alarms.get(id).filter(|r| r.phase != Phase::Disarmed).map(Run::state)
    }

    /// An alarm is gone: its countdown, state and wrong codes with it.
    pub(super) fn alarm_gone(&self, inner: &mut Inner, id: &str) {
        if let Some(t) = inner.alarm_tasks.remove(id) {
            t.abort();
        }
        inner.alarm_codes.remove(id);
        if inner.alarms.remove(id).is_some() {
            self.save_runs(inner);
        }
    }

    /// Wrong codes in a row, for the attributes.
    pub(super) fn alarm_locked(inner: &Inner, id: &str) -> Option<DateTime<Utc>> {
        inner.alarm_codes.get(id).and_then(|a| a.locked(Utc::now()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::entity_services::EntityServiceRouter;
    use runewatt_core::Runewatt;

    #[test]
    fn services_map_to_actions() {
        assert_eq!(action("alarm_arm_away"), Some(Action::Arm(Mode::Away)));
        assert_eq!(action("alarm_arm_custom_bypass"), Some(Action::Arm(Mode::CustomBypass)));
        assert_eq!(action("alarm_disarm"), Some(Action::Disarm));
        assert_eq!(action("alarm_trigger"), Some(Action::Trigger));
        assert_eq!(action("alarm_arm_party"), None);
        assert_eq!(action("turn_on"), None);
    }

    fn call(service: &str, data: Value) -> ServiceCall {
        ServiceCall {
            domain: "alarm_control_panel".into(),
            service: service.into(),
            data: data.as_object().cloned().unwrap_or_default(),
            context: Context::new(),
            return_response: false,
            entity_ids: Some(vec!["alarm_control_panel.house".parse().unwrap()]),
        }
    }

    #[tokio::test]
    async fn the_code_guards_disarming_wrong_codes_lock_and_the_state_survives_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let rw = Runewatt::new_in_memory();
        let router = EntityServiceRouter::new(rw.clone());
        let h = super::super::setup(&rw, &router, Some(dir.path()));
        let mut fields = json!({"name": "House", "code": "2468",
            "modes": {"away": {"arming_time": 0, "delay_time": 0, "trigger_time": 0, "sensors": ["binary_sensor.door"]}}})
        .as_object()
        .unwrap()
        .clone();
        alarm_code::take_code(&mut fields).await.unwrap();
        let made = h.create("alarm", fields, Context::new()).unwrap();
        assert!(made.get("code_hash").is_none(), "the hash never goes back out");
        let listed = h.list("alarm").to_string();
        assert!(!listed.contains("argon2"), "{listed}");
        let state = || rw.states.get_str("alarm_control_panel.house").unwrap();
        assert_eq!(state().state, "disarmed");
        assert_eq!(state().attributes["code_format"], "number");

        // Arming needs the code too (code_arm_required is on by default).
        assert!(h.clone().alarm_call(call("alarm_arm_away", json!({}))).await.is_err());
        h.clone().alarm_call(call("alarm_arm_away", json!({"code": "2468"}))).await.unwrap();
        assert_eq!(state().state, "armed_away");
        assert!(
            h.update("alarm", "house", json!({"name": "Home"}).as_object().unwrap().clone(), Context::new()).is_err()
        );
        assert!(h.delete("alarm", "house", Context::new()).is_err());

        // Wrong codes: the first ones fail, then it locks, and even the right code waits.
        let mut events = rw.bus.subscribe(Some(WRONG_CODE));
        for _ in 0..alarm_code::FREE_TRIES {
            let e = h.clone().alarm_call(call("alarm_disarm", json!({"code": "1111"}))).await.unwrap_err();
            assert!(e.to_string().contains("wrong code"), "{e}");
        }
        let ev = events.recv().await.unwrap();
        assert!(!ev.data.to_string().contains("1111"));
        assert_eq!(ev.data["failures"], 1);
        let e = h.clone().alarm_call(call("alarm_disarm", json!({"code": "2468"}))).await.unwrap_err();
        assert!(e.to_string().contains("try again"), "{e}");
        assert!(state().attributes.contains_key("locked_until"));
        assert_eq!(state().state, "armed_away");

        // After a restart it's still armed (and the lock, kept in memory, is gone).
        drop(h);
        let rw = Runewatt::new_in_memory();
        let router = EntityServiceRouter::new(rw.clone());
        let h = super::super::setup(&rw, &router, Some(dir.path()));
        let state = || rw.states.get_str("alarm_control_panel.house").unwrap();
        assert_eq!(state().state, "armed_away");
        h.alarm_sensor(
            &json!({"entity_id": "binary_sensor.door", "old_state": {"state": "off"}, "new_state": {"state": "on"}}),
        );
        assert_eq!(state().state, "triggered");
        assert_eq!(state().attributes["tripped_by"], "binary_sensor.door");
        h.clone().alarm_call(call("alarm_disarm", json!({"code": 2468}))).await.unwrap();
        assert_eq!(state().state, "disarmed");

        // Removing the code: arming and disarming need none.
        let mut fields = json!({"remove_code": true}).as_object().unwrap().clone();
        alarm_code::take_code(&mut fields).await.unwrap();
        h.update("alarm", "house", fields, Context::new()).unwrap();
        assert_eq!(state().attributes["code_format"], Value::Null);
        rw.states
            .set("binary_sensor.door".parse().unwrap(), "on".to_owned(), Default::default(), Default::default())
            .ok();
        let e = h.clone().alarm_call(call("alarm_arm_away", json!({}))).await.unwrap_err();
        assert!(e.to_string().contains("force: true"), "{e}");
        h.clone().alarm_call(call("alarm_arm_away", json!({"force": true}))).await.unwrap();
        assert_eq!(state().state, "armed_away");
        assert_eq!(state().attributes["bypassed"], json!(["binary_sensor.door"]));
        h.clone().alarm_call(call("alarm_disarm", json!({}))).await.unwrap();
        assert_eq!(state().state, "disarmed");
        h.delete("alarm", "house", Context::new()).unwrap();
    }
}
