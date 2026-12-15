use super::*;
use runewatt_core::registry::{AreaUpdate, EntityRegistration, EntityUpdate};
use runewatt_core::{EntityId, SetStateOptions};

fn id(s: &str) -> EntityId {
    EntityId::new(s).unwrap()
}

fn set(rw: &Runewatt, entity: &str, state: &str, attrs: Value) {
    let attrs = attrs.as_object().cloned().unwrap_or_default();
    rw.states.set(id(entity), state, attrs, SetStateOptions::default()).unwrap();
}

/// Register an entity, put it in an area, and give it a state.
fn entity(rw: &Runewatt, entity: &str, area: Option<&str>, state: &str, attrs: Value) {
    let (domain, object) = entity.split_once('.').unwrap();
    rw.registries
        .entities
        .get_or_create(EntityRegistration {
            domain: domain.into(),
            platform: "test".into(),
            unique_id: entity.into(),
            suggested_object_id: Some(object.into()),
            ..Default::default()
        })
        .unwrap();
    if let Some(a) = area {
        let upd = EntityUpdate { area_id: Some(Some(a.into())), ..Default::default() };
        rw.registries.entities.update(&id(entity), upd).unwrap();
    }
    set(rw, entity, state, attrs);
}

/// Each service call: `domain.service` and its data.
type Calls = Arc<parking_lot::Mutex<Vec<(String, Map<String, Value>)>>>;

/// Services that do what they say to the state, and remember each call.
fn services(rw: &Runewatt) -> Calls {
    let calls = Arc::new(parking_lot::Mutex::new(Vec::new()));
    for (domain, service, to) in [
        ("light", "turn_on", "on"),
        ("light", "turn_off", "off"),
        ("switch", "turn_on", "on"),
        ("switch", "turn_off", "off"),
        ("cover", "open_cover", "open"),
        ("cover", "close_cover", "closed"),
        ("cover", "stop_cover", "keep"),
        ("light", "toggle", "toggle"),
        ("climate", "set_temperature", "heat"),
        ("lock", "lock", "locked"),
        ("lock", "unlock", "unlocked"),
        ("alarm_control_panel", "alarm_arm_away", "armed_away"),
        ("alarm_control_panel", "alarm_arm_night", "armed_night"),
        ("alarm_control_panel", "alarm_disarm", "disarmed"),
    ] {
        let (rw2, calls) = (rw.clone(), calls.clone());
        rw.services
            .register_fn(domain, service, ServiceDescription::default(), move |call: ServiceCall| {
                let (rw, calls) = (rw2.clone(), calls.clone());
                async move {
                    let e = call.data["entity_id"].as_str().unwrap().to_owned();
                    let attrs = rw.states.get_str(&e).map(|s| s.attributes.clone()).unwrap_or_default();
                    calls.lock().push((format!("{}.{}", call.domain, call.service), call.data.clone()));
                    let now = rw.states.get_str(&e).map(|s| s.state.clone()).unwrap_or_default();
                    let to = match to {
                        "toggle" if now == "on" => "off",
                        "toggle" => "on",
                        "keep" => now.as_str(),
                        to => to,
                    };
                    rw.states.set(id(&e), to, attrs, SetStateOptions::default()).unwrap();
                    Ok(None)
                }
            })
            .unwrap();
    }
    calls
}

fn house() -> Runewatt {
    let rw = Runewatt::new_in_memory();
    let kitchen = rw.registries.areas.create("Kitchen").unwrap();
    rw.registries
        .areas
        .update(&kitchen.area_id, AreaUpdate { aliases: Some(vec!["Galley".into()]), ..Default::default() })
        .unwrap();
    rw.registries.areas.create("Garage").unwrap();
    entity(&rw, "light.kitchen_ceiling", Some("kitchen"), "on", json!({"friendly_name": "Kitchen ceiling"}));
    entity(&rw, "light.kitchen_strip", Some("kitchen"), "on", json!({"friendly_name": "Counter strip"}));
    entity(&rw, "light.porch", None, "off", json!({"friendly_name": "Porch light"}));
    entity(&rw, "switch.kettle", Some("kitchen"), "off", json!({"friendly_name": "Kettle"}));
    entity(
        &rw,
        "cover.garage_door",
        Some("garage"),
        "closed",
        json!({"friendly_name": "Garage door", "device_class": "garage"}),
    );
    entity(&rw, "cover.kitchen_blind", Some("kitchen"), "closed", json!({"friendly_name": "Kitchen blind"}));
    entity(&rw, "lock.front", None, "locked", json!({"friendly_name": "Front lock"}));
    entity(
        &rw,
        "sensor.kitchen_temperature",
        Some("kitchen"),
        "21.5",
        json!({"friendly_name": "Kitchen temperature", "device_class": "temperature", "unit_of_measurement": "°C"}),
    );
    entity(&rw, "binary_sensor.back_door", None, "on", json!({"friendly_name": "Back door", "device_class": "door"}));
    entity(&rw, "climate.hall", None, "heat", json!({"friendly_name": "Hall thermostat", "current_temperature": 19}));
    rw
}

async fn say(agent: &Agent, text: &str) -> Reply {
    say_as(agent, text, None).await
}

async fn say_as(agent: &Agent, text: &str, scopes: Option<&[&str]>) -> Reply {
    let scopes = scopes.map(|s| Arc::new(ScopeSet::parse_all(s).unwrap()));
    agent
        .process(Request {
            text: text.into(),
            language: None,
            area: None,
            device_id: None,
            scopes,
            context: Context::default(),
            conversation_id: None,
        })
        .await
}

fn state(rw: &Runewatt, e: &str) -> String {
    rw.states.get_str(e).unwrap().state.clone()
}

#[test]
fn every_sentence_file_parses() {
    let en = Language::parse(include_str!("en.json")).unwrap();
    assert!(en.intents.iter().all(|(_, t)| !t.is_empty()));
    for key in [
        "no_match",
        "no_targets",
        "need_area",
        "not_allowed",
        "too_many",
        "failed",
        "language",
        "item_added",
        "item_completed",
        "no_such_item",
        "list_items",
        "list_empty",
        "list_and",
        "list_more",
        "no_lists",
        "which_list",
        "announced",
        "announced_one",
        "no_speakers",
        "no_speakers_in",
        "not_allowed_announce",
        "announce_failed",
    ] {
        assert!(en.answers.contains_key(key), "{key}");
    }
    for i in Intent::ORDER {
        if !i.is_timer() && !i.is_list() && !matches!(i, Intent::GetState | Intent::GetTemperature) {
            assert!(en.answers.contains_key(i.answer_key()), "{i:?}");
        }
    }
}

