//! Native MQTT triggers and the subscription handshake with the MQTT plugin.
use crate::model::{ActionKind, Automation, TriggerKind, walk_actions};
use minijinja::{Environment, UndefinedBehavior};
use serde_json::{Value, json};
use std::collections::BTreeMap;

pub const MESSAGE: &str = "mqtt_client_message";
pub const REQUEST: &str = "mqtt_client_subscription_request";
pub const TOPICS: &str = "runewatt_mqtt_topics";

pub fn valid_filter(filter: &str) -> bool {
    !filter.is_empty() && filter.len() <= 1024 && !filter.contains('\0') && {
        let parts: Vec<_> = filter.split('/').collect();
        parts
            .iter()
            .enumerate()
            .all(|(i, p)| *p == "+" || (*p == "#" && i + 1 == parts.len()) || !p.contains(['+', '#']))
    }
}

pub fn matches(filter: &str, topic: &str) -> bool {
    if topic.starts_with('$') && (filter.starts_with('+') || filter.starts_with('#')) {
        return false;
    }
    let mut levels = topic.split('/');
    for part in filter.split('/') {
        match (part, levels.next()) {
            ("#", _) => return true,
            ("+", Some(_)) => {}
            (a, Some(b)) if a == b => {}
            _ => return false,
        }
    }
    levels.next().is_none()
}

fn env() -> Environment<'static> {
    let mut env = Environment::new();
    env.set_fuel(Some(10_000));
    env.set_undefined_behavior(UndefinedBehavior::Strict);
    env
}

pub fn check_template(template: &str) -> Result<(), String> {
    let env = env();
    let parsed = env.template_from_str(template).map_err(|e| e.to_string())?;
    if let Err(e) = parsed.render(minijinja::value::Serde(&json!({"value":"0", "value_json":{}})))
        && matches!(
            e.kind(),
            minijinja::ErrorKind::UnknownFunction
                | minijinja::ErrorKind::UnknownFilter
                | minijinja::ErrorKind::UnknownTest
                | minijinja::ErrorKind::TemplateNotFound
                | minijinja::ErrorKind::BadInclude
        )
    {
        return Err(e.to_string());
    }
    Ok(())
}

