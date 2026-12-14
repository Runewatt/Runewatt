//! Engine tests. Tokio's clock is paused (sleeps finish as soon as everything else is idle) and
//! the engine's wall clock is driven by hand with `tick_at`, so these are deterministic.

use crate::engine::{AllowAll, DryTrigger, Engine, EngineError, Hooks, Override};
use crate::model::{Automation, Severity, parse};
use crate::trace::Outcome;
use chrono::{DateTime, TimeZone, Utc};
use parking_lot::Mutex;
use runewatt_core::{Context, EntityId, Runewatt, ServiceDescription, SetStateOptions};
use serde_json::{Map, Value, json};
use std::collections::HashMap;
use std::sync::Arc;

type Calls = Arc<Mutex<Vec<(String, Vec<String>, Context)>>>;

/// A house with a few lights whose turn_on/turn_off write state in the caller's context, like a
/// real integration, and record each call.
fn house() -> (Runewatt, Calls) {
    let h = Runewatt::new_in_memory();
    h.config.write().time_zone = "Europe/Amsterdam".into();
    for e in ["light.porch", "light.hall", "binary_sensor.door", "sensor.lux"] {
        h.states.set(EntityId::new(e).unwrap(), "off", Map::new(), SetStateOptions::default()).unwrap();
    }
    let calls: Calls = Arc::default();
    for (svc, to) in [("turn_on", "on"), ("turn_off", "off")] {
        let (c, states) = (calls.clone(), h.states.clone());
        h.services
            .register_fn("light", svc, ServiceDescription::default(), move |call| {
                let (c, states) = (c.clone(), states.clone());
                async move {
                    for e in call.targets() {
                        states
                            .set(
                                e.clone(),
                                to,
                                Map::new(),
                                SetStateOptions { context: Some(call.context.clone()), ..Default::default() },
                            )
                            .unwrap();
                    }
                    c.lock().push((
                        format!("light.{}", call.service),
                        call.targets().iter().map(ToString::to_string).collect(),
                        call.context.clone(),
                    ));
                    Ok(None)
                }
            })
            .unwrap();
    }
    (h, calls)
}

fn auto(v: Value) -> Automation {
    let (a, p) = parse(&v);
    assert!(p.iter().all(|p| p.severity != Severity::Error), "{p:#?}");
    a.unwrap()
}

fn set(h: &Runewatt, e: &str, s: &str) {
    h.states.set(EntityId::new(e).unwrap(), s, Map::new(), SetStateOptions::default()).unwrap();
}