#[tokio::test]
async fn named_entities_and_areas_are_turned_on_and_off() {
    let rw = house();
    let calls = services(&rw);
    let agent = Agent::new(&rw);

    let r = say(&agent, "Turn on the porch light").await;
    assert_eq!((r.outcome.clone(), r.speech.as_str()), (Outcome::ActionDone, "Turned on Porch light."));
    assert_eq!(state(&rw, "light.porch"), "on");

    let r = say(&agent, "switch off the kitchen lights").await;
    assert_eq!(r.speech, "Turned off the lights in the Kitchen.");
    assert_eq!(r.success.len(), 2);
    assert_eq!(state(&rw, "light.kitchen_ceiling"), "off");
    assert_eq!(state(&rw, "light.kitchen_strip"), "off");
    assert_eq!(state(&rw, "light.porch"), "on", "not in the kitchen");

    // An area's alias.
    let r = say(&agent, "turn on the lights in the galley").await;
    assert_eq!(r.speech, "Turned on the lights in the Kitchen.");

    // The whole house, unasked: which room?
    let r = say(&agent, "turn off the lights").await;
    assert_eq!((r.outcome, r.speech.as_str()), (Outcome::Error("no_valid_targets"), "Which room do you mean?"));
    assert_eq!(state(&rw, "light.porch"), "on");

    // Unless the request says where it comes from.
    let req = Request {
        text: "turn off the lights".into(),
        language: Some("en-US".into()),
        area: Some("kitchen".into()),
        device_id: None,
        scopes: None,
        context: Context::default(),
        conversation_id: None,
    };
    assert_eq!(agent.process(req).await.speech, "Turned off the lights in the Kitchen.");
    assert_eq!(state(&rw, "light.porch"), "on");
    assert_eq!(calls.lock().len(), 1 + 2 + 2 + 2);
}

#[tokio::test]
async fn aliases_brightness_temperature_and_covers() {
    let rw = house();
    let calls = services(&rw);
    let agent = Agent::new(&rw);
    let upd = EntityUpdate { aliases: Some(vec!["big lamp".into()]), ..Default::default() };
    rw.registries.entities.update(&id("light.kitchen_ceiling"), upd).unwrap();

    let r = say(&agent, "dim the big lamp to 40%").await;
    assert_eq!(r.speech, "Set Kitchen ceiling to 40%.");
    assert_eq!(calls.lock().last().unwrap().1["brightness_pct"], json!(40));

    let r = say(&agent, "set the hall thermostat to 21.5 degrees").await;
    assert_eq!(r.speech, "Set Hall thermostat to 21.5 degrees.");
    let (svc, data) = calls.lock().last().cloned().unwrap();
    assert_eq!((svc.as_str(), &data["temperature"]), ("climate.set_temperature", &json!(21.5)));
    // The house's one thermostat, by no name.
    assert_eq!(say(&agent, "set the temperature to 20").await.speech, "Set Hall thermostat to 20 degrees.");

    let r = say(&agent, "open the kitchen blinds").await;
    assert_eq!(r.speech, "Opened the blinds in the Kitchen.");
    assert_eq!(state(&rw, "cover.kitchen_blind"), "open");
    assert_eq!(say(&agent, "stop the kitchen blind").await.speech, "Stopped Kitchen blind.");
    assert_eq!(calls.lock().last().unwrap().0, "cover.stop_cover");

    // Colors: a color, or a white by its warmth.
    let r = say(&agent, "turn the big lamp blue").await;
    assert_eq!(r.speech, "Set Kitchen ceiling to blue.");
    assert_eq!(calls.lock().last().unwrap().1["rgb_color"], json!([0, 0, 255]));
    let r = say(&agent, "set the kitchen lights to warm white").await;
    assert_eq!(r.speech, "Set the lights in the Kitchen to warm white.");
    let (svc, data) = calls.lock().last().cloned().unwrap();
    assert_eq!((svc.as_str(), &data["color_temp_kelvin"]), ("light.turn_on", &json!(2700)));

    // Toggling.
    let before = state(&rw, "light.porch");
    assert_eq!(say(&agent, "toggle the porch light").await.speech, "Toggled Porch light.");
    assert_ne!(state(&rw, "light.porch"), before);
}

#[tokio::test]
async fn a_device_lends_its_name_and_area() {
    let rw = house();
    services(&rw);
    let dev = rw
        .registries
        .devices
        .get_or_create(runewatt_core::registry::DeviceInfo {
            identifiers: vec![("test".into(), "desk".into())],
            name: Some("Desk lamp".into()),
            suggested_area_id: Some("garage".into()),
            ..Default::default()
        })
        .unwrap();
    for (e, state, attrs) in [
        ("light.bulb_1", "off", json!({"friendly_name": "Bulb 1"})),
        ("sensor.bulb_1_power", "3", json!({"friendly_name": "Bulb 1 power", "unit_of_measurement": "W"})),
    ] {
        let (domain, object) = e.split_once('.').unwrap();
        let reg = EntityRegistration {
            domain: domain.into(),
            platform: "test".into(),
            unique_id: e.into(),
            suggested_object_id: Some(object.into()),
            device_id: Some(dev.id.clone()),
            ..Default::default()
        };
        rw.registries.entities.get_or_create(reg).unwrap();
        set(&rw, e, state, attrs);
    }
    let agent = Agent::new(&rw);
    assert_eq!(say(&agent, "turn on the desk lamp").await.speech, "Turned on Bulb 1.");
    assert_eq!(state(&rw, "light.bulb_1"), "on");
    // In its device's area.
    assert_eq!(say(&agent, "turn off the garage lights").await.speech, "Turned off the lights in the Garage.");
    assert_eq!(state(&rw, "light.bulb_1"), "off");
}

