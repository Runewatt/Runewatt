//! Signed, declarative setup metadata. Installation never implies connectivity.
use crate::{Error, Manifest, error::Result};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Setup {
    pub instructions: String,
    pub status_entity: StatusEntity,
    pub test_service: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub actions: Vec<SetupAction>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StatusEntity {
    pub domain: String,
    pub unique_id: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SetupAction {
    pub service: String,
    pub title: String,
    pub description: String,
}

pub fn validate(m: &Manifest) -> Result<()> {
    let Some(s) = &m.setup else { return Ok(()) };
    let text = |v: &str, max| !v.trim().is_empty() && v.len() <= max && !v.chars().any(char::is_control);
    let own_service = |v: &str| {
        v.split_once('.').is_some_and(|(d, n)| {
            m.domains.iter().any(|domain| domain == d)
                && !n.is_empty()
                && n.len() <= 64
                && n.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_')
        })
    };
    if m.is_theme_pack()
        || !text(&s.instructions, 2000)
        || !m.entity_domains.contains(&s.status_entity.domain)
        || !text(&s.status_entity.unique_id, 255)
        || !own_service(&s.test_service)
        || s.actions.len() > 4
    {
        return Err(Error::Manifest("invalid setup metadata or service outside the plugin's domains".into()));
    }
    let mut services = std::collections::BTreeSet::from([s.test_service.as_str()]);
    for a in &s.actions {
        if !own_service(&a.service)
            || !services.insert(&a.service)
            || !text(&a.title, 100)
            || !text(&a.description, 1000)
        {
            return Err(Error::Manifest("invalid or duplicate setup action".into()));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn setup_cannot_invoke_foreign_services_or_read_foreign_domains() {
        let mut m: Manifest = serde_json::from_value(json!({"manifest_version":1,"id":"runewatt.test",
            "name":"Test","version":"0.1.0","api":"0.2.0","domains":["example"],"entity_domains":["sensor"],
            "setup":{"instructions":"Enter the address, then test.","status_entity":{"domain":"sensor","unique_id":"connection"},
                "test_service":"example.test_connection","actions":[{"service":"example.pair","title":"Pair","description":"Press the link button first."}]}})).unwrap();
        validate(&m).unwrap();
        let good = m.clone();
        m.setup.as_mut().unwrap().test_service = "lock.unlock".into();
        assert!(validate(&m).is_err());
        m = good.clone();
        m.setup.as_mut().unwrap().status_entity.domain = "lock".into();
        assert!(validate(&m).is_err());
        m = good.clone();
        m.setup.as_mut().unwrap().actions[0].service = "example.test_connection".into();
        assert!(validate(&m).is_err());
        m = good;
        m.setup = None;
        assert!(serde_json::to_value(m).unwrap().get("setup").is_none(), "old package digests stay stable");
    }
}
