//! What the numbers in a Roborock status mean, after python-roborock's code tables.

/// A status sensor state for a robot's state code.
pub fn status(code: i64) -> &'static str {
    match code {
        1 => "starting",
        2 => "charger_disconnected",
        3 => "idle",
        4 => "remote_control",
        5 => "cleaning",
        6 => "returning_home",
        7 => "manual_mode",
        8 => "charging",
        9 => "charging_problem",
        10 => "paused",
        11 => "spot_cleaning",
        12 => "error",
        13 => "shutting_down",
        14 => "updating",
        15 => "docking",
        16 => "going_to_target",
        17 => "zoned_cleaning",
        18 => "segment_cleaning",
        22 => "emptying_the_bin",
        23 | 25 => "washing_the_mop",
        26 => "going_to_wash_the_mop",
        28 => "in_call",
        29 => "mapping",
        100 => "charging_complete",
        101 => "offline",
        103 => "locked",
        202 => "drying",
        6301..=6309 => "mopping",
        6310 => "washing_the_mop",
        _ => "unknown",
    }
}

/// Every status sensor state, for its `options`.
pub const STATUSES: &[&str] = &[
    "starting",
    "charger_disconnected",
    "idle",
    "remote_control",
    "cleaning",
    "returning_home",
    "manual_mode",
    "charging",
    "charging_problem",
    "paused",
    "spot_cleaning",
    "error",
    "shutting_down",
    "updating",
    "docking",
    "going_to_target",
    "zoned_cleaning",
    "segment_cleaning",
    "emptying_the_bin",
    "washing_the_mop",
    "going_to_wash_the_mop",
    "in_call",
    "mapping",
    "charging_complete",
    "offline",
    "locked",
    "drying",
    "mopping",
    "unknown",
];

/// The vacuum entity's state for a robot's state code.
pub fn vacuum(code: i64) -> &'static str {
    match code {
        4 | 5 | 7 | 11 | 16 | 17 | 18 | 29 | 6301..=6309 => "cleaning",
        6 | 15 | 26 => "returning",
        8 | 14 | 22 | 23 | 25 | 100 | 202 | 6310 => "docked",
        10 => "paused",
        9 | 12 => "error",
        _ => "idle",
    }
}

/// An error sensor state for a robot's error code. Codes that mean the same to a person
/// share a state; the code itself is an attribute.
pub fn error(code: i64) -> &'static str {
    match code {
        0 => "none",
        1 => "lidar_blocked",
        2 => "bumper_stuck",
        3 => "wheels_suspended",
        4 => "cliff_sensor_error",
        5 => "main_brush_jammed",
        6 => "side_brush_jammed",
        7 => "wheels_jammed",
        8 => "robot_trapped",
        9 => "no_dustbin",
        10 | 29 => "filter_blocked",
        11 => "compass_error",
        12 => "low_battery",
        13 => "charging_error",
        14 => "battery_error",
        15 | 26 => "wall_sensor_dirty",
        16 => "robot_tilted",
        17 => "side_brush_error",
        18 => "fan_error",
        19 => "dock_unpowered",
        20 => "optical_flow_sensor_dirt",
        21 => "vertical_bumper_pressed",
        22 => "dock_locator_error",
        23 => "return_to_dock_fail",
        24 | 30 => "nogo_zone_detected",
        25 => "camera_error",
        27 => "vibrarise_jammed",
        28 => "robot_on_carpet",
        31 => "cannot_cross_carpet",
        32 => "internal_error",
        34 | 35 => "auto_empty_dock_error",
        36 | 37 | 45 => "mop_roller_jammed",
        38 | 41 => "clean_water_tank",
        39 => "dirty_water_tank",
        40 | 42 | 44 => "dock_water_filter",
        48 | 49 => "water_supply_error",
        51 => "temperature_protection",
        _ => "other",
    }
}