#[tokio::test]
async fn voice_sees_only_what_is_exposed() {
    let rw = house();
    services(&rw);
    let agent = Agent::new(&rw);

    // Garage doors and locks aren't exposed by default.
    let r = say(&agent, "open the garage door").await;
    assert!(matches!(r.outcome, Outcome::Error(_)), "{r:?}");
    assert_eq!(state(&rw, "cover.garage_door"), "closed");
    assert!(matches!(say(&agent, "is the front lock locked").await.outcome, Outcome::Error(_)));

    // Exposed on purpose, it is.
    let opts = Map::from_iter([("should_expose".to_string(), json!(true))]);
    let upd = EntityUpdate { options: Some(("conversation".into(), opts)), ..Default::default() };
    rw.registries.entities.update(&id("cover.garage_door"), upd).unwrap();
    let r = say(&agent, "open the garage door").await;
    assert_eq!(r.speech, "Open Garage door? Say yes to go ahead.", "it asks first");

    // And hidden on purpose, a light isn't.
    let opts = Map::from_iter([("should_expose".to_string(), json!(false))]);
    let upd = EntityUpdate { options: Some(("conversation".into(), opts)), ..Default::default() };
    rw.registries.entities.update(&id("light.porch"), upd).unwrap();
    assert!(matches!(say(&agent, "turn on the porch light").await.outcome, Outcome::Error(_)));
    assert_eq!(state(&rw, "light.porch"), "off");
}

#[tokio::test]
async fn questions_are_answered() {
    let rw = house();
    let agent = Agent::new(&rw);

    let r = say(&agent, "Is the back door open?").await;
    assert_eq!((r.outcome.clone(), r.speech.as_str()), (Outcome::QueryAnswer, "Yes, Back door is open."));
    assert_eq!(say(&agent, "is the back door closed").await.speech, "No, Back door is open.");
    assert_eq!(say(&agent, "what's the kitchen ceiling").await.speech, "Kitchen ceiling is on.");
    assert_eq!(say(&agent, "what's the temperature in the kitchen").await.speech, "It's 21.5 °C in Kitchen.");
    assert_eq!(say(&agent, "how warm is it").await.speech, "It's 19 degrees.", "the one thermostat");
    let r = say(&agent, "make me a sandwich").await;
    assert_eq!((r.outcome, r.speech.as_str()), (Outcome::Error("no_intent_match"), "Sorry, I didn't understand that."));
}

#[tokio::test]
async fn a_token_limits_what_it_can_change_all_or_nothing() {
    let rw = house();
    let calls = services(&rw);
    let agent = Agent::new(&rw);
    let scopes: &[&str] = &["services:call:light", "states:read:light.kitchen_ceiling"];

    let r = say_as(&agent, "turn off the kitchen lights", Some(scopes)).await;
    assert_eq!(r.outcome, Outcome::Error("failed_to_handle"));
    assert_eq!(r.speech, "Sorry, I'm not allowed to change the lights in the Kitchen.");
    assert!(calls.lock().is_empty(), "nothing changed");
    assert_eq!(state(&rw, "light.kitchen_strip"), "on");

    let r = say_as(&agent, "turn off the kitchen ceiling", Some(scopes)).await;
    assert_eq!(r.outcome, Outcome::ActionDone);
    // A question about what it can't read isn't answered.
    let r = say_as(&agent, "is the back door open", Some(scopes)).await;
    assert_eq!(r.outcome, Outcome::Error("no_valid_targets"));
}

#[tokio::test]
async fn huge_changes_and_other_languages_are_refused() {
    let rw = house();
    let calls = services(&rw);
    for n in 0..MAX_EVER {
        entity(&rw, &format!("light.kitchen_{n}"), Some("kitchen"), "on", json!({}));
    }
    let agent = Agent::new(&rw);
    let r = say(&agent, "turn off the kitchen lights").await;
    assert_eq!(r.speech, format!("That would change {} devices. Name fewer, please.", MAX_EVER + 2));
    assert!(calls.lock().is_empty());

    let req = Request {
        text: "allume la lumière".into(),
        language: Some("fr".into()),
        area: None,
        device_id: None,
        scopes: None,
        context: Context::default(),
        conversation_id: None,
    };
    assert_eq!(agent.process(req).await.speech, "Sorry, I only understand English so far.");
}

#[tokio::test]
async fn it_answers_in_the_shape_ha_clients_read() {
    let rw = house();
    services(&rw);
    let agent = Agent::new(&rw);
    agent.register_service();
    let v = rw
        .services
        .call(
            "conversation",
            "process",
            Map::from_iter([("text".to_string(), json!("turn on the porch light"))]),
            None,
            Context::default(),
            true,
        )
        .await
        .unwrap()
        .unwrap();
    assert_eq!(v["response"]["response_type"], "action_done");
    assert_eq!(v["response"]["speech"]["plain"]["speech"], "Turned on Porch light.");
    assert_eq!(v["response"]["data"]["success"][0]["id"], "light.porch");
    assert_eq!(v["response"]["language"], "en");
    let err = say(&agent, "blah").await.to_json();
    assert_eq!(err["response"]["data"]["code"], "no_intent_match");
}

#[tokio::test]
async fn automations_answer_their_own_sentences_first() {
    use runewatt_automation::engine::{AllowAll, Engine};
    let rw = house();
    services(&rw);
    let engine = Engine::new(rw.clone(), Arc::new(AllowAll));
    engine.start();
    let (doc, problems) = runewatt_automation::model::parse(&json!({"id": "night", "alias": "Good night",
        "triggers": [{"trigger": "conversation", "command": ["good night", "turn off the porch light"]}],
        "actions": [{"action": "light.turn_off", "target": {"entity_id": "light.kitchen_ceiling"}},
                    {"set_conversation_response": "Sleep well."}]}));
    assert!(problems.is_empty(), "{problems:?}");
    engine.set(doc.unwrap(), true);
    let agent = Agent::new(&rw);
    agent.with_automations(engine.clone());

    let r = say(&agent, "Good night!").await;
    assert_eq!((r.outcome.clone(), r.speech.as_str()), (Outcome::ActionDone, "Sleep well."));
    assert_eq!(state(&rw, "light.kitchen_ceiling"), "off");
    // An automation's sentence comes before the agent's own.
    set(&rw, "light.porch", "on", json!({"friendly_name": "Porch light"}));
    assert_eq!(say(&agent, "turn off the porch light").await.speech, "Sleep well.");
    assert_eq!(state(&rw, "light.porch"), "on");
    // Other languages too: the sentence is the automation's own.
    let req = Request {
        text: "good night".into(),
        language: Some("fr".into()),
        area: None,
        device_id: None,
        scopes: None,
        context: Context::default(),
        conversation_id: None,
    };
    assert_eq!(agent.process(req).await.speech, "Sleep well.");
    // A token that may not trigger automations gets the agent's own answer.
    let r = say_as(&agent, "good night", Some(&["services:call:light", "states:read:*"])).await;
    assert_eq!(r.outcome, Outcome::Error("no_intent_match"));
    let r = say_as(&agent, "good night", Some(&["services:call:automation.trigger"])).await;
    assert_eq!(r.speech, "Sleep well.");
}

