use super::*;

/// Trimmed from the `vehicle_data` example in Tesla's Fleet API reference.
fn sample() -> Value {
    json!({
        "charge_state": {
            "battery_level": 42, "battery_range": 133.99, "est_battery_range": 143.88,
            "charge_amps": 48, "charge_current_request": 32, "charge_current_request_max": 48,
            "charge_limit_soc": 90, "charge_limit_soc_max": 100, "charge_limit_soc_min": 50,
            "charge_port_door_open": false, "charger_power": 0, "charging_state": "Disconnected",
            "conn_charge_cable": "<invalid>"
        },
        "climate_state": {
            "driver_temp_setting": 21, "inside_temp": 38.4, "outside_temp": 36.5,
            "is_climate_on": false, "max_avail_temp": 28, "min_avail_temp": 15
        },
        "drive_state": { "heading": 289, "latitude": 37.7765494, "longitude": -122.4195418, "shift_state": null, "speed": null },
        "gui_settings": { "gui_distance_units": "mi/hr", "gui_tirepressure_units": "Psi", "gui_temperature_units": "F" },
        "vehicle_state": {
            "car_version": "2023.7.20 7910d26d5c64", "df": 0, "dr": 0, "pf": 0, "pr": 0,
            "fd_window": 0, "fp_window": 0, "rd_window": 0, "rp_window": 0, "ft": 0, "rt": 0,
            "locked": true, "odometer": 15720.074889, "sentry_mode": false,
            "software_update": { "download_perc": 0, "install_perc": 1, "status": "", "version": " " },
            "tpms_pressure_fl": 3.1, "tpms_pressure_fr": 3.1, "tpms_pressure_rl": 3.15, "tpms_pressure_rr": 3
        }
    })
}

fn state(out: &BTreeMap<&str, (String, Value)>, key: &str) -> String {
    out[key].0.clone()
}

fn idle() -> (String, Value) {
    ("unknown".into(), json!({}))
}

#[test]
fn renders_every_entity_from_vehicle_data() {
    let data = sample();
    let units = Units::from_data(&data, Units::default());
    assert_eq!(units, Units { km: false, psi: true });
    let out = render(&data, units, "online", &Optimistic::default(), &idle());
    for (key, _) in ENTITIES {
        assert!(out.contains_key(key), "{key} has no state");
    }
    assert_eq!(out.len(), ENTITIES.len());
    assert_eq!(state(&out, "battery"), "42");
    assert_eq!(state(&out, "range"), "134");
    assert_eq!(out["range"].1["estimated"], json!(143.9));
    assert_eq!(state(&out, "charging_state"), "disconnected");
    assert_eq!(state(&out, "plugged_in"), "off");
    assert_eq!(state(&out, "charging"), "off");
    assert_eq!(state(&out, "inside_temperature"), "38.4");
    assert_eq!(state(&out, "outside_temperature"), "36.5");
    assert_eq!(state(&out, "odometer"), "15720.1");
    assert_eq!(state(&out, "tire_pressure_front_left"), "45");
    assert_eq!(state(&out, "tire_pressure_rear_left"), "45.7");
    assert_eq!(state(&out, "lock"), "locked");
    assert_eq!(state(&out, "doors"), "off");
    assert_eq!(state(&out, "windows"), "off");
    assert_eq!(state(&out, "trunk"), "off");
    assert_eq!(state(&out, "climate"), "off");
    assert_eq!(out["climate"].1["temperature"], json!(21.0));
    assert_eq!(out["climate"].1["current_temperature"], json!(38.4));
    assert_eq!(state(&out, "sentry_mode"), "off");
    assert_eq!(state(&out, "charge_limit"), "90");
    assert_eq!(state(&out, "charging_amps"), "32");
    assert_eq!(out["charging_amps"].1["max"], json!(48.0));
    assert_eq!(state(&out, "vehicle_state"), "online");
    let loc = &out["location"].1;
    assert_eq!(loc["latitude"], json!(37.7765494));
    assert_eq!(loc["heading"], json!(289.0));
    assert!(loc.get("speed").is_none());
    let update = &out["software_update"];
    assert_eq!(update.0, "off");
    assert_eq!(update.1["installed_version"], "2023.7.20");
    assert_eq!(update.1["latest_version"], "2023.7.20");
}

#[test]
fn kilometers_and_bar_follow_the_cars_screen() {
    let mut data = sample();
    data["gui_settings"] = json!({ "gui_distance_units": "km/hr", "gui_tirepressure_units": "Bar" });
    let units = Units::from_data(&data, Units::default());
    assert_eq!(units, Units { km: true, psi: false });
    let out = render(&data, units, "online", &Optimistic::default(), &idle());
    assert_eq!(state(&out, "range"), "215.6");
    assert_eq!(state(&out, "odometer"), "25299");
    assert_eq!(state(&out, "tire_pressure_rear_right"), "3");
    assert_eq!(state(&out, "tire_pressure_rear_left"), "3.15");
    // A read without gui_settings keeps the units known before.
    assert_eq!(Units::from_data(&json!({}), units), units);
}

#[test]
fn nothing_known_is_unknown() {
    let out = render(&json!({}), Units::default(), "asleep", &Optimistic::default(), &idle());
    for key in ["battery", "range", "charging_state", "plugged_in", "doors", "lock", "climate", "software_update"] {
        assert_eq!(state(&out, key), "unknown", "{key}");
    }
    assert_eq!(state(&out, "vehicle_state"), "asleep");
    assert!(out["location"].1.get("latitude").is_none());
}

