//! Declarative plugin interfaces. No plugin code is executed in the browser.
use crate::{Error, Manifest, Result};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(deny_unknown_fields)]
pub struct UiPage {
    pub id: String,
    pub title: String,
    pub icon: String,
    pub components: Vec<Component>,
    /// page, entity, card; an entity-bound page requires an explicitly selected owned entity.
    #[cfg_attr(feature = "ts", ts(type = "('page' | 'entity' | 'card')[]"))]
    pub placements: Vec<String>,
    #[serde(default)]
    pub entity_domains: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub requires_attribute: Option<String>,
    /// Exact service names, restricted to the plugin's own namespaces/entity domains.
    #[serde(default)]
    pub services: Vec<String>,
}
pub fn slug(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
}
pub fn validate(m: &Manifest) -> Result<()> {
    let fail = || {
        Error::Manifest(
            "invalid ui_pages: bounded unique pages, bundled ui/ files and explicit owned service names required"
                .into(),
        )
    };
    if m.ui_pages.len() > 16 || (m.is_theme_pack() && !m.ui_pages.is_empty()) {
        return Err(fail());
    }
    let mut ids = BTreeSet::new();
    for p in &m.ui_pages {
        if !slug(&p.id)
            || !ids.insert(&p.id)
            || p.title.trim().is_empty()
            || p.title.len() > 80
            || p.title.chars().any(char::is_control)
            || !crate::dashboard::valid_icon(&p.icon)
            || p.placements.is_empty()
            || p.placements.len() > 3
            || p.placements.iter().any(|s| !["page", "entity", "card"].contains(&s.as_str()))
            || p.entity_domains.iter().any(|s| !m.entity_domains.contains(s))
            || (p.placements.iter().any(|s| s == "entity") && p.entity_domains.is_empty())
            || p.requires_attribute.as_ref().is_some_and(|s| !slug(s) || p.entity_domains.is_empty())
            || p.services.len() > 64
            || p.services.iter().any(|s| {
                s.split_once('.').is_none_or(|(d, svc)| {
                    !slug(d) || !slug(svc) || (!m.domains.contains(&d.into()) && !m.entity_domains.contains(&d.into()))
                })
            })
        {
            return Err(fail());
        }
        if p.components.is_empty()
            || p.components.len() > 32
            || p.components.iter().filter(|c| matches!(c, Component::Gallery { .. })).count() > 1
            || serde_json::to_vec(&p.components).map_err(|_| fail())?.len() > 64 * 1024
        {
            return Err(fail());
        }
        for c in &p.components {
            c.validate(p)?;
        }
    }
    Ok(())
}
pub fn check_files(m: &Manifest, _files: &BTreeMap<String, Vec<u8>>) -> Result<()> {
    validate(m)
}
pub fn consent(m: &Manifest) -> Vec<String> {
    m.ui_pages
        .iter()
        .flat_map(|p| {
            std::iter::once(format!("{}:declarative-v1:{}", p.id, serde_json::to_string(&p.components).unwrap()))
                .chain(p.services.iter().map(|s| format!("{}:call:{s}", p.id)))
                .chain(std::iter::once(format!("{}:binding:{}", p.id, {
                    let mut domains = p.entity_domains.clone();
                    domains.sort();
                    domains.dedup();
                    let mut placements = p.placements.clone();
                    placements.sort();
                    placements.dedup();
                    serde_json::json!([domains, p.requires_attribute, placements])
                })))
        })
        .collect()
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(rename = "UiComponent"))]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum Component {
    Text {
        text: String,
    },
    Button {
        label: String,
        service: String,
        #[serde(default)]
        #[cfg_attr(feature = "ts", ts(type = "Record<string, unknown>"))]
        data: BTreeMap<String, serde_json::Value>,
    },
    Form {
        label: String,
        service: String,
        fields: Vec<Field>,
    },
    Gallery {
        request: String,
        job: String,
        upload_begin: String,
        upload_chunk: String,
        pair: String,
    },
    /// A search box: `service` gets `{"query": ...}` and answers
    /// `{"items": [{"id", "title", "subtitle"?, "detail"?}]}`; each action is a button on
    /// every result, calling its service with `{"id": ...}`.
    Search {
        label: String,
        service: String,
        #[serde(default)]
        actions: Vec<Action>,
    },
}
/// A button on each search result.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(rename = "UiAction"))]
#[serde(deny_unknown_fields)]
pub struct Action {
    pub label: String,
    pub service: String,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(rename = "UiField"))]
