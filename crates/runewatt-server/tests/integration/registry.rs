//! Editing the registries over HA's WebSocket commands: areas, floors, labels, devices and
//! entities. A name or
//! icon given to an entity shows in its state whatever provides it, a disabled entity has no
//! state, and an id changes only where what provides the entity follows it.

use futures::{SinkExt, StreamExt};
use runewatt_api::auth::TokenKind;
use runewatt_api::scope::ScopeSet;
use runewatt_server::plugins::PluginOptions;
use runewatt_server::{Server, ServerOptions};
use serde_json::{Value, json};
use std::path::Path;
use std::time::Duration;
use tokio_tungstenite::tungstenite::Message;

const LAMP: &str = "light.living_room_lamp";

async fn start(dir: &Path) -> Server {
    runewatt_server::start(ServerOptions {
        config_dir: dir.to_path_buf(),
        bind: "127.0.0.1:0".parse().unwrap(),
        plugins: PluginOptions { enabled: false, ..Default::default() },
        ..Default::default()
    })
    .await
    .unwrap()
}

type Ws = tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

struct Client {
    ws: Ws,
    next: u64,
}

impl Client {
    async fn connect(server: &Server, token: &str) -> Self {
        let (mut ws, _) =
            tokio_tungstenite::connect_async(format!("ws://{}/api/websocket", server.local_addr)).await.unwrap();
        ws.next().await;
        let mut c = Client { ws, next: 1 };
        c.ws.send(Message::Text(json!({"type": "auth", "access_token": token}).to_string().into())).await.unwrap();
        assert_eq!(c.recv().await["type"], "auth_ok");
        c
    }
    async fn recv(&mut self) -> Value {
        loop {
            let m = tokio::time::timeout(Duration::from_secs(30), self.ws.next()).await.expect("ws timeout");
            if let Message::Text(t) = m.unwrap().unwrap() {
                return serde_json::from_str(&t).unwrap();
            }
        }
    }
    async fn cmd(&mut self, mut v: Value) -> Value {
        let id = self.next;
        self.next += 1;
        v["id"] = json!(id);
        self.ws.send(Message::Text(v.to_string().into())).await.unwrap();
        loop {
            let m = self.recv().await;
            if m["id"] == id && m["type"] == "result" {
                return m;
            }
        }
    }
    async fn ok(&mut self, v: Value) -> Value {
        let r = self.cmd(v.clone()).await;
        assert_eq!(r["success"], true, "{v} -> {r}");
        r["result"].clone()
    }
    async fn err(&mut self, v: Value) -> String {
        let r = self.cmd(v.clone()).await;
        assert_eq!(r["success"], false, "{v} -> {r}");
        r["error"]["code"].as_str().unwrap().to_owned()
    }
}

async fn call(s: &Server, token: &str, service: &str, data: Value) -> u16 {
    let (domain, service) = service.split_once('.').unwrap();
    let r = reqwest::Client::new()
        .post(format!("http://{}/api/services/{domain}/{service}", s.local_addr))
        .bearer_auth(token)
        .json(&data)
        .send()
        .await
        .unwrap();
    r.status().as_u16()
}