/// Say something as someone, in a conversation.
async fn say_in(agent: &Agent, text: &str, user: &str, conversation: Option<&str>) -> Reply {
    let context = Context::with_user(user);
    let conversation_id = conversation.map(str::to_owned);
    agent
        .process(Request {
            text: text.into(),
            language: None,
            area: None,
            device_id: None,
            scopes: None,
            context,
            conversation_id,
        })
        .await
}

fn expose(rw: &Runewatt, e: &str) {
    let opts = Map::from_iter([("should_expose".to_string(), json!(true))]);
    let upd = EntityUpdate { options: Some(("conversation".into(), opts)), ..Default::default() };
    rw.registries.entities.update(&id(e), upd).unwrap();
}

#[tokio::test]
async fn risky_changes_ask_first_and_only_a_yes_from_the_asker_goes_ahead() {
    let rw = house();
    let calls = services(&rw);
    expose(&rw, "cover.garage_door");
    expose(&rw, "lock.front");
    let agent = Agent::new(&rw);

    // Asked, it waits; "yes" in the same conversation goes ahead.
    let q = say_in(&agent, "open the garage door", "ann", None).await;
    assert_eq!(q.speech, "Open Garage door? Say yes to go ahead.");
    let json = q.to_json();
    assert_eq!(json["continue_conversation"], json!(true));
    let conv = q.conversation_id.clone().unwrap();
    assert_eq!(json["conversation_id"], json!(conv));
    assert_eq!(state(&rw, "cover.garage_door"), "closed");
    assert_eq!(say_in(&agent, "Yes!", "ann", Some(&conv)).await.speech, "Opened Garage door.");
    assert_eq!(state(&rw, "cover.garage_door"), "open");
    // Once only.
    let again = say_in(&agent, "yes", "ann", Some(&conv)).await;
    assert_eq!(again.outcome, Outcome::Error("no_intent_match"));

    // "No" doesn't, and closing never asks.
    assert_eq!(say(&agent, "close the garage door").await.speech, "Closed Garage door.");
    let q = say_in(&agent, "open the garage door", "ann", None).await;
    let conv = q.conversation_id.unwrap();
    assert_eq!(say_in(&agent, "never mind", "ann", Some(&conv)).await.speech, "Okay, I won't.");
    assert_eq!(state(&rw, "cover.garage_door"), "closed");

    // Someone else's yes is just a word, and the question is gone.
    let q = say_in(&agent, "unlock the front lock", "ann", None).await;
    assert_eq!(q.speech, "Unlock Front lock? Say yes to go ahead.");
    let conv = q.conversation_id.unwrap();
    assert_eq!(say_in(&agent, "yes", "bob", Some(&conv)).await.outcome, Outcome::Error("no_intent_match"));
    assert_eq!(say_in(&agent, "yes", "ann", Some(&conv)).await.outcome, Outcome::Error("no_intent_match"));
    assert_eq!(state(&rw, "lock.front"), "locked");

    // Saying something else instead drops the question and does that.
    let q = say_in(&agent, "unlock the front lock", "ann", None).await;
    let conv = q.conversation_id.unwrap();
    let r = say_in(&agent, "turn on the porch light", "ann", Some(&conv)).await;
    assert_eq!(r.speech, "Turned on Porch light.");
    assert_eq!(say_in(&agent, "yes", "ann", Some(&conv)).await.outcome, Outcome::Error("no_intent_match"));
    assert_eq!(state(&rw, "lock.front"), "locked");

    // Locking doesn't ask; unlocking, answered, does it.
    let q = say_in(&agent, "unlock the front lock", "ann", None).await;
    say_in(&agent, "go ahead", "ann", q.conversation_id.as_deref()).await;
    assert_eq!(state(&rw, "lock.front"), "unlocked");
    assert_eq!(say(&agent, "lock the front lock").await.speech, "Locked Front lock.");
    assert_eq!(state(&rw, "lock.front"), "locked");
    assert!(calls.lock().iter().any(|(s, _)| s == "lock.unlock"));
}

#[tokio::test]
async fn a_question_is_asked_only_of_whoever_may_do_it_and_each_has_a_few() {
    let rw = house();
    services(&rw);
    expose(&rw, "lock.front");
    let agent = Agent::new(&rw);
    // A token that can't unlock isn't asked "Unlock Front lock?": that would name it.
    let r = say_as(&agent, "unlock the front lock", Some(&["states:read:light.*", "services:call:light"])).await;
    assert_eq!(r.outcome, Outcome::Error("failed_to_handle"));
    assert_eq!(r.conversation_id, None);
    assert!(!r.speech.contains("Front lock?"), "{}", r.speech);

    // Asking many questions drops the asker's oldest, not someone else's.
    let bob = say_in(&agent, "unlock the front lock", "bob", None).await.conversation_id.unwrap();
    let mut ann = vec![];
    for _ in 0..6 {
        ann.push(say_in(&agent, "unlock the front lock", "ann", None).await.conversation_id.unwrap());
    }
    assert_eq!(say_in(&agent, "yes", "ann", Some(&ann[0])).await.outcome, Outcome::Error("no_intent_match"));
    say_in(&agent, "yes", "bob", Some(&bob)).await;
    assert_eq!(state(&rw, "lock.front"), "unlocked");
}

#[tokio::test]
async fn many_changes_ask_first() {
    let rw = house();
    services(&rw);
    for n in 0..MAX_TARGETS {
        entity(&rw, &format!("light.kitchen_{n}"), Some("kitchen"), "on", json!({}));
    }
    let agent = Agent::new(&rw);
    let q = say_in(&agent, "turn off the kitchen lights", "ann", None).await;
    assert_eq!(q.speech, format!("That would change {} devices. Say yes to go ahead.", MAX_TARGETS + 2));
    assert_eq!(state(&rw, "light.kitchen_0"), "on");
    let r = say_in(&agent, "yes", "ann", q.conversation_id.as_deref()).await;
    assert_eq!(r.speech, "Turned off the lights in the Kitchen.");
    assert_eq!(state(&rw, "light.kitchen_0"), "off");
}

