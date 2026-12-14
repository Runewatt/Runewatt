//! The audit trail: which commands count as changes, and what of a command is safe to keep.
//!
//! Device control is already in the activity log through the event bus (service calls and the
//! state changes they cause). Settings changes aren't on the bus: renaming a device, saving a
//! dashboard, installing a plugin, creating a token. The WebSocket dispatcher and the REST
//! enforcement layer ask [`audited`] about every command they run, and record the audited ones
//! with [`crate::activity::ActivityLog::change`] once the outcome is known: who, through which
//! door, what command, on what, and whether it worked.
//!
//! What a command was given is never kept whole: settings, passwords and keys travel in the
//! same messages. [`summary`] keeps only identifying values (ids, names, refs) and the names of
//! the other fields, so the log says "changed the name and area of light.porch" without values.

use crate::scope::Need;
use serde_json::{Map, Value, json};

/// Commands (WebSocket types or REST operation ids) with a write scope that change nothing, or
/// whose effect the activity log already records from the event bus.
const NOT_CHANGES: &[&str] = &[
    // Reads behind a manage or admin scope.
    "config/auth/list",
    "homeassistant/expose_entity/list",
    "runewatt/backups/list",
    "runewatt/backups/offsite/list",
    "runewatt/eink/list",
    "runewatt/eink/oepl_tags",
    "runewatt/ha_bridge/status",
    "runewatt/health",
    "runewatt/logs",
    "runewatt/performance",
    "runewatt/plugins/discover",
    "runewatt/plugins/discovered",
    "runewatt/plugins/github_account",
    "runewatt/plugins/github_updates",
    "runewatt/plugins/logs",
    "runewatt/plugins/network",
    "runewatt/plugins/refresh_catalog",
    "runewatt/plugins/registry_accounts",
    "runewatt/plugins/scan_network",
    "runewatt/plugins/setup_status",
    "runewatt/radios/list",
    "runewatt/radios/zigbee/log",
    "runewatt/radios/zigbee/ui",
    "runewatt/radios/zwave/log",
    "runewatt/radios/zwave/ui",
    "runewatt/settings/get",
    "runewatt/tokens/list",
    "runewatt/updates/status",
    "runewatt/voice/services/check",
    "runewatt/voice/services/discover",
    "runewatt/voice/services/list",
    "runewatt/voice/services/try",
    "scan_network",
    // State writes: the activity log has them as state changes, with the same actor.
    "set_state",
    "delete_state",
];

/// Commands any signed-in person may run that still belong in the audit trail: their own
/// sign-in methods, devices and guest links.
const ALSO_CHANGES: &[&str] = &[
    "config/auth_provider/homeassistant/change_password",
    "runewatt/mobile_app/remove",
    "runewatt/passkeys/add/finish",
    "runewatt/passkeys/delete",
    "runewatt/passkeys/rename",
    "runewatt/push/delete",
    "runewatt/push/subscribe",
    "runewatt/share",
];

/// Whether running `command` (a WebSocket type or a REST operation id) with scope `need`
/// is a change for the audit trail.
pub fn audited(command: &str, need: Need) -> bool {
    if ALSO_CHANGES.contains(&command) {
        return true;
    }
    !NOT_CHANGES.contains(&command)
        && matches!(
            need,
            Need::RegistryWrite
                | Need::PluginsManage
                | Need::DashboardsWrite
                | Need::AutomationsPropose
                | Need::AutomationsWrite
                | Need::TokensManage
                | Need::Admin
        )
}

/// The names [`audited`] lists explicitly, so the server can check each is a real command.
pub fn listed() -> impl Iterator<Item = &'static str> {
    NOT_CHANGES.iter().chain(ALSO_CHANGES).copied()
}

/// Fields whose values identify what a command is about and are never secret.
const IDENTIFYING: &[&str] = &[
    "entity_id",
    "new_entity_id",
    "device_id",
    "area_id",
    "floor_id",
    "label_id",
    "plugin_id",
    "dashboard_id",
    "theme_id",
    "template_id",
    "automation_id",
    "script_id",
    "scene_id",
    "pipeline_id",
    "person_id",
    "user_id",
    "token_id",
    "backup_id",
    "radio_id",
    "service",
    "id",
    "ref",
    "name",
    "title",
    "client_name",
    "username",
    "address",
    "host",
    "repo",
    "version",
    "enabled",
    "kind",
];

