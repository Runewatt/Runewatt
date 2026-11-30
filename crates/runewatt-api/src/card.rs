//! Code cards' tokens (docs/code-cards.md).
//!
//! A card's token is minted by the server for one viewer and one card ([`card_scopes`],
//! `Auth::mint_card`). The server enforces what it may do, whatever the page that holds it does:
//!
//! * only the WebSocket commands in [`CARD_COMMANDS`], and no REST route;
//! * `ScopeSet::satisfies` refuses every need but reading states and calling services;
//! * a call names its targets, each in the call's own domain, and none that guards the home
//!   ([`call_allowed`]): a lock, an alarm, a door or garage, or anything on the same device as
//!   one;
//! * no service that acts beyond its target ([`INDIRECT_DOMAINS`], [`INDIRECT_SERVICES`]):
//!   automations, scripts, scenes, notifications, a speaker fetching a URL and the like.

use crate::scope::{Glob, Scope, ScopeSet};

/// The WebSocket commands a card's token may send.
pub const CARD_COMMANDS: &[&str] = &[
    "ping",
    "supported_features",
    "get_states",
    "subscribe_entities",
    "subscribe_events",
    "unsubscribe_events",
    "call_service",
];

/// Domains whose devices guard the home. The same list as
/// `runewatt_pkg::dashboard::SENSITIVE_DOMAINS`, and a test in runewatt-server keeps them equal.
pub const GUARD_DOMAINS: &[&str] =
    &["lock", "alarm_control_panel", "cover", "valve", "siren", "camera", "button", "homeassistant"];
/// Services in those domains that only make things safer (`runewatt_pkg::dashboard::SAFE_SERVICES`).
pub const SAFE_SERVICES: &[&str] =
    &["lock.lock", "cover.close_cover", "cover.stop_cover", "valve.close_valve", "siren.turn_off"];
/// Domains whose services act beyond the entity they name. The same list as
/// `runewatt_pkg::code_card::INDIRECT_DOMAINS`, and a test in runewatt-server keeps them equal.
pub const INDIRECT_DOMAINS: &[&str] = &[
    "automation",
    "script",
    "scene",
    "input_button",
    "notify",
    "tts",
    "conversation",
    "assist_satellite",
    "mqtt",
    "rest_command",
    "shell_command",
    "downloader",
    "python_script",
    "pyscript",
    "webhook",
];
/// Single services that do the same (`runewatt_pkg::code_card::INDIRECT_SERVICES`).
pub const INDIRECT_SERVICES: &[&str] = &[
    "media_player.play_media",
    "media_player.join",
    "remote.send_command",
    "remote.learn_command",
    "calendar.create_event",
    "todo.add_item",
    "todo.update_item",
    "update.install",
];
/// Device classes of things that open the home (as dashboards' `run_action` checks).
pub const GUARD_DEVICE_CLASSES: &[&str] = &["garage", "garage_door", "door", "gate", "lock", "opening", "window"];

/// Most live tokens one card shown to one viewer's token may have at once; making another
/// revokes the oldest.
pub const MAX_PER_VIEWER: usize = 32;
/// Most live card tokens one account may have, all cards and tokens together; making another
/// revokes its oldest.
pub const MAX_PER_USER: usize = 256;

/// The scopes for a card that declares `reads` (entity globs) and `calls` (`domain.service`),
/// shown to a viewer holding `viewer`: what both allow. A read the viewer has only part of
/// becomes the viewer's narrower globs inside it.
pub fn card_scopes(viewer: &ScopeSet, reads: &[String], calls: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut add = |s: String| {
        if !out.contains(&s) {
            out.push(s);
        }
    };
    if viewer.is_share() || viewer.is_card() {
        return out;
    }
    for r in reads {
        let Ok(g) = Glob::parse(r) else { continue };
        if viewer.has(&Scope::StatesRead(g.clone())) {
            add(format!("states:read:{}", g.as_str()));
            continue;
        }
        for s in viewer.scopes() {
            if let Scope::StatesRead(v) = s
                && g.covers(v)
            {
                add(format!("states:read:{}", v.as_str()));
            }
        }
    }
    for c in calls {
        let Some((domain, service)) = c.split_once('.') else { continue };
        if viewer.can_call(domain, service) {
            add(format!("services:call:{domain}.{service}"));
        }
    }
    out
}

