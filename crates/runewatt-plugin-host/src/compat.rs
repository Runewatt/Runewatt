//! Policy facts the host shares with `runewatt-pkg` (one source of truth: the manifest
//! module). The host re-checks them at runtime as defense in depth, because a package
//! could have been validated by an older `rwp`.

use runewatt_pkg::Manifest;
use runewatt_pkg::manifest::{KNOWN_ENTITY_DOMAINS, RESERVED_DOMAINS, SENSITIVE_ENTITY_DOMAINS};

pub fn is_sensitive_entity_domain(domain: &str) -> bool {
    SENSITIVE_ENTITY_DOMAINS.contains(&domain)
}

/// The entity domains a manifest declares it creates.
pub fn entity_domains(m: &Manifest) -> Vec<String> {
    m.entity_domains.clone()
}

/// Domains no plugin may use as its own service/event namespace: HA core namespaces and
/// names colliding with core event types (review M2), plus the entity platforms
/// themselves, so a plugin can't add services such as `light.foo` or free `light_*` events.
pub fn is_reserved_domain(domain: &str) -> bool {
    RESERVED_DOMAINS.contains(&domain) || KNOWN_ENTITY_DOMAINS.contains(&domain)
}

/// Event types core fires and clients trust (`call_service`, `*_registry_updated`, ...).
pub fn is_core_event(event_type: &str) -> bool {
    runewatt_pkg::is_core_event(event_type)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn core_events_and_reserved_domains() {
        for e in [
            "call_service",
            "entity_registry_updated",
            "device_registry_updated",
            "homeassistant_stop",
            "state_changed",
            "service_registered",
        ] {
            assert!(is_core_event(e), "{e}");
        }
        for e in ["virtual_thermostat", "virtual_thermostat_changed", "my_plugin_event"] {
            assert!(!is_core_event(e), "{e}");
        }
        for d in ["call", "entity", "light", "lock", "homeassistant"] {
            assert!(is_reserved_domain(d), "{d}");
        }
        assert!(!is_reserved_domain("virtual_thermostat"));
        assert!(is_sensitive_entity_domain("lock") && !is_sensitive_entity_domain("sensor"));
    }
}
