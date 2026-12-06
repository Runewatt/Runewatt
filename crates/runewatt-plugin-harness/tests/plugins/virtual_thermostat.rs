//! Contract 0.2 behavior through the reference example: named timers, entity-filtered
//! subscriptions, and live reconfiguration (`handlers.on-config-changed`).

use runewatt_harness::*;
use std::time::Duration;

fn thermostat(config: Value) -> Harness {
    let mut h = Harness::new("virtual-thermostat").config(config).build().unwrap();
    h.init().unwrap();
    h
}

#[test]
fn named_timer_drives_the_simulation() {
    let mut h = thermostat(json!({"name": "Den", "tick_ms": 1000, "ambient": 15}));
    assert_eq!(h.host().timers.keys().collect::<Vec<_>>(), ["poll"]);
    assert_eq!(h.host().timers["poll"].period_ms, Some(1000));
    h.advance(Duration::from_secs(5)).unwrap();
    assert!(h.timer_errors.is_empty(), "{:?}", h.timer_errors);
    let stats = h.call("virtual_thermostat.stats", &[], json!({})).unwrap().unwrap();
    assert_eq!(stats["ticks"], 5);
}

#[test]
fn subscription_is_filtered_to_the_configured_sensor() {
    let mut h = thermostat(json!({"name": "Den", "tick_ms": 1000, "outdoor_sensor": "sensor.outside"}));
    assert_eq!(h.host().subscriptions.get("state_changed"), Some(&vec!["sensor.outside".to_string()]));
    // Only the chosen sensor's changes reach the plugin.
    h.set_foreign("sensor.kitchen", "30", json!({})).unwrap();
    assert!(!h.event("state_changed", json!({"entity_id": "sensor.kitchen"})).unwrap());
    assert!(h.event("state_changed", json!({"entity_id": "sensor.outside", "new_state": {"state": "4"}})).unwrap());
}

#[test]
fn reconfigure_applies_live_and_renames_restart() {
    let mut h = thermostat(json!({"name": "Den", "tick_ms": 1000, "outdoor_sensor": "sensor.outside"}));
    h.call("climate.set_temperature", &["climate.den_thermostat"], json!({"temperature": 25})).unwrap();

    // New tick and a different sensor: applied in place (no restart, state kept).
    let live = h.reconfigure(json!({"name": "Den", "tick_ms": 250, "outdoor_sensor": "sensor.porch"})).unwrap();
    assert!(live, "the thermostat applies tick and sensor changes live");
    assert_eq!(h.host().timers["poll"].period_ms, Some(250));
    assert_eq!(h.host().subscriptions.get("state_changed"), Some(&vec!["sensor.porch".to_string()]));
    let stats = h.call("virtual_thermostat.stats", &[], json!({})).unwrap().unwrap();
    assert_eq!(stats["target"], 25.0);

    // Dropping the sensor unsubscribes.
    assert!(h.reconfigure(json!({"name": "Den", "tick_ms": 250})).unwrap());
    assert!(h.host().subscriptions.is_empty());

    // A rename changes entity ids, so the plugin answers `unsupported` and the host restarts it.
    assert!(!h.reconfigure(json!({"name": "Attic", "tick_ms": 250})).unwrap());
    assert!(h.entity_ids().iter().any(|e| e == "climate.attic_thermostat"), "{:?}", h.entity_ids());
}

#[test]
fn host_rejects_bad_config_before_the_plugin_sees_it() {
    let mut h = thermostat(json!({"name": "Den"}));
    let e = h.reconfigure(json!({"tick_ms": 5})).unwrap_err();
    assert!(e.contains("config rejected"), "{e}");
}

#[test]
fn out_of_range_is_a_typed_invalid_error() {
    let mut h = thermostat(json!({"name": "Den"}));
    let e = h.call("climate.set_temperature", &["climate.den_thermostat"], json!({"temperature": 99})).unwrap_err();
    assert_eq!(e, "invalid: Temperature 99 °C is out of range (7 to 30 °C).");
}

/// Entity names come from the translation files in the server language (docs/localization.md).
#[test]
fn entity_names_follow_the_server_language() {
    for (lang, sensor) in [
        ("en", "Den Temperature"),
        ("fr", "Den Température"),
        ("fr-CA", "Den Température"),
        ("de", "Den Temperatur"),
        ("ja", "Den 温度"),
        ("ko", "Den 온도"),
        ("zh-CN", "Den 温度"),
        ("nl", "Den Temperatuur"),
        ("sv", "Den Temperatur"),
        ("pl", "Den Temperatura"),
        ("fi", "Den Lämpötila"),
        ("hu", "Den Hőmérséklet"),
        // Not in the common dictionary: English.
        ("vi", "Den Temperature"),
    ] {
        let mut h = Harness::new("virtual-thermostat").config(json!({"name": "Den"})).language(lang).build().unwrap();
        h.init().unwrap();
        let id = h.find("sensor", "den_temperature");
        assert_eq!(h.state(&id).name.as_deref(), Some(sensor), "{lang}");
        let id = h.find("climate", "den_thermostat");
        let thermostat = match lang {
            "ja" => "Den サーモスタット",
            "ko" => "Den 온도 조절기",
            "zh-CN" => "Den 温控器",
            _ => "Den Thermostat",
        };
        assert_eq!(h.state(&id).name.as_deref(), Some(thermostat), "{lang}");
    }
}

/// Run-time text through `runewatt:locale`: the plugin's error follows the server language.
#[test]
fn errors_follow_the_server_language() {
    for (lang, want) in [
        ("fr", "La température 99 °C est hors plage (7 à 30 °C)."),
        ("de", "Die Temperatur 99 °C liegt außerhalb des Bereichs (7 bis 30 °C)."),
        ("ja", "温度 99 °C は範囲外です（7〜30 °C）。"),
        ("ko", "온도 99°C는 범위를 벗어났습니다(7~30°C)."),
        ("zh-Hans-CN", "温度 99 °C 超出范围（7 至 30 °C）。"),
    ] {
        let mut h = Harness::new("virtual-thermostat").config(json!({"name": "Den"})).language(lang).build().unwrap();
        h.init().unwrap();
        let id = h.find("climate", "den_thermostat");
        let e = h.call("climate.set_temperature", &[&id], json!({"temperature": 99})).unwrap_err();
        assert_eq!(e, format!("invalid: {want}"), "{lang}");
        assert!(h.imports().iter().any(|i| i.starts_with("runewatt:locale/")), "{:?}", h.imports());
    }
}