/// Whether a card may make this call: explicit targets, each in the call's own domain, and no
/// guard (by domain, device class, or a device that has a guard on it). "Safer" services in a
/// guard domain (lock, close, stop) may target their own domain.
pub fn call_allowed(runewatt: &runewatt_core::Runewatt, domain: &str, service: &str, targets: &[String]) -> bool {
    let full = format!("{domain}.{service}");
    let safe = SAFE_SERVICES.contains(&full.as_str());
    if targets.is_empty() || (GUARD_DOMAINS.contains(&domain) && !safe) {
        return false;
    }
    if INDIRECT_DOMAINS.contains(&domain) || INDIRECT_SERVICES.contains(&full.as_str()) {
        return false;
    }
    targets.iter().all(|t| {
        let Ok(id) = runewatt_core::EntityId::new(t) else { return false };
        // A target that doesn't exist would let a card call any service of a domain it names
        // (`foo.x` for `foo.anything`), its real effect in the data.
        if id.domain() != domain || runewatt.states.get(&id).is_none() {
            return false;
        }
        if safe {
            return true;
        }
        let class = runewatt
            .states
            .get(&id)
            .and_then(|s| s.attributes.get("device_class").and_then(serde_json::Value::as_str).map(str::to_owned));
        if class.is_some_and(|c| GUARD_DEVICE_CLASSES.contains(&c.as_str())) {
            return false;
        }
        let device = runewatt.registries.entities.get(&id).and_then(|e| e.device_id);
        !device.is_some_and(|d| {
            runewatt
                .registries
                .entities
                .entities_for_device(&d)
                .iter()
                .any(|e| GUARD_DOMAINS.contains(&e.entity_id.domain()))
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(s: &[&str]) -> ScopeSet {
        ScopeSet::parse_all(s).unwrap()
    }
    fn strs(s: &[&str]) -> Vec<String> {
        s.iter().map(|x| (*x).to_owned()).collect()
    }

    #[test]
    fn a_card_never_calls_a_service_that_acts_beyond_its_target() {
        let r = runewatt_core::Runewatt::new_in_memory();
        let on = |id: &str| {
            let id = runewatt_core::EntityId::new(id).unwrap();
            r.states.set(id, "on", Default::default(), Default::default()).unwrap();
        };
        assert!(!call_allowed(&r, "light", "turn_on", &strs(&["light.kitchen"])), "no such light");
        assert!(!call_allowed(&r, "foo", "anything", &strs(&["foo.x"])), "no such entity");
        on("light.kitchen");
        assert!(call_allowed(&r, "light", "turn_on", &strs(&["light.kitchen"])));
        for (domain, service, target) in [
            ("script", "turn_on", "script.open_up"),
            ("automation", "trigger", "automation.disarm"),
            ("scene", "turn_on", "scene.leaving"),
            ("input_button", "press", "input_button.go"),
            ("media_player", "play_media", "media_player.den"),
            ("remote", "send_command", "remote.tv"),
            ("media_player", "join", "media_player.den"),
            ("todo", "add_item", "todo.shopping"),
            ("update", "install", "update.router"),
        ] {
            on(target);
            assert!(!call_allowed(&r, domain, service, &strs(&[target])), "{domain}.{service}");
        }
    }

    #[test]
    fn a_cards_scopes_are_what_it_and_the_viewer_both_allow() {
        let reads = strs(&["light.*", "sensor.t", "switch.*"]);
        let calls = strs(&["light.toggle", "switch.turn_on", "fan.turn_on"]);
        // The viewer reads one light and every sensor, and calls light services.
        let viewer = set(&["states:read:light.kitchen", "states:read:sensor.*", "services:call:light"]);
        assert_eq!(
            card_scopes(&viewer, &reads, &calls),
            strs(&["states:read:light.kitchen", "states:read:sensor.t", "services:call:light.toggle"])
        );
        // An admin gets exactly what the card declares.
        assert_eq!(
            card_scopes(&ScopeSet::admin(), &reads, &calls),
            strs(&[
                "states:read:light.*",
                "states:read:sensor.t",
                "states:read:switch.*",
                "services:call:light.toggle",
                "services:call:switch.turn_on",
                "services:call:fan.turn_on"
            ])
        );
        // Nothing in common: nothing. And a card's own token can't pass its scopes on.
        assert!(card_scopes(&set(&["states:read:climate.*"]), &reads, &calls).is_empty());
        assert!(card_scopes(&ScopeSet::admin().into_card(), &reads, &calls).is_empty());
    }

    #[test]
    fn a_card_token_reads_states_and_calls_services_only() {
        use crate::scope::Need;
        let card = set(&["states:read:*", "services:call:light", "history:read", "config:read"]).into_card();
        for need in [Need::StatesRead, Need::ServicesCall, Need::EventsSubscribe, Need::Authenticated] {
            assert!(card.satisfies(need), "{need:?}");
        }
        for need in
            [Need::HistoryRead, Need::ConfigRead, Need::Browse, Need::DashboardsRead, Need::TokensManage, Need::Admin]
        {
            assert!(!card.satisfies(need), "{need:?}");
        }
        let admin_card = ScopeSet::admin().into_card();
        assert!(!admin_card.satisfies(Need::TokensManage) && !admin_card.satisfies(Need::RegistryRead));
    }
}
