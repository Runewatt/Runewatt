//! Importing from Home Assistant: from the web app into the running server (a preview changes
//! nothing, an import shows up at once), and with `runewatt import-ha` (a preview changes nothing,
//! an import needs the server stopped). Either way the server then shows HA's entities as
//! unavailable placeholders in their areas, with HA's automations (turned off), scripts and scenes.

use runewatt_server::ha_import;
use runewatt_server::plugins::PluginOptions;
use runewatt_server::{Server, ServerOptions};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::Path;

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

fn write(dir: &Path, key: &str, data: Value) {
    let s = dir.join(".storage");
    std::fs::create_dir_all(&s).unwrap();
    let body = json!({"version": 1, "minor_version": 1, "key": key, "data": data});
    std::fs::write(s.join(key), serde_json::to_vec(&body).unwrap()).unwrap();
}

fn ha_setup(dir: &Path) {
    write(
        dir,
        "core.area_registry",
        json!({"areas": [{"area_id": "kitchen", "name": "Kitchen", "icon": "mdi:stove",
                          "created_at": "2025-01-01T00:00:00+00:00", "modified_at": "2025-01-01T00:00:00+00:00"}]}),
    );
    write(
        dir,
        "core.device_registry",
        json!({"devices": [{"id": "dev1", "area_id": "kitchen", "config_entries": ["ce1"],
                            "identifiers": [["hue", "abc"]], "name": "Kitchen Light"}], "deleted_devices": []}),
    );
    write(
        dir,
        "core.entity_registry",
        json!({"entities": [
            {"id": "e1", "entity_id": "light.kitchen", "platform": "hue", "unique_id": "abc-light",
             "device_id": "dev1", "has_entity_name": true, "original_name": null, "supported_features": 0},
            {"id": "e2", "entity_id": "sensor.kitchen_temperature", "platform": "hue", "unique_id": "abc-temp",
             "device_id": "dev1", "has_entity_name": true, "original_name": "Temperature",
             "unit_of_measurement": "°C", "original_device_class": "temperature"}
        ], "deleted_entities": []}),
    );
}

/// Every file under `dir` with its contents, to see that nothing changed.
fn snapshot(dir: &Path) -> BTreeMap<String, Vec<u8>> {
    let mut out = BTreeMap::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else if !p.ends_with(runewatt_server::dir_lock::LOCK_FILE) {
                out.insert(p.strip_prefix(dir).unwrap().display().to_string(), std::fs::read(&p).unwrap());
            }
        }
    }
    out
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_imported_setup_shows_up_unavailable_until_its_integration_starts() {
    let tmp = tempfile::tempdir().unwrap();
    let (ha, config) = (tmp.path().join("ha"), tmp.path().join("config"));
    ha_setup(&ha);
    start(&config).await.shutdown().await.unwrap();

    // A preview changes nothing, here or in HA's folder.
    let (before, ha_before) = (snapshot(&config), snapshot(&ha));
    let r = ha_import::preview(&ha, &config).unwrap();
    assert_eq!((r.areas.len(), r.devices.len(), r.entities.len(), r.states), (1, 1, 2, 2));
    assert_eq!(snapshot(&config), before);

    // Not while the server runs.
    let s = start(&config).await;
    let e = ha_import::apply(&ha, &config).unwrap_err();
    assert!(e.to_string().contains("stop it first"), "{e}");
    s.shutdown().await.unwrap();

    let r = ha_import::apply(&ha, &config).unwrap();
    assert_eq!((r.areas.len(), r.devices.len(), r.entities.len(), r.states), (1, 1, 2, 2));
    assert_eq!(snapshot(&ha), ha_before, "HA's folder is only read");

    let s = start(&config).await;
    let light = s.runewatt.states.get(&"light.kitchen".parse().unwrap()).expect("a placeholder");
    assert_eq!(light.state, "unavailable");
    assert_eq!(light.attributes["restored"], true);
    assert_eq!(light.attributes["friendly_name"], "Kitchen Light");
    let temp = s.runewatt.states.get(&"sensor.kitchen_temperature".parse().unwrap()).unwrap();
    assert_eq!(temp.attributes["friendly_name"], "Kitchen Light Temperature");
    assert_eq!(temp.attributes["unit_of_measurement"], "°C");
    let dev = s.runewatt.registries.devices.get("dev1").unwrap();
    assert_eq!(dev.area_id.as_deref(), Some("kitchen"));
    assert_eq!(s.runewatt.registries.areas.get("kitchen").unwrap().icon.as_deref(), Some("mdi:stove"));
    s.shutdown().await.unwrap();

    // The placeholders outlive another restart, and a second import adds nothing.
    let r = ha_import::apply(&ha, &config).unwrap();
    assert!(r.areas.is_empty() && r.devices.is_empty() && r.entities.is_empty() && r.states == 0, "{r:?}");
    let s = start(&config).await;
    assert_eq!(s.runewatt.states.get(&"light.kitchen".parse().unwrap()).unwrap().state, "unavailable");
    s.shutdown().await.unwrap();
}

