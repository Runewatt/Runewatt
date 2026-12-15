//! Localization for plugins (docs/localization.md).
//!
//! A plugin ships one JSON translation file per language, named in the manifest's
//! `translations` map (`{"fr": "translations/fr.json"}`). Each file is nested objects whose
//! leaves are strings, or plural objects (`{"one": "…", "other": "…"}`, CLDR categories).
//! The manifest's own text is the fallback for every language.
//!
//! Runewatt also ships a **common dictionary** of phrases most integrations need, already
//! translated (`locales/common/<lang>.json`): states, device classes, config labels, error
//! messages, durations. A string anywhere (manifest text, a translation file, an entity
//! name) that is exactly `@common.<path>` stands for that phrase in whatever language is
//! being shown, so a plugin written in English gets those words localized for free.
//!
//! Lookup for a language walks a chain: `fr-CA`, then `fr`, then `en`, then the manifest.
//! Placeholders are `{name}`; plural objects choose a form with the `count` argument.

use crate::plugin_ui::{Component, UiPage};
use crate::{Error, Manifest, Package, Result};
use serde_json::{Map, Value};
use std::collections::BTreeMap;
use std::sync::OnceLock;

/// Max bytes in one translation file.
pub const MAX_FILE_BYTES: usize = 64 * 1024;
/// Max languages one package may ship.
pub const MAX_LANGUAGES: usize = 64;
/// Max chars in one translated string.
pub const MAX_STRING_CHARS: usize = 2000;
/// Max leaves in one translation file.
pub const MAX_LEAVES: usize = 2048;
/// Max nesting depth of a translation file.
pub const MAX_DEPTH: usize = 6;
/// Prefix of a reference to the common dictionary.
pub const COMMON_PREFIX: &str = "@common.";
/// The language every chain ends in before the manifest text.
pub const BASE_LANGUAGE: &str = "en";
/// The optional extension that lets a plugin read the locale and translate at run time
/// (`wit/locale/v0.1.0`); a component importing it must declare it in `extensions`.
pub const EXTENSION: &str = "runewatt:locale@0.1.0";
/// The WIT package name its imports start with.
pub const WIT_PACKAGE: &str = "runewatt:locale";
/// `translate` arguments past these limits are ignored.
pub const MAX_ARGS: usize = 16;
pub const MAX_ARG_NAME_BYTES: usize = 64;
pub const MAX_ARG_VALUE_BYTES: usize = 1024;
/// A longer key is treated as unknown.
pub const MAX_KEY_BYTES: usize = 256;

/// Top-level sections a plugin translation file may have.
pub const SECTIONS: &[&str] =
    &["name", "description", "capabilities", "config", "entity", "services", "messages", "ui_pages", "setup"];

const PLURAL_CATEGORIES: &[&str] = &["zero", "one", "two", "few", "many", "other"];

/// Languages the common dictionary ships in.
pub const COMMON_LANGUAGES: &[&str] = &[
    "en", "cs", "da", "de", "el", "es", "fi", "fr", "hu", "it", "ja", "ko", "nb", "nl", "pl", "pt", "pt-PT", "ro",
    "ru", "sv", "tr", "uk", "zh-Hans", "zh-Hant",
];

fn common_source(lang: &str) -> Option<&'static str> {
    match lang {
        "en" => Some(include_str!("../locales/common/en.json")),
        "cs" => Some(include_str!("../locales/common/cs.json")),
        "da" => Some(include_str!("../locales/common/da.json")),
        "de" => Some(include_str!("../locales/common/de.json")),
        "el" => Some(include_str!("../locales/common/el.json")),
        "es" => Some(include_str!("../locales/common/es.json")),
        "fi" => Some(include_str!("../locales/common/fi.json")),
        "fr" => Some(include_str!("../locales/common/fr.json")),
        "hu" => Some(include_str!("../locales/common/hu.json")),
        "it" => Some(include_str!("../locales/common/it.json")),
        "ja" => Some(include_str!("../locales/common/ja.json")),
        "ko" => Some(include_str!("../locales/common/ko.json")),
        "nb" => Some(include_str!("../locales/common/nb.json")),
        "nl" => Some(include_str!("../locales/common/nl.json")),
        "pl" => Some(include_str!("../locales/common/pl.json")),
        "pt" => Some(include_str!("../locales/common/pt.json")),
        "pt-PT" => Some(include_str!("../locales/common/pt-PT.json")),
        "ro" => Some(include_str!("../locales/common/ro.json")),
        "ru" => Some(include_str!("../locales/common/ru.json")),
        "sv" => Some(include_str!("../locales/common/sv.json")),
        "tr" => Some(include_str!("../locales/common/tr.json")),
        "uk" => Some(include_str!("../locales/common/uk.json")),
        "zh-Hans" => Some(include_str!("../locales/common/zh-Hans.json")),
        "zh-Hant" => Some(include_str!("../locales/common/zh-Hant.json")),
        _ => None,
    }
}

/// The common dictionary for one language, parsed once.
pub fn common(lang: &str) -> Option<&'static Value> {
    static CACHE: OnceLock<BTreeMap<&'static str, Value>> = OnceLock::new();
    let all = CACHE.get_or_init(|| {
        COMMON_LANGUAGES
            .iter()
            .map(|l| (*l, serde_json::from_str(common_source(l).unwrap()).expect("common dictionary is valid JSON")))
            .collect()
    });
    all.get(lang)
}

/// Is `tag` a language tag we accept: `ll`, `lll`, optionally `-Ssss` (script) and/or
/// `-RR`/`-999` (region), in canonical case (`fr`, `fr-CA`, `zh-Hant`, `es-419`)?
pub fn valid_language(tag: &str) -> bool {
    let mut parts = tag.split('-');
    let Some(lang) = parts.next() else { return false };
    if !(2..=3).contains(&lang.len()) || !lang.bytes().all(|b| b.is_ascii_lowercase()) {
        return false;
    }
    let mut seen_script = false;
    let mut seen_region = false;
    for p in parts {
        let script =
            p.len() == 4 && p.as_bytes()[0].is_ascii_uppercase() && p.bytes().skip(1).all(|b| b.is_ascii_lowercase());
        let region = (p.len() == 2 && p.bytes().all(|b| b.is_ascii_uppercase()))
            || (p.len() == 3 && p.bytes().all(|b| b.is_ascii_digit()));
        if script && !seen_script && !seen_region {
            seen_script = true;
        } else if region && !seen_region {
            seen_region = true;
        } else {
            return false;
        }
    }
    true
}

/// Put a loosely written tag (`fr_ca`, `FR-ca`, `pt-br`) in canonical case, or `None`.
pub fn normalize_language(tag: &str) -> Option<String> {
    let parts: Vec<String> = tag
        .trim()
        .split(['-', '_'])
        .enumerate()
        .map(|(i, p)| match (i, p.len()) {
            (0, _) => p.to_ascii_lowercase(),
            (_, 4) => {
                let mut s = p.to_ascii_lowercase();
                s[..1].make_ascii_uppercase();
                s
            }
            _ => p.to_ascii_uppercase(),
        })
        .collect();
    let t = parts.join("-");
    valid_language(&t).then_some(t)
}

