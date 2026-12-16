//! What a Roomba's reported mission phase and error numbers mean, after roombapy's tables
//! (which come from the iRobot app's own strings).

/// The vacuum entity's state for a mission phase and error number.
pub fn vacuum(phase: &str, error: i64) -> &'static str {
    if error != 0 || matches!(phase, "stuck" | "chargingerror") {
        return "error";
    }
    match phase {
        "run" | "new" | "resume" | "spot" | "train" => "cleaning",
        "hmMidMsn" | "hmUsrDock" | "hmPostMsn" | "dock" | "recharge" => "returning",
        "charge" | "evac" | "refill" | "dockend" | "completed" => "docked",
        "pause" => "paused",
        _ => "idle",
    }
}

/// A status sensor state for a mission phase.
pub fn status(phase: &str) -> &'static str {
    match phase {
        "charge" => "charging",
        "new" => "starting",
        "run" | "resume" => "cleaning",
        "spot" => "spot_cleaning",
        "train" => "mapping",
        "hmMidMsn" | "recharge" => "recharging",
        "hmUsrDock" => "returning",
        "hmPostMsn" => "finishing",
        "dock" | "dockend" => "docking",
        "evac" => "emptying_the_bin",
        "refill" => "refilling",
        "stuck" => "stuck",
        "chargingerror" => "base_unplugged",
        "pause" => "paused",
        "stop" => "stopped",
        "cancelled" => "cancelled",
        "completed" => "completed",
        _ => "unknown",
    }
}

/// Every status sensor state, for its `options`.
pub const STATUSES: &[&str] = &[
    "charging",
    "starting",
    "cleaning",
    "spot_cleaning",
    "mapping",
    "recharging",
    "returning",
    "finishing",
    "docking",
    "emptying_the_bin",
    "refilling",
    "stuck",
    "base_unplugged",
    "paused",
    "stopped",
    "cancelled",
    "completed",
    "unknown",
];

/// An error sensor state for an error number. Numbers that mean the same to a person share a
/// state; the number itself is an attribute.
pub fn error(code: i64) -> &'static str {
    match code {
        0 => "none",
        1 | 3 | 4 | 5 | 7 | 10 | 13 | 78 | 79 => "wheel_problem",
        2 | 1000 | 1001 => "brush_stuck",
        6 | 17 | 33 | 48 | 1009 => "stuck",
        8 | 11 | 14 => "bin_problem",
        36 => "bin_full",
        9 => "bumper_stuck",
        12 => "cliff_sensor",
        15 => "rebooted",
        16 => "bumped",
        18..=20 | 85 | 86 => "docking_problem",
        21 | 22 | 24 | 32 | 40 | 42 | 43 | 58 | 69 | 75 | 88 | 99 | 1004 => "navigation_problem",
        23 | 46 | 101..=123 => "battery_problem",
        25 | 31 | 34 | 39 | 47 => "reboot_required",
        26 | 27 | 30 => "vacuum_problem",
        29 | 53 => "software_update",
        35 | 37 | 44 | 52 | 73 => "mop_problem",
        45 => "lid_open",
        41 | 89 => "timed_out",
        _ => "other",
    }
}

/// Every error sensor state, for its `options`.
pub const ERRORS: &[&str] = &[
    "none",
    "wheel_problem",
    "brush_stuck",
    "stuck",
    "bin_problem",
    "bin_full",
    "bumper_stuck",
    "cliff_sensor",
    "rebooted",
    "bumped",
    "docking_problem",
    "navigation_problem",
    "battery_problem",
    "reboot_required",
    "vacuum_problem",
    "software_update",
    "mop_problem",
    "lid_open",
    "timed_out",
    "other",
];

/// The suction modes, as the `carpetBoost` and `vacHigh` pair the robot keeps.
pub const SUCTION: &[(&str, bool, bool)] =
    &[("automatic", true, false), ("eco", false, false), ("performance", false, true)];

/// The suction mode a `carpetBoost` and `vacHigh` pair means.
pub fn suction(carpet_boost: bool, vac_high: bool) -> &'static str {
    match (carpet_boost, vac_high) {
        (true, _) => "automatic",
        (false, true) => "performance",
        (false, false) => "eco",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_state_is_listed() {
        for phase in [
            "charge",
            "new",
            "run",
            "resume",
            "spot",
            "train",
            "hmMidMsn",
            "recharge",
            "hmUsrDock",
            "hmPostMsn",
            "dock",
            "dockend",
            "evac",
            "refill",
            "stuck",
            "chargingerror",
            "pause",
            "stop",
            "cancelled",
            "completed",
            "odd",
        ] {
            assert!(STATUSES.contains(&status(phase)), "{phase}");
        }
        for code in 0..1100 {
            assert!(ERRORS.contains(&error(code)), "{code}");
        }
    }

    #[test]
    fn phases_become_vacuum_states() {
        assert_eq!(vacuum("run", 0), "cleaning");
        assert_eq!(vacuum("charge", 0), "docked");
        assert_eq!(vacuum("hmUsrDock", 0), "returning");
        assert_eq!(vacuum("pause", 0), "paused");
        assert_eq!(vacuum("stop", 0), "idle");
        assert_eq!(vacuum("run", 17), "error");
        assert_eq!(vacuum("stuck", 0), "error");
    }

    #[test]
    fn suction_round_trips() {
        for (name, boost, high) in SUCTION {
            assert_eq!(suction(*boost, *high), *name);
        }
    }
}
