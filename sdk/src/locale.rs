//! `runewatt:locale@0.1.0`: the server's language and regional settings, and translation of
//! text the plugin makes at run time (errors, notifications, log lines). Entity names,
//! service text and the consent sheet are translated by the server without this module;
//! see docs/localization.md.
//!
//! A plugin that calls anything here must declare
//! `"extensions": ["runewatt:locale@0.1.0"]` in its manifest.
//!
//! ```ignore
//! use runewatt_plugin_sdk::{locale, t};
//!
//! // "messages": { "filter_due": { "one": "Filter due in {count} day", "other": "…{count} days" } }
//! let text = t!("messages.filter_due", count = days);
//! let offline = t!("@common.message.device_offline", name = device_name);
//! if locale::current().unit_system == locale::UnitSystem::UsCustomary { /* °F */ }
//! ```

use crate::bindings::runewatt::locale::locale as l;

pub use l::{LocaleInfo, UnitSystem};

/// The server's settings now. They can change while the plugin runs, so read them when
/// needed instead of caching them at init.
pub fn current() -> LocaleInfo {
    l::get()
}

/// The server language, a BCP 47 tag such as "fr" or "fr-CA".
pub fn language() -> String {
    current().language
}

fn owned(args: &[(&str, &str)]) -> Vec<(String, String)> {
    args.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
}

/// `key` in the server language: a dotted path into the plugin's translation files
/// (`"messages.filter_due"`) or a common dictionary entry
/// (`"@common.message.cant_connect"`). `{name}` placeholders take the argument of that name;
/// a plural entry picks its form by `count`. Never fails: an unknown key comes back
/// humanized. The [`t!`](crate::t) macro is shorter.
pub fn translate(key: &str, args: &[(&str, &str)]) -> String {
    l::translate(key, &owned(args))
}

/// Like [`translate`], in `language` instead of the server's (text for someone else, such
/// as a notification to a phone set to another language).
pub fn translate_in(language: &str, key: &str, args: &[(&str, &str)]) -> String {
    l::translate_in(language, key, &owned(args))
}

/// Translate a key in the server language, with named arguments formatted by `Display`:
/// `t!("messages.filter_due", count = days)`, `t!("@common.message.cant_connect", host = ip)`.
#[macro_export]
macro_rules! t {
    ($key:expr $(,)?) => { $crate::locale::translate($key, &[]) };
    ($key:expr, $($name:ident = $value:expr),+ $(,)?) => {{
        let values = [$(::std::string::ToString::to_string(&$value)),+];
        let names = [$(::std::stringify!($name)),+];
        let args: ::std::vec::Vec<(&str, &str)> =
            names.iter().zip(values.iter()).map(|(n, v)| (*n, v.as_str())).collect();
        $crate::locale::translate($key, &args)
    }};
}