#[tokio::test]
async fn alarm_panels_arm_and_disarm_but_codes_stay_in_the_app() {
    let rw = house();
    let calls = services(&rw);
    entity(&rw, "alarm_control_panel.house", None, "disarmed", json!({"friendly_name": "House alarm"}));
    entity(
        &rw,
        "alarm_control_panel.shed",
        None,
        "disarmed",
        json!({"friendly_name": "Shed alarm", "code_format": "number", "code_arm_required": false}),
    );
    entity(&rw, "lock.side", None, "locked", json!({"friendly_name": "Side lock", "code_format": "^\\d{4}$"}));
    for e in ["alarm_control_panel.house", "alarm_control_panel.shed", "lock.side"] {
        expose(&rw, e);
    }
    let agent = Agent::new(&rw);

    assert_eq!(say(&agent, "arm the house alarm in night mode").await.speech, "Armed House alarm.");
    assert_eq!(state(&rw, "alarm_control_panel.house"), "armed_night");
    let q = say_in(&agent, "disarm the house alarm", "ann", None).await;
    assert_eq!(q.speech, "Disarm House alarm? Say yes to go ahead.");
    say_in(&agent, "yes", "ann", q.conversation_id.as_deref()).await;
    assert_eq!(state(&rw, "alarm_control_panel.house"), "disarmed");

    // Arming the shed takes no code; disarming it does, and that's not for saying out loud.
    assert_eq!(say(&agent, "arm the shed alarm").await.speech, "Armed Shed alarm.");
    assert_eq!(state(&rw, "alarm_control_panel.shed"), "armed_away");
    // It isn't asked "are you sure?" first, as the answer couldn't be yes.
    let r = say_in(&agent, "disarm the shed alarm", "ann", None).await;
    assert_eq!(r.speech, "Shed alarm needs its code. Use the app for that.");
    assert_eq!(r.conversation_id, None);
    assert_eq!(state(&rw, "alarm_control_panel.shed"), "armed_away");
    assert_eq!(say(&agent, "lock the side lock").await.speech, "Side lock needs its code. Use the app for that.");
    let disarmed_shed = |(s, d): &(String, Map<String, Value>)| {
        s == "alarm_control_panel.alarm_disarm" && d["entity_id"] == "alarm_control_panel.shed"
    };
    assert!(!calls.lock().iter().any(disarmed_shed));
}

/// Say something on a device (a satellite).
async fn say_on(agent: &Agent, text: &str, device: &str) -> Reply {
    let req = Request {
        text: text.into(),
        language: None,
        area: None,
        device_id: Some(device.into()),
        scopes: None,
        context: Context::default(),
        conversation_id: None,
    };
    agent.process(req).await
}

#[test]
fn durations_are_heard_as_said() {
    let en = Language::parse(include_str!("en.json")).unwrap();
    let whole = |s: &str| {
        let words = template::words(s);
        en.durations(&words, 0).into_iter().find(|(n, _)| *n == words.len()).map(|(_, d)| d)
    };
    assert_eq!(whole("5 minutes"), Some([0, 5, 0]));
    assert_eq!(whole("twenty five seconds"), Some([0, 0, 25]));
    assert_eq!(whole("an hour and 30 minutes"), Some([1, 30, 0]));
    assert_eq!(whole("1 hour, 2 minutes and 3 seconds"), Some([1, 2, 3]));
    assert_eq!(whole("a minute and a half"), Some([0, 1, 30]));
    assert_eq!(whole("half an hour"), Some([0, 30, 0]));
    assert_eq!(whole("90 minutes"), Some([0, 90, 0]), "kept as said");
    assert_eq!(whole("2.5 mins"), Some([0, 2, 30]));
    assert_eq!(whole("minutes"), None);
    assert_eq!(whole("five"), None);
    assert_eq!(en.duration([1, 30, 0]), "1 hour and 30 minutes");
    assert_eq!(en.duration([0, 1, 1]), "1 minute and 1 second");
    assert_eq!(en.duration([2, 3, 4]), "2 hours, 3 minutes and 4 seconds");
    assert_eq!(en.duration([0, 0, 0]), "less than a second");
}

#[tokio::test]
async fn timers_are_set_asked_about_changed_and_cancelled_on_their_device() {
    let rw = house();
    services(&rw);
    let agent = Agent::new(&rw);
    let r = say(&agent, "set a timer for 5 minutes").await;
    assert_eq!(
        (r.outcome, r.speech.as_str()),
        (Outcome::Error("failed_to_handle"), "Timers need a voice satellite to ring on.")
    );

    let r = say_on(&agent, "set a timer for 5 minutes", "sat1").await;
    assert_eq!((r.outcome, r.speech.as_str()), (Outcome::ActionDone, "Timer set for 5 minutes."));
    assert_eq!(say_on(&agent, "set a 10 minute pizza timer", "sat1").await.speech, "Pizza timer set for 10 minutes.");
    assert_eq!(
        say_on(&agent, "start a timer for an hour and a half called the roast", "sat1").await.speech,
        "Roast timer set for 1 hour and 30 minutes."
    );
    assert_eq!(agent.timers().of("sat1").len(), 3);
    assert!(agent.timers().of("sat2").is_empty(), "each device its own");
    assert_eq!(say_on(&agent, "how much time is left", "sat2").await.speech, "You have no timers.");

    let r = say_on(&agent, "how much time is left on the pizza timer", "sat1").await;
    assert_eq!(r.outcome, Outcome::QueryAnswer);
    assert!(r.speech.ends_with(" left on the pizza timer."), "{}", r.speech);
    assert!(
        say_on(&agent, "how much time is left", "sat1")
            .await
            .speech
            .starts_with("You have 3 timers. The next ends in ")
    );
    assert_eq!(say_on(&agent, "pause the timer", "sat1").await.speech, "Which timer? You have 3.");
    assert_eq!(say_on(&agent, "pause the pizza timer", "sat1").await.speech, "Timer paused.");
    assert!(say_on(&agent, "what's left on the pizza timer", "sat1").await.speech.ends_with(" left, paused."));
    assert_eq!(say_on(&agent, "pause the pizza timer", "sat1").await.speech, "Sorry, I couldn't find that timer.");
    assert_eq!(say_on(&agent, "resume the timer", "sat1").await.speech, "Timer resumed.", "the only paused one");
    assert_eq!(say_on(&agent, "add 2 minutes to the pizza timer", "sat1").await.speech, "Added 2 minutes.");
    assert_eq!(say_on(&agent, "take 30 seconds off the 5 minute timer", "sat1").await.speech, "Took off 30 seconds.");
    let pizza = agent.timers().of("sat1").into_iter().find(|t| t.name.as_deref() == Some("pizza")).unwrap();
    assert!((715..=720).contains(&pizza.seconds), "{pizza:?}");
    // "Stop" is a timer's before it's a cover's.
    assert_eq!(say_on(&agent, "stop the roast timer", "sat1").await.speech, "Timer cancelled.");
    assert_eq!(say_on(&agent, "cancel the 5 minute timer", "sat1").await.speech, "Timer cancelled.");
    assert_eq!(say_on(&agent, "cancel the eggs timer", "sat1").await.speech, "Sorry, I couldn't find that timer.");
    assert_eq!(say_on(&agent, "cancel all timers", "sat1").await.speech, "Timer cancelled.");
    assert_eq!(say_on(&agent, "cancel the timer", "sat1").await.speech, "You have no timers.");
    let r = say_on(&agent, "set a timer for 25 hours", "sat1").await;
    assert_eq!(r.outcome, Outcome::Error("failed_to_handle"));
    // A duration too long to count is too long, not a short timer that wraps round.
    let r = say_on(&agent, "set a timer for 5124095576030432 hours", "sat1").await;
    assert_eq!(r.outcome, Outcome::Error("failed_to_handle"));
    assert!(agent.timers().of("sat1").is_empty());
    // Nor does adding go past 24 hours, and taking off a lot leaves nothing.
    say_on(&agent, "set a timer for 23 hours", "sat1").await;
    assert_eq!(say_on(&agent, "add 2 hours to the timer", "sat1").await.speech, "Sorry, timers go up to 24 hours.");
    let r = say_on(&agent, "add 5124095576030432 hours to the timer", "sat1").await;
    assert_eq!(r.speech, "Sorry, timers go up to 24 hours.");
    let r = say_on(&agent, "take 5124095576030432 hours off the timer", "sat1").await;
    assert_eq!(r.outcome, Outcome::ActionDone);
    // Everything else is as before.
    assert_eq!(say_on(&agent, "stop the kitchen blind", "sat1").await.speech, "Stopped Kitchen blind.");
}