/// The languages to try for `lang`, most specific first, ending in [`BASE_LANGUAGE`]:
/// `zh-Hant-TW` → `zh-Hant-TW`, `zh-Hant`, `zh`, `en`.
pub fn language_chain(lang: &str) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(l) = normalize_language(lang) {
        let parts: Vec<&str> = l.split('-').collect();
        for n in (1..=parts.len()).rev() {
            out.push(parts[..n].join("-"));
        }
        // Chinese is written in two scripts, and a tag often names only the region:
        // `zh-CN` and plain `zh` read Simplified, `zh-TW`, `zh-HK` and `zh-MO` Traditional.
        if parts[0] == "zh" && !parts.iter().any(|p| p.len() == 4) {
            let script = if parts.iter().any(|p| matches!(*p, "TW" | "HK" | "MO")) { "zh-Hant" } else { "zh-Hans" };
            out.insert(out.len() - 1, script.to_string());
        }
        // Portuguese outside Brazil (Portugal, Angola, Mozambique, …) is written the European way,
        // which plain `pt` (Brazilian) isn't.
        if parts[0] == "pt" && parts.len() > 1 && parts[1] != "PT" && parts[1] != "BR" {
            out.insert(out.len() - 1, "pt-PT".to_string());
        }
        // Norwegian has two written forms; Bokmål (`nb`) is the one most write, and the one a
        // reader of plain `no`, or of Nynorsk (`nn`), reads best after their own.
        if parts[0] == "no" || parts[0] == "nn" {
            out.push("nb".to_string());
        }
    }
    if !out.iter().any(|l| l == BASE_LANGUAGE) {
        out.push(BASE_LANGUAGE.to_string());
    }
    out
}

/// The CLDR plural category of `n` in `lang` (integers; the languages most homes use).
pub fn plural_category(lang: &str, n: f64) -> &'static str {
    let base = lang.split('-').next().unwrap_or(lang);
    let int = n.fract() == 0.0;
    let i = n.abs().trunc() as u64;
    // European Portuguese counts 0 as plural, unlike Brazilian: "0 minutos".
    if base == "pt" && language_chain(lang).iter().any(|l| l == "pt-PT") {
        return if int && i == 1 { "one" } else { "other" };
    }
    match base {
        // No plural forms.
        "ja" | "zh" | "ko" | "vi" | "th" | "id" | "ms" | "lo" | "my" => "other",
        // 0 and 1 are singular.
        "fr" | "pt" | "hy" | "kab" => {
            if i <= 1 {
                "one"
            } else if int && i != 0 && i.is_multiple_of(1_000_000) {
                "many"
            } else {
                "other"
            }
        }
        "ru" | "uk" | "be" | "sr" | "hr" | "bs" => {
            if !int {
                "other"
            } else if i % 10 == 1 && i % 100 != 11 {
                "one"
            } else if (2..=4).contains(&(i % 10)) && !(12..=14).contains(&(i % 100)) {
                "few"
            } else {
                "many"
            }
        }
        "pl" => {
            if !int {
                "other"
            } else if i == 1 {
                "one"
            } else if (2..=4).contains(&(i % 10)) && !(12..=14).contains(&(i % 100)) {
                "few"
            } else {
                "many"
            }
        }
        "ar" => {
            let m = i % 100;
            if !int {
                "other"
            } else if i == 0 {
                "zero"
            } else if i == 1 {
                "one"
            } else if i == 2 {
                "two"
            } else if (3..=10).contains(&m) {
                "few"
            } else if (11..=99).contains(&m) {
                "many"
            } else {
                "other"
            }
        }
        // Romanian (and Moldovan): 1 is singular; 0, fractions and 2 to 19 (also 101 to 119, …)
        // take "few"; 20 and up otherwise take "other", with "de": "20 de minute".
        "ro" | "mo" => {
            if int && i == 1 {
                "one"
            } else if !int || i == 0 || (1..=19).contains(&(i % 100)) {
                "few"
            } else {
                "other"
            }
        }
        "cs" | "sk" => {
            if !int {
                "many"
            } else if i == 1 {
                "one"
            } else if (2..=4).contains(&i) {
                "few"
            } else {
                "other"
            }
        }
        _ => {
            if int && i == 1 {
                "one"
            } else {
                "other"
            }
        }
    }
}

fn is_plural(m: &Map<String, Value>) -> bool {
    m.contains_key("other") && m.iter().all(|(k, v)| PLURAL_CATEGORIES.contains(&k.as_str()) && v.is_string())
}

fn get<'a>(root: &'a Value, path: &[&str]) -> Option<&'a Value> {
    let mut v = root;
    for seg in path {
        v = v.as_object()?.get(*seg)?;
    }
    match v {
        Value::String(_) => Some(v),
        Value::Object(m) if is_plural(m) => Some(v),
        _ => None,
    }
}

/// Does the common dictionary (in [`BASE_LANGUAGE`]) have `path`?
pub fn common_has(path: &str) -> bool {
    common(BASE_LANGUAGE).and_then(|c| get(c, &path.split('.').collect::<Vec<_>>())).is_some()
}

/// Run-time translation (`runewatt:locale` `translate`): `key` is a dotted path into the
/// plugin's files (`messages.filter_due`) or an `@common.` reference. Never fails; an
/// unknown key comes back humanized. Arguments past the limits are dropped.
pub fn translate(cat: &Catalog, lang: &str, key: &str, args: &[(String, String)]) -> String {
    let args: Vec<(&str, &str)> = args
        .iter()
        .filter(|(k, v)| k.len() <= MAX_ARG_NAME_BYTES && v.len() <= MAX_ARG_VALUE_BYTES)
        .take(MAX_ARGS)
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();
    if key.len() > MAX_KEY_BYTES || key.is_empty() {
        return humanize(key.get(..MAX_KEY_BYTES.min(key.len())).unwrap_or(""));
    }
    if key.starts_with(COMMON_PREFIX) {
        return render(&Value::String(key.to_string()), lang, &args);
    }
    let path: Vec<&str> = key.split('.').collect();
    cat.text(lang, &path, None, &args).unwrap_or_else(|| fill(&humanize(key), &args))
}

/// Look `path` (dotted, after `@common.`) up in the common dictionary for `lang`'s chain.
pub fn common_lookup(lang: &str, path: &str) -> Option<&'static Value> {
    let segs: Vec<&str> = path.split('.').collect();
    language_chain(lang).iter().find_map(|l| common(l).and_then(|c| get(c, &segs)))
}

/// The last resort for a reference nobody can resolve (a newer common key on an older
/// server): its last segment, humanized (`@common.config.api_key` → "Api key").
fn humanize(path: &str) -> String {
    let last = path.rsplit('.').next().unwrap_or(path).replace('_', " ");
    let mut c = last.chars();
    c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
}

/// Turn a leaf into text for `lang`: pick the plural form, follow an `@common.` reference
/// (one level), fill `{placeholders}`. Unknown placeholders are left as written.
pub fn render(leaf: &Value, lang: &str, args: &[(&str, &str)]) -> String {
    let pick = |v: &Value| -> String {
        match v {
            Value::String(s) => s.clone(),
            Value::Object(m) => {
                let n = args.iter().find(|(k, _)| *k == "count").and_then(|(_, v)| v.parse::<f64>().ok());
                let cat = n.map(|n| plural_category(lang, n)).unwrap_or("other");
                m.get(cat).or_else(|| m.get("other")).and_then(Value::as_str).unwrap_or_default().to_string()
            }
            _ => String::new(),
        }
    };
    let mut text = pick(leaf);
    if let Some(path) = text.strip_prefix(COMMON_PREFIX) {
        let path = path.to_string();
        text = common_lookup(lang, &path).map(&pick).unwrap_or_else(|| humanize(&path));
    }
    fill(&text, args)
}

