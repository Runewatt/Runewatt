//! Tests for the Home Assistant import.

use super::*;

fn write(dir: &Path, key: &str, data: Value) {
    let s = dir.join(".storage");
    std::fs::create_dir_all(&s).unwrap();
    let body = json!({"version": 1, "minor_version": 1, "key": key, "data": data});
    std::fs::write(s.join(key), serde_json::to_vec_pretty(&body).unwrap()).unwrap();
}

/// A small HA setup in the shapes older and newer HA versions write.
fn ha(dir: &Path) {
    write(
        dir,
        "core.area_registry",
        json!({"areas": [
            {"id": "kitchen", "area_id": "kitchen", "name": "Kitchen", "aliases": [], "icon": "mdi:stove"},
            {"area_id": "living_room", "name": "Living Room", "created_at": "2025-01-01T00:00:00+00:00",
             "modified_at": "2025-01-01T00:00:00+00:00", "floor_id": "ground"},
            {"area_id": 7, "name": "Broken"}
        ]}),
    );
    write(
        dir,
        "core.device_registry",
        json!({"devices": [
            {"id": "dev1", "area_id": "kitchen", "config_entries": ["ce1"], "identifiers": [["hue", "abc"]],
             "connections": [], "manufacturer": "Signify", "model": "Bulb", "name": "Kitchen Light",
             "name_by_user": null, "via_device_id": "bridge", "disabled_by": null, "entry_type": null},
            {"id": "bridge", "config_entries": ["ce1"], "identifiers": [["hue", "bridge"]], "name": "Hue Bridge"}
        ], "deleted_devices": []}),
    );
    write(
        dir,
        "core.entity_registry",
        json!({"entities": [
            {"id": "e1", "entity_id": "light.kitchen", "platform": "hue", "unique_id": "abc-light",
             "device_id": "dev1", "has_entity_name": true, "original_name": null, "config_entry_id": "ce1"},
            {"id": "e2", "entity_id": "sensor.kitchen_temperature", "platform": "hue", "unique_id": "abc-temp",
             "device_id": "dev1", "has_entity_name": true, "original_name": "Temperature",
             "unit_of_measurement": "°C", "original_device_class": "temperature", "area_id": "living_room"},
            {"id": "e3", "entity_id": "input_boolean.guest_mode", "platform": "input_boolean",
             "unique_id": "guest_mode", "name": "Guest mode", "icon": "mdi:account"},
            {"id": "e4", "entity_id": "switch.old", "platform": "zwave", "unique_id": "9",
             "disabled_by": "user"},
            {"id": "e5", "entity_id": "not an entity id", "platform": "x", "unique_id": "1"}
        ], "deleted_entities": []}),
    );
    write(
        dir,
        "core.restore_state",
        json!([{"state": {"entity_id": "input_boolean.guest_mode", "state": "on",
                 "attributes": {"friendly_name": "Guest mode", "icon": "mdi:account"},
                 "last_changed": "2026-11-01T10:00:00+00:00", "last_updated": "2026-11-01T10:00:00+00:00",
                 "context": {"id": "01J", "parent_id": null, "user_id": null}},
                "extra_data": null, "last_seen": "2026-11-27T10:00:00+00:00"}]),
    );
}

#[test]
fn reads_older_and_newer_shapes_and_lists_what_it_cant() {
    let tmp = tempfile::tempdir().unwrap();
    ha(tmp.path());
    let src = read(tmp.path()).unwrap();
    assert_eq!(src.areas.len(), 2);
    assert_eq!(src.devices.len(), 2);
    assert_eq!(src.devices[0].parent_device_id.as_deref(), Some("bridge"));
    assert_eq!(src.entities.len(), 4);
    assert!(src.states.contains_key("input_boolean.guest_mode"));
    let skipped: Vec<_> = src.skipped.iter().map(|s| (s.kind, s.what.as_str())).collect();
    assert_eq!(skipped, [("area", "Broken"), ("entity", "not an entity id")]);
}

#[test]
fn no_storage_folder_is_an_error() {
    let tmp = tempfile::tempdir().unwrap();
    assert!(read(tmp.path()).is_err());
    std::fs::create_dir(tmp.path().join(".storage")).unwrap();
    assert!(read(tmp.path()).is_err(), "no registries at all");
}