/// HA's `homeassistant/expose_entity/list` and `homeassistant/expose_entity`, for Settings › Voice.
#[tokio::test]
async fn what_voice_can_use_is_listed_and_changed() {
    let rw = house();
    services(&rw);
    let agent = Agent::new(&rw);
    let list = agent.exposure();
    assert_eq!(list["light.porch"], json!({"conversation": true}));
    assert_eq!(list["lock.front"], json!({"conversation": false}), "locks wait to be asked for");

    let msg =
        json!({"assistants": ["conversation"], "entity_ids": ["lock.front", "light.porch"], "should_expose": true});
    agent.expose(&msg).unwrap();
    assert_eq!(agent.exposure()["lock.front"], json!({"conversation": true}));
    let off = json!({"assistants": ["conversation"], "entity_ids": ["light.porch"], "should_expose": false});
    agent.expose(&off).unwrap();
    assert_eq!(agent.exposure()["light.porch"], json!({"conversation": false}));
    assert_eq!(say(&agent, "turn on the porch light").await.outcome, Outcome::Error("no_intent_match"));

    // Other assistants aren't Runewatt's, and an entity needs a registry entry to keep the choice.
    let alexa = json!({"assistants": ["cloud.alexa"], "entity_ids": ["light.porch"], "should_expose": true});
    assert!(agent.expose(&alexa).is_err());
    let nowhere = json!({"assistants": ["conversation"], "entity_ids": ["light.nowhere"], "should_expose": true});
    assert!(agent.expose(&nowhere).is_err());
}

/// A to-do list's services, over items kept here: (uid, summary, done).
fn todo_services(rw: &Runewatt) -> Arc<parking_lot::Mutex<Vec<(String, String, bool)>>> {
    let items = Arc::new(parking_lot::Mutex::new(Vec::<(String, String, bool)>::new()));
    for service in ["add_item", "update_item", "get_items"] {
        let items = items.clone();
        let desc = ServiceDescription {
            supports_response: if service == "get_items" {
                runewatt_core::service::SupportsResponse::Only
            } else {
                Default::default()
            },
            ..Default::default()
        };
        rw.services
            .register_fn("todo", service, desc, move |call: ServiceCall| {
                let items = items.clone();
                async move {
                    let e = call.data["entity_id"].as_str().unwrap().to_owned();
                    let mut items = items.lock();
                    match call.service.as_str() {
                        "add_item" => {
                            let n = items.len();
                            items.push((format!("u{n}"), call.data["item"].as_str().unwrap().into(), false));
                        }
                        "update_item" => {
                            let uid = call.data["item"].as_str().unwrap();
                            let i = items.iter_mut().find(|i| i.0 == uid).expect("an item by its uid");
                            i.2 = call.data["status"] == "completed";
                        }
                        _ => {
                            let open: Vec<Value> = items
                                .iter()
                                .filter(|i| !i.2)
                                .map(|i| json!({"uid": i.0, "summary": i.1, "status": "needs_action"}))
                                .collect();
                            return Ok(Some(json!({ e: {"items": open} })));
                        }
                    }
                    Ok(None)
                }
            })
            .unwrap();
    }
    items
}

