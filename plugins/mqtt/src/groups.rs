//! Device-controlled groups: membership is metadata, never a command fan-out.
use super::Mqtt;
use runewatt_plugin_sdk::prelude::*;
use std::collections::BTreeSet;

pub fn valid(c: &Value) -> bool {
    let Some(group) = c.get("group") else { return true };
    let members: Vec<_> = match group {
        Value::String(_) => vec![group],
        Value::Array(members) => members.iter().collect(),
        _ => return false,
    };
    members.len() <= 256
        && group.to_string().len() <= 4096
        && members
            .iter()
            .all(|v| v.as_str().is_some_and(|s| !s.is_empty() && s.len() <= 255 && !s.chars().any(char::is_control)))
}

pub fn same_without_members(a: &Value, b: &Value) -> bool {
    let without = |v: &Value| {
        let mut v = v.clone();
        v.as_object_mut().unwrap().remove("group");
        v
    };
    without(a) == without(b)
}

impl Mqtt {
    pub fn sync_groups(&mut self) -> Result<()> {
        let mut updates = Vec::new();
        for (uid, entity) in &self.ents {
            let attrs = entity.cfg.get("group").map(|group| {
                let members: Vec<_> = match group {
                    Value::String(member) => vec![member.as_str()],
                    Value::Array(members) => members.iter().filter_map(Value::as_str).collect(),
                    _ => vec![], // Discovery validation owns the shape.
                };
                let mut seen = BTreeSet::new();
                let mut ids = Vec::new();
                let mut missing = 0;
                for member in members {
                    let member_uid = format!("{}:{member}", entity.component);
                    if member_uid == *uid || !seen.insert(member) {
                        continue;
                    }
                    if let Some(member) = self.ents.get(&member_uid) {
                        ids.push(member.entity.id.clone());
                    } else {
                        missing += 1;
                    }
                }
                let mut attrs = json!({"mqtt_group":true,"entity_id":ids,"mqtt_group_unresolved":missing});
                if attrs.to_string().len() > 4096 {
                    attrs = json!({"mqtt_group":true,"entity_id":[],"mqtt_group_error":
                        "This group's member list is too large to display."});
                }
                attrs
            });
            if entity.group != attrs {
                updates.push((uid.clone(), attrs));
            }
        }
        for (uid, attrs) in updates {
            let active = self.conn.is_some() && self.config_topics.values().any(|id| id == &uid);
            let entity = self.ents.get_mut(&uid).unwrap();
            entity.group = attrs;
            if active {
                entity.render()?;
            } else {
                let mut attrs = json!({});
                entity.add_template_issues(&mut attrs);
                entity.entity.set("unavailable", attrs)?;
            }
        }
        Ok(())
    }
}
