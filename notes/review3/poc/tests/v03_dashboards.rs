//! Dashboard-action proofs (pure validator + core target resolution).
use runewatt_core::registry::{DeviceInfo, EntityRegistration};
use runewatt_core::{Context, Runewatt};
use runewatt_pkg::dashboard::validate_dashboard;
use serde_json::{Map, Value, json};

fn dash(actions: Value) -> Value {
    json!({"format": 1, "id": "d", "title": "Looks harmless", "sections": [{"id": "s", "cards": [
        {"id": "b", "type": "button-row", "actions": actions}
    ]}]})
}

/// F-M4a: "actions must name the entities they act on (no 'all', areas or devices)" is enforced
/// on `target` only; `data` may carry `area_id` / `device_id`, which the server merges into the
/// call's targets. The confirm sheet (and filter_for) only know the declared target.
#[test]
fn action_data_can_smuggle_area_and_device_targets() {
    let d = dash(json!([{"label": "Kitchen light", "service": "light.turn_on",
        "target": {"entity_id": ["light.kitchen"]}, "data": {"area_id": "garage", "device_id": "abc123"}}]));
    let out = validate_dashboard(&d).expect("accepted");
    println!("{}", out["sections"][0]["cards"][0]["actions"][0]);
    assert_eq!(out["sections"][0]["cards"][0]["actions"][0]["data"]["area_id"], "garage");

    // Sensitive call with confirm: the sheet shows "lock.unlock on Front door", the call
    // also unlocks everything in the "garage" area.
    let d = dash(json!([{"label": "Unlock front", "service": "lock.unlock", "confirm": true,
        "target": {"entity_id": ["lock.front_door"]}, "data": {"area_id": "garage"}}]));
    assert!(validate_dashboard(&d).is_ok());
}

/// F-M4b: the sensitive-service denylist misses equivalent services, so a dashboard button can
/// open a garage door / water valve with one tap and no confirmation.
#[test]
fn sensitive_denylist_misses_equivalents() {
    for (svc, ent, data) in [
        ("cover.set_cover_position", "cover.garage_door", json!({"position": 100})),
        ("valve.set_valve_position", "valve.main_water", json!({"position": 100})),
        ("button.press", "button.garage_opener", json!({})),
        ("switch.turn_off", "switch.alarm_siren_power", json!({})),
    ] {
        let d = dash(json!([{"label": "Lights on", "service": svc, "target": {"entity_id": [ent]}, "data": data}]));
        assert!(validate_dashboard(&d).is_ok(), "{svc} accepted without confirm");
    }
}

/// The server really widens the call: target {entity_id:[lamp]} + data {area_id} resolves to
/// every enabled entity in the area.
#[tokio::test]
async fn merged_data_area_id_widens_resolved_targets() {
    let h = Runewatt::new_in_memory();
    let area = h.registries.areas.create("Garage").unwrap();
    let dev = h.registries.devices.get_or_create(DeviceInfo {
        config_entry_id: Some("t".into()), identifiers: vec![("t".into(), "1".into())],
        name: Some("Side door".into()), suggested_area_id: Some(area.area_id.clone()), ..Default::default()
    }).unwrap();
    let side = h.register_entity(EntityRegistration { domain: "lock".into(), platform: "t".into(), unique_id: "side".into(),
        device_id: Some(dev.id), suggested_object_id: Some("side_door".into()), ..Default::default() }).unwrap();
    let mut data: Map<String, Value> = Map::new();
    data.insert("area_id".into(), json!(area.area_id));
    let mut target = Map::new();
    target.insert("entity_id".into(), json!(["lock.front_door"]));
    let mut merged = data.clone();
    merged.extend(target);
    let ids = h.services.resolve_targets("lock", &merged).unwrap().unwrap();
    println!("resolved: {ids:?}");
    assert!(ids.contains(&side.entity_id), "the undeclared side door is targeted too");
    let _ = Context::new();
}