async fn until(what: &str, f: impl Fn() -> bool) {
    for _ in 0..20_000 {
        if f() {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    panic!("timed out waiting for {what}");
}

fn t0() -> DateTime<Utc> {
    // Thursday 2026-11-26 12:00 UTC = 13:00 in Amsterdam.
    Utc.with_ymd_and_hms(2026, 11, 26, 12, 0, 0).unwrap()
}

fn engine(h: &Runewatt) -> Arc<Engine> {
    let e = Engine::new(h.clone(), Arc::new(AllowAll));
    e.start_manual_clock(t0());
    e
}

fn outcomes(e: &Engine, id: &str) -> Vec<Outcome> {
    e.traces(id)
        .unwrap()
        .iter()
        .map(|t| serde_json::from_value::<String>(t["outcome"].clone()).unwrap())
        .map(|s| match s.as_str() {
            "running" => Outcome::Running,
            "finished" => Outcome::Finished,
            "condition_failed" => Outcome::ConditionFailed,
            "error" => Outcome::Error,
            "aborted" => Outcome::Aborted,
            _ => Outcome::Refused,
        })
        .collect()
}

#[tokio::test(start_paused = true)]
async fn mqtt_native_triggers_match_live_payloads_and_expose_message_variables() {
    let (h, _) = house();
    let e = engine(&h);
    e.set(auto(json!({"id":"mqtt", "alias":"MQTT button", "mode":"queued",
        "triggers":[{"trigger":"mqtt", "topic":"home/+/button", "qos":2, "payload":"press", "value_template":"{{ value_json.action }}"}],
        "actions":[{"event":"pressed", "event_data":{"topic":"{{ trigger.topic }}", "payload":"{{ trigger.payload }}", "action":"{{ trigger.payload_json.action }}", "qos":"{{ trigger.qos }}", "platform":"{{ trigger.platform }}"}}]})), true);
    let mut pressed = h.bus.subscribe(Some("pressed"));
    for (topic, payload, retained) in [
        ("home/kitchen/button", r#"{"action":"press"}"#, true),
        ("home/kitchen/button", r#"{"action":"release"}"#, false),
        ("home/kitchen/button", "invalid JSON", false),
        ("home/kitchen/other", r#"{"action":"press"}"#, false),
        ("home/kitchen/button", r#"{"action":"press"}"#, false),
        ("home/kitchen/button", r#"{"action":"press"}"#, false),
    ] {
        h.bus.fire(
            crate::mqtt::MESSAGE,
            json!({"topic":topic,"payload":payload,"retained":retained,"qos":1}),
            Context::new(),
        );
    }
    until("two repeated button presses", || {
        e.traces("mqtt").unwrap().iter().filter(|t| t["outcome"] == "finished").count() == 2
    })
    .await;
    for _ in 0..2 {
        assert_eq!(
            pressed.try_recv().unwrap().data,
            json!({"topic":"home/kitchen/button", "payload":r#"{"action":"press"}"#, "action":"press", "qos":1, "platform":"mqtt"})
        );
    }
    assert!(pressed.try_recv().is_none());
}

#[tokio::test(start_paused = true)]
async fn mqtt_subscriptions_follow_edits_disabling_deletion_and_plugin_restart() {
    let (h, _) = house();
    let e = engine(&h);
    let mut topics = h.bus.subscribe(Some(crate::mqtt::TOPICS));
    let a = auto(json!({"id":"mqtt", "alias":"MQTT", "triggers":[{"trigger":"mqtt","topic":"home/#"}],
        "actions":[{"wait_for_trigger":[{"trigger":"mqtt","topic":"reply/+"}]},
            {"enabled":false,"sequence":[{"wait_for_trigger":[{"trigger":"mqtt","topic":"disabled"}]}]}]}));
    e.set(a, true);
    assert_eq!(
        topics.try_recv().unwrap().data,
        json!({"source":"automation","topics":["home/#","reply/+"],"subscriptions":{"home/#":0,"reply/+":0}})
    );
    e.set_enabled("mqtt", false);
    assert_eq!(topics.try_recv().unwrap().data["topics"], json!([]));
    e.set_enabled("mqtt", true);
    assert_eq!(topics.try_recv().unwrap().data["topics"], json!(["home/#", "reply/+"]));
    e.set(auto(json!({"id":"mqtt", "alias":"Changed", "triggers":[{"trigger":"mqtt","topic":"new"}], "actions":[{"event":"done"}]})), true);
    assert_eq!(topics.try_recv().unwrap().data["topics"], json!(["new"]));
    h.bus.fire(crate::mqtt::REQUEST, json!({}), Context::new());
    assert_eq!(topics.recv().await.unwrap().data["topics"], json!(["new"]));
    assert!(e.remove("mqtt"));
    assert_eq!(topics.try_recv().unwrap().data["topics"], json!([]));
    let scripts = Engine::new_scripts(h.clone(), Arc::new(AllowAll));
    scripts.set(auto(json!({"id":"script", "alias":"Reply", "actions":[{"wait_for_trigger":[{"trigger":"mqtt","topic":"script/reply"}]}]})), true);
    assert_eq!(
        topics.try_recv().unwrap().data,
        json!({"source":"script","topics":["script/reply"],"subscriptions":{"script/reply":0}})
    );
}

#[tokio::test(start_paused = true)]
async fn mqtt_wait_for_trigger_passes_the_reply_to_following_actions() {
    let (h, _) = house();
    let e = engine(&h);
    e.set(auto(json!({"id":"mqtt_wait", "alias":"Wait for reply", "triggers":[{"trigger":"event","event_type":"begin"}],
        "actions":[{"wait_for_trigger":[{"trigger":"mqtt","topic":"reply/+","payload":"ready"}], "timeout":30},
            {"event":"done", "event_data":{"topic":"{{ wait.trigger.topic }}", "payload":"{{ wait.trigger.payload }}"}}]})), true);
    let mut done = h.bus.subscribe(Some("done"));
    h.bus.fire("begin", json!({}), Context::new());
    until("waiting for a reply", || h.bus.listeners().get("*").copied().unwrap_or(0) >= 2).await;
    h.bus.fire(crate::mqtt::MESSAGE, json!({"topic":"reply/device", "payload":"ready"}), Context::new());
    assert_eq!(done.recv().await.unwrap().data, json!({"topic":"reply/device","payload":"ready"}));
}

#[tokio::test(start_paused = true)]
async fn state_trigger_with_for_waits_and_cancels() {
    let (h, calls) = house();
    let e = engine(&h);
    e.set(
        auto(json!({"id": "door", "alias": "Door left open",
        "triggers": [{"trigger": "state", "entity_id": "binary_sensor.door", "to": "on", "for": {"minutes": 2}}],
        "actions": [{"action": "light.turn_on", "target": {"entity_id": "light.porch"}}]})),
        true,
    );

    set(&h, "binary_sensor.door", "on");
    until("the for timer", || e.status("door").unwrap().waiting == 1).await;
    e.tick_at(t0() + chrono::Duration::seconds(60));
    assert!(calls.lock().is_empty(), "not yet");
    // Closed before two minutes: the timer is canceled.
    set(&h, "binary_sensor.door", "off");
    until("the timer to be canceled", || e.status("door").unwrap().waiting == 0).await;
    e.tick_at(t0() + chrono::Duration::seconds(200));
    assert!(calls.lock().is_empty());

    // Open, and left open.
    set(&h, "binary_sensor.door", "on");
    until("the for timer", || e.status("door").unwrap().waiting == 1).await;
    e.tick_at(t0() + chrono::Duration::seconds(200 + 121));
    until("the light", || h.states.get_str("light.porch").unwrap().state == "on").await;
    let traces = e.traces("door").unwrap();
    assert_eq!(traces.len(), 1);
    assert_eq!(traces[0]["trigger"]["entity_id"], "binary_sensor.door");
    assert_eq!(traces[0]["trigger"]["to"], "on");
    // The automation's entity says when it last ran.
    let st = h.states.get_str("automation.door").unwrap();
    assert_eq!(st.state, "on");
    assert!(st.attributes["last_triggered"].is_string());
}

#[tokio::test(start_paused = true)]
async fn conditions_are_traced_and_gate_the_run() {
    let (h, calls) = house();
    let e = engine(&h);
    e.set(
        auto(json!({"id": "dark", "alias": "Porch when dark",
        "triggers": [{"trigger": "state", "entity_id": "binary_sensor.door", "to": "on"}],
        "conditions": [{"condition": "numeric_state", "entity_id": "sensor.lux", "below": 10}],
        "actions": [{"action": "light.turn_on", "target": {"entity_id": "light.porch"}}]})),
        true,
    );
    set(&h, "sensor.lux", "50");
    set(&h, "binary_sensor.door", "on");
    until("a trace", || !e.traces("dark").unwrap().is_empty()).await;
    assert_eq!(outcomes(&e, "dark"), [Outcome::ConditionFailed]);
    let run = e.traces("dark").unwrap()[0]["run_id"].as_str().unwrap().to_owned();
    let t = e.trace("dark", &run).unwrap();
    assert_eq!(t.conditions[0].path, "/conditions/0");
    assert_eq!(t.conditions[0].result, Some(false));
    assert_eq!(t.conditions[0].detail["values"]["sensor.lux"], 50.0);
    assert!(calls.lock().is_empty());

    set(&h, "sensor.lux", "3");
    set(&h, "binary_sensor.door", "off");
    set(&h, "binary_sensor.door", "on");
    until("the light", || calls.lock().len() == 1).await;
}

fn slow(mode: &str) -> Value {
    json!({"id": "slow", "alias": "Slow", "mode": mode, "max": 2,
        "actions": [{"action": "light.turn_on", "target": {"entity_id": "light.porch"}}, {"delay": 10}, {"event": "slow_done"}]})
}

#[tokio::test(start_paused = true)]
async fn modes_single_restart_queued_parallel() {
    let (h, calls) = house();
    let e = engine(&h);
    let done = || calls.lock().len();

    e.set(auto(slow("single")), true);
    e.trigger("slow", false, None).unwrap();
    until("running", || e.status("slow").unwrap().running == 1).await;
    assert!(matches!(e.trigger("slow", false, None), Err(EngineError::Skipped(_))));
    until("finished", || e.status("slow").unwrap().running == 0).await;
    assert_eq!(outcomes(&e, "slow"), [Outcome::Finished]);

    e.set(auto(slow("restart")), true);
    e.trigger("slow", false, None).unwrap();
    until("running", || e.status("slow").unwrap().running == 1).await;
    e.trigger("slow", false, None).unwrap();
    until("finished", || e.status("slow").unwrap().running == 0).await;
    assert_eq!(&outcomes(&e, "slow")[..2], [Outcome::Finished, Outcome::Aborted]);

    e.set(auto(slow("queued")), true);
    let before = done();
    for _ in 0..3 {
        e.trigger("slow", false, None).unwrap();
    }
    assert_eq!(e.status("slow").unwrap().queued, 2);
    assert!(matches!(e.trigger("slow", false, None), Err(EngineError::Skipped(_))), "max 2 queued");
    until("all three", || done() == before + 3 && e.status("slow").unwrap().running == 0).await;
    assert_eq!(&outcomes(&e, "slow")[..3], [Outcome::Finished; 3]);

    e.set(auto(slow("parallel")), true);
    e.trigger("slow", false, None).unwrap();
    e.trigger("slow", false, None).unwrap();
    assert_eq!(e.status("slow").unwrap().running, 2);
    assert!(matches!(e.trigger("slow", false, None), Err(EngineError::Skipped(_))), "max 2 at once");

    // Turning it off stops what is running.
    e.set_enabled("slow", false);
    assert_eq!(e.status("slow").unwrap().running, 0);
    assert_eq!(&outcomes(&e, "slow")[..2], [Outcome::Aborted; 2]);
    assert_eq!(h.states.get_str("automation.slow").unwrap().state, "off");
}

#[tokio::test(start_paused = true)]
async fn time_pattern_and_sun_triggers_follow_local_time() {
    let (h, _) = house();
    let e = engine(&h);
    e.set(auto(json!({"id": "seven", "alias": "Seven", "triggers": [{"trigger": "time", "at": "07:00"}], "actions": [{"event": "seven"}]})), true);
    e.set(auto(json!({"id": "quarter", "alias": "Quarter", "triggers": [{"trigger": "time_pattern", "minutes": "/15"}], "actions": [{"event": "q"}]})), true);
    e.set(auto(json!({"id": "dusk", "alias": "Dusk", "triggers": [{"trigger": "sun", "event": "sunset", "offset": "-00:30:00"}], "actions": [{"event": "d"}]})), true);
    // Amsterdam: 07:00 CET is 06:00 UTC the next morning.
    let next_morning = Utc.with_ymd_and_hms(2026, 11, 27, 5, 59, 59).unwrap();
    e.tick_at(t0() + chrono::Duration::seconds(1));
    assert!(e.traces("seven").unwrap().is_empty());
    assert!(e.traces("quarter").unwrap().is_empty());
    e.tick_at(Utc.with_ymd_and_hms(2026, 11, 26, 12, 15, 0).unwrap());
    assert_eq!(e.traces("quarter").unwrap().len(), 1, "13:15 local");
    e.tick_at(Utc.with_ymd_and_hms(2026, 11, 26, 12, 16, 0).unwrap());
    assert_eq!(e.traces("quarter").unwrap().len(), 1);
    // Sunset in Amsterdam on 26 November is about 16:35 local (15:35 UTC); 30 minutes before.
    e.tick_at(Utc.with_ymd_and_hms(2026, 11, 26, 14, 50, 0).unwrap());
    assert!(e.traces("dusk").unwrap().is_empty());
    e.tick_at(Utc.with_ymd_and_hms(2026, 11, 26, 15, 15, 0).unwrap());
    assert_eq!(e.traces("dusk").unwrap().len(), 1);
    assert!(e.traces("dusk").unwrap()[0]["trigger"]["description"].as_str().unwrap().starts_with("sunset -1800s"));

    e.tick_at(next_morning);
    assert!(e.traces("seven").unwrap().is_empty());
    e.tick_at(next_morning + chrono::Duration::seconds(2));
    assert_eq!(e.traces("seven").unwrap().len(), 1);
    e.tick_at(next_morning + chrono::Duration::seconds(3));
    assert_eq!(e.traces("seven").unwrap().len(), 1, "once");
}

/// Home Assistant's `timer.cancelled`, spelled the US way, still triggers.
#[tokio::test(start_paused = true)]
async fn us_spelling_of_a_home_assistant_event_triggers() {
    let (h, _) = house();
    let e = engine(&h);
    e.set(
        auto(json!({"id": "tea", "alias": "Tea",
        "triggers": [{"trigger": "event", "event_type": "timer.canceled"}],
        "actions": [{"event": "tea_canceled"}]})),
        true,
    );
    let mut done = h.bus.subscribe(Some("tea_canceled"));
    h.bus.fire("timer.cancelled", json!({"entity_id": "timer.tea"}), Context::new());
    tokio::time::timeout(std::time::Duration::from_secs(5), done.recv()).await.expect("triggered");
}

#[tokio::test(start_paused = true)]
async fn event_triggers_choose_if_repeat_and_stop() {
    let (h, calls) = house();
    let e = engine(&h);
    e.set(auto(json!({"id": "bell", "alias": "Bell",
        "triggers": [{"trigger": "event", "event_type": "doorbell", "event_data": {"button": "front"}, "id": "front"}],
        "actions": [
            {"choose": [
                {"conditions": [{"condition": "trigger", "id": "back"}], "sequence": [{"event": "never"}]},
                {"conditions": [{"condition": "trigger", "id": "front"}], "sequence": [{"action": "light.turn_on", "target": {"entity_id": "light.porch"}}]}
            ]},
            {"if": [{"condition": "state", "entity_id": "light.porch", "state": "on"}], "then": [{"action": "light.turn_on", "target": {"entity_id": "light.hall"}}], "else": [{"event": "never"}]},
            {"repeat": {"count": 3, "sequence": [{"action": "light.turn_off", "target": {"entity_id": "light.hall"}}]}},
            {"stop": "all done"},
            {"event": "never"}
        ]})), true);
    let mut never = h.bus.subscribe(Some("never"));
    h.bus.fire("doorbell", json!({"button": "back"}), Context::new());
    h.bus.fire("doorbell", json!({"button": "front", "extra": 1}), Context::new());
    until("the run", || e.traces("bell").unwrap().first().is_some_and(|t| t["outcome"] == "finished")).await;
    assert_eq!(e.traces("bell").unwrap().len(), 1, "the back button doesn't match event_data");
    let names: Vec<String> = calls.lock().iter().map(|c| format!("{} {}", c.0, c.1.join(","))).collect();
    assert_eq!(
        names,
        [
            "light.turn_on light.porch",
            "light.turn_on light.hall",
            "light.turn_off light.hall",
            "light.turn_off light.hall",
            "light.turn_off light.hall"
        ]
    );
    assert!(never.try_recv().is_none());
    let run = e.traces("bell").unwrap()[0]["run_id"].as_str().unwrap().to_owned();
    let t = e.trace("bell", &run).unwrap();
    assert_eq!(t.message.as_deref(), Some("all done"));
    let paths: Vec<&str> = t.steps.iter().map(|s| s.path.as_str()).collect();
    assert!(paths.contains(&"/actions/0/choose/0/conditions/0"));
    assert!(paths.contains(&"/actions/0/choose/1/sequence/0"));
    assert!(paths.contains(&"/actions/1/then/0"));
    assert!(paths.contains(&"/actions/2/repeat/sequence/0"));
    assert!(!paths.contains(&"/actions/4"));
    // Every change the run made carries its context.
    assert!(calls.lock().iter().all(|c| c.2.id == t.context_id));
}

/// Home Assistant's `tag` trigger: any of its tags, from any of its devices (or any device).
#[tokio::test(start_paused = true)]
async fn tag_triggers_fire_on_their_tags_from_their_devices() {
    let (h, _) = house();
    let e = engine(&h);
    e.set(auto(json!({"id": "tags", "alias": "Tags",
        "triggers": [{"trigger": "tag", "tag_id": ["kitchen", "hall"], "device_id": "phone_1"}],
        "actions": [{"event": "scanned", "event_data": {"tag": "{{ trigger.tag_id }}", "by": "{{ trigger.device_id }}", "how": "{{ trigger.platform }}"}}]})), true);
    let mut scanned = h.bus.subscribe(Some("scanned"));
    h.bus.fire("tag_scanned", json!({"tag_id": "garage", "device_id": "phone_1"}), Context::new());
    h.bus.fire("tag_scanned", json!({"tag_id": "kitchen", "device_id": "phone_2"}), Context::new());
    h.bus.fire("tag_scanned", json!({"tag_id": "kitchen"}), Context::new());
    h.bus.fire("doorbell", json!({"tag_id": "hall", "device_id": "phone_1"}), Context::new());
    h.bus.fire("tag_scanned", json!({"tag_id": "hall", "device_id": "phone_1"}), Context::new());
    until("the run", || e.traces("tags").unwrap().first().is_some_and(|t| t["outcome"] == "finished")).await;
    assert_eq!(e.traces("tags").unwrap().len(), 1, "only the hall tag from phone_1 matches");
    let ev = scanned.try_recv().unwrap();
    assert_eq!(ev.data, json!({"tag": "hall", "by": "phone_1", "how": "tag"}));

    // Without device_id, any device.
    e.set(
        auto(json!({"id": "any", "alias": "Any",
        "triggers": [{"trigger": "tag", "tag_id": "kitchen"}], "actions": [{"event": "scanned"}]})),
        true,
    );
    h.bus.fire("tag_scanned", json!({"tag_id": "kitchen"}), Context::new());
    until("the second run", || e.traces("any").unwrap().first().is_some_and(|t| t["outcome"] == "finished")).await;

    let (_, problems) =
        parse(&json!({"id": "x", "alias": "x", "triggers": [{"trigger": "tag"}], "actions": [{"event": "x"}]}));
    assert!(problems.iter().any(|p| p.severity == Severity::Error && p.message.contains("tag_id")), "{problems:#?}");
}

/// Home Assistant's `persistent_notification` trigger: its notification (or any), for its kinds
/// of change (or any), with `trigger.notification` and `trigger.update_type`.
#[tokio::test(start_paused = true)]
async fn persistent_notification_triggers_fire_on_their_changes() {
    let (h, _) = house();
    let e = engine(&h);
    e.set(auto(json!({"id": "notes", "alias": "Notes",
        "triggers": [{"trigger": "persistent_notification", "notification_id": "freezer", "update_type": ["removed"]}],
        "actions": [{"event": "seen", "event_data": {"what": "{{ trigger.notification.message }}", "how": "{{ trigger.update_type }}", "platform": "{{ trigger.platform }}"}}]})), true);
    let mut seen = h.bus.subscribe(Some("seen"));
    let note = |id: &str, msg: &str| json!({"notification_id": id, "title": null, "message": msg, "created_at": "2026-12-09T00:00:00Z"});
    let fire = |update: &str, n: Value| {
        h.bus.fire(
            crate::triggers::PERSISTENT_NOTIFICATION,
            json!({"update_type": update, "notification": n}),
            Context::new(),
        )
    };
    fire("added", note("freezer", "Freezer open"));
    fire("removed", note("oven", "Oven on"));
    fire("removed", note("freezer", "Freezer open"));
    until("the run", || e.traces("notes").unwrap().first().is_some_and(|t| t["outcome"] == "finished")).await;
    assert_eq!(e.traces("notes").unwrap().len(), 1, "only the freezer's dismissal matches");
    assert_eq!(
        seen.try_recv().unwrap().data,
        json!({"what": "Freezer open", "how": "removed", "platform": "persistent_notification"})
    );

    // Without either, any change to any notification.
    e.set(
        auto(json!({"id": "any", "alias": "Any",
        "triggers": [{"trigger": "persistent_notification"}], "actions": [{"event": "seen"}]})),
        true,
    );
    fire("updated", note("oven", "Oven still on"));
    until("the second run", || e.traces("any").unwrap().first().is_some_and(|t| t["outcome"] == "finished")).await;

    let (_, problems) = parse(&json!({"id": "x", "alias": "x",
        "triggers": [{"trigger": "persistent_notification", "update_type": "dismissed"}], "actions": [{"event": "x"}]}));
    assert!(problems.iter().any(|p| p.severity == Severity::Error && p.message.contains("dismissed")), "{problems:#?}");
}

/// Home Assistant's `conversation` trigger: a sentence that matches a command starts the
/// automation, with its wildcard slots, and `set_conversation_response` is the answer.
#[tokio::test(start_paused = true)]
async fn conversation_triggers_answer_their_sentences() {
    let (h, _) = house();
    let e = engine(&h);
    e.set(auto(json!({"id": "party", "alias": "Party",
        "triggers": [{"trigger": "conversation", "command": ["[it's] party time [in [the] {room}]", "let's party"]}],
        "actions": [
            {"event": "party", "event_data": {"room": "{{ trigger.slots.room | default('house') }}", "said": "{{ trigger.sentence }}", "how": "{{ trigger.platform }}", "where": "{{ trigger.satellite_id or 'nowhere' }}", "device": "{{ trigger.device_id or '' }}"}},
            {"set_conversation_response": "Party in the {{ trigger.slots.room | default('house') }}!"}
        ]})), true);
    let mut party = h.bus.subscribe(Some("party"));
    assert!(e.conversation("turn on the lights", None, None, None).is_empty());
    let runs = e.conversation("It's party time in the living room!", None, None, None);
    assert_eq!(runs.len(), 1);
    let t = e.wait(&runs[0].0, &runs[0].1).await.unwrap();
    assert_eq!(t.conversation_response.as_deref(), Some("Party in the living room!"));
    let ev = party.try_recv().unwrap();
    assert_eq!(
        ev.data,
        json!({"room": "living room", "said": "It's party time in the living room!", "how": "conversation", "where": "nowhere", "device": ""})
    );
    // Said on a satellite, the run knows which.
    let runs = e.conversation("let's party", None, Some("d1"), Some("assist_satellite.kitchen"));
    let t = e.wait(&runs[0].0, &runs[0].1).await.unwrap();
    assert_eq!(t.conversation_response.as_deref(), Some("Party in the house!"));
    let ev = party.try_recv().unwrap();
    assert_eq!((&ev.data["where"], &ev.data["device"]), (&json!("assist_satellite.kitchen"), &json!("d1")));

    // Turned off, it doesn't hear.
    e.set_enabled("party", false);
    assert!(e.conversation("party time", None, None, None).is_empty());

    for (bad, why) in [
        (json!({"trigger": "conversation"}), "command"),
        (json!({"trigger": "conversation", "command": "party [time"}), "without"),
    ] {
        let (_, problems) = parse(&json!({"id": "x", "alias": "x", "triggers": [bad], "actions": [{"event": "x"}]}));
        assert!(problems.iter().any(|p| p.severity == Severity::Error && p.message.contains(why)), "{problems:#?}");
    }
}

#[tokio::test(start_paused = true)]
async fn loops_are_refused() {
    let (h, _) = house();
    let e = engine(&h);
    e.set(
        auto(json!({"id": "echo", "alias": "Echo", "mode": "parallel", "max": 100,
        "triggers": [{"trigger": "event", "event_type": "ping"}], "actions": [{"event": "ping"}]})),
        true,
    );
    h.bus.fire("ping", json!({}), Context::new());
    until("the refusal", || outcomes(&e, "echo").contains(&Outcome::Refused)).await;
    tokio::time::sleep(std::time::Duration::from_secs(1)).await;
    let o = outcomes(&e, "echo");
    assert_eq!(o.iter().filter(|x| **x == Outcome::Finished).count(), crate::engine::MAX_CHAIN as usize + 1);
    assert_eq!(o.iter().filter(|x| **x == Outcome::Refused).count(), 1, "and it stops there");
}

struct NoLocks;
impl Hooks for NoLocks {
    fn check_call(&self, _: &str, domain: &str, _: &str, _: &Map<String, Value>) -> Result<(), String> {
        if domain == "light" { Err("this automation may not control lights".into()) } else { Ok(()) }
    }
}

#[tokio::test(start_paused = true)]
async fn hooks_can_refuse_a_call() {
    let (h, calls) = house();
    let e = Engine::new(h.clone(), Arc::new(NoLocks));
    e.start_manual_clock(t0());
    e.set(auto(json!({"id": "x", "alias": "x", "actions": [{"action": "light.turn_on", "target": {"entity_id": "light.porch"}, "continue_on_error": true}, {"event": "after"}]})), true);
    let run = e.trigger("x", false, None).unwrap();
    until("the run", || e.status("x").unwrap().running == 0).await;
    let t = e.trace("x", &run).unwrap();
    assert_eq!(t.outcome, Outcome::Error, "a refused call isn't something continue_on_error skips");
    assert!(t.steps[0].error.as_deref().unwrap().contains("may not control lights"));
    assert!(calls.lock().is_empty());
}

#[tokio::test(start_paused = true)]
async fn wait_for_trigger_and_timeouts() {
    let (h, calls) = house();
    let e = engine(&h);
    e.set(auto(json!({"id": "w", "alias": "w", "actions": [
        {"wait_for_trigger": [{"trigger": "state", "entity_id": "binary_sensor.door", "to": "on"}], "timeout": 30, "continue_on_timeout": false},
        {"action": "light.turn_on", "target": {"entity_id": "light.porch"}}
    ]})), true);
    let run = e.trigger("w", false, None).unwrap();
    tokio::time::sleep(std::time::Duration::from_secs(5)).await;
    set(&h, "binary_sensor.door", "on");
    until("the light", || calls.lock().len() == 1).await;
    assert_eq!(e.trace("w", &run).unwrap().steps[0].detail["fired"]["entity_id"], "binary_sensor.door");

    let run = e.trigger("w", false, None).unwrap();
    until("the timeout", || e.status("w").unwrap().running == 0).await;
    let t = e.trace("w", &run).unwrap();
    assert_eq!(t.outcome, Outcome::Finished);
    assert_eq!(t.message.as_deref(), Some("wait_for_trigger timed out"));
    assert_eq!(calls.lock().len(), 1);
}

#[tokio::test(start_paused = true)]
async fn dry_runs_change_nothing() {
    let (h, calls) = house();
    let e = engine(&h);
    let a = auto(json!({"id": "dry", "alias": "Dry",
        "triggers": [{"trigger": "state", "entity_id": "binary_sensor.door", "to": "on"}],
        "conditions": [
            {"condition": "state", "entity_id": "binary_sensor.door", "state": "on"},
            {"condition": "state", "entity_id": "light.hall", "state": "on", "for": "00:05:00"}
        ],
        "actions": [{"action": "light.turn_on", "target": {"entity_id": "light.porch"}}, {"delay": 3600}, {"event": "x"}, {"action": "vacuum.start"}]}));
    // The hall light isn't on: the condition fails.
    let t = e
        .dry_run(&a, DryTrigger { to: Some("on".into()), ..Default::default() }, &HashMap::new(), crate::allow_all())
        .await;
    assert_eq!(t.outcome, Outcome::ConditionFailed);
    assert_eq!(t.conditions.len(), 2, "the triggering entity is taken to be in its new state");
    // Pretend it has been on for ten minutes.
    let ov = HashMap::from([(
        "light.hall".to_owned(),
        Override { state: "on".into(), attributes: None, changed_seconds_ago: Some(600.0) },
    )]);
    let t = e.dry_run(&a, DryTrigger { to: Some("on".into()), ..Default::default() }, &ov, crate::allow_all()).await;
    assert!(t.dry_run);
    assert_eq!(t.outcome, Outcome::Error, "{t:#?}");
    assert_eq!(t.steps[0].detail["resolved"], json!(["light.porch"]));
    assert_eq!(t.steps[0].detail["dry_run"], "not called");
    assert_eq!(t.steps[1].kind, "delay");
    assert!(t.steps[3].error.as_deref().unwrap().contains("vacuum.start doesn't exist"));
    assert!(calls.lock().is_empty());
    assert_eq!(h.states.get_str("light.porch").unwrap().state, "off");
    assert!(e.traces("dry").is_none(), "dry runs aren't stored");
}

#[tokio::test(start_paused = true)]
async fn replacing_and_removing() {
    let (h, _) = house();
    let e = engine(&h);
    e.set(auto(slow("single")), true);
    e.trigger("slow", false, None).unwrap();
    e.set(auto(slow("single")), true);
    assert_eq!(outcomes(&e, "slow"), [Outcome::Aborted], "changing it stops the run; traces survive");
    assert!(e.remove("slow"));
    assert!(h.states.get_str("automation.slow").is_none());
    assert_eq!(e.trigger("slow", false, None), Err(EngineError::NotFound));
}

// ---------------------------------------------------------------- templates, modes, webhooks

fn last_trace(e: &Engine, id: &str) -> crate::trace::Trace {
    let run = e.traces(id).unwrap()[0]["run_id"].as_str().unwrap().to_owned();
    e.trace(id, &run).unwrap()
}

#[tokio::test(start_paused = true)]
async fn templates_in_variables_conditions_and_actions() {
    let (h, calls) = house();
    let e = engine(&h);
    e.set(auto(json!({"id": "t", "alias": "t",
        "variables": {"room": "{{ 'porch' if trigger.to_state.state == 'on' else 'hall' }}", "level": 40},
        "triggers": [{"trigger": "state", "entity_id": "binary_sensor.door"}],
        "conditions": "{{ is_state('sensor.lux', 'off') and level > 30 }}",
        "actions": [
            {"action": "light.turn_on", "target": {"entity_id": "light.{{ room }}"}, "data": {}},
            {"variables": {"others": "{{ states.light | rejectattr('entity_id', 'eq', 'light.' ~ room) | map(attribute='entity_id') | list }}"}},
            {"repeat": {"for_each": "{{ others }}", "sequence": [{"action": "light.turn_on", "target": {"entity_id": "{{ repeat.item }}"}}]}},
            {"delay": "{{ level / 20 }}"},
            {"event": "lit", "event_data": {"who": "{{ trigger.entity_id }}", "n": "{{ others | length }}"}}
        ]})), true);
    set(&h, "binary_sensor.door", "on");
    until("the run", || e.traces("t").is_some_and(|t| !t.is_empty()) && e.status("t").unwrap().running == 0).await;
    let t = last_trace(&e, "t");
    assert_eq!(t.outcome, Outcome::Finished, "{t:#?}");
    let lit: Vec<Vec<String>> = calls.lock().iter().map(|c| c.1.clone()).collect();
    assert_eq!(lit, [vec!["light.porch".to_owned()], vec!["light.hall".to_owned()]]);
    assert_eq!(t.steps[0].detail["target"]["entity_id"], "light.porch", "the trace shows rendered values");
    let delay = t.steps.iter().find(|s| s.kind == "delay").unwrap();
    assert_eq!(delay.detail["seconds"], 2.0);
    let ev = t.steps.iter().find(|s| s.kind == "event").unwrap();
    assert_eq!(
        ev.detail["event_data"],
        json!({"who": "binary_sensor.door", "n": 1}),
        "single expressions keep their type"
    );

    // The condition is false now: lux isn't off.
    set(&h, "sensor.lux", "12");
    set(&h, "binary_sensor.door", "off");
    until("the second trace", || e.traces("t").unwrap().len() == 2).await;
    assert_eq!(last_trace(&e, "t").outcome, Outcome::ConditionFailed);
}

#[tokio::test(start_paused = true)]
async fn template_triggers_fire_when_they_turn_true() {
    let (h, _) = house();
    set(&h, "light.porch", "on");
    set(&h, "light.hall", "on");
    let e = engine(&h);
    e.set(auto(json!({"id": "both", "alias": "both",
        "triggers": [{"trigger": "template", "value_template": "{{ is_state('light.porch', 'on') and is_state('light.hall', 'on') }}"}],
        "actions": [{"event": "both_on", "event_data": {"by": "{{ trigger.entity_id }}"}}]})), true);
    let runs = |e: &Engine| e.traces("both").map_or(0, |t| t.len());
    // Already true when turned on: nothing until it turns false and true again.
    set(&h, "sensor.lux", "5");
    tokio::time::sleep(std::time::Duration::from_secs(1)).await;
    assert_eq!(runs(&e), 0);
    set(&h, "light.hall", "off");
    set(&h, "light.hall", "on");
    until("a run", || runs(&e) == 1).await;
    assert_eq!(last_trace(&e, "both").trigger["kind"], "template");
    until("its step", || !last_trace(&e, "both").steps.is_empty()).await;
    assert_eq!(last_trace(&e, "both").steps[0].detail["event_data"]["by"], "light.hall");
    set(&h, "light.porch", "on");
    tokio::time::sleep(std::time::Duration::from_secs(1)).await;
    assert_eq!(runs(&e), 1, "staying true doesn't fire again");

    // Templates that use the time render once a minute.
    e.set(
        auto(json!({"id": "clock", "alias": "clock",
        "triggers": [{"trigger": "template", "value_template": "{{ now().hour == 14 }}", "for": 120}],
        "actions": [{"event": "two"}]})),
        true,
    );
    e.tick_at(t0() + chrono::Duration::minutes(30));
    tokio::time::sleep(std::time::Duration::from_secs(1)).await;
    assert!(e.traces("clock").unwrap().is_empty());
    e.tick_at(t0() + chrono::Duration::minutes(60));
    assert_eq!(e.status("clock").unwrap().waiting, 1, "true, waiting out its for");
    e.tick_at(t0() + chrono::Duration::minutes(62));
    until("the clock run", || e.traces("clock").unwrap().len() == 1).await;
}

#[tokio::test(start_paused = true)]
async fn wait_template_waits_for_what_it_reads() {
    let (h, calls) = house();
    let e = engine(&h);
    e.set(auto(json!({"id": "w", "alias": "w", "actions": [
        {"wait_template": "{{ is_state('binary_sensor.door', 'on') }}", "timeout": 30, "continue_on_timeout": false},
        {"action": "light.turn_on", "target": {"entity_id": "light.porch"}},
        {"event": "done", "event_data": {"completed": "{{ wait.completed }}"}}
    ]})), true);
    let run = e.trigger("w", false, None).unwrap();
    tokio::time::sleep(std::time::Duration::from_secs(5)).await;
    assert!(calls.lock().is_empty());
    set(&h, "binary_sensor.door", "on");
    until("the light", || calls.lock().len() == 1).await;
    until("the end", || e.status("w").unwrap().running == 0).await;
    assert_eq!(e.trace("w", &run).unwrap().steps[2].detail["event_data"]["completed"], true);

    set(&h, "binary_sensor.door", "off");
    let run = e.trigger("w", false, None).unwrap();
    until("the timeout", || e.status("w").unwrap().running == 0).await;
    let t = e.trace("w", &run).unwrap();
    assert_eq!(t.message.as_deref(), Some("wait_template timed out"));
    assert_eq!(calls.lock().len(), 1);
}

struct OnlyRemoteReads;
impl Hooks for OnlyRemoteReads {
    fn can_read(&self, _: &str, entity_id: &str) -> bool {
        entity_id == "event.remote"
    }
}

#[tokio::test(start_paused = true)]
async fn device_events_match_actions_and_enforce_entity_permissions_in_triggers_and_waits() {
    let (h, _) = house();
    let e = Engine::new(h.clone(), Arc::new(OnlyRemoteReads));
    e.start_manual_clock(t0());
    let trigger = json!({"trigger":"device","device_id":"remote","domain":"mqtt","type":"action","subtype":"left"});
    e.set(auto(json!({"id":"button","alias":"Button","mode":"queued","triggers":[trigger],
        "actions":[{"event":"pressed","event_data":{"device":"{{ trigger.device_id }}","subtype":"{{ trigger.subtype }}","platform":"{{ trigger.platform }}","payload":"{{ trigger.payload }}"}}]})),true);
    // Generic event subscriptions must not bypass the device's entity read permission.
    e.set(auto(json!({"id":"generic","alias":"Generic","triggers":[{"trigger":"event","event_type":runewatt_core::device_triggers::EVENT}],
        "actions":[{"event":"generic_pressed"}]})),true);
    let mut pressed = h.bus.subscribe(Some("pressed"));
    let mut generic = h.bus.subscribe(Some("generic_pressed"));
    let payload = json!({"entity_id":"event.remote","device_id":"remote","domain":"mqtt","type":"action","subtype":"left","payload":"click"});
    let mut denied = payload.clone();
    denied["entity_id"] = json!("event.private");
    h.bus.fire(runewatt_core::device_triggers::EVENT, denied.clone(), Context::new());
    tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    assert!(pressed.try_recv().is_none());
    assert!(generic.try_recv().is_none());
    for (key, value) in [("device_id", "other"), ("subtype", "right"), ("type", "release"), ("domain", "other")] {
        let mut wrong = payload.clone();
        wrong[key] = json!(value);
        h.bus.fire(runewatt_core::device_triggers::EVENT, wrong, Context::new());
    }
    h.bus.fire("mqtt_client_trigger", payload.clone(), Context::new());
    for _ in 0..2 {
        h.bus.fire(runewatt_core::device_triggers::EVENT, payload.clone(), Context::new());
    }
    until("two device presses", || e.traces("button").unwrap().len() == 2 && e.status("button").unwrap().running == 0)
        .await;
    for _ in 0..2 {
        assert_eq!(
            pressed.try_recv().unwrap().data,
            json!({"device":"remote","subtype":"left","platform":"device","payload":"click"})
        );
    }
    assert!(pressed.try_recv().is_none());
    for (id, wait) in [
        ("device_wait", trigger),
        ("generic_wait", json!({"trigger":"event","event_type":runewatt_core::device_triggers::EVENT})),
    ] {
        e.set(
            auto(json!({"id":id,"alias":"Wait","actions":[{"wait_for_trigger":[wait]},
            {"event":"waited"}]})),
            true,
        );
        let mut waited = h.bus.subscribe(Some("waited"));
        e.trigger(id, false, None).unwrap();
        until("device wait subscribed", || h.bus.listeners().get("*").copied().unwrap_or(0) >= 2).await;
        h.bus.fire(runewatt_core::device_triggers::EVENT, denied.clone(), Context::new());
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        assert!(waited.try_recv().is_none());
        h.bus.fire(runewatt_core::device_triggers::EVENT, payload.clone(), Context::new());
        assert!(waited.recv().await.is_some());
        until("wait completed", || e.status(id).unwrap().running == 0).await;
    }
}

#[test]
fn device_events_require_complete_definitions_and_cannot_be_forged_by_actions() {
    let valid = json!({"trigger":"device","device_id":"remote","domain":"mqtt","type":"action","subtype":"left"});
    for key in ["device_id", "domain", "type", "subtype"] {
        let mut bad = valid.clone();
        bad[key] = json!("");
        let (_, problems) = parse(&json!({"alias":"Bad","triggers":[bad],"actions":[]}));
        assert!(problems.iter().any(|p| p.severity == Severity::Error), "{key}: {problems:?}");
    }
    let mut hold = valid;
    hold["for"] = json!(1);
    let (_, problems) = parse(&json!({"alias":"Bad","triggers":[hold],"actions":[]}));
    assert!(problems.iter().any(|p| p.severity == Severity::Error));
    let (_, problems) = parse(&json!({"alias":"Bad","actions":[{"event":runewatt_core::device_triggers::EVENT}]}));
    assert!(problems.iter().any(|p| p.severity == Severity::Error));
}

struct NoLockReads;
impl Hooks for NoLockReads {
    fn can_read(&self, _: &str, entity_id: &str) -> bool {
        !entity_id.starts_with("lock.")
    }
}

#[tokio::test(start_paused = true)]
async fn templates_read_only_what_the_automation_may() {
    let (h, _) = house();
    set(&h, "lock.front", "unlocked");
    let e = Engine::new(h.clone(), Arc::new(NoLockReads));
    e.start_manual_clock(t0());
    e.set(
        auto(json!({"id": "peek", "alias": "peek",
        "conditions": [{"condition": "template", "value_template": "{{ states('lock.front') == 'unlocked' }}"}],
        "actions": [{"event": "x"}]})),
        true,
    );
    let run = e.trigger("peek", false, None).unwrap();
    let t = e.trace("peek", &run).unwrap();
    assert_eq!(t.outcome, Outcome::ConditionFailed);
    assert!(t.conditions[0].detail["error"].as_str().unwrap().contains("permissions"), "{t:#?}");
    // Dry runs read with the caller's permissions.
    let a = auto(
        json!({"id": "d", "alias": "d", "actions": [{"event": "x", "event_data": {"n": "{{ states.lock | list | length }}"}}]}),
    );
    let t = e.dry_run(&a, DryTrigger::default(), &HashMap::new(), Arc::new(|e: &str| !e.starts_with("lock."))).await;
    assert_eq!(t.steps[0].detail["event_data"]["n"], 0, "iterating skips what it can't read");
}

#[tokio::test(start_paused = true)]
async fn mode_sugar_and_webhooks() {
    let (h, _) = house();
    set(&h, "select.home_mode", "home");
    let e = engine(&h);
    e.set(
        auto(json!({"id": "away", "alias": "away",
        "triggers": [{"trigger": "mode", "to": "away"}],
        "conditions": [{"condition": "mode", "mode": ["away", "vacation"]}],
        "actions": [{"event": "left"}]})),
        true,
    );
    set(&h, "select.home_mode", "away");
    until("the mode run", || e.traces("away").is_some_and(|t| t.len() == 1)).await;
    until("the end", || e.status("away").unwrap().running == 0).await;
    let t = last_trace(&e, "away");
    assert_eq!(t.trigger["kind"], "mode");
    assert_eq!(t.outcome, Outcome::Finished);
    let a = auto(json!({"id": "s", "alias": "s", "actions": [{"set_mode": "night"}]}));
    match &a.actions[0].kind {
        crate::model::ActionKind::Service(s) => {
            assert_eq!((s.domain.as_str(), s.service.as_str()), ("select", "select_option"));
            assert_eq!(s.entity_ids(), ["select.home_mode"]);
            assert_eq!(s.data["option"], "night");
        }
        other => panic!("{other:?}"),
    }

    e.set(auto(json!({"id": "hook", "alias": "hook",
        "triggers": [{"trigger": "webhook", "webhook_id": "k3y-0123456789abcdef"}],
        "actions": [{"event": "hooked", "event_data": {"v": "{{ trigger.json.value }}", "q": "{{ trigger.query.x }}"}}]})), true);
    let call = |method: &str, local: bool| crate::engine::WebhookCall {
        method: method.into(),
        json: json!({"value": 7}),
        data: Value::Null,
        query: json!({"x": "y"}).as_object().cloned().unwrap(),
        local,
    };
    assert!(e.webhook("nope", &call("POST", true)).is_empty());
    assert!(
        matches!(&e.webhook("k3y-0123456789abcdef", &call("POST", false))[0].1, Err(EngineError::Refused(m)) if m.contains("local"))
    );
    assert!(
        matches!(&e.webhook("k3y-0123456789abcdef", &call("GET", true))[0].1, Err(EngineError::Refused(m)) if m.contains("GET"))
    );
    let r = e.webhook("k3y-0123456789abcdef", &call("post", true));
    let run = r[0].1.clone().unwrap();
    until("the webhook run", || e.status("hook").unwrap().running == 0).await;
    let t = e.trace("hook", &run).unwrap();
    assert_eq!(t.trigger["kind"], "webhook");
    assert_eq!(t.steps[0].detail["event_data"], json!({"v": 7, "q": "y"}));
}

#[test]
fn template_problems_point_at_the_field() {
    let (_, p) = parse(&json!({"id": "x", "alias": "x",
        "triggers": [{"trigger": "state", "entity_id": "{{ x }}"}, {"trigger": "template", "value_template": "{{ states('a.b') "}],
        "conditions": [{"condition": "state", "entity_id": "light.a", "state": "{{ 'on' }}"}, "{{ expand('group.all') }}"],
        "actions": [{"action": "{{ svc }}"}, {"delay": "{{ 5 }}"}, {"event": "{{ name }}"}],
        "description": "use {{ like this }} - not checked"}));
    let errs: Vec<&str> = p.iter().filter(|x| x.severity == Severity::Error).map(|x| x.path.as_str()).collect();
    for path in [
        "/triggers/0/entity_id",
        "/triggers/1/value_template",
        "/conditions/0/state",
        "/conditions/1/value_template",
        "/actions/0/action",
        "/actions/2/event",
    ] {
        assert!(errs.contains(&path), "missing {path} in {p:#?}");
    }
    assert!(!errs.iter().any(|e| e.starts_with("/actions/1") || e.starts_with("/description")), "{p:#?}");
}

// ---------------------------------------------------------------- replay

fn hist(id: &str, state: &str, at: DateTime<Utc>) -> runewatt_core::State {
    runewatt_core::State {
        entity_id: EntityId::new(id).unwrap(),
        state: state.into(),
        attributes: Map::new(),
        last_changed: at,
        last_reported: at,
        last_updated: at,
        context: Context::new(),
    }
}

#[tokio::test(start_paused = true)]
async fn replay_walks_history_with_a_simulated_clock() {
    let (h, calls) = house();
    let e = engine(&h);
    let day = Utc.with_ymd_and_hms(2026, 11, 25, 0, 0, 0).unwrap();
    let at = |hh: i64, mm: i64, ss: i64| day + chrono::Duration::seconds(hh * 3600 + mm * 60 + ss);
    let a = auto(json!({"id": "r", "alias": "r",
        "triggers": [
            {"trigger": "state", "entity_id": "binary_sensor.door", "to": "on", "for": {"minutes": 5}},
            {"trigger": "time", "at": "20:00:00"},
            {"trigger": "template", "value_template": "{{ is_state('binary_sensor.door', 'on') and is_state('sensor.lux', 'dark') }}"},
            {"trigger": "event", "event_type": "doorbell"},
            {"trigger": "device", "device_id": "remote", "domain":"mqtt", "type":"action", "subtype":"left"}
        ],
        "conditions": "{{ is_state('sensor.lux', 'dark') }}",
        "actions": [{"action": "light.turn_on", "target": {"entity_id": "light.porch"}}]}));
    let history = crate::replay::History {
        start: day,
        end: at(24, 0, 0),
        initial: vec![
            hist("binary_sensor.door", "off", day - chrono::Duration::hours(3)),
            hist("sensor.lux", "bright", day - chrono::Duration::hours(3)),
        ],
        changes: vec![
            hist("binary_sensor.door", "on", at(8, 0, 0)),
            hist("binary_sensor.door", "off", at(8, 0, 30)),
            hist("sensor.lux", "dark", at(17, 0, 0)),
            hist("binary_sensor.door", "on", at(18, 0, 0)),
            hist("binary_sensor.door", "off", at(18, 10, 0)),
        ],
        can_read: crate::allow_all(),
        simulate_effects: true,
    };
    let r = e.replay(&a, history).await;
    let fires: Vec<(String, DateTime<Utc>)> =
        r.runs.iter().map(|t| (t.trigger["kind"].as_str().unwrap().to_owned(), t.started)).collect();
    assert_eq!(
        fires,
        [("template".to_owned(), at(18, 0, 0)), ("state".to_owned(), at(18, 5, 0)), ("time".to_owned(), at(19, 0, 0))],
        "the 08:00 opening didn't last 5 minutes; 20:00 in Amsterdam is 19:00 UTC"
    );
    assert_eq!((r.fired, r.would_run, r.changes), (3, 3, 5));
    assert_eq!(r.simulated, 1, "the porch light turns on once and stays on");
    assert!(r.runs.iter().all(|t| t.dry_run && t.outcome == Outcome::Finished), "{:#?}", r.runs);
    assert!(r.notes.iter().any(|n| n.contains("event")), "{:?}", r.notes);
    assert!(r.notes.iter().any(|n| n.contains("button presses")), "{:?}", r.notes);
    assert!(calls.lock().is_empty(), "nothing is called");
    assert_eq!(h.states.get_str("light.porch").unwrap().state, "off");

    // Before dark the condition fails: it fires but wouldn't run.
    let early = crate::replay::History {
        start: day,
        end: at(12, 0, 0),
        initial: vec![hist("binary_sensor.door", "off", day), hist("sensor.lux", "bright", day)],
        changes: vec![hist("binary_sensor.door", "on", at(9, 0, 0))],
        can_read: crate::allow_all(),
        simulate_effects: true,
    };
    let r = e.replay(&a, early).await;
    assert_eq!((r.fired, r.would_run), (1, 0));
    assert_eq!(r.runs[0].outcome, Outcome::ConditionFailed);
}

fn noop_service(h: &Runewatt, domain: &str, service: &str) {
    h.services.register_fn(domain, service, ServiceDescription::default(), |_| async { Ok(None) }).unwrap();
}

/// A replay sees the automation's own effects: a light it turned on is on for its next run, a
/// delay moves the effects after it, and a wait ends the prediction. Turned off, history is
/// replayed as it was recorded.
#[tokio::test(start_paused = true)]
async fn replay_simulates_its_own_effects() {
    let (h, _calls) = house();
    noop_service(&h, "climate", "set_temperature");
    let e = engine(&h);
    let day = Utc.with_ymd_and_hms(2026, 11, 25, 0, 0, 0).unwrap();
    let at = |hh: i64, mm: i64| day + chrono::Duration::minutes(hh * 60 + mm);
    let a = auto(json!({"id": "hall", "alias": "hall",
    "triggers": [{"trigger": "state", "entity_id": "binary_sensor.door", "to": "on"}],
    "conditions": [{"condition": "state", "entity_id": "light.hall", "state": "off"}],
    "actions": [
        {"action": "light.turn_on", "target": {"entity_id": "light.hall"}},
        {"action": "climate.set_temperature", "target": {"entity_id": "climate.hall"}, "data": {"temperature": 20}},
        {"delay": {"minutes": 10}},
        {"action": "light.turn_off", "target": {"entity_id": "light.hall"}},
        {"wait_for_trigger": [{"trigger": "state", "entity_id": "binary_sensor.door", "to": "off"}]},
        {"action": "light.turn_on", "target": {"entity_id": "light.porch"}}
    ]}));
    let history = |simulate_effects| crate::replay::History {
        start: day,
        end: at(12, 0),
        initial: vec![hist("binary_sensor.door", "off", day), hist("light.hall", "off", day)],
        changes: vec![
            hist("binary_sensor.door", "on", at(8, 0)),
            hist("binary_sensor.door", "off", at(8, 1)),
            // Within the 10 minutes its first run keeps the light on.
            hist("binary_sensor.door", "on", at(8, 5)),
            hist("binary_sensor.door", "off", at(8, 6)),
            hist("binary_sensor.door", "on", at(9, 0)),
        ],
        can_read: crate::allow_all(),
        simulate_effects,
    };

    let r = e.replay(&a, history(true)).await;
    assert_eq!((r.fired, r.would_run, r.simulated), (3, 2, 4), "{:?}", r.notes);
    let outcomes: Vec<_> = r.runs.iter().map(|t| (t.started, t.outcome)).collect();
    assert_eq!(
        outcomes,
        [(at(8, 0), Outcome::Finished), (at(8, 5), Outcome::ConditionFailed), (at(9, 0), Outcome::Finished)]
    );
    assert!(r.notes.iter().any(|n| n.contains("`climate.set_temperature`")), "{:?}", r.notes);
    assert!(r.notes.iter().any(|n| n.contains("after a wait")), "{:?}", r.notes);

    let r = e.replay(&a, history(false)).await;
    assert_eq!((r.fired, r.would_run, r.simulated), (3, 3, 0));
    assert!(!r.notes.iter().any(|n| n.contains("after a wait")), "{:?}", r.notes);
}

/// An automation that sets off its own trigger every time can't keep a replay going forever.
#[tokio::test(start_paused = true)]
async fn replay_of_an_automation_that_sets_itself_off_ends() {
    let (h, _calls) = house();
    noop_service(&h, "light", "toggle");
    let e = engine(&h);
    let day = Utc.with_ymd_and_hms(2026, 11, 25, 0, 0, 0).unwrap();
    let a = auto(json!({"id": "flip", "alias": "flip",
        "triggers": [{"trigger": "state", "entity_id": "light.hall"}],
        "actions": [{"action": "light.toggle", "target": {"entity_id": "light.hall"}}]}));
    let r = e
        .replay(
            &a,
            crate::replay::History {
                start: day,
                end: day + chrono::Duration::hours(1),
                initial: vec![hist("light.hall", "off", day)],
                changes: vec![hist("light.hall", "on", day + chrono::Duration::minutes(5))],
                can_read: crate::allow_all(),
                simulate_effects: true,
            },
        )
        .await;
    assert_eq!(r.fired, crate::replay::MAX_REPLAY_DRY_RUNS + 1);
    assert_eq!(r.runs.len(), crate::replay::MAX_REPLAY_RUNS);
    assert!(r.truncated);
    assert!(r.notes.iter().any(|n| n.contains("Only the first")), "{:?}", r.notes);
}

fn set_attrs(h: &Runewatt, e: &str, s: &str, a: Value) {
    h.states
        .set(EntityId::new(e).unwrap(), s, a.as_object().cloned().unwrap_or_default(), SetStateOptions::default())
        .unwrap();
}

#[tokio::test(start_paused = true)]
async fn zone_and_device_triggers_and_device_and_scene_actions() {
    let (h, calls) = house();
    set_attrs(&h, "zone.home", "0", json!({"latitude": 52.37, "longitude": 4.90, "radius": 100}));
    set_attrs(&h, "person.ann", "not_home", json!({"latitude": 52.40, "longitude": 4.95, "gps_accuracy": 20}));
    let e = engine(&h);
    e.set(auto(json!({"id": "arrive", "alias": "arrive",
        "triggers": [{"trigger": "zone", "entity_id": "person.ann", "zone": "zone.home", "event": "enter"}],
        "conditions": [{"condition": "zone", "entity_id": "person.ann", "zone": "zone.home"}],
        "actions": [{"event": "arrived", "event_data": {"who": "{{ trigger.entity_id }}", "how": "{{ trigger.event }}"}}]})), true);
    e.set(
        auto(json!({"id": "leave", "alias": "leave",
        "triggers": [{"trigger": "zone", "entity_id": "person.ann", "zone": "zone.home", "event": "leave"}],
        "actions": [{"event": "left"}]})),
        true,
    );
    // Moving around outside doesn't count; coming within the radius does.
    set_attrs(&h, "person.ann", "not_home", json!({"latitude": 52.39, "longitude": 4.93, "gps_accuracy": 20}));
    set_attrs(&h, "person.ann", "home", json!({"latitude": 52.3704, "longitude": 4.9001, "gps_accuracy": 20}));
    until("the arrival", || e.traces("arrive").unwrap().len() == 1 && e.status("arrive").unwrap().running == 0).await;
    let t = last_trace(&e, "arrive");
    assert_eq!(t.outcome, Outcome::Finished, "{t:#?}");
    assert_eq!(t.trigger["kind"], "zone");
    assert_eq!(t.steps[0].detail["event_data"], json!({"who": "person.ann", "how": "enter"}));
    assert!(e.traces("leave").unwrap().is_empty());
    set_attrs(&h, "person.ann", "not_home", json!({"latitude": 52.38, "longitude": 4.90, "gps_accuracy": 20}));
    until("leaving", || e.traces("leave").unwrap().len() == 1).await;

    // Device blocks are state triggers and service calls on the device's entity.
    e.set(auto(json!({"id": "door", "alias": "door",
        "triggers": [{"trigger": "device", "device_id": "d1", "domain": "binary_sensor", "entity_id": "binary_sensor.door", "type": "opened"}],
        "actions": [{"device_id": "d2", "domain": "light", "entity_id": "light.hall", "type": "turn_on"}]})), true);
    set(&h, "binary_sensor.door", "on");
    until("the hall light", || h.states.get_str("light.hall").unwrap().state == "on").await;
    assert_eq!(last_trace(&e, "door").trigger["kind"], "device");
    assert!(calls.lock().iter().any(|(s, t, _)| s == "light.turn_on" && t == &["light.hall"]));
    let a = auto(
        json!({"id": "s", "alias": "s", "actions": [{"scene": "scene.movie"}, {"device_id": "d3", "entity_id": "cover.blind", "type": "close"}]}),
    );
    let svc = |i: usize| match &a.actions[i].kind {
        crate::model::ActionKind::Service(s) => (format!("{}.{}", s.domain, s.service), s.entity_ids()),
        other => panic!("{other:?}"),
    };
    assert_eq!(svc(0), ("scene.turn_on".into(), vec!["scene.movie".to_owned()]));
    assert_eq!(svc(1), ("cover.close_cover".into(), vec!["cover.blind".to_owned()]));
    let (_, p) = parse(
        &json!({"id": "x", "alias": "x", "actions": [{"device_id": "d", "entity_id": "light.x", "type": "lock"}]}),
    );
    assert!(p.iter().any(|p| p.path == "/actions/0/type" && p.message.contains("doesn't work on light.x")), "{p:?}");
}

#[tokio::test(start_paused = true)]
async fn calendar_triggers_fire_at_start_and_end_with_offsets() {
    let (h, _) = house();
    // Local (Amsterdam) times, as HA shows them: 13:30–14:00 local is 12:30–13:00 UTC.
    set_attrs(
        &h,
        "calendar.family",
        "off",
        json!({"message": "Dentist", "start_time": "2026-11-26 13:30:00", "end_time": "2026-11-26 14:00:00", "all_day": false, "location": "Main St"}),
    );
    let e = engine(&h);
    e.set(auto(json!({"id": "soon", "alias": "soon",
        "triggers": [{"trigger": "calendar", "entity_id": "calendar.family", "event": "start", "offset": "-00:15:00"}],
        "actions": [{"event": "reminder", "event_data": {"what": "{{ trigger.calendar_event.summary }}", "where": "{{ trigger.calendar_event.location }}"}}]})), true);
    e.set(
        auto(json!({"id": "over", "alias": "over",
        "triggers": [{"trigger": "calendar", "entity_id": "calendar.family", "event": "end"}],
        "actions": [{"event": "done"}]})),
        true,
    );
    e.tick_at(Utc.with_ymd_and_hms(2026, 11, 26, 12, 14, 59).unwrap());
    assert!(e.traces("soon").unwrap().is_empty());
    e.tick_at(Utc.with_ymd_and_hms(2026, 11, 26, 12, 15, 0).unwrap());
    until("the reminder", || e.traces("soon").unwrap().len() == 1 && e.status("soon").unwrap().running == 0).await;
    let t = last_trace(&e, "soon");
    assert_eq!(t.steps[0].detail["event_data"], json!({"what": "Dentist", "where": "Main St"}));
    e.tick_at(Utc.with_ymd_and_hms(2026, 11, 26, 12, 16, 0).unwrap());
    assert_eq!(e.traces("soon").unwrap().len(), 1, "once");

    // The calendar moves on to the next event just as this one ends: `end` still fires.
    e.tick_at(Utc.with_ymd_and_hms(2026, 11, 26, 12, 59, 59).unwrap());
    set_attrs(
        &h,
        "calendar.family",
        "off",
        json!({"message": "Swim", "start_time": "2026-11-27 09:00:00", "end_time": "2026-11-27 10:00:00"}),
    );
    e.tick_at(Utc.with_ymd_and_hms(2026, 11, 26, 13, 0, 0).unwrap());
    until("the end", || e.traces("over").unwrap().len() == 1).await;
    assert!(
        last_trace(&e, "over").trigger["description"].as_str().unwrap().starts_with("Dentist on calendar.family ends")
    );
}

/// A calendar that answers `calendar.get_events` fires every event, including two that overlap
/// and one its attributes never showed. It's asked again every 15 minutes (or when it
/// changes), not every second.
#[tokio::test(start_paused = true)]
async fn calendar_triggers_see_every_event_the_calendar_lists() {
    let (h, _) = house();
    let asked: Arc<Mutex<Vec<(String, String)>>> = Arc::default();
    let a2 = asked.clone();
    h.services
        .register_fn(
            "calendar",
            "get_events",
            ServiceDescription { supports_response: runewatt_core::service::SupportsResponse::Only, ..Default::default() },
            move |call| {
                let a2 = a2.clone();
                async move {
                    a2.lock().push((
                        call.data["start_date_time"].as_str().unwrap_or_default().to_owned(),
                        call.data["end_date_time"].as_str().unwrap_or_default().to_owned(),
                    ));
                    Ok(Some(json!({"calendar.family": {"events": [
                        {"start": "2026-11-26T12:30:00+00:00", "end": "2026-11-26T13:00:00+00:00", "summary": "Dentist"},
                        {"start": "2026-11-26T12:30:00+00:00", "end": "2026-11-26T12:45:00+00:00", "summary": "School run", "location": "School"},
                        {"start": "2026-11-26T12:40:00+00:00", "end": "2026-11-26T12:50:00+00:00", "summary": "Call"}
                    ]}})))
                }
            },
        )
        .unwrap();
    // The attributes show only the dentist.
    set_attrs(
        &h,
        "calendar.family",
        "off",
        json!({"message": "Dentist", "start_time": "2026-11-26 13:30:00", "end_time": "2026-11-26 14:00:00"}),
    );
    let e = engine(&h);
    e.set(
        auto(json!({"id": "starts", "alias": "starts", "mode": "parallel",
        "triggers": [{"trigger": "calendar", "entity_id": "calendar.family", "event": "start"}],
        "actions": [{"event": "began", "event_data": {"what": "{{ trigger.calendar_event.summary }}"}}]})),
        true,
    );
    let at = |m: u32, s: u32| Utc.with_ymd_and_hms(2026, 11, 26, 12, m, s).unwrap();
    e.tick_at(at(20, 0));
    until("the calendar is asked", || asked.lock().len() == 1).await;
    tokio::time::sleep(std::time::Duration::from_millis(1)).await;
    for s in 1..60 {
        e.tick_at(at(20, s));
    }
    assert_eq!(asked.lock().len(), 1, "not asked again every second");
    e.tick_at(at(30, 0));
    assert_eq!(asked.lock().len(), 1);
    until("both 12:30 events", || e.traces("starts").unwrap().len() == 2).await;
    e.tick_at(at(40, 0));
    until("the call", || e.traces("starts").unwrap().len() == 3 && e.status("starts").unwrap().running == 0).await;
    let mut what: Vec<String> = e
        .traces("starts")
        .unwrap()
        .iter()
        .map(|t| {
            e.trace("starts", t["run_id"].as_str().unwrap()).unwrap().steps[0].detail["event_data"]["what"]
                .as_str()
                .unwrap()
                .to_owned()
        })
        .collect();
    what.sort();
    assert_eq!(what, ["Call", "Dentist", "School run"], "the dentist fires once, though the attributes show it too");
    // 12:30 was within 15 minutes of asking; by 12:40 it's asked again.
    until("asked again", || asked.lock().len() == 2).await;
    assert_eq!(asked.lock()[0], ("2026-11-26T12:19:00+00:00".to_owned(), "2026-11-26T12:50:00+00:00".to_owned()));
}

#[test]
fn calendar_occurrence_identity_and_all_day_timezone() {
    use crate::engine::calendar_hits;
    use crate::model::{CalendarEdge, TriggerKind};
    let kind = TriggerKind::Calendar { entity_id: "calendar.work".into(), event: CalendarEdge::Start, offset: 0 };
    let event = json!({"message":"Same title","start_time":"2026-03-08","end_time":"2026-03-09","uid":"one","recurrence_id":"2026-03-08","time_zone":"America/New_York"});
    let mut other = event.clone();
    other["uid"] = json!("two");
    let rows = vec![
        event.as_object().unwrap().clone(),
        other.as_object().unwrap().clone(),
        event.as_object().unwrap().clone(),
    ];
    let current = Utc.with_ymd_and_hms(2026, 3, 8, 5, 0, 0).unwrap();
    let cal = |_: &str| rows.clone();
    let hits = calendar_hits(&kind, current - chrono::Duration::seconds(1), current, &chrono_tz::UTC, &cal);
    assert_eq!(hits.len(), 2);
    assert_eq!(hits[0].1["calendar_event"]["uid"], "one");
    assert_eq!(hits[1].1["calendar_event"]["uid"], "two");
    assert!(
        calendar_hits(
            &kind,
            current - chrono::Duration::hours(5) - chrono::Duration::seconds(1),
            current - chrono::Duration::hours(5),
            &chrono_tz::UTC,
            &cal
        )
        .is_empty()
    );
}

#[tokio::test(start_paused = true)]
async fn calendar_fetches_ranges_for_large_positive_and_negative_offsets() {
    let (h, _) = house();
    let asked: Arc<Mutex<Vec<Value>>> = Arc::default();
    let log = asked.clone();
    h.services.register_fn("calendar","get_events",ServiceDescription {supports_response:runewatt_core::SupportsResponse::Only,..Default::default()},move |call:runewatt_core::ServiceCall| {
        log.lock().push(json!(call.data));
        async move { Ok(Some(json!({"calendar.work":{"events":[
            {"summary":"Later","start":"2026-11-26T14:30:00Z","end":"2026-11-26T15:30:00Z","uid":"later"},
            {"summary":"Earlier","start":"2026-11-26T10:30:00Z","end":"2026-11-26T11:30:00Z","uid":"earlier"}
        ]}}))) }
    }).unwrap();
    set_attrs(&h, "calendar.work", "off", json!({}));
    let e = engine(&h);
    for (id, offset) in [("early", "-02:00:00"), ("late", "02:00:00")] {
        e.set(auto(json!({"id":id,"alias":id,"triggers":[{"trigger":"calendar","entity_id":"calendar.work","event":"start","offset":offset}],"actions":[{"event":"calendar_fired"}]})),true);
    }
    let at = |m| Utc.with_ymd_and_hms(2026, 11, 26, 12, m, 0).unwrap();
    e.tick_at(at(20));
    until("calendar range fetched", || !asked.lock().is_empty()).await;
    tokio::time::sleep(std::time::Duration::from_millis(1)).await;
    assert_eq!(asked.lock()[0]["start_date_time"], "2026-11-26T10:19:00+00:00");
    assert_eq!(asked.lock()[0]["end_date_time"], "2026-11-26T14:50:00+00:00");
    e.tick_at(at(30));
    until("both offset triggers fired", || {
        e.traces("early").unwrap().len() == 1 && e.traces("late").unwrap().len() == 1
    })
    .await;
}

#[tokio::test(start_paused = true)]
async fn calendar_offset_edits_refresh_even_when_an_old_request_is_in_flight() {
    let (h, _) = house();
    let asked: Arc<Mutex<Vec<Value>>> = Arc::default();
    let gate = Arc::new(tokio::sync::Notify::new());
    let log = asked.clone();
    let release = gate.clone();
    h.services
        .register_fn(
            "calendar",
            "get_events",
            ServiceDescription { supports_response: runewatt_core::SupportsResponse::Only, ..Default::default() },
            move |call: runewatt_core::ServiceCall| {
                let first = {
                    let mut log = log.lock();
                    log.push(json!(call.data));
                    log.len() == 1
                };
                let release = release.clone();
                async move {
                    if first {
                        release.notified().await;
                    }
                    Ok(Some(json!({"calendar.work":{"events":[]}})))
                }
            },
        )
        .unwrap();
    set_attrs(&h, "calendar.work", "off", json!({}));
    let e = engine(&h);
    let automation = |offset| {
        auto(json!({"id":"edited","triggers":[{
        "trigger":"calendar","entity_id":"calendar.work","event":"start","offset":offset
    }],"actions":[{"event":"done"}]}))
    };
    e.set(automation("00:00:00"), true);
    let now = Utc.with_ymd_and_hms(2026, 11, 26, 12, 20, 0).unwrap();
    e.tick_at(now);
    until("first request started", || asked.lock().len() == 1).await;
    e.set(automation("-02:00:00"), true);
    gate.notify_one();
    tokio::time::sleep(std::time::Duration::from_millis(1)).await;
    e.tick_at(now + chrono::Duration::seconds(1));
    until("edited offset fetched", || asked.lock().len() == 2).await;
    assert_eq!(asked.lock()[1]["end_date_time"], "2026-11-26T14:50:01+00:00");
}

#[tokio::test(start_paused = true)]
async fn parallel_branches_run_together_and_the_first_error_stops_the_rest() {
    let (h, calls) = house();
    let e = engine(&h);
    e.set(
        auto(json!({"id": "both", "alias": "both", "actions": [{"parallel": [
        {"sequence": [{"delay": 5}, {"action": "light.turn_on", "target": {"entity_id": "light.porch"}}]},
        {"action": "light.turn_on", "target": {"entity_id": "light.hall"}}
    ]}, {"event": "after"}]})),
        true,
    );
    let run = e.trigger("both", false, None).unwrap();
    until("both lights", || e.status("both").unwrap().running == 0).await;
    let order: Vec<String> = calls.lock().iter().map(|(_, t, _)| t[0].clone()).collect();
    assert_eq!(order, ["light.hall", "light.porch"], "the branch without a delay goes first");
    let t = e.trace("both", &run).unwrap();
    assert_eq!(t.outcome, Outcome::Finished);
    let paths: Vec<&str> = t.steps.iter().map(|s| s.path.as_str()).collect();
    assert!(
        paths.contains(&"/actions/0/parallel/0/sequence/1")
            && paths.contains(&"/actions/0/parallel/1")
            && paths.contains(&"/actions/1"),
        "{paths:?}"
    );

    e.set(
        auto(json!({"id": "fail", "alias": "fail", "actions": [{"parallel": [
        {"sequence": [{"delay": 60}, {"event": "never"}]},
        {"stop": "nope", "error": true}
    ]}, {"event": "after"}]})),
        true,
    );
    let run = e.trigger("fail", false, None).unwrap();
    until("the failure", || e.status("fail").unwrap().running == 0).await;
    let t = e.trace("fail", &run).unwrap();
    assert_eq!(t.outcome, Outcome::Error);
    assert!(
        !t.steps.iter().any(|s| s.path == "/actions/0/parallel/0/sequence/1" || s.path == "/actions/1"),
        "{:?}",
        t.steps
    );
}

#[test]
fn clock_watch_tells_a_jump_from_time_passing() {
    use crate::engine::ClockWatch;
    use std::time::{Duration, Instant};
    let (wall, mono) = (t0(), Instant::now());
    let mut w = ClockWatch::new(wall, mono);
    let secs = |n: i64| chrono::Duration::seconds(n);
    // Ordinary ticks, a little late or early.
    assert_eq!(w.observe(wall + secs(1), mono + Duration::from_millis(1003)), None);
    assert_eq!(w.observe(wall + secs(3), mono + Duration::from_secs(3)), None);
    // A stall: two hours really passed (a busy machine, a paused VM), so it's no jump.
    assert_eq!(w.observe(wall + secs(7203), mono + Duration::from_secs(7203)), None);
    // The network corrects a clock that started 8 days behind.
    let j = w.observe(wall + secs(7204) + chrono::Duration::days(8), mono + Duration::from_secs(7204)).unwrap();
    assert_eq!(j, chrono::Duration::days(8));
    // And one that was a day ahead.
    let j = w.observe(wall + secs(7205), mono + Duration::from_secs(7205)).unwrap();
    assert_eq!(j, -chrono::Duration::days(8));
}

fn morning_and_door(e: &Engine) {
    e.set(
        auto(json!({"id": "morning", "alias": "Morning",
        "triggers": [{"trigger": "time", "at": "07:00:00"}],
        "actions": [{"action": "light.turn_on", "target": {"entity_id": "light.hall"}}]})),
        true,
    );
    e.set(
        auto(json!({"id": "door", "alias": "Door left open",
        "triggers": [{"trigger": "state", "entity_id": "binary_sensor.door", "to": "on", "for": {"minutes": 5}}],
        "actions": [{"action": "light.turn_on", "target": {"entity_id": "light.porch"}}]})),
        true,
    );
}

/// A Raspberry Pi starts from the time it last saved, and the network corrects it once it's up:
/// a jump of days. Time triggers whose moment fell in the jump don't all fire at once, and a
/// `for` timer keeps the time it had left. Triggers fire as usual afterwards.
#[tokio::test(start_paused = true)]
async fn a_clock_jumping_forward_fires_nothing_it_skipped() {
    let (h, calls) = house();
    let e = engine(&h);
    morning_and_door(&e);
    set(&h, "binary_sensor.door", "on");
    until("the for timer", || e.status("door").unwrap().waiting == 1).await;
    e.tick_at(t0() + chrono::Duration::seconds(60));

    let jump = chrono::Duration::days(8);
    e.clock_jumped(jump);
    e.tick_at(t0() + jump + chrono::Duration::seconds(61));
    tokio::time::sleep(std::time::Duration::from_secs(1)).await;
    assert!(calls.lock().is_empty(), "fired across the jump: {:?}", calls.lock());
    assert_eq!(e.traces("morning").unwrap().len(), 0);
    // Four of the five minutes have passed, for real.
    e.tick_at(t0() + jump + chrono::Duration::seconds(240));
    tokio::time::sleep(std::time::Duration::from_secs(1)).await;
    assert_eq!(e.status("door").unwrap().waiting, 1, "the for timer ran out early");
    e.tick_at(t0() + jump + chrono::Duration::seconds(301));
    until("the porch light", || h.states.get_str("light.porch").unwrap().state == "on").await;

    // The next morning (07:00 in Amsterdam, 06:00 UTC in December) fires as usual.
    e.tick_at(Utc.with_ymd_and_hms(2026, 12, 5, 6, 0, 1).unwrap());
    until("the hall light", || h.states.get_str("light.hall").unwrap().state == "on").await;
    assert_eq!(e.traces("morning").unwrap().len(), 1);
}

/// A clock that was ahead and is set back: time triggers carry on from the corrected time.
/// Before, the engine waited for the clock to catch up with the time it had last seen, so no
/// time trigger fired in between.
#[tokio::test(start_paused = true)]
async fn a_clock_set_back_keeps_time_triggers_running() {
    let (h, _calls) = house();
    let e = engine(&h);
    morning_and_door(&e);
    e.tick_at(t0() + chrono::Duration::seconds(1));
    let jump = -chrono::Duration::days(1);
    e.clock_jumped(jump);
    e.tick_at(t0() + jump + chrono::Duration::seconds(2));
    // 07:00 the next morning in Amsterdam, which is before the time it had last seen.
    e.tick_at(Utc.with_ymd_and_hms(2026, 11, 26, 6, 0, 1).unwrap());
    until("the hall light", || h.states.get_str("light.hall").unwrap().state == "on").await;
}

fn script(v: Value) -> Automation {
    let (a, p) = crate::model::parse_script(&v);
    assert!(p.iter().all(|p| p.severity != Severity::Error), "{p:#?}");
    a.unwrap()
}

#[test]
fn scripts_parse_in_their_own_shape() {
    let s = script(json!({"id": "movie", "alias": "Movie time", "icon": "mdi:movie-open",
        "fields": {"who": {"description": "Who's watching", "example": "Sam"}},
        "sequence": {"service": "light.turn_off", "target": {"entity_id": "light.porch"}}}));
    assert!(s.triggers.is_empty() && s.conditions.is_empty());
    assert_eq!(s.actions.len(), 1);
    assert_eq!(s.source["sequence"][0]["action"], "light.turn_off", "{}", s.source);
    assert_eq!(s.source["icon"], "mdi:movie-open");
    assert!(
        s.source.get("fields").is_some() && s.source.get("actions").is_none() && s.source.get("triggers").is_none()
    );

    let (_, p) =
        crate::model::parse_script(&json!({"id": "x", "alias": "X", "sequence": [{"delay": "soon"}], "icon": 3}));
    let errors: Vec<&str> = p.iter().filter(|p| p.severity == Severity::Error).map(|p| p.path.as_str()).collect();
    assert!(errors.contains(&"/sequence/0/delay") && errors.contains(&"/icon"), "{p:#?}");
    let (_, p) = crate::model::parse_script(&json!({"id": "x", "alias": "X", "sequence": []}));
    assert!(p.iter().any(|p| p.path == "/sequence" && p.message.contains("a script")), "{p:#?}");
    assert!(p.iter().all(|p| p.path != "/triggers"));
}

#[tokio::test(start_paused = true)]
async fn scripts_run_with_fields_are_on_while_running_and_stop() {
    let (h, calls) = house();
    let e = Engine::new_scripts(h.clone(), Arc::new(AllowAll));
    e.start_manual_clock(t0());
    e.set(
        script(json!({"id": "goodnight", "alias": "Goodnight", "icon": "mdi:weather-night",
        "sequence": [
            {"action": "light.turn_on", "target": {"entity_id": "{{ which }}"}},
            {"delay": {"seconds": 5}},
            {"action": "light.turn_off", "target": {"entity_id": "{{ which }}"}}]})),
        true,
    );
    let state = || h.states.get_str("script.goodnight").unwrap();
    assert_eq!(state().state, "off");
    assert_eq!(state().attributes["icon"], "mdi:weather-night");
    assert!(state().attributes.get("id").is_none());
    assert!(h.states.get_str("automation.goodnight").is_none());

    let mut vars = Map::new();
    vars.insert("which".into(), json!("light.hall"));
    let run = e.run_with("goodnight", vars.clone(), None).unwrap();
    until("the hall on", || calls.lock().len() == 1).await;
    assert_eq!(state().state, "on");
    assert!(e.is_running("goodnight"));
    let t = e.wait("goodnight", &run).await.unwrap();
    assert_eq!(t.outcome, Outcome::Finished);
    assert_eq!(state().state, "off");
    let got: Vec<_> = calls.lock().iter().map(|c| (c.0.clone(), c.1.clone())).collect();
    assert_eq!(
        got,
        [
            ("light.turn_on".into(), vec!["light.hall".to_owned()]),
            ("light.turn_off".into(), vec!["light.hall".to_owned()])
        ]
    );

    // Stopped part way: the waiter hears it ended, as aborted.
    let run = e.run_with("goodnight", vars, None).unwrap();
    until("the hall on again", || calls.lock().len() == 3).await;
    let waiting = tokio::spawn({
        let e = e.clone();
        async move { e.wait("goodnight", &run).await }
    });
    tokio::task::yield_now().await;
    assert!(e.stop("goodnight", "turned off"));
    assert_eq!(waiting.await.unwrap().unwrap().outcome, Outcome::Aborted);
    assert_eq!(state().state, "off");
    assert!(!e.is_running("goodnight"));
    assert_eq!(e.run_with("nothing", Map::new(), None), Err(EngineError::NotFound));
    assert!(e.remove("goodnight"));
    assert!(h.states.get_str("script.goodnight").is_none());
}

#[tokio::test(start_paused = true)]
async fn mqtt_qos_snapshots_merge_consumers_and_report_level_only_changes() {
    let (h, _) = house();
    let e = engine(&h);
    let mut events = h.bus.subscribe(Some(crate::mqtt::TOPICS));
    let make = |id: &str, qos: u8| {
        auto(json!({"id":id,"triggers":[{"trigger":"mqtt","topic":"shared","qos":qos}],
        "actions":[{"event":"done"}]}))
    };
    e.set(make("one", 1), true);
    assert_eq!(events.try_recv().unwrap().data["subscriptions"], json!({"shared":1}));
    e.set(make("two", 2), true);
    assert_eq!(events.try_recv().unwrap().data["subscriptions"], json!({"shared":2}));
    e.set(make("one", 0), true);
    assert!(events.try_recv().is_none(), "lower consumer cannot downgrade a shared subscription");
    e.set_enabled("two", false);
    assert_eq!(events.try_recv().unwrap().data["subscriptions"], json!({"shared":0}));
    e.set(make("one", 1), true);
    let snapshot = events.try_recv().unwrap();
    assert_eq!(snapshot.data["topics"], json!(["shared"]));
    assert_eq!(snapshot.data["subscriptions"], json!({"shared":1}));
    h.bus.fire(crate::mqtt::REQUEST, json!({}), Context::new());
    assert_eq!(events.recv().await.unwrap().data, snapshot.data);
    e.remove("one");
    assert_eq!(events.try_recv().unwrap().data["subscriptions"], json!({}));
}

/// An engine following its own clock task, on a wall clock that starts at [`t0`] and moves
/// with Tokio's paused clock.
fn clocked_engine(h: &Runewatt) -> Arc<Engine> {
    let e = Engine::new(h.clone(), Arc::new(AllowAll));
    let start = tokio::time::Instant::now();
    e.start_with_clock(Arc::new(move || {
        t0() + chrono::Duration::from_std(tokio::time::Instant::now() - start).unwrap()
    }));
    e
}

/// Paused Tokio time passes `secs` (everything due in between runs on the way).
async fn pass(secs: u64) {
    tokio::time::sleep(std::time::Duration::from_secs(secs)).await;
}

/// The clock task sleeps until a time trigger is due, looking in between only now and then, and
/// the trigger fires right at its time.
#[tokio::test(start_paused = true)]
async fn a_time_trigger_fires_on_time_without_a_look_every_second() {
    let (h, _calls) = house();
    let e = clocked_engine(&h);
    // t0 is 13:00:00 in Amsterdam.
    e.set(
        auto(json!({"id": "soon", "triggers": [{"trigger": "time", "at": "13:05:00"}],
            "actions": [{"action": "light.turn_on", "target": {"entity_id": "light.hall"}}]})),
        true,
    );
    pass(299).await;
    assert_eq!(e.traces("soon").unwrap().len(), 0, "fired early");
    pass(1).await;
    tokio::task::yield_now().await;
    let fired = e.status("soon").unwrap().last_triggered.expect("fired at 13:05");
    let late = fired - (t0() + chrono::Duration::minutes(5));
    assert!(late >= chrono::Duration::zero() && late < chrono::Duration::milliseconds(50), "{late}");
    // Every 30 s at most, while a time trigger is on: 300 looks a second before.
    let looks = e.clock_looks();
    assert!(looks <= 14, "{looks} looks in five minutes");
    // The next one is tomorrow: it fires again then, not before.
    pass(24 * 3600 - 1).await;
    assert_eq!(e.traces("soon").unwrap().len(), 1);
    pass(1).await;
    tokio::task::yield_now().await;
    assert_eq!(e.traces("soon").unwrap().len(), 2);
}

/// A `for` timer started by a state change wakes the sleeping clock task, and fires when it
/// runs out; with nothing else waiting on the clock, the task doesn't look at all in between.
#[tokio::test(start_paused = true)]
async fn a_for_timer_fires_on_time_and_the_clock_task_sleeps_otherwise() {
    let (h, _calls) = house();
    let e = clocked_engine(&h);
    e.set(
        auto(json!({"id": "door", "triggers": [{"trigger": "state", "entity_id": "binary_sensor.door", "to": "on", "for": {"seconds": 45}}],
            "actions": [{"action": "light.turn_on", "target": {"entity_id": "light.porch"}}]})),
        true,
    );
    pass(3600).await;
    let idle = e.clock_looks();
    assert!(idle <= 3, "{idle} looks in an idle hour");
    set(&h, "binary_sensor.door", "on");
    pass(44).await;
    assert_eq!(h.states.get_str("light.porch").unwrap().state, "off", "fired early");
    assert_eq!(e.status("door").unwrap().waiting, 1);
    pass(1).await;
    tokio::task::yield_now().await;
    let fired = e.status("door").unwrap().last_triggered.expect("fired after 45 s");
    let late = fired - (t0() + chrono::Duration::seconds(3600 + 45));
    assert!(late >= chrono::Duration::zero() && late < chrono::Duration::milliseconds(50), "{late}");
    until("the porch light", || h.states.get_str("light.porch").unwrap().state == "on").await;
    // A timer the state cancels fires nothing.
    set(&h, "binary_sensor.door", "off");
    set(&h, "binary_sensor.door", "on");
    pass(20).await;
    set(&h, "binary_sensor.door", "off");
    pass(60).await;
    assert_eq!(e.traces("door").unwrap().len(), 1);
    assert!(e.clock_looks() - idle <= 6, "{} looks", e.clock_looks() - idle);
}

/// A time_pattern trigger fires at each matching second, and a template that reads the time is
/// rendered again as each minute turns.
#[tokio::test(start_paused = true)]
async fn time_patterns_and_time_templates_keep_their_moments() {
    let (h, _calls) = house();
    let e = clocked_engine(&h);
    e.set(
        auto(json!({"id": "pattern", "mode": "parallel", "triggers": [{"trigger": "time_pattern", "seconds": "/20"}],
            "actions": [{"event": "beat"}]})),
        true,
    );
    // True from 13:02 on (t0 is 13:00 in Amsterdam).
    e.set(
        auto(json!({"id": "tpl", "triggers": [{"trigger": "template", "value_template": "{{ now().minute >= 2 }}"}],
            "actions": [{"event": "late"}]})),
        true,
    );
    let mut beats = h.bus.subscribe(Some("beat"));
    let mut late = h.bus.subscribe(Some("late"));
    pass(119).await;
    assert!(late.try_recv().is_none(), "the template fired early");
    let mut n = 0;
    while beats.try_recv().is_some() {
        n += 1;
    }
    // :20, :40, 1:00, 1:20, 1:40.
    assert_eq!(n, 5);
    pass(1).await;
    tokio::task::yield_now().await;
    assert!(late.try_recv().is_some(), "the template fired at 13:02");
    assert!(beats.try_recv().is_some(), "2:00");
    let fired = e.status("tpl").unwrap().last_triggered.unwrap();
    assert!(fired - (t0() + chrono::Duration::minutes(2)) < chrono::Duration::milliseconds(50));
}

/// A time trigger that takes its moment from a date and time helper or a timestamp sensor fires
/// right then, plans again when the entity changes, and fires nothing while it's unknown.
#[tokio::test(start_paused = true)]
async fn time_triggers_follow_the_entities_that_hold_their_time() {
    let (h, _calls) = house();
    // States get the real time as `last_changed`, so this clock starts from it.
    let t0 = Utc.timestamp_opt(Utc::now().timestamp(), 0).unwrap();
    let local = |s: i64| (t0 + chrono::Duration::seconds(s)).with_timezone(&chrono_tz::Europe::Amsterdam);
    let start = tokio::time::Instant::now();
    let e = Engine::new(h.clone(), Arc::new(AllowAll));
    e.start_with_clock(Arc::new(move || t0 + chrono::Duration::from_std(tokio::time::Instant::now() - start).unwrap()));
    set_attrs(
        &h,
        "input_datetime.wake",
        &local(300).format("%H:%M:%S").to_string(),
        json!({"has_date": false, "has_time": true}),
    );
    set_attrs(
        &h,
        "sensor.alarm",
        &(t0 + chrono::Duration::seconds(1500)).to_rfc3339(),
        json!({"device_class": "timestamp"}),
    );
    e.set(
        auto(json!({"id": "wake", "mode": "parallel",
            "triggers": [{"trigger": "time", "at": ["input_datetime.wake", {"entity_id": "sensor.alarm", "offset": "-00:05:00"}]}],
            "actions": [{"event": "woke", "event_data": {"by": "{{ trigger.entity_id }}"}}]})),
        true,
    );
    let mut woke = h.bus.subscribe(Some("woke"));
    pass(299).await;
    assert!(woke.try_recv().is_none(), "fired early");
    pass(1).await;
    tokio::task::yield_now().await;
    let fired = e.status("wake").unwrap().last_triggered.expect("fired at the helper's time");
    let late = fired - (t0 + chrono::Duration::seconds(300));
    assert!(late >= chrono::Duration::zero() && late < chrono::Duration::milliseconds(50), "{late}");
    assert_eq!(woke.recv().await.unwrap().data["by"], json!("input_datetime.wake"));
    assert!(e.clock_looks() <= 14, "{} looks", e.clock_looks());

    // Moved to later today: it fires then.
    set_attrs(&h, "input_datetime.wake", &local(900).format("%H:%M:%S").to_string(), json!({"has_time": true}));
    pass(599).await;
    assert_eq!(e.traces("wake").unwrap().len(), 1);
    pass(1).await;
    tokio::task::yield_now().await;
    until("the second run", || e.traces("wake").unwrap().len() == 2).await;

    // The sensor's moment less five minutes; nothing while it's unknown.
    while woke.try_recv().is_some() {}
    pass(299).await;
    assert_eq!(e.traces("wake").unwrap().len(), 2, "fired early");
    pass(1).await;
    tokio::task::yield_now().await;
    assert_eq!(woke.recv().await.unwrap().data["by"], json!("sensor.alarm"));
    set_attrs(&h, "sensor.alarm", "unknown", json!({"device_class": "timestamp"}));
    set_attrs(&h, "input_datetime.wake", "unknown", json!({"has_time": true}));
    pass(2 * 86_400).await;
    assert_eq!(e.traces("wake").unwrap().len(), 3);
}

#[test]
fn entity_times_parse_and_ask_to_read_their_entities() {
    let a = auto(
        json!({"id": "t", "triggers": [{"trigger": "time", "at": ["07:00", "input_datetime.wake", {"entity_id": "sensor.alarm", "offset": -60}]}],
        "actions": [{"event": "up"}]}),
    );
    let r = crate::requirements(&a);
    assert!(r.entities.contains("input_datetime.wake") && r.entities.contains("sensor.alarm"), "{:?}", r.entities);
    for (at, msg) in [
        (json!("light.kitchen"), "input_datetime"),
        (json!({"entity_id": "sensor.alarm", "offset": "later"}), "offset"),
        (json!("25:00"), "timestamp sensor"),
    ] {
        let (_, p) = parse(&json!({"triggers": [{"trigger": "time", "at": at}], "actions": [{"event": "up"}]}));
        let e = p.iter().find(|p| p.severity == Severity::Error && p.path.starts_with("/triggers")).expect("an error");
        assert_eq!(e.path, "/triggers/0/at");
        assert!(e.message.contains(msg), "{}", e.message);
    }
}