/// Replace `{name}` with its argument.
pub fn fill(text: &str, args: &[(&str, &str)]) -> String {
    if args.is_empty() || !text.contains('{') {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find('{') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        match after.find('}') {
            Some(end) if args.iter().any(|(k, _)| *k == &after[..end]) => {
                let key = &after[..end];
                out.push_str(args.iter().find(|(k, _)| *k == key).map(|(_, v)| *v).unwrap_or_default());
                rest = &after[end + 1..];
            }
            _ => {
                out.push('{');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

/// A string that may be a common reference, rendered for `lang` (for manifest text and
/// entity names, which have no translation-file entry of their own).
pub fn text(s: &str, lang: &str) -> String {
    if s.starts_with(COMMON_PREFIX) { render(&Value::String(s.to_string()), lang, &[]) } else { s.to_string() }
}

/// A plugin's translations, one parsed file per language.
#[derive(Debug, Clone, Default)]
pub struct Catalog {
    files: BTreeMap<String, Value>,
}

impl Catalog {
    /// Parse every translation file the manifest names (checked when the package loaded).
    pub fn from_package(pkg: &Package) -> Self {
        let mut files = BTreeMap::new();
        for (lang, path) in &pkg.manifest().translations {
            if let Some(v) = pkg.files().get(path).and_then(|b| serde_json::from_slice::<Value>(b).ok()) {
                files.insert(lang.clone(), v);
            }
        }
        Catalog { files }
    }

    /// A catalog from files already parsed (tests, the harness).
    pub fn from_files(files: BTreeMap<String, Value>) -> Self {
        Catalog { files }
    }

    pub fn languages(&self) -> impl Iterator<Item = &str> {
        self.files.keys().map(String::as_str)
    }

    /// The leaf for `path` in `lang`'s chain, if a translation file has one.
    pub fn leaf(&self, lang: &str, path: &[&str]) -> Option<&Value> {
        language_chain(lang).iter().find_map(|l| self.files.get(l).and_then(|f| get(f, path)))
    }

    /// `path` rendered for `lang`, falling back to `fallback` (the manifest text, which may
    /// itself be an `@common.` reference) when no translation file has it.
    pub fn text(&self, lang: &str, path: &[&str], fallback: Option<&str>, args: &[(&str, &str)]) -> Option<String> {
        match self.leaf(lang, path) {
            Some(leaf) => Some(render(leaf, lang, args)),
            None => fallback.map(|f| render(&Value::String(f.to_string()), lang, args)),
        }
    }

    /// Every leaf for `lang` as `(dotted path, text)`, translation files merged along the
    /// chain (more specific wins), references and plurals resolved with no arguments.
    pub fn flatten(&self, lang: &str) -> BTreeMap<String, String> {
        let mut out = BTreeMap::new();
        for l in language_chain(lang).iter().rev() {
            if let Some(f) = self.files.get(l) {
                walk(f, &mut Vec::new(), &mut |path, leaf| {
                    out.insert(path.join("."), render(leaf, lang, &[]));
                });
            }
        }
        out
    }
}

impl Catalog {
    /// Text a reader of `lang` would see in English: keys the manifest or the English file
    /// has that `lang`'s own chain (English aside) doesn't. `@common.` references aren't
    /// counted, since the common dictionary already translates them. For `rwp inspect`.
    pub fn missing(&self, m: &Manifest, lang: &str) -> Vec<String> {
        let mut base: Vec<String> = Vec::new();
        let mut add = |path: String, text: &str| {
            if !text.starts_with(COMMON_PREFIX) {
                base.push(path);
            }
        };
        add("name".into(), &m.name);
        add("description".into(), &m.description);
        for c in &m.capabilities {
            add(format!("capabilities.{}", c.capability), &c.reason);
        }
        if let Some(props) = m.config_schema.as_ref().and_then(|s| s.get("properties")).and_then(Value::as_object) {
            for (name, p) in props {
                for key in ["title", "description"] {
                    if let Some(t) = p.get(key).and_then(Value::as_str) {
                        add(format!("config.{name}.{key}"), t);
                    }
                }
            }
        }
        for (path, text) in page_texts(m) {
            add(path, &text);
        }
        if let Some(en) = self.files.get(BASE_LANGUAGE) {
            walk(en, &mut Vec::new(), &mut |path, leaf| {
                if !leaf.as_str().is_some_and(|t| t.starts_with(COMMON_PREFIX)) {
                    add(path.join("."), "");
                }
            });
        }
        base.sort();
        base.dedup();
        let own: Vec<&Value> =
            language_chain(lang).iter().filter(|l| *l != BASE_LANGUAGE).filter_map(|l| self.files.get(l)).collect();
        base.into_iter()
            .filter(|path| {
                let parts: Vec<&str> = split_key(path);
                !own.iter().any(|f| get(f, &parts).is_some())
            })
            .collect()
    }
}

/// A dotted key back into path segments; a capability or a setup action's service (which
/// may hold dots) stays whole.
fn split_key(path: &str) -> Vec<&str> {
    match path.split_once('.') {
        Some(("capabilities", cap)) => vec!["capabilities", cap],
        Some(("setup", rest)) => match rest.strip_prefix("actions.").and_then(|a| a.rsplit_once('.')) {
            Some((service, field)) => vec!["setup", "actions", service, field],
            None => path.split('.').collect(),
        },
        _ => path.split('.').collect(),
    }
}

fn walk<'a>(v: &'a Value, path: &mut Vec<&'a str>, f: &mut impl FnMut(&[&str], &Value)) {
    match v {
        Value::String(_) => f(path, v),
        Value::Object(m) if is_plural(m) => f(path, v),
        Value::Object(m) => {
            for (k, child) in m {
                path.push(k);
                walk(child, path, f);
                path.pop();
            }
        }
        _ => {}
    }
}

/// The manifest as shown to someone reading `lang`: name, description, capability reasons
/// and config field titles/descriptions translated, `@common.` references resolved. Enum
/// labels from `config.<field>.options.<value>` land in a display-only `x-enum-labels`
/// keyword on the field (the stored schema never has it).
pub fn localize_manifest(m: &Manifest, cat: &Catalog, lang: &str) -> Manifest {
    let mut out = m.clone();
    out.name = cat.text(lang, &["name"], Some(&m.name), &[]).unwrap_or_default();
    out.description = cat.text(lang, &["description"], Some(&m.description), &[]).unwrap_or_default();
    if let Some(s) = &mut out.setup {
        s.instructions = cat.text(lang, &["setup", "instructions"], Some(&s.instructions), &[]).unwrap_or_default();
        for a in &mut s.actions {
            a.title =
                cat.text(lang, &["setup", "actions", &a.service, "title"], Some(&a.title), &[]).unwrap_or_default();
            a.description = cat
                .text(lang, &["setup", "actions", &a.service, "description"], Some(&a.description), &[])
                .unwrap_or_default();
        }
        for (i, step) in s.steps.iter_mut().enumerate() {
            *step = cat.text(lang, &["setup", "steps", &i.to_string()], Some(step), &[]).unwrap_or_default();
        }
        // Link addresses are never translated: only the button text.
        for (i, link) in s.links.iter_mut().enumerate() {
            link.title = cat
                .text(lang, &["setup", "links", &i.to_string(), "title"], Some(&link.title), &[])
                .unwrap_or_default();
        }
    }
    for c in &mut out.capabilities {
        let reason = c.reason.clone();
        c.reason = cat.text(lang, &["capabilities", &c.capability], Some(&reason), &[]).unwrap_or_default();
    }
    if let Some(props) = out.config_schema.as_mut().and_then(|s| s.get_mut("properties")).and_then(Value::as_object_mut)
    {
        for (name, p) in props.iter_mut() {
            let Some(p) = p.as_object_mut() else { continue };
            for key in ["title", "description"] {
                let fallback = p.get(key).and_then(Value::as_str).map(str::to_string);
                if let Some(t) = cat.text(lang, &["config", name, key], fallback.as_deref(), &[]) {
                    p.insert(key.into(), Value::String(t));
                }
            }
            let values: Vec<String> = p
                .get("enum")
                .or_else(|| p.get("items").and_then(|i| i.get("enum")))
                .and_then(Value::as_array)
                .map(|a| a.iter().map(|v| v.as_str().map_or_else(|| v.to_string(), str::to_string)).collect())
                .unwrap_or_default();
            let labels: Map<String, Value> = values
                .iter()
                .filter_map(|v| {
                    cat.text(lang, &["config", name, "options", v], None, &[]).map(|t| (v.clone(), Value::String(t)))
                })
                .collect();
            if !labels.is_empty() {
                p.insert("x-enum-labels".into(), Value::Object(labels));
            }
        }
    }
    out
}

/// The most a page's components may serialize to; the web app refuses larger pages.
const MAX_PAGE_COMPONENT_BYTES: usize = 64 * 1024;

/// A declarative plugin page (docs/plugin-ui.md) as shown to someone reading `lang`: its
/// title and each component's text, label and field labels from the translation files'
/// `ui_pages` section, `@common.` references resolved. Service names, data and layout are
/// never translated. If translated text would make the page too large to show, the
/// components stay in the manifest's language.
pub fn localize_page(page: &UiPage, cat: &Catalog, lang: &str) -> UiPage {
    let mut out = page.clone();
    let tr = |index: usize, rest: &[&str], fallback: &str| {
        let index = index.to_string();
        let mut path = vec!["ui_pages", page.id.as_str(), "components", index.as_str()];
        path.extend_from_slice(rest);
        cat.text(lang, &path, Some(fallback), &[]).unwrap_or_else(|| fallback.to_string())
    };
    out.title = cat.text(lang, &["ui_pages", &page.id, "title"], Some(&page.title), &[]).unwrap_or_default();
    for (i, c) in out.components.iter_mut().enumerate() {
        match c {
            Component::Text { text } => *text = tr(i, &["text"], text),
            Component::Button { label, .. } => *label = tr(i, &["label"], label),
            Component::Form { label, fields, .. } => {
                *label = tr(i, &["label"], label);
                for f in fields {
                    f.label = tr(i, &["fields", &f.name], &f.label);
                }
            }
            Component::Search { label, actions, .. } => {
                *label = tr(i, &["label"], label);
                for (j, a) in actions.iter_mut().enumerate() {
                    a.label = tr(i, &["actions", &j.to_string()], &a.label);
                }
            }
            Component::Gallery { .. } => {}
        }
    }
    if serde_json::to_vec(&out.components).map_or(true, |b| b.len() > MAX_PAGE_COMPONENT_BYTES) {
        out.components = page.components.clone();
    }
    out
}

/// Every translatable string in the manifest's declarative pages, by translation path.
fn page_texts(m: &Manifest) -> Vec<(String, String)> {
    let mut out = vec![];
    if let Some(s) = &m.setup {
        out.push(("setup.instructions".into(), s.instructions.clone()));
        for a in &s.actions {
            out.push((format!("setup.actions.{}.title", a.service), a.title.clone()));
            out.push((format!("setup.actions.{}.description", a.service), a.description.clone()));
        }
        for (i, step) in s.steps.iter().enumerate() {
            out.push((format!("setup.steps.{i}"), step.clone()));
        }
        for (i, link) in s.links.iter().enumerate() {
            out.push((format!("setup.links.{i}.title"), link.title.clone()));
        }
    }
    for p in &m.ui_pages {
        out.push((format!("ui_pages.{}.title", p.id), p.title.clone()));
        for (i, c) in p.components.iter().enumerate() {
            let at = format!("ui_pages.{}.components.{i}", p.id);
            match c {
                Component::Text { text } => out.push((format!("{at}.text"), text.clone())),
                Component::Button { label, .. } => out.push((format!("{at}.label"), label.clone())),
                Component::Form { label, fields, .. } => {
                    out.push((format!("{at}.label"), label.clone()));
                    for f in fields {
                        out.push((format!("{at}.fields.{}", f.name), f.label.clone()));
                    }
                }
                Component::Search { label, actions, .. } => {
                    out.push((format!("{at}.label"), label.clone()));
                    for (j, a) in actions.iter().enumerate() {
                        out.push((format!("{at}.actions.{j}"), a.label.clone()));
                    }
                }
                Component::Gallery { .. } => {}
            }
        }
    }
    out
}

/// A translated page title or label: one line, at most `max` UTF-16 units (what the web
/// app measures).
fn short_text(v: &Value, max: usize, at: &str) -> std::result::Result<(), String> {
    match v.as_str() {
        Some(s) if !s.trim().is_empty() && !s.contains('\n') && s.encode_utf16().count() <= max => Ok(()),
        _ => Err(format!("{at} must be one non-empty line of at most {max} characters")),
    }
}

fn check_ui_pages(m: &Manifest, section: &Value) -> std::result::Result<(), String> {
    for (id, p) in section.as_object().ok_or("ui_pages must be an object")? {
        let page = m.ui_pages.iter().find(|x| &x.id == id).ok_or(format!("ui_pages.{id}: not a page in ui_pages"))?;
        for (key, v) in p.as_object().ok_or(format!("ui_pages.{id} must be an object"))? {
            match key.as_str() {
                "title" => short_text(v, 80, &format!("ui_pages.{id}.title"))?,
                "components" => {
                    for (i, c) in v.as_object().ok_or(format!("ui_pages.{id}.components must be an object"))? {
                        let component = i
                            .parse::<usize>()
                            .ok()
                            .filter(|n| n.to_string() == *i)
                            .and_then(|n| page.components.get(n))
                            .ok_or(format!("ui_pages.{id}.components.{i}: no component at that index"))?;
                        for (k, t) in c.as_object().ok_or(format!("ui_pages.{id}.components.{i} must be an object"))? {
                            let at = format!("ui_pages.{id}.components.{i}.{k}");
                            match (component, k.as_str()) {
                                (Component::Text { .. }, "text") if t.is_string() => {}
                                (
                                    Component::Button { .. } | Component::Form { .. } | Component::Search { .. },
                                    "label",
                                ) => {
                                    short_text(t, 160, &at)?;
                                }
                                (Component::Form { fields, .. }, "fields") => {
                                    for (name, label) in t.as_object().ok_or(format!("{at} must be an object"))? {
                                        if !fields.iter().any(|f| &f.name == name) {
                                            return Err(format!("{at}.{name}: not a field of this form"));
                                        }
                                        short_text(label, 160, &format!("{at}.{name}"))?;
                                    }
                                }
                                (Component::Search { actions, .. }, "actions") => {
                                    for (j, label) in t.as_object().ok_or(format!("{at} must be an object"))? {
                                        if !j.parse::<usize>().is_ok_and(|n| n.to_string() == *j && n < actions.len()) {
                                            return Err(format!("{at}.{j}: no action at that index"));
                                        }
                                        short_text(label, 40, &format!("{at}.{j}"))?;
                                    }
                                }
                                _ => return Err(format!("{at}: not text this component has")),
                            }
                        }
                    }
                }
                other => return Err(format!("ui_pages.{id}.{other}: expected title or components")),
            }
        }
    }
    Ok(())
}

/// Check every translation file a package ships. `strict` (packing) also refuses
/// `@common.` references this build doesn't know; installs accept them (the plugin may be
/// newer than the server) and show the humanized key until the server catches up.
pub fn check_package(m: &Manifest, files: &BTreeMap<String, Vec<u8>>, strict: bool) -> Result<()> {
    let err = |msg: String| Err(Error::Package(msg));
    if m.translations.len() > MAX_LANGUAGES {
        return err(format!("translations: at most {MAX_LANGUAGES} languages"));
    }
    if strict {
        for (what, s) in manifest_texts(m) {
            check_reference(&s, strict).map_err(|e| Error::Package(format!("{what}: {e}")))?;
        }
    }
    for (lang, path) in &m.translations {
        if !valid_language(lang) {
            return err(format!("translations: {lang:?} is not a language tag (e.g. \"fr\", \"pt-BR\")"));
        }
        let Some(bytes) = files.get(path) else { return err(format!("translations: {path} is missing")) };
        if bytes.len() > MAX_FILE_BYTES {
            return err(format!("{path}: over {} KiB", MAX_FILE_BYTES / 1024));
        }
        let v: Value = serde_json::from_slice(bytes).map_err(|e| Error::Package(format!("{path}: {e}")))?;
        check_file(m, &v, strict).map_err(|e| Error::Package(format!("{path}: {e}")))?;
    }
    Ok(())
}

fn manifest_texts(m: &Manifest) -> Vec<(String, String)> {
    let mut out = vec![("name".to_string(), m.name.clone()), ("description".into(), m.description.clone())];
    for c in &m.capabilities {
        out.push((format!("capability {} reason", c.capability), c.reason.clone()));
    }
    if let Some(props) = m.config_schema.as_ref().and_then(|s| s.get("properties")).and_then(Value::as_object) {
        for (name, p) in props {
            for key in ["title", "description"] {
                if let Some(s) = p.get(key).and_then(Value::as_str) {
                    out.push((format!("config_schema.{name}.{key}"), s.to_string()));
                }
            }
        }
    }
    out.extend(page_texts(m));
    out
}

fn check_reference(s: &str, strict: bool) -> std::result::Result<(), String> {
    let Some(path) = s.strip_prefix(COMMON_PREFIX) else { return Ok(()) };
    let well_formed = !path.is_empty()
        && path.split('.').all(|seg| {
            !seg.is_empty() && seg.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
        });
    if !well_formed {
        return Err(format!("{s:?} is not a valid common reference (e.g. \"@common.config.host\")"));
    }
    if strict && !common_has(path) {
        return Err(format!("{s:?}: the common dictionary has no {path:?} (see docs/localization.md)"));
    }
    Ok(())
}

fn check_file(m: &Manifest, v: &Value, strict: bool) -> std::result::Result<(), String> {
    let top = v.as_object().ok_or("must be a JSON object")?;
    let mut leaves = 0usize;
    check_node(v, 0, &mut leaves, strict)?;
    for (k, child) in top {
        match k.as_str() {
            "name" | "description" => {
                if !child.is_string() {
                    return Err(format!("{k} must be a string"));
                }
            }
            "capabilities" => {
                for cap in child.as_object().ok_or("capabilities must be an object")?.keys() {
                    if !m.capabilities.iter().any(|c| &c.capability == cap) {
                        return Err(format!("capabilities.{cap:?}: the manifest doesn't request it"));
                    }
                }
            }
            "config" => {
                let props = m.config_schema.as_ref().and_then(|s| s.get("properties")).and_then(Value::as_object);
                for (field, f) in child.as_object().ok_or("config must be an object")? {
                    if !props.is_some_and(|p| p.contains_key(field)) {
                        return Err(format!("config.{field}: not a field in config_schema"));
                    }
                    for key in f.as_object().ok_or(format!("config.{field} must be an object"))?.keys() {
                        if !["title", "description", "options"].contains(&key.as_str()) {
                            return Err(format!("config.{field}.{key}: expected title, description or options"));
                        }
                    }
                }
            }
            "entity" => {
                for domain in child.as_object().ok_or("entity must be an object")?.keys() {
                    if !m.allows_entity_domain(domain) {
                        return Err(format!("entity.{domain}: not in the manifest's entity_domains"));
                    }
                }
            }
            "services" | "messages" => {
                if !child.is_object() {
                    return Err(format!("{k} must be an object"));
                }
            }
            "ui_pages" => check_ui_pages(m, child)?,
            "setup" => {
                let setup = m.setup.as_ref().ok_or("setup translations need setup metadata")?;
                for (key, value) in child.as_object().ok_or("setup must be an object")? {
                    match key.as_str() {
                        "instructions" => short_text(value, 2000, "setup.instructions")?,
                        "actions" => {
                            for (service, action) in value.as_object().ok_or("setup.actions must be an object")? {
                                if !setup.actions.iter().any(|a| &a.service == service) {
                                    return Err(format!("unknown setup action {service}"));
                                }
                                for (field, text) in action.as_object().ok_or("setup action must be an object")? {
                                    let max = match field.as_str() {
                                        "title" => 100,
                                        "description" => 1000,
                                        _ => return Err(format!("unknown setup action field {field}")),
                                    };
                                    short_text(text, max, "setup action text")?;
                                }
                            }
                        }
                        "steps" => {
                            for (i, text) in value.as_object().ok_or("setup.steps must be an object by step number")? {
                                if !i.parse::<usize>().is_ok_and(|i| i < setup.steps.len()) {
                                    return Err(format!("setup.steps.{i}: no such step"));
                                }
                                short_text(text, crate::setup::MAX_STEP_LEN, "setup step")?;
                            }
                        }
                        "links" => {
                            for (i, link) in value.as_object().ok_or("setup.links must be an object by link number")? {
                                if !i.parse::<usize>().is_ok_and(|i| i < setup.links.len()) {
                                    return Err(format!("setup.links.{i}: no such link"));
                                }
                                for (field, text) in link.as_object().ok_or("setup link must be an object")? {
                                    if field != "title" {
                                        return Err(format!("setup.links.{i}.{field}: only the title is translated"));
                                    }
                                    short_text(text, crate::setup::MAX_LINK_TITLE_LEN, "setup link title")?;
                                }
                            }
                        }
                        _ => return Err(format!("unknown setup field {key}")),
                    }
                }
            }
            other => return Err(format!("unknown section {other:?} (expected {})", SECTIONS.join(", "))),
        }
    }
    Ok(())
}

fn check_node(v: &Value, depth: usize, leaves: &mut usize, strict: bool) -> std::result::Result<(), String> {
    if depth > MAX_DEPTH {
        return Err(format!("nested deeper than {MAX_DEPTH} levels"));
    }
    match v {
        Value::String(s) => {
            *leaves += 1;
            if *leaves > MAX_LEAVES {
                return Err(format!("more than {MAX_LEAVES} strings"));
            }
            if s.chars().count() > MAX_STRING_CHARS {
                return Err(format!("a string is over {MAX_STRING_CHARS} characters"));
            }
            if s.chars().any(|c| c.is_control() && c != '\n') {
                return Err("strings may not contain control characters".into());
            }
            check_reference(s, strict)
        }
        Value::Object(m) => {
            for (k, child) in m {
                if k.is_empty() || k.len() > 256 {
                    return Err("keys must be 1..=256 bytes".into());
                }
                check_node(child, depth + 1, leaves, strict)?;
            }
            Ok(())
        }
        _ => Err("values must be strings, objects or plural objects".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn language_tags() {
        for ok in ["en", "fr", "fr-CA", "pt-BR", "zh-Hant", "zh-Hant-TW", "es-419", "kab"] {
            assert!(valid_language(ok), "{ok}");
        }
        for bad in ["", "e", "EN", "fr_CA", "fr-ca", "english", "zh-TW-Hant", "fr-CA-US", "fr-", "../x"] {
            assert!(!valid_language(bad), "{bad}");
        }
        assert_eq!(normalize_language("pt_br").as_deref(), Some("pt-BR"));
        assert_eq!(normalize_language("ZH-hant-tw").as_deref(), Some("zh-Hant-TW"));
        assert_eq!(language_chain("fr-CA"), ["fr-CA", "fr", "en"]);
        assert_eq!(language_chain("en-GB"), ["en-GB", "en"]);
        assert_eq!(language_chain("nonsense!"), ["en"]);
        assert_eq!(language_chain("zh"), ["zh-Hans", "zh", "en"]);
        assert_eq!(language_chain("zh-CN"), ["zh-CN", "zh-Hans", "zh", "en"]);
        assert_eq!(language_chain("zh-TW"), ["zh-TW", "zh-Hant", "zh", "en"]);
        assert_eq!(language_chain("zh-Hans-SG"), ["zh-Hans-SG", "zh-Hans", "zh", "en"]);
        assert_eq!(language_chain("pt-PT"), ["pt-PT", "pt", "en"]);
        assert_eq!(language_chain("pt-BR"), ["pt-BR", "pt", "en"]);
        assert_eq!(language_chain("pt-AO"), ["pt-AO", "pt-PT", "pt", "en"]);
        assert_eq!(language_chain("pt"), ["pt", "en"]);
        assert_eq!(language_chain("no"), ["no", "nb", "en"]);
        assert_eq!(language_chain("nn-NO"), ["nn-NO", "nn", "nb", "en"]);
        assert_eq!(language_chain("nb-NO"), ["nb-NO", "nb", "en"]);
    }

    #[test]
    fn plurals() {
        assert_eq!(plural_category("en", 1.0), "one");
        assert_eq!(plural_category("en", 0.0), "other");
        assert_eq!(plural_category("fr", 0.0), "one");
        assert_eq!(plural_category("fr", 1.0), "one");
        assert_eq!(plural_category("fr", 2.0), "other");
        assert_eq!(plural_category("ru", 21.0), "one");
        assert_eq!(plural_category("ru", 22.0), "few");
        assert_eq!(plural_category("ru", 25.0), "many");
        assert_eq!(plural_category("ja", 1.0), "other");
        assert_eq!(plural_category("pt-BR", 0.0), "one");
        assert_eq!(plural_category("pt-PT", 0.0), "other");
        assert_eq!(plural_category("pt-MZ", 0.0), "other");
        assert_eq!(plural_category("pt-PT", 1.0), "one");
        let pl: Vec<_> = [1.0, 2.0, 5.0, 12.0, 22.0, 25.0].map(|n| plural_category("pl", n)).into();
        assert_eq!(pl, ["one", "few", "many", "many", "few", "many"]);
        let cs: Vec<_> = [1.0, 3.0, 5.0, 1.5].map(|n| plural_category("cs", n)).into();
        assert_eq!(cs, ["one", "few", "other", "many"]);
        let ro: Vec<_> = [0.0, 1.0, 2.0, 19.0, 20.0, 101.0, 120.0, 1.5].map(|n| plural_category("ro", n)).into();
        assert_eq!(ro, ["few", "one", "few", "few", "other", "few", "other", "few"]);
        let ar: Vec<_> = [0.0, 1.0, 2.0, 5.0, 11.0, 100.0, 103.0].map(|n| plural_category("ar", n)).into();
        assert_eq!(ar, ["zero", "one", "two", "few", "many", "other", "few"]);
    }

    #[test]
    fn common_dictionaries_match() {
        fn keys(v: &Value) -> Vec<String> {
            let mut out = Vec::new();
            walk(v, &mut Vec::new(), &mut |p, _| out.push(p.join(".")));
            out
        }
        let en = keys(common("en").unwrap());
        assert!(en.len() > 150);
        for l in COMMON_LANGUAGES {
            let other = keys(common(l).unwrap());
            assert_eq!(other, en, "common/{l}.json must have exactly the keys of common/en.json");
        }
    }

    /// Every translation of a common entry takes the same `{placeholders}` as the English,
    /// every plural has the forms its language uses, and nothing is left blank.
    #[test]
    fn common_translations_are_complete() {
        fn placeholders(s: &str) -> std::collections::BTreeSet<String> {
            s.split('{').skip(1).filter_map(|p| p.split_once('}').map(|(name, _)| name.to_string())).collect()
        }
        fn leaves(v: &Value) -> BTreeMap<String, Value> {
            let mut out = BTreeMap::new();
            walk(v, &mut Vec::new(), &mut |p, leaf| {
                out.insert(p.join("."), leaf.clone());
            });
            out
        }
        let forms = |leaf: &Value| -> Vec<String> {
            match leaf {
                Value::String(s) => vec![s.clone()],
                Value::Object(m) => m.values().filter_map(Value::as_str).map(str::to_string).collect(),
                _ => vec![],
            }
        };
        let en = leaves(common("en").unwrap());
        for l in COMMON_LANGUAGES {
            for (key, leaf) in leaves(common(l).unwrap()) {
                let want = placeholders(&forms(&en[&key]).concat());
                for text in forms(&leaf) {
                    assert!(!text.trim().is_empty(), "{l}: {key} is blank");
                    assert_eq!(placeholders(&text), want, "{l}: {key} = {text:?}");
                }
                if let Value::Object(m) = &leaf {
                    // Each category the language's rules can produce for 0..=200 needs a form.
                    for n in 0..=200 {
                        let cat = plural_category(l, f64::from(n));
                        assert!(m.contains_key(cat) || cat == "many", "{l}: {key} has no {cat:?} form (n = {n})");
                    }
                }
            }
        }
    }

    #[test]
    fn rendering() {
        assert_eq!(render(&json!("@common.state.on"), "fr-CA", &[]), "Allumé");
        // A language the dictionary doesn't have reads English.
        assert_eq!(render(&json!("@common.state.on"), "vi", &[]), "On");
        assert_eq!(render(&json!("@common.state.on"), "hu", &[]), "Be");
        assert_eq!(render(&json!("@common.state.locked"), "ru-BY", &[]), "Заперто");
        assert_eq!(render(&json!("@common.state.on"), "fi", &[]), "Päällä");
        assert_eq!(render(&json!("@common.state.locked"), "el-CY", &[]), "Κλειδωμένο");
        assert_eq!(render(&json!("@common.state.on"), "sv-FI", &[]), "På");
        assert_eq!(render(&json!("@common.state.on"), "da", &[]), "Tændt");
        // Plain Norwegian and Nynorsk read Bokmål.
        assert_eq!(render(&json!("@common.state.locked"), "no", &[]), "Låst");
        assert_eq!(render(&json!("@common.state.locked"), "nn", &[]), "Låst");
        assert_eq!(render(&json!("@common.state.on"), "tr", &[]), "Açık");
        let minutes = |lang: &str, n: &str| render(&json!("@common.time.minutes"), lang, &[("count", n)]);
        let ru = [1, 3, 5, 11, 21, 22].map(|n| minutes("ru", &n.to_string()));
        assert_eq!(ru, ["1 минута", "3 минуты", "5 минут", "11 минут", "21 минута", "22 минуты"]);
        let ro = [1, 2, 20, 101].map(|n| minutes("ro-MD", &n.to_string()));
        assert_eq!(ro, ["1 minut", "2 minute", "20 de minute", "101 minute"]);
        assert_eq!(minutes("hu", "5"), "5 perc");
        assert_eq!([minutes("pl", "1"), minutes("pl", "3"), minutes("pl", "5")], ["1 minuta", "3 minuty", "5 minut"]);
        assert_eq!([minutes("cs", "1"), minutes("cs", "3"), minutes("cs", "5")], ["1 minuta", "3 minuty", "5 minut"]);
        let uk = [1, 3, 5, 11, 21, 22].map(|n| minutes("uk", &n.to_string()));
        assert_eq!(uk, ["1 хвилина", "3 хвилини", "5 хвилин", "11 хвилин", "21 хвилина", "22 хвилини"]);
        assert_eq!([minutes("fi", "1"), minutes("fi", "2")], ["1 minuutti", "2 minuuttia"]);
        // European Portuguese counts 0 as plural; Angola reads it too.
        assert_eq!(minutes("pt-PT", "0"), "0 minutos");
        assert_eq!(minutes("pt-AO", "0"), "0 minutos");
        assert_eq!(render(&json!("@common.state.locked"), "pt-PT", &[]), "Trancado");
        assert_eq!(render(&json!("@common.state.on"), "nl-BE", &[]), "Aan");
        assert_eq!(render(&json!("@common.state.locked"), "zh-TW", &[]), "已上鎖");
        assert_eq!(render(&json!("@common.state.locked"), "zh-HK", &[]), "已上鎖");
        assert_eq!(render(&json!("@common.time.days"), "es-419", &[("count", "1")]), "1 día");
        assert_eq!(render(&json!("@common.time.hours"), "it", &[("count", "2")]), "2 ore");
        // Brazilian Portuguese, like French, counts 0 as singular.
        assert_eq!(render(&json!("@common.time.minutes"), "pt-BR", &[("count", "0")]), "0 minuto");
        assert_eq!(render(&json!("@common.state.on"), "de-AT", &[]), "An");
        assert_eq!(render(&json!("@common.state.locked"), "zh-CN", &[]), "已上锁");
        assert_eq!(render(&json!("@common.time.minutes"), "ja", &[("count", "1")]), "1分");
        assert_eq!(render(&json!("@common.time.days"), "ko", &[("count", "3")]), "3일");
        assert_eq!(render(&json!("@common.time.days"), "de", &[("count", "1")]), "1 Tag");
        assert_eq!(
            render(&json!("@common.message.cant_connect"), "fr", &[("host", "hue.local")]),
            "Impossible de joindre hue.local."
        );
        assert_eq!(render(&json!("@common.time.minutes"), "fr", &[("count", "1")]), "1 minute");
        assert_eq!(render(&json!("@common.time.minutes"), "en", &[("count", "0")]), "0 minutes");
        assert_eq!(render(&json!("@common.config.brand_new_thing"), "fr", &[]), "Brand new thing");
        assert_eq!(fill("{a} and {b} {c", &[("a", "1"), ("b", "2")]), "1 and 2 {c");
        assert_eq!(fill("{unknown}", &[("a", "1")]), "{unknown}");
    }

    fn manifest() -> Manifest {
        Manifest::from_slice(
            json!({
                "manifest_version": 1, "id": "io.github.alice.demo", "name": "Demo", "version": "0.1.0", "api": "0.2.0",
                "domains": ["demo"], "entity_domains": ["sensor"],
                "description": "A demo",
                "capabilities": [{"capability": "network:http", "reason": "Talk to the cloud"}],
                "network": {"allow": ["api.example.com"]},
                "config_schema": {"type": "object", "properties": {
                    "host": {"type": "string", "title": "@common.config.host"},
                    "mode": {"type": "string", "title": "Mode", "enum": ["eco", "boost"]}
                }},
                "translations": {"fr": "translations/fr.json"}
            })
            .to_string()
            .as_bytes(),
        )
        .unwrap()
    }

    #[test]
    fn localizes_the_manifest() {
        let m = manifest();
        let fr = json!({
            "description": "Une démo",
            "capabilities": {"network:http": "Parler au cloud"},
            "config": {"mode": {"title": "Mode de chauffe", "options": {"eco": "Économie"}}},
            "entity": {"sensor": {"outside": {"name": "@common.device_class.temperature", "state": {"ok": "Tout va bien"}}}}
        });
        let cat = Catalog::from_files(BTreeMap::from([("fr".to_string(), fr)]));
        let l = localize_manifest(&m, &cat, "fr-CA");
        assert_eq!(l.name, "Demo");
        assert_eq!(l.description, "Une démo");
        assert_eq!(l.capabilities[0].reason, "Parler au cloud");
        let props = &l.config_schema.as_ref().unwrap()["properties"];
        assert_eq!(props["host"]["title"], "Hôte");
        assert_eq!(props["mode"]["title"], "Mode de chauffe");
        assert_eq!(props["mode"]["x-enum-labels"], json!({"eco": "Économie"}));
        let en = localize_manifest(&m, &cat, "en");
        assert_eq!(en.description, "A demo");
        assert_eq!(en.config_schema.as_ref().unwrap()["properties"]["host"]["title"], "Host");
        let flat = cat.flatten("fr");
        assert_eq!(flat["entity.sensor.outside.name"], "Température");
        assert_eq!(flat["entity.sensor.outside.state.ok"], "Tout va bien");
    }

    #[test]
    fn localizes_setup_copy_without_changing_actions_or_identity() {
        let mut m = manifest();
        m.setup = Some(
            serde_json::from_value(json!({"instructions":"Set up the bridge.",
            "status_entity":{"domain":"sensor","unique_id":"connection"},"test_service":"demo.test_connection",
            "actions":[{"service":"demo.pair","title":"Pair","description":"Press the button first."}],
            "steps":["Open the app.","Create a key."],"links":[{"title":"Open the bridge","url":"https://{config.host}/keys","qr":true}]}))
            .unwrap(),
        );
        let fr = json!({"setup":{"instructions":"Configurer le pont.","actions":{"demo.pair":{"title":"Associer"}},
            "steps":{"1":"Créez une clé."},"links":{"0":{"title":"Ouvrir le pont"}}}});
        check_file(&m, &fr, true).unwrap();
        let cat = Catalog::from_files(BTreeMap::from([("fr".into(), fr)]));
        let localized = localize_manifest(&m, &cat, "fr");
        let setup = localized.setup.unwrap();
        assert_eq!(setup.instructions, "Configurer le pont.");
        assert_eq!(setup.actions[0].title, "Associer");
        assert_eq!(setup.actions[0].service, "demo.pair");
        assert_eq!(setup.status_entity.unique_id, "connection");
        assert_eq!(setup.steps, ["Open the app.", "Créez une clé."]);
        assert_eq!(setup.links[0].title, "Ouvrir le pont");
        assert_eq!(setup.links[0].url, "https://{config.host}/keys", "addresses are never translated");
        let missing = cat.missing(&m, "fr");
        assert!(!missing.contains(&"setup.actions.demo.pair.title".to_string()), "{missing:?}");
        assert!(missing.contains(&"setup.actions.demo.pair.description".to_string()), "{missing:?}");
        assert!(check_file(&m, &json!({"setup":{"steps":{"2":"Extra."}}}), true).is_err());
        assert!(check_file(&m, &json!({"setup":{"steps":{"0":"Two\nlines."}}}), true).is_err());
        assert!(check_file(&m, &json!({"setup":{"links":{"0":{"url":"https://evil.example/"}}}}), true).is_err());
        assert!(check_file(&m, &json!({"setup":{"links":{"1":{"title":"No such link"}}}}), true).is_err());
        assert!(check_file(&m, &json!({"setup":{"actions":{"other.pair":{"title":"x"}}}}), true).is_err());
        assert!(check_file(&m, &json!({"setup":{"test_service":"other.pair"}}), true).is_err());
    }

    #[test]
    fn translates_at_run_time() {
        let cat = Catalog::from_files(BTreeMap::from([(
            "fr".to_string(),
            json!({"messages": {"due": {"one": "Dans {count} jour", "other": "Dans {count} jours"}, "hi": "Salut {name}"}}),
        )]));
        let a = |pairs: &[(&str, &str)]| pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect::<Vec<_>>();
        assert_eq!(translate(&cat, "fr-CA", "messages.due", &a(&[("count", "3")])), "Dans 3 jours");
        assert_eq!(translate(&cat, "fr", "messages.hi", &a(&[("name", "Ana")])), "Salut Ana");
        assert_eq!(
            translate(&cat, "fr", "@common.message.device_offline", &a(&[("name", "Hue")])),
            "Hue est hors ligne."
        );
        assert_eq!(translate(&cat, "en", "messages.hi", &[]), "Hi");
        assert_eq!(translate(&cat, "fr", "messages.filter_due", &[]), "Filter due");
        assert_eq!(translate(&cat, "fr", "", &[]), "");
        let long = "x".repeat(MAX_ARG_VALUE_BYTES + 1);
        assert_eq!(translate(&cat, "fr", "messages.hi", &a(&[("name", &long)])), "Salut {name}");
        assert!(translate(&cat, "fr", &"a.".repeat(500), &[]).len() <= MAX_KEY_BYTES);
    }

    #[test]
    fn reports_missing_text() {
        let m: Manifest = serde_json::from_value(json!({
            "manifest_version": 1, "id": "io.github.alice.demo", "name": "Demo", "version": "1.0.0",
            "api": "0.2.0", "description": "A demo.", "entry": "plugin.wasm", "domains": ["demo"],
            "entity_domains": ["sensor"],
            "capabilities": [{"capability": "entities:read:sensor.*", "reason": "To read sensors."}],
            "config_schema": {"type": "object", "properties": {"host": {"type": "string", "title": "@common.config.host"}}}
        }))
        .unwrap();
        let cat = Catalog::from_files(BTreeMap::from([
            (
                "en".to_string(),
                json!({"entity": {"sensor": {"t": {"name": "@common.device_class.temperature"}, "u": {"name": "Up"}}}}),
            ),
            ("fr".to_string(), json!({"name": "Démo", "capabilities": {"entities:read:sensor.*": "Pour lire."}})),
        ]));
        assert_eq!(cat.missing(&m, "fr"), ["description", "entity.sensor.u.name"]);
        assert_eq!(cat.missing(&m, "fr-CA"), ["description", "entity.sensor.u.name"]);
        assert_eq!(cat.missing(&m, "de").len(), 4);
    }

    #[test]
    fn checks_translation_files() {
        let m = manifest();
        let check = |v: Value, strict: bool| {
            let files = BTreeMap::from([("translations/fr.json".to_string(), serde_json::to_vec(&v).unwrap())]);
            check_package(&m, &files, strict)
        };
        check(json!({"name": "Démo", "config": {"host": {"title": "@common.config.host"}}}), true).unwrap();
        check(json!({"messages": {"left": {"one": "{count} restant", "other": "{count} restants"}}}), true).unwrap();
        for bad in [
            json!(["not", "an", "object"]),
            json!({"names": "typo"}),
            json!({"capabilities": {"lan:http:x": "not requested"}}),
            json!({"config": {"nope": {"title": "x"}}}),
            json!({"config": {"host": {"label": "x"}}}),
            json!({"entity": {"lock": {"x": {"name": "not declared"}}}}),
            json!({"messages": {"x": 5}}),
            json!({"messages": {"x": "bell\u{7}"}}),
            json!({"messages": {"x": "x".repeat(MAX_STRING_CHARS + 1)}}),
            json!({"messages": {"x": "@common.Bad Ref"}}),
        ] {
            assert!(check(bad.clone(), true).is_err(), "{bad}");
        }
        let unknown = json!({"messages": {"x": "@common.config.from_the_future"}});
        assert!(check(unknown.clone(), true).is_err());
        check(unknown, false).unwrap();
        let deep = json!({"messages": {"a": {"b": {"c": {"d": {"e": {"f": "too deep"}}}}}}});
        assert!(check(deep, true).is_err());
    }

    fn page_manifest() -> Manifest {
        let mut v = serde_json::to_value(manifest()).unwrap();
        v["ui_pages"] = json!([{
            "id": "panel", "title": "Panel", "icon": "mdi:tune", "placements": ["page"], "services": ["demo.run"],
            "components": [
                {"type": "text", "text": "Hello"},
                {"type": "button", "label": "Run", "service": "demo.run"},
                {"type": "form", "label": "Set", "service": "demo.run",
                 "fields": [{"name": "level", "label": "@common.config.host", "kind": "text"}]}
            ]
        }]);
        serde_json::from_value(v).unwrap()
    }

    #[test]
    fn localizes_plugin_pages() {
        let m = page_manifest();
        let fr = json!({"ui_pages": {"panel": {"title": "Panneau", "components": {
            "0": {"text": "Bonjour"}, "2": {"label": "Régler"}
        }}}});
        let files = BTreeMap::from([("translations/fr.json".to_string(), serde_json::to_vec(&fr).unwrap())]);
        check_package(&m, &files, true).unwrap();
        let cat = Catalog::from_files(BTreeMap::from([("fr".to_string(), fr)]));
        let page = localize_page(&m.ui_pages[0], &cat, "fr-CA");
        assert_eq!(page.title, "Panneau");
        let Component::Text { text } = &page.components[0] else { panic!() };
        assert_eq!(text, "Bonjour");
        // Left out: the manifest's text. A common reference: the dictionary's French.
        let Component::Button { label, service, .. } = &page.components[1] else { panic!() };
        assert_eq!((label.as_str(), service.as_str()), ("Run", "demo.run"));
        let Component::Form { label, fields, .. } = &page.components[2] else { panic!() };
        assert_eq!(label, "Régler");
        assert_eq!(fields[0].label, render(&json!("@common.config.host"), "fr", &[]));
        assert_ne!(fields[0].label, "@common.config.host");
        assert_eq!(localize_page(&m.ui_pages[0], &cat, "de").title, "Panel");
        assert!(cat.missing(&m, "fr").contains(&"ui_pages.panel.components.1.label".to_string()));
        assert!(!cat.missing(&m, "fr").contains(&"ui_pages.panel.title".to_string()));

        // Text that would make the page too large to show leaves the components untranslated.
        let mut big = m.ui_pages[0].clone();
        big.components = vec![big.components[0].clone(); 32];
        let mut tr = Map::new();
        for i in 0..32 {
            tr.insert(i.to_string(), json!({"text": "é".repeat(MAX_STRING_CHARS)}));
        }
        let cat = Catalog::from_files(BTreeMap::from([(
            "fr".to_string(),
            json!({"ui_pages": {"panel": {"title": "Grand", "components": tr}}}),
        )]));
        let shown = localize_page(&big, &cat, "fr");
        assert_eq!(shown.title, "Grand");
        assert_eq!(shown.components, big.components);
    }

    #[test]
    fn checks_page_translations() {
        let m = page_manifest();
        let check = |v: Value| {
            let files = BTreeMap::from([("translations/fr.json".to_string(), serde_json::to_vec(&v).unwrap())]);
            check_package(&m, &files, true)
        };
        check(json!({"ui_pages": {"panel": {"components": {"2": {"fields": {"level": "Niveau"}}}}}})).unwrap();
        for bad in [
            json!({"ui_pages": {"other": {"title": "x"}}}),
            json!({"ui_pages": {"panel": {"subtitle": "x"}}}),
            json!({"ui_pages": {"panel": {"title": ""}}}),
            json!({"ui_pages": {"panel": {"title": "x".repeat(81)}}}),
            json!({"ui_pages": {"panel": {"title": "two\nlines"}}}),
            json!({"ui_pages": {"panel": {"components": {"3": {"text": "x"}}}}}),
            json!({"ui_pages": {"panel": {"components": {"01": {"label": "x"}}}}}),
            json!({"ui_pages": {"panel": {"components": {"+1": {"label": "x"}}}}}),
            json!({"ui_pages": {"panel": {"components": {"0": {"label": "text has no label"}}}}}),
            json!({"ui_pages": {"panel": {"components": {"1": {"text": "a button has no text"}}}}}),
            json!({"ui_pages": {"panel": {"components": {"1": {"label": "x".repeat(161)}}}}}),
            json!({"ui_pages": {"panel": {"components": {"0": {"text": {"one": "a", "other": "b"}}}}}}),
            json!({"ui_pages": {"panel": {"components": {"2": {"fields": {"nope": "x"}}}}}}),
        ] {
            assert!(check(bad.clone()).is_err(), "{bad}");
        }
    }
}