const AUTOMATIONS: &str = "- id: '1700000000000'
  alias: Wake up
  description: ''
  trigger:
  - platform: time
    at: 07:30:00
  condition: []
  action:
  - service: light.turn_on
    target:
      entity_id: light.kitchen
    data:
      brightness_pct: 40
  mode: single
- id: '1700000000002'
  alias: Broken one
  trigger:
  - platform: nonsense
  action: []
- id: '1700000000003'
  alias: Alarm code
  trigger:
  - platform: state
    entity_id: light.kitchen
    to: 'on'
  action:
  - service: light.turn_off
    data:
      code: !secret alarm_code
";

const SCRIPTS: &str = "dim:
  alias: Dim the kitchen
  sequence:
  - service: light.turn_on
    target:
      entity_id: light.kitchen
    data:
      brightness: 20
  mode: single
turn_on:
  alias: Bad id
  sequence: []
";

const SCENES: &str = "- id: '1700000000001'
  name: Movie night
  icon: mdi:movie
  entities:
    light.kitchen:
      state: 'on'
      brightness: 40
      friendly_name: Kitchen Light
";

fn owner(dir: &Path) -> String {
    std::fs::read_to_string(dir.join(runewatt_server::INITIAL_TOKEN_FILE)).unwrap().trim().to_owned()
}