#[serde(deny_unknown_fields)]
pub struct Field {
    pub name: String,
    pub label: String,
    pub kind: FieldKind,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(rename = "UiFieldKind"))]
#[serde(rename_all = "snake_case")]
pub enum FieldKind {
    Text,
    Number,
    Boolean,
}
impl Component {
    fn validate(&self, p: &UiPage) -> Result<()> {
        let fail = || Error::Manifest("invalid declarative interface component".into());
        let label = |s: &str| !s.trim().is_empty() && s.len() <= 160 && !s.chars().any(char::is_control);
        let service = |s: &String| p.services.contains(s);
        let target = |s: &str| {
            ["entity_id", "area_id", "device_id", "floor_id", "label_id", "__proto__", "constructor", "prototype"]
                .contains(&s)
        };
        let valid = match self {
            Self::Text { text } => text.len() <= 4096,
            Self::Button { label: l, service: s, data } => {
                label(l)
                    && service(s)
                    && data.len() <= 16
                    && data.iter().all(|(k, v)| {
                        slug(k)
                            && !target(k)
                            && (v.is_boolean() || v.is_number() || v.as_str().is_some_and(|s| s.len() <= 1024))
                    })
            }
            Self::Form { label: l, service: s, fields } => {
                label(l) && service(s) && !fields.is_empty() && fields.len() <= 16 && {
                    let mut names = BTreeSet::new();
                    fields.iter().all(|f| slug(&f.name) && !target(&f.name) && label(&f.label) && names.insert(&f.name))
                }
            }
            Self::Gallery { request, job, upload_begin, upload_chunk, pair } => {
                !p.entity_domains.is_empty()
                    && [request, job, upload_begin, upload_chunk, pair].into_iter().all(service)
            }
            Self::Search { label: l, service: s, actions } => {
                label(l)
                    && service(s)
                    && actions.len() <= 4
                    && actions.iter().all(|a| label(&a.label) && a.label.len() <= 40 && service(&a.service))
            }
        };
        if valid { Ok(()) } else { Err(fail()) }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn m() -> Manifest {
        serde_json::from_str(include_str!("../../../plugins/samsung-tv/pkg/runewatt-plugin.json")).unwrap()
    }
    #[test]
    fn rejects_executable_and_unknown_components() {
        let m = m();
        assert!(validate(&m).is_ok());
        for field in ["html", "script", "style", "url", "onload"] {
            let mut v = serde_json::to_value(&m).unwrap();
            v["ui_pages"][0][field] = serde_json::json!("attack");
            assert!(serde_json::from_value::<Manifest>(v).is_err());
        }
        for kind in ["iframe", "html", "script", "image"] {
            let mut v = serde_json::to_value(&m).unwrap();
            v["ui_pages"][0]["components"] = serde_json::json!([{"type":kind}]);
            assert!(serde_json::from_value::<Manifest>(v).is_err());
        }
    }
    #[test]
    fn bounds_and_permissions() {
        let mut m = m();
        let c = m.ui_pages[0].components[0].clone();
        m.ui_pages[0].components = vec![c; 33];
        assert!(validate(&m).is_err());
        m.ui_pages[0].components =
            vec![Component::Button { label: "Run".into(), service: "system.restart".into(), data: BTreeMap::new() }];
        assert!(validate(&m).is_err());
    }
    #[test]
    fn search_needs_its_own_services() {
        let mut m = m();
        let search = |service: &str, action: &str| Component::Search {
            label: "Find one".into(),
            service: service.into(),
            actions: vec![Action { label: "Use".into(), service: action.into() }],
        };
        let own = m.ui_pages[0].services[0].clone();
        m.ui_pages[0].components = vec![search(&own, &own)];
        assert!(validate(&m).is_ok());
        m.ui_pages[0].components = vec![search(&own, "system.restart")];
        assert!(validate(&m).is_err());
        m.ui_pages[0].components = vec![Component::Search {
            label: "Find one".into(),
            service: own.clone(),
            actions: vec![Action { label: "Use".into(), service: own }; 5],
        }];
        assert!(validate(&m).is_err());
    }
    #[test]
    fn changed_interface_requires_consent() {
        use crate::consent::ConsentProfile;
        let mut m = m();
        let old = ConsentProfile::from_manifest(&m, &[]);
        assert!(!old.diff(&m).needs_consent());
        m.ui_pages[0].components.push(Component::Text { text: "Changed".into() });
        assert!(old.diff(&m).needs_consent());
    }
}