/// Every error sensor state, for its `options`.
pub const ERRORS: &[&str] = &[
    "none",
    "lidar_blocked",
    "bumper_stuck",
    "wheels_suspended",
    "cliff_sensor_error",
    "main_brush_jammed",
    "side_brush_jammed",
    "wheels_jammed",
    "robot_trapped",
    "no_dustbin",
    "filter_blocked",
    "compass_error",
    "low_battery",
    "charging_error",
    "battery_error",
    "wall_sensor_dirty",
    "robot_tilted",
    "side_brush_error",
    "fan_error",
    "dock_unpowered",
    "optical_flow_sensor_dirt",
    "vertical_bumper_pressed",
    "dock_locator_error",
    "return_to_dock_fail",
    "nogo_zone_detected",
    "camera_error",
    "vibrarise_jammed",
    "robot_on_carpet",
    "cannot_cross_carpet",
    "internal_error",
    "auto_empty_dock_error",
    "mop_roller_jammed",
    "clean_water_tank",
    "dirty_water_tank",
    "dock_water_filter",
    "water_supply_error",
    "temperature_protection",
    "other",
];

/// Suction levels of robots that count from 101.
const FAN_V2: &[(&str, i64)] = &[("quiet", 101), ("balanced", 102), ("turbo", 103), ("max", 104)];
/// Max+ on the robots that have it; offered once the robot has reported it.
const MAX_PLUS: (&str, i64) = ("max_plus", 108);
/// Suction levels of older robots, which give a percentage.
const FAN_V1: &[(&str, i64)] = &[("quiet", 38), ("balanced", 60), ("turbo", 77), ("max", 90)];
const FAN_V3: &[(&str, i64)] = &[("quiet", 38), ("balanced", 60), ("turbo", 75), ("max", 100)];

/// The suction levels to offer, given the robot's current `fan_power` and whether it has
/// ever reported Max+.
pub fn fan_speeds(current: i64, max_plus: bool) -> Vec<(&'static str, i64)> {
    if current > 100 {
        let mut v = FAN_V2.to_vec();
        if max_plus || current == MAX_PLUS.1 {
            v.push(MAX_PLUS);
        }
        v
    } else if matches!(current, 75 | 100) {
        FAN_V3.to_vec()
    } else {
        FAN_V1.to_vec()
    }
}

/// The name of the current suction level. Modes outside the list (mop only, custom per
/// room) are "custom".
pub fn fan_name(current: i64, max_plus: bool) -> &'static str {
    fan_speeds(current, max_plus).into_iter().find(|(_, c)| *c == current).map(|(n, _)| n).unwrap_or("custom")
}

/// Consumables: sensor key, status field, rated life in seconds.
pub const CONSUMABLES: &[(&str, &str, f64)] = &[
    ("main_brush", "main_brush_work_time", 1_080_000.0),
    ("side_brush", "side_brush_work_time", 720_000.0),
    ("filter", "filter_work_time", 540_000.0),
    ("sensors", "sensor_dirty_time", 108_000.0),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_state_is_an_option() {
        for code in (0..300).chain(6300..6320) {
            assert!(STATUSES.contains(&status(code)), "{code}");
            assert!(ERRORS.contains(&error(code)), "{code}");
        }
    }

    #[test]
    fn maps_robot_states_to_vacuum_states() {
        assert_eq!(vacuum(5), "cleaning");
        assert_eq!(vacuum(18), "cleaning");
        assert_eq!(vacuum(6), "returning");
        assert_eq!(vacuum(8), "docked");
        assert_eq!(vacuum(100), "docked");
        assert_eq!(vacuum(10), "paused");
        assert_eq!(vacuum(12), "error");
        assert_eq!(vacuum(3), "idle");
    }

    #[test]
    fn picks_the_fan_table_from_the_current_level() {
        assert_eq!(fan_name(102, false), "balanced");
        assert_eq!(fan_name(108, false), "max_plus");
        assert_eq!(fan_speeds(102, false).len(), 4);
        assert_eq!(fan_speeds(102, true).len(), 5);
        assert_eq!(fan_name(105, false), "custom");
        assert_eq!(fan_name(60, false), "balanced");
        assert_eq!(fan_name(75, false), "turbo");
        assert_eq!(fan_name(41, false), "custom");
    }
}