/// How the lamp's last `service` call came, as the activity log has it.
async fn said_by(s: &Server, token: &str, service: &str) -> String {
    for _ in 0..100 {
        let r = reqwest::Client::new()
            .get(format!("http://{}/api/runewatt/activity?entity_id={LAMP}", s.local_addr))
            .bearer_auth(token)
            .send()
            .await
            .unwrap();
        let list: Value = r.json().await.unwrap();
        let found =
            list.as_array().into_iter().flatten().find(|e| e["kind"] == "service_call" && e["service"] == service);
        if let Some(e) = found {
            return e["actor"]["via"].as_str().unwrap_or_default().to_owned();
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("no {service} in the activity log");
}

fn attr(s: &Server, id: &str, k: &str) -> Value {
    s.runewatt.states.get_str(id).map(|st| st.attributes.get(k).cloned().unwrap_or(Value::Null)).unwrap_or(Value::Null)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn areas_devices_and_entities_can_be_edited() {
    let tmp = tempfile::tempdir().unwrap();
    let s = start(tmp.path()).await;
    let owner = s.initial_token.clone().unwrap();
    let mut ws = Client::connect(&s, &owner).await;

    // Areas.
    let k = ws.ok(json!({"type": "config/area_registry/create", "name": "Kitchen", "icon": "mdi:stove"})).await;
    assert_eq!((&k["area_id"], &k["icon"]), (&json!("kitchen"), &json!("mdi:stove")));
    assert_eq!(ws.err(json!({"type": "config/area_registry/create", "name": "kitchen"})).await, "invalid_format");
    let k = ws.ok(json!({"type": "config/area_registry/update", "area_id": "kitchen", "name": "Cookhouse", "aliases": ["galley"]})).await;
    assert_eq!((&k["name"], &k["aliases"]), (&json!("Cookhouse"), &json!(["galley"])));

    // A name and icon show in the state at once, and stay when the demo writes its own.
    ws.ok(json!({"type": "config/entity_registry/update", "entity_id": LAMP, "name": "Reading lamp",
                 "icon": "mdi:lamp", "area_id": "kitchen"}))
        .await;
    assert_eq!(attr(&s, LAMP, "friendly_name"), "Reading lamp");
    assert_eq!(attr(&s, LAMP, "icon"), "mdi:lamp");
    assert_eq!(call(&s, &owner, "light.toggle", json!({"entity_id": LAMP})).await, 200);

    // Voice: an alias, a sentence over the WebSocket, and keeping an entity from voice (docs/voice.md).
    let r = ws
        .ok(json!({"type": "config/entity_registry/update", "entity_id": LAMP, "aliases": ["book light", " "]}))
        .await;
    assert_eq!(r["entity_entry"]["aliases"], json!(["book light"]));
    let said = ws.ok(json!({"type": "conversation/process", "text": "Turn off the book light"})).await;
    assert_eq!(said["response"]["response_type"], "action_done", "{said}");
    assert_eq!(s.runewatt.states.get_str(LAMP).unwrap().state, "off");
    // What a sentence does is whoever said it's, in the activity log, over REST as over the WebSocket.
    let r = reqwest::Client::new()
        .post(format!("http://{}/api/conversation/process", s.local_addr))
        .bearer_auth(&owner)
        .json(&json!({"text": "turn on the book light"}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status().as_u16(), 200);
    assert_eq!(s.runewatt.states.get_str(LAMP).unwrap().state, "on");
    assert_eq!(said_by(&s, &owner, "turn_off").await, "websocket");
    assert_eq!(said_by(&s, &owner, "turn_on").await, "rest");
    ws.ok(json!({"type": "conversation/process", "text": "Turn off the book light"})).await;
    let hide = json!({"type": "config/entity_registry/update", "entity_id": LAMP, "options_domain": "conversation",
                      "options": {"should_expose": false}});
    ws.ok(hide).await;
    let said = ws.ok(json!({"type": "conversation/process", "text": "turn on the book light"})).await;
    assert_eq!(said["response"]["response_type"], "error");
    assert_eq!(s.runewatt.states.get_str(LAMP).unwrap().state, "off");
    // Speech services: none yet, and an address that isn't one is refused.
    assert_eq!(ws.ok(json!({"type": "runewatt/voice/services/list"})).await, json!([]));
    let bad = json!({"type": "runewatt/voice/services/add", "host": "not a host", "port": 10300});
    assert_eq!(ws.err(bad).await, "invalid_format");
    let bad =
        json!({"type": "config/entity_registry/update", "entity_id": LAMP, "options_domain": "cloud", "options": {}});
    assert_eq!(ws.err(bad).await, "invalid_format");
    // One pipeline to start with, preferred, and HA's commands edit it.
    let list = ws.ok(json!({"type": "assist_pipeline/pipeline/list"})).await;
    let id = list["pipelines"][0]["id"].clone();
    assert_eq!(list["preferred_pipeline"], id);
    let renamed = ws.ok(json!({"type": "assist_pipeline/pipeline/update", "pipeline_id": id, "name": "Home"})).await;
    assert_eq!(renamed["name"], "Home");
    let wrong = json!({"type": "assist_pipeline/pipeline/update", "pipeline_id": id, "stt_engine": "stt.nothing"});
    assert_eq!(ws.err(wrong).await, "invalid_format");
    assert_eq!(attr(&s, LAMP, "friendly_name"), "Reading lamp");
    let missing = ws.cmd(json!({"type": "config/entity_registry/update", "entity_id": LAMP, "area_id": "attic"})).await;
    assert_eq!(missing["success"], false);

    // The demo's lamp keeps its id; a name is the way.
    let e = ws
        .err(json!({"type": "config/entity_registry/update", "entity_id": LAMP, "new_entity_id": "light.reading"}))
        .await;
    assert_eq!(e, "not_supported");
    assert_eq!(ws.err(json!({"type": "config/entity_registry/remove", "entity_id": LAMP})).await, "not_supported");

    // A disabled entity has no state, even when its owner writes one.
    ws.ok(json!({"type": "config/entity_registry/update", "entity_id": LAMP, "disabled_by": "user"})).await;
    assert!(s.runewatt.states.get_str(LAMP).is_none());
    call(&s, &owner, "light.turn_on", json!({"entity_id": LAMP})).await;
    assert!(s.runewatt.states.get_str(LAMP).is_none());
    ws.ok(json!({"type": "config/entity_registry/update", "entity_id": LAMP, "disabled_by": null})).await;
    call(&s, &owner, "light.turn_on", json!({"entity_id": LAMP})).await;
    assert_eq!(s.runewatt.states.get_str(LAMP).unwrap().state, "on");
    assert_eq!(attr(&s, LAMP, "friendly_name"), "Reading lamp");

    // Devices.
    let dev = s.runewatt.registries.entities.get(&LAMP.parse().unwrap()).unwrap().device_id.unwrap();
    let d = ws
        .ok(json!({"type": "config/device_registry/update", "device_id": dev, "name_by_user": "Desk light",
                         "area_id": "kitchen"}))
        .await;
    assert_eq!((&d["name_by_user"], &d["area_id"]), (&json!("Desk light"), &json!("kitchen")));

    // Deleting an area takes it off its devices and entities.
    ws.ok(json!({"type": "config/area_registry/delete", "area_id": "kitchen"})).await;
    assert_eq!(s.runewatt.registries.devices.get(&dev).unwrap().area_id, None);
    assert_eq!(s.runewatt.registries.entities.get(&LAMP.parse().unwrap()).unwrap().area_id, None);

    // A helper's id can change, and it works under the new one straight away.
    ws.ok(json!({"type": "input_boolean/create", "name": "Away"})).await;
    let r = ws
        .ok(json!({"type": "config/entity_registry/update", "entity_id": "input_boolean.away",
                   "new_entity_id": "input_boolean.on_holiday"}))
        .await;
    assert_eq!(r["entity_entry"]["entity_id"], "input_boolean.on_holiday");
    assert_eq!(s.runewatt.states.get_str("input_boolean.on_holiday").unwrap().state, "off");
    assert!(s.runewatt.states.get_str("input_boolean.away").is_none());
    call(&s, &owner, "input_boolean.turn_on", json!({"entity_id": "input_boolean.on_holiday"})).await;
    assert_eq!(s.runewatt.states.get_str("input_boolean.on_holiday").unwrap().state, "on");

    // Only tokens with registry:write edit.
    let owner_id = s.auth.users().into_iter().find(|u| u.is_owner).unwrap().id;
    let set = ScopeSet::parse_all(&["states:read:*".to_owned(), "registry:read".to_owned()]).unwrap();
    let (_, reader) = s.auth.create_token_with(&owner_id, "reader", &set, TokenKind::User, None).unwrap();
    let mut rws = Client::connect(&s, &reader).await;
    rws.err(json!({"type": "config/entity_registry/update", "entity_id": LAMP, "name": "Hacked"})).await;
    rws.err(json!({"type": "config/area_registry/create", "name": "Attic"})).await;
    assert_eq!(attr(&s, LAMP, "friendly_name"), "Reading lamp");
    s.shutdown().await.unwrap();

    // After a restart the name still applies, and clearing it brings the demo's back.
    let s = start(tmp.path()).await;
    assert_eq!(attr(&s, LAMP, "friendly_name"), "Reading lamp");
    let mut ws = Client::connect(&s, &owner).await;
    ws.ok(json!({"type": "config/entity_registry/update", "entity_id": LAMP, "name": null, "icon": null})).await;
    assert_eq!(attr(&s, LAMP, "friendly_name"), "Living Room Lamp");
    assert_eq!(attr(&s, LAMP, "icon"), Value::Null);
    s.shutdown().await.unwrap();
}

/// An entity nothing provides any more (one brought over from Home Assistant, say) can be given
/// a new id, keeping its placeholder, and removed.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn orphans_can_be_renamed_and_removed() {
    let tmp = tempfile::tempdir().unwrap();
    let s = start(tmp.path()).await;
    let owner = s.initial_token.clone().unwrap();
    let entry: runewatt_core::registry::EntityEntry = serde_json::from_value(json!({
        "id": "x1", "entity_id": "sensor.old_thing", "platform": "zwave_js", "unique_id": "9",
        "area_id": null, "config_entry_id": null, "device_id": null, "disabled_by": null, "entity_category": null,
        "hidden_by": null, "icon": null, "name": null, "original_name": "Old thing", "original_icon": null,
        "original_device_class": null, "translation_key": null, "unit_of_measurement": null,
        "created_at": "2026-01-01T00:00:00+00:00", "modified_at": "2026-01-01T00:00:00+00:00"
    }))
    .unwrap();
    s.runewatt.registries.entities.import(vec![entry]);
    let _ = s.runewatt.states.set(
        "sensor.old_thing".parse().unwrap(),
        "unavailable",
        json!({"restored": true, "friendly_name": "Old thing"}).as_object().unwrap().clone(),
        Default::default(),
    );
    let mut ws = Client::connect(&s, &owner).await;
    ws.ok(json!({"type": "config/entity_registry/update", "entity_id": "sensor.old_thing",
                 "new_entity_id": "sensor.garage_temperature"}))
        .await;
    assert!(s.runewatt.states.get_str("sensor.old_thing").is_none());
    assert_eq!(s.runewatt.states.get_str("sensor.garage_temperature").unwrap().state, "unavailable");
    let e = ws
        .err(json!({"type": "config/entity_registry/update", "entity_id": "sensor.garage_temperature",
                          "new_entity_id": "light.garage"}))
        .await;
    assert_eq!(e, "invalid_format", "the domain stays");
    ws.ok(json!({"type": "config/entity_registry/remove", "entity_id": "sensor.garage_temperature"})).await;
    assert!(s.runewatt.states.get_str("sensor.garage_temperature").is_none());
    assert!(s.runewatt.registries.entities.get(&"sensor.garage_temperature".parse().unwrap()).is_none());
    s.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn vacuum_rooms_validate_permissions_maps_batches_and_persist() {
    use runewatt_core::{EntityId, registry::EntityRegistration};
    use std::sync::{Arc, Mutex};
    let tmp = tempfile::tempdir().unwrap();
    let s = start(tmp.path()).await;
    let owner = s.initial_token.clone().unwrap();
    let mut ws = Client::connect(&s, &owner).await;
    for name in ["Vacuum kitchen", "Vacuum hall", "Unmapped"] {
        ws.ok(json!({"type":"config/area_registry/create","name":name})).await;
    }
    let calls = Arc::new(Mutex::new(Vec::new()));
    let report = |id: &EntityId, state: &str, name: &str| {
        s.runewatt
            .states
            .set(
                id.clone(),
                state,
                json!({"supported_features":16384,"segments":{"1":name}}).as_object().unwrap().clone(),
                Default::default(),
            )
            .unwrap();
    };
    let one = s
        .runewatt
        .registries
        .entities
        .get_or_create(EntityRegistration {
            domain: "vacuum".into(),
            platform: "test".into(),
            unique_id: "one".into(),
            suggested_object_id: Some("one".into()),
            ..Default::default()
        })
        .unwrap()
        .entity_id;
    let two = s
        .runewatt
        .registries
        .entities
        .get_or_create(EntityRegistration {
            domain: "vacuum".into(),
            platform: "test".into(),
            unique_id: "two".into(),
            suggested_object_id: Some("two".into()),
            ..Default::default()
        })
        .unwrap()
        .entity_id;
    for id in [&one, &two] {
        let calls = calls.clone();
        let key = id.to_string();
        s.entity_router().claim(
            id.clone(),
            &key,
            Arc::new(move |call| {
                calls.lock().unwrap().push(call);
                Box::pin(async { Ok(None) })
            }),
        );
        report(id, "docked", "Kitchen");
    }
    let update = |id: &EntityId, area: &str, name: &str| json!({"type":"config/entity_registry/update","entity_id":id,"options_domain":"vacuum","options":{"area_mapping":{area:["1"]},"last_seen_segments":[{"id":"1","name":name}]}});
    let clean = |ids: Value, rooms: Value| json!({"type":"call_service","domain":"vacuum","service":"clean_area","target":{"entity_id":ids},"service_data":{"cleaning_area_id":rooms}});
    ws.ok(update(&one, "vacuum_kitchen", "Kitchen")).await;
    ws.ok(update(&two, "vacuum_hall", "Kitchen")).await;
    let original = s.runewatt.registries.entities.get(&one).unwrap().options;
    for bad in [
        update(&one, "missing", "Kitchen"),
        update(&one, "vacuum_kitchen", "Old map"),
        json!({"type":"config/entity_registry/update","entity_id":one,"options_domain":"vacuum","options":{"area_mapping":{"vacuum_kitchen":["1"],"vacuum_hall":["1"]},"last_seen_segments":[{"id":"1","name":"Kitchen"}]}}),
    ] {
        ws.err(bad).await;
    }
    let mut malformed = update(&one, "vacuum_kitchen", "Kitchen");
    malformed["options"]["last_seen_segments"] = json!([{"id":"unknown"}]);
    ws.err(malformed).await;
    assert_eq!(s.runewatt.registries.entities.get(&one).unwrap().options, original);
    let owner_id = s.auth.users().into_iter().find(|u| u.is_owner).unwrap().id;
    let (_, token) = s
        .auth
        .create_token_with(
            &owner_id,
            "reader",
            &ScopeSet::parse_all(&["states:read:*", "registry:read"]).unwrap(),
            TokenKind::User,
            None,
        )
        .unwrap();
    let mut reader = Client::connect(&s, &token).await;
    reader.err(update(&one, "vacuum_kitchen", "Kitchen")).await;
    reader.err(clean(json!(one), json!(["vacuum_kitchen"]))).await;
    for rooms in [json!([]), json!(["unmapped"]), json!(["vacuum_kitchen", "unmapped"])] {
        ws.err(clean(json!([one, two]), rooms)).await;
    }
    report(&two, "unavailable", "Kitchen");
    ws.err(clean(json!([one, two]), json!(["vacuum_kitchen", "vacuum_hall"]))).await;
    report(&two, "docked", "Bedroom");
    ws.err(clean(json!([one, two]), json!(["vacuum_kitchen", "vacuum_hall"]))).await;
    assert!(calls.lock().unwrap().is_empty());
    ws.ok(update(&two, "vacuum_hall", "Bedroom")).await;
    ws.ok(clean(json!([one, two]), json!(["vacuum_kitchen", "vacuum_hall", "vacuum_kitchen"]))).await;
    {
        let calls = calls.lock().unwrap();
        assert_eq!(calls.len(), 2);
        for call in calls.iter() {
            assert_eq!(call.service, "clean_segments");
            assert_eq!(call.targets().len(), 1);
            let id = call.targets()[0].as_str();
            assert_eq!(call.data["segments_by_entity"].as_object().unwrap().len(), 1);
            assert_eq!(call.data["segments_by_entity"][id], json!(["1"]));
            assert_eq!(
                call.data["expected_segments_by_entity"][id]["1"],
                if id == two.as_str() { "Bedroom" } else { "Kitchen" }
            );
        }
    }
    s.entity_router().claim(
        two.clone(),
        "failing",
        Arc::new(|_| Box::pin(async { Err(runewatt_core::ServiceError::Failed("lost ack".into())) })),
    );
    ws.err(clean(json!([one, two]), json!(["vacuum_kitchen", "vacuum_hall"]))).await;
    // A successful owner must not hide partial delivery to another owner.
    assert_eq!(calls.lock().unwrap().len(), 3);
    assert!(s.runewatt.services.as_json()["vacuum"].get("clean_segments").is_none());
    s.shutdown().await.unwrap();
    let restored = runewatt_core::Runewatt::load(tmp.path()).unwrap();
    assert_eq!(restored.registries.entities.get(&one).unwrap().options, original);
    let router = runewatt_server::entity_services::EntityServiceRouter::new(restored.clone());
    router.claim(
        one.clone(),
        "restored",
        Arc::new(|_| Box::pin(async { panic!("No fresh report; must not dispatch") })),
    );
    assert!(
        restored
            .services
            .call(
                "vacuum",
                "clean_area",
                json!({"cleaning_area_id":["vacuum_kitchen"]}).as_object().unwrap().clone(),
                Some(json!({"entity_id":one}).as_object().unwrap().clone()),
                runewatt_core::Context::new(),
                true
            )
            .await
            .is_err()
    );

    assert_eq!(
        restored.registries.entities.get(&two).unwrap().options["vacuum"]["last_seen_segments"],
        json!([{"id":"1","name":"Bedroom"}])
    );
}

/// Floors and labels: made, given to areas and entities, used as action targets, shown only as
/// far as a token may see, and taken off what had them when deleted.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn floors_and_labels_group_and_target_things() {
    let tmp = tempfile::tempdir().unwrap();
    let s = start(tmp.path()).await;
    let owner = s.initial_token.clone().unwrap();
    let mut ws = Client::connect(&s, &owner).await;

    let f = ws.ok(json!({"type": "config/floor_registry/create", "name": "Upstairs", "level": 1})).await;
    assert_eq!((&f["floor_id"], &f["level"]), (&json!("upstairs"), &json!(1)));
    assert_eq!(
        ws.err(json!({"type": "config/floor_registry/create", "name": "Sky", "level": 5000})).await,
        "invalid_format"
    );
    let l = ws.ok(json!({"type": "config/label_registry/create", "name": "Cozy", "color": "orange"})).await;
    assert_eq!(l["label_id"], "cozy");
    ws.ok(json!({"type": "config/area_registry/create", "name": "Bedroom", "floor_id": "upstairs"})).await;
    ws.ok(json!({"type": "config/area_registry/create", "name": "Den"})).await;
    let a = ws.ok(json!({"type": "config/area_registry/update", "area_id": "den", "labels": ["cozy"]})).await;
    assert_eq!(a["labels"], json!(["cozy"]));
    assert_eq!(
        ws.err(json!({"type": "config/area_registry/update", "area_id": "den", "floor_id": "attic"})).await,
        "not_found"
    );
    assert_eq!(
        ws.err(json!({"type": "config/area_registry/update", "area_id": "den", "labels": ["nope"]})).await,
        "not_found"
    );
    let e = ws
        .ok(json!({"type": "config/entity_registry/update", "entity_id": LAMP, "area_id": "bedroom", "labels": ["cozy"]}))
        .await;
    assert_eq!(e["entity_entry"]["labels"], json!(["cozy"]));
    assert_eq!(ws.ok(json!({"type": "config/floor_registry/list"})).await.as_array().unwrap().len(), 1);
    assert_eq!(ws.ok(json!({"type": "config/label_registry/list"})).await[0]["name"], "Cozy");

    // As action targets.
    assert_eq!(call(&s, &owner, "light.turn_off", json!({"floor_id": "upstairs"})).await, 200);
    assert_eq!(s.runewatt.states.get_str(LAMP).unwrap().state, "off");
    assert_eq!(call(&s, &owner, "light.turn_on", json!({"label_id": "cozy"})).await, 200);
    assert_eq!(s.runewatt.states.get_str(LAMP).unwrap().state, "on");

    // A token sees the floors and labels of what it may read, and can't change them.
    let owner_id = s.auth.users().into_iter().find(|u| u.is_owner).unwrap().id;
    let lamp_only = ScopeSet::parse_all(&[format!("states:read:{LAMP}")]).unwrap();
    let (_, lamp_token) = s.auth.create_token_with(&owner_id, "lamp", &lamp_only, TokenKind::User, None).unwrap();
    let mut lws = Client::connect(&s, &lamp_token).await;
    assert_eq!(lws.ok(json!({"type": "config/floor_registry/list"})).await[0]["floor_id"], "upstairs");
    assert_eq!(lws.ok(json!({"type": "config/label_registry/list"})).await[0]["label_id"], "cozy");
    lws.err(json!({"type": "config/label_registry/create", "name": "Mine"})).await;
    lws.err(json!({"type": "config/floor_registry/delete", "floor_id": "upstairs"})).await;
    let other = ScopeSet::parse_all(&["states:read:sensor.nothing_here".to_owned()]).unwrap();
    let (_, other_token) = s.auth.create_token_with(&owner_id, "other", &other, TokenKind::User, None).unwrap();
    let mut ows = Client::connect(&s, &other_token).await;
    assert_eq!(ows.ok(json!({"type": "config/floor_registry/list"})).await, json!([]));
    assert_eq!(ows.ok(json!({"type": "config/label_registry/list"})).await, json!([]));

    // Deleting a label takes it off everything; a floor's areas are left without one.
    ws.ok(json!({"type": "config/label_registry/delete", "label_id": "cozy"})).await;
    assert!(s.runewatt.registries.entities.get(&LAMP.parse().unwrap()).unwrap().labels.is_empty());
    assert!(s.runewatt.registries.areas.get("den").unwrap().labels.is_empty());
    s.shutdown().await.unwrap();

    // They're kept across a restart.
    let s = start(tmp.path()).await;
    assert_eq!(s.runewatt.registries.floors.get("upstairs").unwrap().level, Some(1));
    assert_eq!(s.runewatt.registries.areas.get("bedroom").unwrap().floor_id.as_deref(), Some("upstairs"));
    let mut ws = Client::connect(&s, &owner).await;
    ws.ok(json!({"type": "config/floor_registry/delete", "floor_id": "upstairs"})).await;
    assert_eq!(s.runewatt.registries.areas.get("bedroom").unwrap().floor_id, None);
    s.shutdown().await.unwrap();
}