#[test]
fn imports_with_placeholders_and_a_second_run_adds_nothing() {
    let tmp = tempfile::tempdir().unwrap();
    ha(tmp.path());
    let rw = Runewatt::new_in_memory();
    rw.registries.areas.get_or_create("living room").unwrap();
    let (r, states) = import_into(&rw, read(tmp.path()).unwrap());
    assert_eq!(r.found, (2, 2, 4));
    assert_eq!(r.areas, ["kitchen"], "Living Room is already here");
    assert_eq!(r.devices.len(), 2);
    assert_eq!(r.entities.len(), 4);
    assert_eq!(r.platforms.get("hue"), Some(&2));
    // The sensor's area is the Living Room already here.
    let here = rw.registries.areas.list().into_iter().find(|a| a.name == "living room").unwrap();
    let temp = rw.registries.entities.get(&"sensor.kitchen_temperature".parse().unwrap()).unwrap();
    assert_eq!(temp.area_id.as_deref(), Some(here.area_id.as_str()));
    assert_eq!(temp.config_entry_id, None);
    // Placeholders: not for the disabled switch; HA's own state for guest mode.
    assert_eq!((r.states, r.states_from_ha), (3, 1));
    let by_id: HashMap<&str, &Value> =
        states.iter().map(|v| (v["state"]["entity_id"].as_str().unwrap(), &v["state"])).collect();
    assert_eq!(by_id["input_boolean.guest_mode"]["state"], "on");
    assert_eq!(by_id["light.kitchen"]["attributes"]["friendly_name"], "Kitchen Light");
    let t = &by_id["sensor.kitchen_temperature"]["attributes"];
    assert_eq!(t["friendly_name"], "Kitchen Light Temperature");
    assert_eq!(t["unit_of_measurement"], "°C");
    assert_eq!(t["device_class"], "temperature");

    let (again, states) = import_into(&rw, read(tmp.path()).unwrap());
    assert!(again.areas.is_empty() && again.devices.is_empty() && again.entities.is_empty());
    assert!(states.is_empty());
}

#[test]
fn floors_and_labels_come_over_and_match_ones_here() {
    let tmp = tempfile::tempdir().unwrap();
    ha(tmp.path());
    write(
        tmp.path(),
        "core.floor_registry",
        json!({"floors": [
            {"floor_id": "ground", "name": "Ground", "aliases": [], "icon": null, "level": 0},
            {"floor_id": "loft", "name": "Loft", "level": 2}
        ]}),
    );
    write(
        tmp.path(),
        "core.label_registry",
        json!({"labels": [
            {"label_id": "cozy", "name": "Cozy", "color": "orange", "icon": null, "description": null},
            {"label_id": "kids", "name": "Kids"},
            {"label_id": 3}
        ]}),
    );
    // The entity has a label HA lists, one it doesn't, and one that's already here by name.
    let reg = tmp.path().join(".storage/core.entity_registry");
    let mut data: Value = serde_json::from_str(&std::fs::read_to_string(&reg).unwrap()).unwrap();
    data["data"]["entities"][0]["labels"] = json!(["cozy", "gone", "kids"]);
    std::fs::write(&reg, data.to_string()).unwrap();

    let rw = Runewatt::new_in_memory();
    let mine = rw.registries.labels.create("KIDS", Default::default()).unwrap();
    let src = read(tmp.path()).unwrap();
    assert_eq!((src.floors.len(), src.labels.len()), (2, 2));
    assert!(src.skipped.iter().any(|s| s.kind == "label"), "the label without a name or id");
    let (r, _) = import_into(&rw, src);
    assert_eq!(r.floors, ["ground", "loft"]);
    assert_eq!(r.labels, ["cozy"]);
    assert_eq!((r.found_floors, r.found_labels), (2, 2));
    assert_eq!(r.to_json()["found"]["floors"], 2);
    assert_eq!(r.to_json()["labels"], json!(["cozy"]));
    assert_eq!(rw.registries.floors.get("loft").unwrap().level, Some(2));
    assert_eq!(rw.registries.labels.get("cozy").unwrap().color.as_deref(), Some("orange"));
    // The living room keeps its floor; the light's labels point at the ones here.
    assert_eq!(rw.registries.areas.get("living_room").unwrap().floor_id.as_deref(), Some("ground"));
    let light = rw.registries.entities.get(&"light.kitchen".parse().unwrap()).unwrap();
    assert_eq!(light.labels, ["cozy".to_owned(), mine.label_id]);

    let (again, _) = import_into(&rw, read(tmp.path()).unwrap());
    assert!(again.floors.is_empty() && again.labels.is_empty());
}

#[test]
fn what_is_already_here_wins() {
    let tmp = tempfile::tempdir().unwrap();
    ha(tmp.path());
    let rw = Runewatt::new_in_memory();
    // A Hue light this server already has, under another id.
    let dev = rw
        .registries
        .devices
        .get_or_create(runewatt_core::registry::DeviceInfo {
            identifiers: vec![("hue".into(), "abc".into())],
            name: Some("Mine".into()),
            ..Default::default()
        })
        .unwrap();
    let (r, _) = import_into(&rw, read(tmp.path()).unwrap());
    assert_eq!(r.devices, ["bridge"]);
    let light = rw.registries.entities.get(&"light.kitchen".parse().unwrap()).unwrap();
    assert_eq!(light.device_id.as_deref(), Some(dev.id.as_str()), "points at the device already here");
}

