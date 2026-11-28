//! Bindings for the `runewatt:locale@0.1.0` extension (`wit/locale/v0.1.0`, world `imports`).
//!
//! Self-contained like `runewatt:lan`, so linked once for every core contract version. A
//! component may import it only if its manifest declares the extension (checked at load);
//! the calls need no capability. The bridge supplies the settings; translation uses the
//! catalog the host parsed from the package at load.

use crate::runtime::PluginState;

wasmtime::component::bindgen!({
    path: ["../../wit/locale/v0.1.0"],
    world: "runewatt:locale/imports",
    imports: { default: async },
});

pub(crate) use self::Imports as World;
use self::runewatt::locale::locale as l;

impl l::Host for PluginState {
    async fn get(&mut self) -> l::LocaleInfo {
        let i = self.shared.bridge.locale();
        let languages = runewatt_pkg::i18n::language_chain(&i.language);
        l::LocaleInfo {
            language: i.language,
            languages,
            unit_system: if i.us_customary { l::UnitSystem::UsCustomary } else { l::UnitSystem::Metric },
            time_zone: i.time_zone,
            currency: i.currency,
            country: i.country,
        }
    }

    async fn translate(&mut self, key: String, args: Vec<(String, String)>) -> String {
        let lang = self.shared.bridge.locale().language;
        runewatt_pkg::i18n::translate(&self.shared.catalog, &lang, &key, &args)
    }

    async fn translate_in(&mut self, language: String, key: String, args: Vec<(String, String)>) -> String {
        let lang =
            runewatt_pkg::i18n::normalize_language(&language).unwrap_or_else(|| self.shared.bridge.locale().language);
        runewatt_pkg::i18n::translate(&self.shared.catalog, &lang, &key, &args)
    }
}