/// Objects whose field names (never values) say what was changed: `config.wind_unit`.
const CHANGED_OBJECTS: &[&str] = &["config", "settings", "changes", "options", "prefs", "dashboard"];

/// Longest identifying value kept.
const MAX_VALUE: usize = 128;
/// Field names kept per command.
const MAX_FIELDS: usize = 32;

/// What of a command's parameters is safe to keep: identifying values, and the names of the
/// other fields (nested one level into settings-like objects). `id` and `type`, the WebSocket
/// envelope, are left out.
pub fn summary(params: &Value) -> (Map<String, Value>, Vec<String>) {
    let mut target = Map::new();
    let mut fields = Vec::new();
    let Some(obj) = params.as_object() else { return (target, fields) };
    for (k, v) in obj {
        if k == "type" || (k == "id" && v.is_u64()) {
            continue;
        }
        if identifying(k, v) {
            target.insert(k.clone(), v.clone());
        } else if CHANGED_OBJECTS.contains(&k.as_str())
            && let Some(inner) = v.as_object()
        {
            for (f, v) in inner {
                if identifying(f, v) {
                    target.insert(format!("{k}.{f}"), v.clone());
                } else {
                    fields.push(format!("{k}.{f}"));
                }
            }
        } else {
            fields.push(k.clone());
        }
    }
    fields.sort();
    fields.truncate(MAX_FIELDS);
    for f in &mut fields {
        if f.len() > MAX_VALUE {
            *f = f.chars().take(MAX_VALUE).collect();
        }
    }
    (target, fields)
}

fn identifying(key: &str, v: &Value) -> bool {
    IDENTIFYING.contains(&key)
        && match v {
            Value::String(s) => s.len() <= MAX_VALUE && !s.chars().any(char::is_control),
            Value::Bool(_) | Value::Number(_) => true,
            _ => false,
        }
}

/// A REST call's path parameters as a target (`{"entity_id": "light.porch"}`).
pub fn path_target(params: impl IntoIterator<Item = (String, String)>) -> Map<String, Value> {
    params
        .into_iter()
        .filter(|(_, v)| v.len() <= MAX_VALUE && !v.chars().any(char::is_control))
        .map(|(k, v)| (k, json!(v)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_are_audited_and_reads_are_not() {
        assert!(audited("config/entity_registry/update", Need::RegistryWrite));
        assert!(audited("runewatt/plugins/install", Need::PluginsManage));
        assert!(audited("runewatt/plugins/set_config", Need::Admin));
        assert!(!audited("runewatt/plugins/setup_status", Need::Admin));
        assert!(!audited("runewatt/tokens/list", Need::TokensManage));
        assert!(!audited("get_states", Need::StatesRead));
        assert!(!audited("call_service", Need::ServicesCall));
        assert!(audited("runewatt/passkeys/delete", Need::Authenticated));
        assert!(!audited("frontend/set_user_data", Need::Authenticated));
    }

    #[test]
    fn keeps_ids_and_field_names_never_settings_values() {
        let (target, fields) = summary(&json!({
            "id": 12, "type": "runewatt/plugins/set_config", "plugin_id": "runewatt.open_meteo",
            "config": {"api_key": "hunter2", "wind_unit": "mph"}
        }));
        assert_eq!(target, json!({"plugin_id": "runewatt.open_meteo"}).as_object().unwrap().clone());
        assert_eq!(fields, ["config.api_key", "config.wind_unit"]);
        assert!(!format!("{target:?}{fields:?}").contains("hunter2"));

        let (target, fields) =
            summary(&json!({"entity_id": "light.porch", "name": "Porch", "area_id": "patio", "hidden_by": "user"}));
        assert_eq!(target.len(), 3);
        assert_eq!(fields, ["hidden_by"]);
        // A token or password is a field name, never a value.
        let (target, fields) = summary(&json!({"token": "ghp_secret", "password": "x", "name": "me"}));
        assert_eq!(target, json!({"name": "me"}).as_object().unwrap().clone());
        assert_eq!(fields, ["password", "token"]);
        let (target, fields) = summary(&json!({"dashboard": {"id": "home", "title": "Home", "sections": []}}));
        assert_eq!(target, json!({"dashboard.id": "home", "dashboard.title": "Home"}).as_object().unwrap().clone());
        assert_eq!(fields, ["dashboard.sections"]);
    }
}