/// What the web app sends is held to a number of files and to sizes, with a clear refusal,
/// and files the import doesn't read aren't kept.
#[test]
fn uploads_are_held_to_a_count_and_sizes() {
    let parse = |v: Value| serde_json::from_value::<ImportRequest>(v);
    let many: Map<String, Value> = (0..=MAX_UPLOAD_FILES).map(|i| (format!("f{i}"), json!(""))).collect();
    let e = parse(json!({"files": many})).err().unwrap();
    assert!(e.to_string().contains("more than 256 files"), "{e}");
    let r = parse(json!({"files": {"automations.yaml": "[]", "secrets.yaml": "x: y", "junk": [[1]]}, "apply": true}))
        .unwrap();
    assert!(r.apply && r.from.is_none());
    assert_eq!(r.files.0.keys().collect::<Vec<_>>(), ["automations.yaml"]);
    assert!(parse(json!({"files": {"scenes.yaml": 1}})).is_err(), "a file is text");
    assert!(matches!(parse(json!({"from": "bridge"})).unwrap().from, Some(FromHa::Bridge)));
    let r = parse(json!({"from": {"url": "http://ha:8123", "token": "t", "other": {"deep": [1]}}})).unwrap();
    assert!(matches!(r.from, Some(FromHa::Running { url, token }) if url == "http://ha:8123" && token == "t"));
    assert!(parse(json!({"from": "elsewhere"})).is_err());
    assert!(parse(json!({"files": null, "from": null})).unwrap().files.0.is_empty());

    let mut total = 0;
    let e = check_size("a", (MAX_FILE_BYTES + 1) as usize, &mut total).unwrap_err();
    assert!(e.to_string().contains("more than the 128 MiB a file may be"), "{e}");
    check_size("a", (MAX_FILE_BYTES - 1) as usize, &mut total).unwrap();
    check_size("b", (MAX_FILE_BYTES - 1) as usize, &mut total).unwrap();
    let e = check_size("c", 4, &mut total).unwrap_err();
    assert!(e.to_string().contains("more than the 256 MiB an import takes"), "{e}");
}

/// Every value in every HA file, swapped one at a time for a value of the wrong type, and
/// every file cut short: the import reads what it can and never panics.
#[test]
fn damaged_files_never_stop_the_import() {
    let tmp = tempfile::tempdir().unwrap();
    ha(tmp.path());
    let storage = tmp.path().join(".storage");
    let swaps = [
        Value::Null,
        json!(0),
        json!(-1),
        json!(1e300),
        json!(""),
        json!("x".repeat(10_000)),
        json!([]),
        json!({}),
        json!(true),
        json!([["a"]]),
    ];
    let run = || {
        if let Ok(src) = read(tmp.path()) {
            import_into(&Runewatt::new_in_memory(), src);
        }
    };
    let mut runs = 0;
    for key in ["core.area_registry", "core.device_registry", "core.entity_registry", "core.restore_state"] {
        let path = storage.join(key);
        let original = std::fs::read(&path).unwrap();
        let doc: Value = serde_json::from_slice(&original).unwrap();
        let mut pointers = Vec::new();
        let mut stack = vec![(String::new(), &doc)];
        while let Some((at, v)) = stack.pop() {
            match v {
                Value::Object(m) => stack.extend(m.iter().map(|(k, v)| (format!("{at}/{k}"), v))),
                Value::Array(a) => stack.extend(a.iter().enumerate().map(|(i, v)| (format!("{at}/{i}"), v))),
                _ => {}
            }
            pointers.push(at);
        }
        for at in &pointers {
            for swap in &swaps {
                let mut d = doc.clone();
                *d.pointer_mut(at).unwrap() = swap.clone();
                std::fs::write(&path, serde_json::to_vec(&d).unwrap()).unwrap();
                run();
                runs += 1;
            }
        }
        for cut in [0, 1, original.len() / 3, original.len() / 2, original.len() - 1] {
            std::fs::write(&path, &original[..cut]).unwrap();
            run();
            runs += 1;
        }
        std::fs::write(&path, b"\xff\xfe not json").unwrap();
        run();
        std::fs::remove_file(&path).unwrap();
        run();
        std::fs::write(&path, &original).unwrap();
    }
    assert!(runs > 500, "{runs}");
}

#[test]
fn unreadable_saved_states_dont_stop_the_import() {
    let tmp = tempfile::tempdir().unwrap();
    let (ha_dir, config) = (tmp.path().join("ha"), tmp.path().join("config"));
    ha(&ha_dir);
    let storage = config.join(".storage");
    std::fs::create_dir_all(&storage).unwrap();
    std::fs::write(storage.join(restore::STORAGE_KEY), b"{ truncated").unwrap();
    let r = apply(&ha_dir, &config).unwrap();
    assert_eq!(r.states, 3);
    let saved: Value = serde_json::from_slice(&std::fs::read(storage.join(restore::STORAGE_KEY)).unwrap()).unwrap();
    assert_eq!(saved["data"].as_array().unwrap().len(), 3);
}