pub fn value(template: &str, payload: &str) -> Option<String> {
    struct Bounded(Vec<u8>);
    impl std::io::Write for Bounded {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            if self.0.len() + bytes.len() > 16 * 1024 {
                return Err(std::io::Error::other("MQTT template result exceeds 16 KiB"));
            }
            self.0.extend_from_slice(bytes);
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let env = env();
    let mut output = Bounded(Vec::new());
    env.template_from_str(template)
        .ok()?
        .render_captured_to(
            minijinja::value::Serde(&json!({
                "value":payload, "value_json":serde_json::from_str::<Value>(payload).unwrap_or(Value::Null),
            })),
            &mut output,
        )
        .ok()?;
    String::from_utf8(output.0).ok()
}

pub fn subscriptions(auto: &Automation) -> BTreeMap<String, u8> {
    let mut topics = BTreeMap::<String, u8>::new();
    let mut add = |kind: &TriggerKind| {
        if let TriggerKind::Mqtt { topic, qos, .. } = kind {
            let level = topics.entry(topic.clone()).or_insert(0);
            *level = (*level).max(*qos);
        }
    };
    for trigger in &auto.triggers {
        add(&trigger.kind);
    }
    let mut disabled = Vec::<String>::new();
    walk_actions(&auto.actions, "/actions", &mut |action, path| {
        if !action.enabled {
            disabled.push(format!("{path}/"));
        }
        if disabled.iter().any(|p| path.starts_with(p)) {
            return;
        }
        if action.enabled
            && let ActionKind::WaitForTrigger { triggers, .. } = &action.kind
        {
            for trigger in triggers {
                add(&trigger.kind);
            }
        }
    });
    topics
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Severity, parse};

    #[test]
    fn mqtt_filters_and_payload_templates() {
        for filter in ["", "x+", "x/#/y", "x/##", "x/\0"] {
            assert!(!valid_filter(filter));
        }
        for filter in ["#", "$SYS/#", "x/+", "x/#", "/"] {
            assert!(valid_filter(filter));
        }
        for (filter, topic, expected) in [
            ("x/#", "x", true),
            ("x/+", "x/", true),
            ("x/+", "x", false),
            ("x/+", "x/a/b", false),
            ("#", "$SYS/status", false),
            ("+/status", "$SYS/status", false),
            ("$SYS/#", "$SYS/status", true),
        ] {
            assert_eq!(matches(filter, topic), expected, "{filter}: {topic}");
        }
        assert_eq!(value("{{ value_json.action }}", r#"{"action":"press"}"#).as_deref(), Some("press"));
        assert_eq!(value("{{ value }}", "  press  ").as_deref(), Some("  press  "));
        assert!(value("{{ value_json.missing }}", "{}").is_none());
        assert!(value("{{ value_json.action }}", "not JSON").is_none());
        assert!(value("{{ value }}{{ value }}", &"x".repeat(9000)).is_none());
        assert!(check_template("{{ value | nonexistent }}").is_err());
        assert!(check_template("{{ states('sensor.x') }}").is_err());
    }

    #[test]
    fn mqtt_subscription_levels_survive_import_and_nested_waits() {
        for qos in [0, 1, 2] {
            let (auto, problems) =
                parse(&json!({"id":"imported","trigger":[{"platform":"mqtt","topic":"x","qos":qos}],
                "action":[{"event":"done"}]}));
            assert!(problems.iter().all(|p| p.severity != Severity::Error), "{problems:?}");
            assert_eq!(subscriptions(&auto.unwrap()), BTreeMap::from([("x".into(), qos)]));
        }
        let (auto, problems) = parse(&json!({"id":"nested","triggers":[
            {"trigger":"mqtt","topic":"shared","qos":1},
            {"trigger":"mqtt","topic":"disabled","qos":2,"enabled":false}],
            "actions":[{"sequence":[{"wait_for_trigger":[{"trigger":"mqtt","topic":"shared","qos":2}]}]},
                {"enabled":false,"sequence":[{"wait_for_trigger":[{"trigger":"mqtt","topic":"ignored","qos":2}]}]},
                {"wait_for_trigger":[{"trigger":"mqtt","topic":"default"}]}]}));
        assert!(problems.iter().all(|p| p.severity != Severity::Error), "{problems:?}");
        assert_eq!(subscriptions(&auto.unwrap()), BTreeMap::from([("shared".into(), 2), ("default".into(), 0)]));
    }

    #[test]
    fn imported_mqtt_is_validated_without_losing_empty_payloads() {
        let (auto, problems) = parse(
            &json!({"id":"mqtt", "trigger":[{"platform":"mqtt", "topic":"x/+", "payload":"", "qos":0, "encoding":"utf-8"}], "action":[{"event":"done"}]}),
        );
        assert!(problems.iter().all(|p| p.severity != Severity::Error), "{problems:?}");
        assert!(matches!(&auto.unwrap().triggers[0].kind, TriggerKind::Mqtt { payload: Some(p), .. } if p.is_empty()));
        for extra in [
            json!({"topic":"x/#/y"}),
            json!({"qos":3}),
            json!({"qos":-1}),
            json!({"qos":1.5}),
            json!({"qos":"2"}),
            json!({"qos":null}),
            json!({"encoding":"ascii"}),
            json!({"payload":1}),
            json!({"value_template":"{{ broken"}),
        ] {
            let mut trigger = json!({"trigger":"mqtt", "topic":"x"});
            trigger.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
            let (_, problems) = parse(&json!({"id":"mqtt", "triggers":[trigger], "actions":[{"event":"done"}]}));
            assert!(problems.iter().any(|p| p.severity == Severity::Error), "{extra}");
        }
    }
}
