//! Reading the Tesla Backup Gateway's answers.

use runewatt_plugin_sdk::prelude::*;

/// One of the meters in `/api/meters/aggregates`: its power (W) and lifetime counters (Wh).
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct Flow {
    pub power: Option<f64>,
    pub imported: Option<f64>,
    pub exported: Option<f64>,
}

#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct Aggregates {
    /// The grid connection: positive while the home draws from the grid.
    pub site: Flow,
    pub solar: Flow,
    /// The Powerwalls: positive while they discharge.
    pub battery: Flow,
    /// The home.
    pub load: Flow,
}

fn flow(v: &Value) -> Flow {
    // Counters of 0 mean the gateway hasn't counted yet (or has no such meter).
    let counter = |k: &str| v.get(k).and_then(Value::as_f64).filter(|x| *x > 0.0);
    Flow {
        power: v.get("instant_power").and_then(Value::as_f64),
        imported: counter("energy_imported"),
        exported: counter("energy_exported"),
    }
}

pub fn aggregates(v: &Value) -> Aggregates {
    Aggregates {
        site: flow(&v["site"]),
        solar: flow(&v["solar"]),
        battery: flow(&v["battery"]),
        load: flow(&v["load"]),
    }
}

/// The gateway keeps 5% of each Powerwall out of reach; the Tesla app shows the rest as 0–100%.
/// Charge and reserve are both reported on the gateway's own scale.
pub fn app_percent(raw: f64) -> f64 {
    ((raw - 5.0) / 0.95).clamp(0.0, 100.0)
}

/// The states of the grid connection, and whether the home is on the grid.
pub const GRID_STATES: &[&str] =
    &["connected", "islanded", "islanded_ready", "going_to_grid", "going_off_grid", "waiting_for_user"];

pub fn grid(status: &str) -> Option<(&'static str, bool)> {
    Some(match status {
        "SystemGridConnected" => ("connected", true),
        "SystemIslandedActive" => ("islanded", false),
        "SystemIslandedReady" => ("islanded_ready", false),
        "SystemTransitionToGrid" => ("going_to_grid", false),
        "SystemTransitionToIsland" => ("going_off_grid", false),
        "SystemWaitForUser" => ("waiting_for_user", false),
        _ => return None,
    })
}

/// The modes the Powerwalls run in, as the gateway names them.
pub const MODES: &[&str] = &["self_consumption", "backup", "autonomous", "scheduler", "site_control"];

pub fn mode(v: &Value) -> Option<&'static str> {
    let m = v.get("real_mode").and_then(Value::as_str)?;
    MODES.iter().copied().find(|x| *x == m)
}

/// The session cookies a login sets, ready to send back.
pub fn cookies(headers: &[(String, String)]) -> Option<String> {
    let all: Vec<&str> = headers
        .iter()
        .filter(|(k, _)| k.eq_ignore_ascii_case("set-cookie"))
        .filter_map(|(_, v)| v.split(';').next().map(str::trim))
        .filter(|c| c.contains('=') && !c.starts_with('='))
        .collect();
    (!all.is_empty()).then(|| all.join("; "))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_aggregates() {
        let a = aggregates(&json!({
            "site": { "instant_power": -1520.5, "energy_imported": 3_200_000.0, "energy_exported": 5_100_000.0 },
            "battery": { "instant_power": 800, "energy_imported": 0, "energy_exported": 950_000.0 },
            "load": { "instant_power": 2100.0 },
            "solar": { "instant_power": 2820.5, "energy_exported": 9_800_000.0 }
        }));
        assert_eq!(a.site.power, Some(-1520.5));
        assert_eq!((a.site.imported, a.site.exported), (Some(3_200_000.0), Some(5_100_000.0)));
        assert_eq!((a.battery.power, a.battery.imported, a.battery.exported), (Some(800.0), None, Some(950_000.0)));
        assert_eq!(a.load.power, Some(2100.0));
        assert_eq!(a.solar.exported, Some(9_800_000.0));
    }

    #[test]
    fn scales_and_names() {
        assert_eq!(app_percent(100.0), 100.0);
        assert_eq!(app_percent(5.0), 0.0);
        assert_eq!(app_percent(52.5), 50.0);
        assert_eq!(app_percent(2.0), 0.0);
        assert_eq!(grid("SystemGridConnected"), Some(("connected", true)));
        assert_eq!(grid("SystemIslandedActive"), Some(("islanded", false)));
        assert_eq!(grid("Mystery"), None);
        assert_eq!(
            mode(&json!({ "real_mode": "self_consumption", "backup_reserve_percent": 24.0 })),
            Some("self_consumption")
        );
        assert_eq!(mode(&json!({ "real_mode": "brand_new" })), None);
        let h = vec![
            ("Set-Cookie".to_string(), "AuthCookie=abc; Path=/; HttpOnly".to_string()),
            ("set-cookie".to_string(), "UserRecord=xyz; Path=/".to_string()),
        ];
        assert_eq!(cookies(&h).as_deref(), Some("AuthCookie=abc; UserRecord=xyz"));
    }
}
