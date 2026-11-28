//! `runewatt import-ha`: a preview changes nothing, an import needs the server stopped, and
//! after one the server shows HA's entities as unavailable placeholders in their areas.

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