async fn get(s: &Server, token: &str, path: &str) -> Value {
    let url = format!("http://{}{path}", s.local_addr);
    reqwest::Client::new().get(url).bearer_auth(token).send().await.unwrap().json().await.unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn automations_scripts_and_scenes_come_over() {
    let tmp = tempfile::tempdir().unwrap();
    let (ha, config) = (tmp.path().join("ha"), tmp.path().join("config"));
    ha_setup(&ha);
    // The entities HA made for the automation and the scene, named after them.
    let mut reg: Value =
        serde_json::from_slice(&std::fs::read(ha.join(".storage/core.entity_registry")).unwrap()).unwrap();
    let ents = reg["data"]["entities"].as_array_mut().unwrap();
    ents.push(
        json!({"id": "e3", "entity_id": "automation.wake_up", "platform": "automation", "unique_id": "1700000000000"}),
    );
    ents.push(json!({"id": "e4", "entity_id": "scene.movie_night", "platform": "homeassistant", "unique_id": "1700000000001"}));
    std::fs::write(ha.join(".storage/core.entity_registry"), serde_json::to_vec(&reg).unwrap()).unwrap();
    std::fs::write(ha.join("automations.yaml"), AUTOMATIONS).unwrap();
    std::fs::write(ha.join("scripts.yaml"), SCRIPTS).unwrap();
    std::fs::write(ha.join("scenes.yaml"), SCENES).unwrap();
    start(&config).await.shutdown().await.unwrap();

    let before = snapshot(&config);
    let preview = ha_import::preview(&ha, &config).unwrap();
    assert_eq!(snapshot(&config), before, "a preview changes nothing");
    let r = ha_import::apply(&ha, &config).unwrap();
    for r in [&preview, &r] {
        assert_eq!((r.found_automations, r.found_scripts, r.found_scenes), (3, 2, 1));
        // Named as HA's entity is; the broken one kept as a draft under HA's id.
        assert_eq!(r.automations, ["wake_up", "1700000000002"]);
        assert_eq!(r.automation_drafts, ["1700000000002"]);
        assert_eq!(r.scripts, ["dim"]);
        assert_eq!(r.scenes, ["movie_night"]);
        let left: Vec<(&str, &str)> = r.skipped.iter().map(|s| (s.kind, s.what.as_str())).collect();
        assert!(left.contains(&("automation", "Alarm code")), "{left:?}");
        assert!(left.contains(&("script", "Bad id")), "{left:?}");
        let secret = r.skipped.iter().find(|s| s.what == "Alarm code").unwrap();
        assert!(secret.why.contains("!secret"), "{}", secret.why);
    }

    let s = start(&config).await;
    let token = owner(&config);
    let list = get(&s, &token, "/api/runewatt/automations").await;
    let by_id = |id: &str| list.as_array().unwrap().iter().find(|a| a["id"] == id).cloned().unwrap();
    let wake = by_id("wake_up");
    assert_eq!((wake["enabled"].clone(), wake["live"].clone()), (json!(false), json!(true)), "{wake}");
    assert_eq!(wake["alias"], "Wake up");
    let broken = by_id("1700000000002");
    assert_eq!((broken["live"].clone(), broken["pending"].clone()), (json!(false), json!(true)), "{broken}");
    let script = s.runewatt.states.get(&"script.dim".parse().unwrap()).expect("the script");
    assert_eq!(script.state, "off");
    assert_eq!(script.attributes["friendly_name"], "Dim the kitchen");
    let scene = s.runewatt.states.get(&"scene.movie_night".parse().unwrap()).expect("the scene");
    assert_eq!(scene.state, "unknown");
    assert_eq!(scene.attributes["entity_id"], json!(["light.kitchen"]));
    let saved = get(&s, &token, "/api/runewatt/scenes/movie_night").await;
    assert!(saved["scopes"].as_array().unwrap().contains(&json!("services:call:light.turn_on")), "{saved}");
    s.shutdown().await.unwrap();

    // Again: nothing new, nothing changed.
    let r = ha_import::apply(&ha, &config).unwrap();
    assert!(r.automations.is_empty() && r.scripts.is_empty() && r.scenes.is_empty(), "{r:?}");
    let again = |kind: &str| r.skipped.iter().filter(|s| s.kind == kind && s.why == "already here").count();
    assert_eq!((again("automation"), again("script"), again("scene")), (2, 1, 1), "{:?}", r.skipped);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn unreadable_automations_here_stop_the_import_without_saving_over_them() {
    let tmp = tempfile::tempdir().unwrap();
    let (ha, config) = (tmp.path().join("ha"), tmp.path().join("config"));
    ha_setup(&ha);
    std::fs::write(ha.join("automations.yaml"), AUTOMATIONS).unwrap();
    start(&config).await.shutdown().await.unwrap();
    let file = config.join(".storage").join("runewatt.automations");
    let _ = std::fs::remove_file(&file);
    std::fs::create_dir_all(&file).unwrap();
    let e = ha_import::apply(&ha, &config).unwrap_err();
    assert!(e.to_string().contains("automations already here"), "{e:#}");
    assert!(file.is_dir(), "nothing saved in its place");
    // A damaged YAML file in HA's folder is reported, not fatal.
    std::fs::remove_dir(&file).unwrap();
    std::fs::write(ha.join("automations.yaml"), "- id: x\n  alias: [unclosed\n").unwrap();
    let r = ha_import::apply(&ha, &config).unwrap();
    assert!(r.skipped.iter().any(|s| s.kind == "file" && s.what == "automations.yaml"), "{:?}", r.skipped);
}

/// What the web app sends: the files of HA's folder by path, as text.
fn files_of(ha: &Path) -> Value {
    let mut files = serde_json::Map::new();
    for (path, bytes) in snapshot(ha) {
        files.insert(path.replace('\\', "/"), json!(String::from_utf8(bytes).unwrap()));
    }
    Value::Object(files)
}

async fn post_import(s: &Server, token: &str, files: &Value, apply: bool) -> (u16, Value) {
    let url = format!("http://{}/api/runewatt/import_ha", s.local_addr);
    let r = reqwest::Client::new()
        .post(url)
        .bearer_auth(token)
        .json(&json!({"files": files, "apply": apply}))
        .send()
        .await
        .unwrap();
    (r.status().as_u16(), r.json().await.unwrap_or(Value::Null))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_web_app_imports_into_the_running_server() {
    let tmp = tempfile::tempdir().unwrap();
    let (ha, config) = (tmp.path().join("ha"), tmp.path().join("config"));
    ha_setup(&ha);
    write(&ha, "input_boolean", json!({"items": [{"id": "guest_mode", "name": "Guest mode"}]}));
    std::fs::write(ha.join("automations.yaml"), AUTOMATIONS).unwrap();
    std::fs::write(ha.join("scripts.yaml"), SCRIPTS).unwrap();
    std::fs::write(ha.join("scenes.yaml"), SCENES).unwrap();
    // Never wanted, so never kept even for a moment.
    std::fs::write(ha.join("secrets.yaml"), "alarm_code: '1234'\n").unwrap();
    let files = files_of(&ha);

    let s = start(&config).await;
    let token = owner(&config);
    let light: runewatt_core::EntityId = "light.kitchen".parse().unwrap();

    let (code, _) = post_import(&s, "not-a-token", &files, true).await;
    assert_eq!(code, 401);

    // A preview says what would come and changes nothing.
    let before = stores(&config);
    let (code, body) = post_import(&s, &token, &files, false).await;
    assert_eq!(code, 200, "{body}");
    let r = &body["report"];
    assert_eq!(body["applied"], false);
    assert_eq!(r["entities"].as_array().unwrap().len(), 2, "{r}");
    assert_eq!(r["helpers"], json!(["input_boolean.guest_mode"]));
    assert_eq!(r["automations"], json!(["1700000000000", "1700000000002"]));
    assert_eq!(r["scripts"], json!(["dim"]));
    assert_eq!(r["scenes"], json!(["movie_night"]));
    assert!(s.runewatt.states.get(&light).is_none());
    assert!(s.runewatt.registries.entities.get(&light).is_none());
    assert!(s.runewatt.states.get(&"input_boolean.guest_mode".parse().unwrap()).is_none());
    assert_eq!(get(&s, &token, "/api/runewatt/automations").await, json!([]));
    assert_eq!(stores(&config), before, "a preview changes nothing");

    // Applied: everything is there at once, without a restart.
    let (code, body) = post_import(&s, &token, &files, true).await;
    assert_eq!(code, 200, "{body}");
    assert_eq!(body["applied"], true);
    assert_eq!(body["report"]["scripts"], json!(["dim"]));
    let placeholder = s.runewatt.states.get(&light).expect("a placeholder");
    assert_eq!(placeholder.state, "unavailable");
    assert_eq!(placeholder.attributes["friendly_name"], "Kitchen Light");
    assert_eq!(s.runewatt.registries.areas.get("kitchen").unwrap().icon.as_deref(), Some("mdi:stove"));
    assert_eq!(s.runewatt.states.get(&"input_boolean.guest_mode".parse().unwrap()).unwrap().state, "off");
    assert_eq!(s.runewatt.states.get(&"script.dim".parse().unwrap()).unwrap().state, "off");
    assert!(s.runewatt.states.get(&"scene.movie_night".parse().unwrap()).is_some());
    let autos = get(&s, &token, "/api/runewatt/automations").await;
    let wake = autos.as_array().unwrap().iter().find(|a| a["id"] == "1700000000000").cloned().expect("{autos}");
    assert_eq!(wake["enabled"], false, "HA's automations come over turned off");
    let leftovers: Vec<_> = std::fs::read_dir(&config)
        .unwrap()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with(".import-ha-"))
        .collect();
    assert!(leftovers.is_empty(), "the uploaded files are cleaned up");

    // Again: nothing new.
    let (_, body) = post_import(&s, &token, &files, true).await;
    let r = &body["report"];
    for k in ["areas", "devices", "entities", "helpers", "automations", "scripts", "scenes"] {
        assert_eq!(r[k], json!([]), "{k}: {r}");
    }
    s.shutdown().await.unwrap();

    // And it all outlives a restart.
    let s = start(&config).await;
    assert_eq!(s.runewatt.states.get(&light).unwrap().state, "unavailable");
    assert!(s.runewatt.states.get(&"input_boolean.guest_mode".parse().unwrap()).is_some());
    assert!(s.runewatt.states.get(&"script.dim".parse().unwrap()).is_some());
    s.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_web_app_import_takes_only_the_files_it_needs() {
    let mut files = serde_json::Map::new();
    files.insert("secrets.yaml".into(), json!("a: 1"));
    files.insert("../escape".into(), json!("x"));
    files.insert(".storage/../../escape".into(), json!("x"));
    files.insert("./automations.yaml".into(), json!("[]"));
    let tmp = tempfile::tempdir().unwrap();
    let dir = ha_import::unpack(&files, tmp.path()).unwrap();
    let kept: Vec<String> = snapshot(dir.path()).into_keys().map(|p| p.replace('\\', "/")).collect();
    assert_eq!(kept, ["automations.yaml"]);
    assert!(!tmp.path().join("escape").exists() && !tmp.path().parent().unwrap().join("escape").exists());
}

/// The files an import writes to (a running server keeps writing others, such as its tokens').
fn stores(dir: &Path) -> BTreeMap<String, Vec<u8>> {
    let mut all = snapshot(dir);
    all.retain(|p, _| {
        let name = Path::new(p).file_name().unwrap().to_string_lossy().into_owned();
        name.starts_with("core.") && name != "core.restore_state"
            || ["runewatt.automations", "runewatt.scripts", "runewatt.scenes"].contains(&name.as_str())
            || runewatt_server::helpers::DOMAINS.contains(&name.as_str())
    });
    all
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn files_left_by_an_interrupted_web_import_are_removed_at_start() {
    let tmp = tempfile::tempdir().unwrap();
    let left = tmp.path().join(".import-ha-abc123").join(".storage");
    std::fs::create_dir_all(&left).unwrap();
    std::fs::write(left.join("core.entity_registry"), "{}").unwrap();
    let s = start(tmp.path()).await;
    assert!(!tmp.path().join(".import-ha-abc123").exists());
    s.shutdown().await.unwrap();
}