#[test]
fn charging_states_and_plug() {
    assert_eq!(charging_state("NoPower"), "no_power");
    assert_eq!(charging_state("Charging"), "charging");
    for raw in ["Disconnected", "Charging", "Complete", "Stopped", "Starting", "NoPower"] {
        assert!(CHARGING_STATES.contains(&charging_state(raw).as_str()), "{raw}");
    }
    let mut data = sample();
    data["charge_state"]["charging_state"] = json!("Charging");
    data["charge_state"]["charger_power"] = json!(11);
    let out = render(&data, Units::default(), "online", &Optimistic::default(), &idle());
    assert_eq!(state(&out, "plugged_in"), "on");
    assert_eq!(state(&out, "charging"), "on");
    assert_eq!(state(&out, "charger_power"), "11");
    assert!(is_active(&data));

    // Plugged in but stopped: the cable says so.
    data["charge_state"]["charging_state"] = json!("Disconnected");
    data["charge_state"]["conn_charge_cable"] = json!("SAE");
    let out = render(&data, Units::default(), "online", &Optimistic::default(), &idle());
    assert_eq!(state(&out, "plugged_in"), "on");
    assert_eq!(state(&out, "charging"), "off");
}

#[test]
fn an_open_door_or_window_opens_the_group() {
    let mut data = sample();
    data["vehicle_state"]["pr"] = json!(1);
    data["vehicle_state"]["fd_window"] = json!(2);
    data["vehicle_state"]["rt"] = json!(1);
    let out = render(&data, Units::default(), "online", &Optimistic::default(), &idle());
    assert_eq!(state(&out, "doors"), "on");
    assert_eq!(out["doors"].1["rear_right"], json!(true));
    assert_eq!(out["doors"].1["front_left"], json!(false));
    assert_eq!(state(&out, "windows"), "on");
    assert_eq!(state(&out, "trunk"), "on");
    assert_eq!(state(&out, "frunk"), "off");
}

#[test]
fn a_waiting_lock_command_shows_locking() {
    let mut data = sample();
    let lock = Optimistic { lock: Some(false) };
    let out = render(&data, Units::default(), "online", &lock, &idle());
    assert_eq!(state(&out, "lock"), "unlocking");
    data["vehicle_state"]["locked"] = json!(false);
    let out = render(&data, Units::default(), "online", &lock, &idle());
    assert_eq!(state(&out, "lock"), "unlocked");
    let out = render(&data, Units::default(), "online", &Optimistic { lock: Some(true) }, &idle());
    assert_eq!(state(&out, "lock"), "locking");
}

#[test]
fn a_pending_software_update() {
    let mut data = sample();
    data["vehicle_state"]["software_update"] =
        json!({ "status": "installing", "version": "2024.2.7", "install_perc": 40, "download_perc": 100 });
    let out = render(&data, Units::default(), "online", &Optimistic::default(), &idle());
    let (s, attrs) = &out["software_update"];
    assert_eq!(s, "on");
    assert_eq!(attrs["latest_version"], "2024.2.7");
    assert_eq!(attrs["in_progress"], json!(true));
    assert_eq!(attrs["update_percentage"], json!(40.0));
}

#[test]
fn activity_decides_how_often_to_pay_for_reads() {
    let mut data = sample();
    assert!(!is_active(&data));
    data["drive_state"]["shift_state"] = json!("D");
    assert!(is_active(&data));
    data["drive_state"]["shift_state"] = json!("P");
    data["climate_state"]["is_climate_on"] = json!(true);
    assert!(is_active(&data));
}

#[test]
fn a_cached_read_keeps_the_last_location() {
    let mut known = Value::Null;
    merge(&mut known, &sample());
    let cached = json!({ "charge_state": { "battery_level": 50 }, "vehicle_state": { "locked": false } });
    merge(&mut known, &cached);
    assert_eq!(known["charge_state"]["battery_level"], 50);
    assert!(known["charge_state"].get("battery_range").is_none());
    assert_eq!(known["drive_state"]["latitude"], json!(37.7765494));
    assert_eq!(known["vehicle_state"]["locked"], json!(false));
}

#[test]
fn models_from_the_vin() {
    assert_eq!(model("5YJ3E1EA7KF000001"), "Model 3");
    assert_eq!(model("7SAYGDEE1PA000001"), "Model Y");
    assert_eq!(model("5YJSA1E2XHF000001"), "Model S");
    assert_eq!(model("short"), "Tesla");
    assert!(uses_units("range") && uses_units("tire_pressure_front_left") && !uses_units("battery"));
}

#[test]
fn a_carried_out_command_shows_before_the_next_read() {
    let mut data = sample();
    apply(&mut data, Command::Unlock);
    apply(&mut data, Command::ClimateOn);
    apply(&mut data, Command::SetTemp(22.5));
    apply(&mut data, Command::ChargeLimit(80));
    apply(&mut data, Command::Sentry(true));
    let out = render(&data, Units::default(), "online", &Optimistic::default(), &idle());
    assert_eq!(state(&out, "lock"), "unlocked");
    assert_eq!(state(&out, "climate"), "heat_cool");
    assert_eq!(out["climate"].1["temperature"], json!(22.5));
    assert_eq!(state(&out, "charge_limit"), "80");
    assert_eq!(state(&out, "sentry_mode"), "on");
    let mut empty = Value::Null;
    apply(&mut empty, Command::ChargeStart);
    assert_eq!(empty["charge_state"]["charging_state"], "Starting");
}