#[tokio::test]
async fn lists_are_added_to_checked_off_and_read_out() {
    let rw = house();
    let items = todo_services(&rw);
    let agent = Agent::new(&rw);
    assert_eq!(say(&agent, "add milk to the list").await.speech, "You have no lists yet. Make one under Helpers.");

    entity(&rw, "todo.groceries", None, "0", json!({"friendly_name": "Groceries"}));
    let r = say(&agent, "add milk to the groceries").await;
    assert_eq!((r.outcome, r.speech.as_str()), (Outcome::ActionDone, "Added milk to Groceries."));
    assert_eq!(
        say(&agent, "put a big bag of dog food on my groceries list").await.speech,
        "Added a big bag of dog food to Groceries."
    );
    // With one list, it needn't be named.
    assert_eq!(say(&agent, "add salt and pepper to the list").await.speech, "Added salt and pepper to Groceries.");
    let said: Vec<String> = items.lock().iter().map(|i| i.1.clone()).collect();
    assert_eq!(said, ["Milk", "A big bag of dog food", "Salt and pepper"], "stored with a capital");

    assert_eq!(
        say(&agent, "what's on the groceries list").await.speech,
        "On Groceries: Milk, A big bag of dog food and Salt and pepper."
    );
    let r = say(&agent, "check off milk on the groceries").await;
    assert_eq!((r.outcome, r.speech.as_str()), (Outcome::ActionDone, "Checked off milk on Groceries."));
    assert!(items.lock()[0].2, "checked off by its uid");
    assert_eq!(say(&agent, "cross off eggs from the list").await.speech, "Sorry, eggs isn't on Groceries.");
    assert_eq!(
        say(&agent, "read me the groceries").await.speech,
        "On Groceries: A big bag of dog food and Salt and pepper."
    );

    // Two lists: "the list" has to say which.
    entity(&rw, "todo.chores", None, "0", json!({"friendly_name": "Chores"}));
    assert_eq!(say(&agent, "add milk to the list").await.speech, "Which list? You have 2.");
    assert_eq!(say(&agent, "add sweep to chores").await.speech, "Added sweep to Chores.");

    // A token that may read a list but not change it changes nothing.
    let scopes: &[&str] = &["states:read:todo.groceries"];
    let r = say_as(&agent, "add tea to the groceries", Some(scopes)).await;
    assert_eq!(r.speech, "Sorry, I'm not allowed to change Groceries.");
    assert!(!items.lock().iter().any(|i| i.1 == "Tea"));
    // One that can't read it doesn't learn it's there.
    let r = say_as(&agent, "what's on the chores", Some(scopes)).await;
    assert_eq!(r.outcome, Outcome::Error("no_valid_targets"));
}

#[tokio::test]
async fn announcements_play_on_the_speakers_not_the_tvs() {
    let rw = house();
    let spoken = Arc::new(parking_lot::Mutex::new(Vec::<Value>::new()));
    let s2 = spoken.clone();
    rw.services
        .register_fn("tts", "speak", ServiceDescription::default(), move |call: ServiceCall| {
            s2.lock().push(Value::Object(call.data.clone()));
            async { Ok(None) }
        })
        .unwrap();
    let agent = Agent::new(&rw);
    assert_eq!(say(&agent, "announce dinner is ready").await.speech, "Sorry, there are no speakers to announce on.");

    entity(&rw, "media_player.kitchen_speaker", Some("kitchen"), "idle", json!({"friendly_name": "Kitchen speaker"}));
    entity(&rw, "media_player.den", None, "playing", json!({"friendly_name": "Den speaker"}));
    entity(&rw, "media_player.tv", None, "on", json!({"friendly_name": "TV", "device_class": "tv"}));
    entity(&rw, "media_player.attic", None, "unavailable", json!({"friendly_name": "Attic speaker"}));

    let r = say(&agent, "announce dinner is ready").await;
    assert_eq!((r.outcome, r.speech.as_str()), (Outcome::ActionDone, "Announced on 2 speakers."));
    let last = spoken.lock().last().cloned().unwrap();
    assert_eq!(last["message"], "Dinner is ready");
    let mut players: Vec<&str> =
        last["media_player_entity_id"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
    players.sort();
    assert_eq!(players, ["media_player.den", "media_player.kitchen_speaker"], "no TVs, nothing offline");

    let r = say(&agent, "announce dinner is ready in the kitchen").await;
    assert_eq!(r.speech, "Announced on Kitchen speaker.");
    assert_eq!(spoken.lock().last().unwrap()["message"], "Dinner is ready");
    assert_eq!(say(&agent, "tell everyone that the car is here").await.speech, "Announced on 2 speakers.");
    assert_eq!(spoken.lock().last().unwrap()["message"], "The car is here");
    assert_eq!(say(&agent, "announce hello in the garage").await.speech, "Sorry, there are no speakers in Garage.");

    // A token that can't see a speaker can't announce on it.
    let before = spoken.lock().len();
    let r = say_as(&agent, "announce hi", Some(&["states:read:light.porch"])).await;
    assert_eq!(r.outcome, Outcome::Error("no_valid_targets"));
    assert_eq!(spoken.lock().len(), before);
}

/// Media players that do what they're told, and remember each call.
fn players(rw: &Runewatt) -> Calls {
    let calls: Calls = Arc::new(parking_lot::Mutex::new(Vec::new()));
    for service in ["media_pause", "media_play", "media_next_track", "media_previous_track", "volume_set"] {
        let (rw2, calls) = (rw.clone(), calls.clone());
        rw.services
            .register_fn("media_player", service, ServiceDescription::default(), move |call: ServiceCall| {
                let (rw, calls) = (rw2.clone(), calls.clone());
                async move {
                    let e = call.data["entity_id"].as_str().unwrap().to_owned();
                    let s = rw.states.get_str(&e).unwrap();
                    let (mut to, mut attrs) = (s.state.clone(), s.attributes.clone());
                    match call.service.as_str() {
                        "media_pause" => to = "paused".into(),
                        "media_play" => to = "playing".into(),
                        "volume_set" => {
                            attrs.insert("volume_level".into(), call.data["volume_level"].clone());
                        }
                        _ => {}
                    }
                    calls.lock().push((format!("media_player.{}", call.service), call.data.clone()));
                    rw.states.set(id(&e), &to, attrs, SetStateOptions::default()).unwrap();
                    Ok(None)
                }
            })
            .unwrap();
    }
    calls
}

async fn said_in(agent: &Agent, text: &str, area: &str) -> Reply {
    agent
        .process(Request {
            text: text.into(),
            language: None,
            area: Some(area.into()),
            device_id: None,
            scopes: None,
            context: Context::default(),
            conversation_id: None,
        })
        .await
}

#[tokio::test]
async fn media_is_paused_skipped_and_turned_up_where_it_plays() {
    let rw = house();
    let calls = players(&rw);
    let agent = Agent::new(&rw);
    assert_eq!(say(&agent, "pause the music").await.speech, "Sorry, I couldn't find a media player.");

    entity(&rw, "media_player.den", None, "playing", json!({"friendly_name": "Den speaker", "volume_level": 0.5}));
    entity(
        &rw,
        "media_player.kitchen_speaker",
        Some("kitchen"),
        "paused",
        json!({"friendly_name": "Kitchen speaker", "volume_level": 0.3, "media_title": "Blue", "media_artist": "Joni"}),
    );
    entity(&rw, "media_player.tv", None, "off", json!({"friendly_name": "TV", "device_class": "tv"}));

    let r = say(&agent, "pause the music").await;
    assert_eq!((r.outcome, r.speech.as_str()), (Outcome::ActionDone, "Paused Den speaker."));
    assert_eq!(state(&rw, "media_player.den"), "paused");
    assert_eq!(say(&agent, "pause").await.speech, "Nothing is playing.");
    assert_eq!(say(&agent, "resume").await.speech, "Which room do you mean?", "two are paused");
    assert_eq!(say(&agent, "resume the music in the kitchen").await.speech, "Resumed Kitchen speaker.");

    assert_eq!(say(&agent, "next song").await.speech, "Next track on Kitchen speaker.");
    assert_eq!(calls.lock().last().unwrap().0, "media_player.media_next_track");
    assert_eq!(say(&agent, "go back a song").await.speech, "Previous track on Kitchen speaker.");
    assert_eq!(say(&agent, "turn it up").await.speech, "Turned up Kitchen speaker to 40%.");
    assert_eq!(calls.lock().last().unwrap().1["volume_level"], json!(0.4));
    assert_eq!(say(&agent, "set the volume to 25%").await.speech, "Set the volume on Kitchen speaker to 25%.");
    assert_eq!(say(&agent, "turn down the den speaker").await.speech, "Turned down Den speaker to 40%.", "named");
    assert_eq!(say(&agent, "what's playing").await.speech, "Kitchen speaker is playing Blue by Joni.");

    // Said in a room where nothing plays, it reaches the music elsewhere.
    let garage = rw.registries.areas.list().into_iter().find(|a| a.name == "Garage").unwrap().area_id;
    let r = said_in(&agent, "pause", &garage).await;
    assert_eq!(r.speech, "Paused Kitchen speaker.");

    // A name that isn't a player leaves the sentence to others.
    let r = say(&agent, "turn up the porch light").await;
    assert!(matches!(r.outcome, Outcome::Error(_)));
    assert_eq!(state(&rw, "light.porch"), "off");

    // A token that may only look can't change anything.
    let before = calls.lock().len();
    let r = say_as(&agent, "resume the kitchen speaker", Some(&["states:read:media_player.kitchen_speaker"])).await;
    assert_eq!(r.speech, "Sorry, I'm not allowed to change Kitchen speaker.");
    assert_eq!(calls.lock().len(), before);
}

#[tokio::test]
async fn the_time_the_date_and_the_weather_are_told() {
    let rw = house();
    let agent = Agent::new(&rw);
    let r = say(&agent, "what time is it").await;
    assert_eq!(r.outcome, Outcome::QueryAnswer);
    assert!(r.speech.starts_with("It's ") && r.speech.contains(':'), "{}", r.speech);
    let r = say(&agent, "what's the date today").await;
    let days = ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"];
    assert!(days.iter().any(|d| r.speech.contains(d)), "{}", r.speech);

    let none = say(&agent, "what's the weather like").await;
    assert_eq!(none.speech, "Sorry, I don't know the weather. Add a weather service first.");
    entity(&rw, "weather.home", None, "partlycloudy", json!({"friendly_name": "Home", "temperature": 18.4}));
    assert_eq!(say(&agent, "what's the weather like").await.speech, "It's partly cloudy and 18 degrees.");
    set(&rw, "weather.home", "clear-night", json!({"friendly_name": "Home"}));
    assert_eq!(say(&agent, "how's the weather outside").await.speech, "It's clear.");
}

/// A model's server that answers from a script: each answer in turn, and each request kept.
async fn fake_model(answers: Vec<Value>) -> (String, Arc<parking_lot::Mutex<Vec<Value>>>) {
    use axum::routing::post;
    let seen = Arc::new(parking_lot::Mutex::new(Vec::<Value>::new()));
    let (seen2, answers) = (seen.clone(), Arc::new(parking_lot::Mutex::new(answers.into_iter())));
    let app = axum::Router::new().route(
        "/v1/chat/completions",
        post(move |body: axum::Json<Value>| {
            let (seen, answers) = (seen2.clone(), answers.clone());
            async move {
                seen.lock().push(body.0);
                let content = answers.lock().next().unwrap_or(json!({"content": "No more."}));
                axum::Json(json!({"choices": [{"message": content}]}))
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (format!("http://{addr}/v1"), seen)
}

fn tool_call(sentence: &str) -> Value {
    json!({"content": null, "tool_calls": [{"id": "c1", "type": "function",
        "function": {"name": "command", "arguments": json!({"sentence": sentence}).to_string()}}]})
}

#[tokio::test]
async fn the_ai_turns_what_voice_does_not_know_into_sentences_it_does() {
    let rw = house();
    let _calls = services(&rw);
    let agent = Agent::new(&rw);
    assert_eq!(say(&agent, "it's dark out front").await.outcome, Outcome::Error("no_intent_match"), "no AI yet");

    let (url, seen) = fake_model(vec![
        tool_call("turn on the porch light"),
        json!({"content": "<think>the porch</think>The porch light is on."}),
        tool_call("unlock the side door"),
    ])
    .await;
    let brain = brain::Brain::load(None);
    let set = json!({"enabled": true, "url": url, "model": "small"});
    brain.set(set.as_object().unwrap()).unwrap();
    agent.with_brain(brain);

    let r = say(&agent, "it's dark out front").await;
    assert_eq!((r.outcome, r.speech.as_str()), (Outcome::ActionDone, "The porch light is on."));
    assert_eq!(state(&rw, "light.porch"), "on");
    let first = seen.lock()[0].clone();
    let briefing = first["messages"][0]["content"].as_str().unwrap().to_owned();
    assert!(briefing.contains("- Porch light: light, off"), "{briefing}");
    assert!(!briefing.contains("Front lock"), "locks aren't voice's unless exposed");
    assert_eq!(seen.lock()[1]["messages"][3]["content"], "Turned on Porch light.", "it hears what happened");

    // Risky things still ask the person, and the model can't answer for them.
    entity(&rw, "lock.side", None, "locked", json!({"friendly_name": "Side door"}));
    let on = json!({"should_expose": true}).as_object().unwrap().clone();
    let expose = EntityUpdate { options: Some(("conversation".into(), on)), ..Default::default() };
    rw.registries.entities.update(&id("lock.side"), expose).unwrap();
    let r = say(&agent, "let the neighbor in").await;
    assert!(r.conversation_id.is_some() && r.speech.starts_with("Unlock"), "{}", r.speech);
    assert_eq!(state(&rw, "lock.side"), "locked");

    // Sentences voice knows never reach the model.
    let before = seen.lock().len();
    say(&agent, "turn off the porch light").await;
    assert_eq!(seen.lock().len(), before);
}
