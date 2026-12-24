//! Writes the web app's types for what the server sends from the Rust types it sends, so each is
//! written once: here in Rust. The files are `automation-replies.ts`, `plugin-replies.ts` and
//! `dashboard-replies.ts` in `web/src/generated`.
//!
//! `cargo test -p runewatt-server web_types` rewrites one that is out of date and fails once;
//! run it again and check the file in. CI fails while one is stale. The limits and lists the app
//! checks with are written the same way by `web_rules.rs` in `runewatt-pkg`.
//!
//! To share another reply: make it a struct with
//! `#[cfg_attr(test, derive(ts_rs::TS))]` instead of a `json!`, and add it to the list below.
//! A field left out when empty (`skip_serializing_if`) needs `ts(optional)` too.

use crate::automations::replies::*;
use crate::automations::{Editor, Version};
use crate::dashboard_replies as dashboards;
use crate::picture_sources::Item;
use crate::plugins::{discovery, inspect, inventory, replies as plugins, updates};
use runewatt_automation::triggers::TriggerInfo;
use runewatt_automation::{Missing, Outcome, Problem, Severity, Status, Step, Trace, TraceSummary, replay};
use runewatt_consoles::Console;
use runewatt_pkg::config_schema::ConfigField;
use runewatt_pkg::consent::{DefaultChange, SignerChange};
use runewatt_pkg::dashboard_suggestion::{
    DashboardSuggestion, DashboardSuggestionSection, FeaturedCard, SuggestedCard, SuggestionMatch,
};
use runewatt_pkg::pack_fonts::PackFace;
use runewatt_pkg::{PlanKind, index, plugin_ui, setup};
use runewatt_plugin_host::ipc::{Lockdown, WorkerStatus, WorkerTier};
use std::iter::Peekable;
use std::path::Path;
use std::str::Chars;
use ts_rs::{Config, TS};

/// `export type …` for each Rust type, with its docs.
macro_rules! types {
    ($($t:ty),* $(,)?) => {{
        // Numbers are numbers in JSON, however wide.
        let cfg = Config::new().with_large_int("number");
        let mut out = String::new();
        $(
            out.push('\n');
            out.push_str(&layout(&format!("{}export {}", <$t>::docs().unwrap_or_default(), <$t>::decl(&cfg))));
            out.push('\n');
        )*
        out
    }};
}

fn automation_replies() -> String {
    let mut out = String::from(
        "\nimport type { AutomationDoc, Block } from '@/automations/types'\n\
         import type { SceneDoc, SceneTarget } from '@/scenes/types'\n\
         import type { ScriptDoc } from '@/scripts/types'\n",
    );
    out.push_str(&types!(
        // The engine's.
        Severity,
        Problem,
        Missing,
        Status,
        Outcome,
        TriggerInfo,
        Step,
        Trace,
        TraceSummary,
        replay::Report,
        // The commands'.
        Editor,
        AutomationSummary,
        PendingVersion,
        AutomationDetail,
        Version,
        SaveResult,
        ValidateResult,
        DiscardResult,
        EnableResult,
        TriggerResult,
        DryRunResult,
        ReplayResult,
        RunSearch,
        EntityUse,
        ScriptSummary,
        SceneSummary,
        SceneCapture,
        DocSaveResult,
        DocValidateResult,
        TrashedItem,
    ));
    out
}

fn plugin_replies() -> String {
    let mut out = String::from(
        "\nimport type { CardOptions } from '@/dashboards/types'\n\
         import type { JsonSchema } from '@/plugins/types'\n",
    );
    out.push_str(&types!(
        // A plugin, installed or not.
        plugins::CapabilityRequest,
        plugins::Tier,
        plugins::Provenance,
        ConfigField,
        plugins::ConsentDomain,
        plugins::ConsentPage,
        plugins::Consent,
        plugins::NewCapability,
        DefaultChange,
        SignerChange,
        plugins::DiffReply,
        PlanKind,
        plugins::InstallPlan,
        plugins::Category,
        plugins::PackTheme,
        plugins::PackTemplate,
        plugins::PackAction,
        plugins::ThemePackSummary,
        plugins::GithubRelease,
        plugins::PluginSource,
        index::PluginStats,
        plugins::SimilarPlugin,
        plugins::SameIdPlugin,
        setup::StatusEntity,
        setup::SetupAction,
        setup::SetupLink,
        setup::SetupOAuth,
        setup::Setup,
        SuggestionMatch,
        FeaturedCard,
        SuggestedCard,
        DashboardSuggestionSection,
        DashboardSuggestion,
        plugins::RegistryPlugin,
        plugins::Status,
        plugins::PluginResources,
        updates::Held,
        plugins::PluginUpdate,
        plugins::InstalledPlugin,
        plugins::PluginStatsEvent,
        plugins::HeldRelease,
        plugins::PluginAttention,
        plugins::Attention,
        // Catalogs, GitHub, the plugin process.
        plugins::RemoteCatalog,
        plugins::CatalogStatus,
        plugins::GithubAccount,
        plugins::GithubUpdate,
        plugins::RegistryAccount,
        WorkerTier,
        Lockdown,
        WorkerStatus,
        plugins::PluginProcess,
        // The network.
        discovery::Via,
        discovery::Setup,
        discovery::Device,
        plugins::FoundPlugin,
        plugins::Discovered,
        inventory::HostKind,
        inventory::HostNetwork,
        inventory::Service,
        Console,
        inventory::Host,
        plugins::NetworkView,
        inspect::Http,
        inspect::Port,
        plugins::Inspection,
        // Setup.
        plugins::SetupState,
        plugins::SetupSignIn,
        plugins::SetupPrompt,
        plugins::ConfigChoice,
        plugins::SetupStatus,
        // A plugin's own pages.
        plugin_ui::FieldKind,
        plugin_ui::Field,
        plugin_ui::Action,
        plugin_ui::Component,
        plugins::PluginPage,
    ));
    out
}

fn dashboard_replies() -> String {
    let mut out = String::from(
        "\nimport type { Dashboard, DashboardTheme } from '@/dashboards/types'\n\
         import type { Theme } from '@/themes/schema'\n",
    );
    out.push_str(&types!(
        dashboards::DashboardSummary,
        dashboards::DashboardEvent,
        dashboards::DashboardExport,
        PackFace,
        dashboards::ThemeEntry,
        dashboards::AppThemeEntry,
        dashboards::TemplateAction,
        dashboards::TemplateEntry,
        dashboards::FontPayload,
        dashboards::PackArtwork,
        dashboards::PictureUse,
        dashboards::UserPicture,
        dashboards::PictureDeleteResult,
        dashboards::AssetPayload,
        dashboards::PictureSource,
        Item,
        dashboards::SourceItems,
        dashboards::SourceUse,
        dashboards::SourceRemoveResult,
    ));
    out
}

/// ts-rs writes a type on one line, but for the docs; this puts each field on its own, as the
/// rest of the app is written.
fn layout(src: &str) -> String {
    let mut out = String::new();
    let mut it = src.trim().trim_end_matches(';').chars().peekable();
    // For each open brace, how many brackets are open inside it: a comma ends a field only at none.
    let mut open: Vec<usize> = vec![0];
    fn line(out: &mut String, depth: usize) {
        out.truncate(out.trim_end_matches([' ', '\n']).len());
        out.push('\n');
        out.push_str(&"  ".repeat(depth));
    }
    while let Some(c) = it.next() {
        let depth = open.len() - 1;
        match c {
            '/' if it.peek() == Some(&'*') => {
                out.push_str(&comment(&mut it, depth));
                line(&mut out, depth);
            }
            '"' => {
                out.push(c);
                for c in it.by_ref() {
                    out.push(c);
                    if c == '"' {
                        break;
                    }
                }
            }
            // An index signature stays on its line: `{ [key in string]: number }`.
            '{' if it.clone().find(|c| *c != ' ') == Some('[') => {
                out.push(c);
                let mut braces = 1;
                for c in it.by_ref() {
                    out.push(c);
                    braces += i32::from(c == '{') - i32::from(c == '}');
                    if braces == 0 {
                        break;
                    }
                }
            }
            '{' => {
                out.push(c);
                open.push(0);
                line(&mut out, depth + 1);
            }
            '}' => {
                open.pop();
                line(&mut out, depth - 1);
                out.push(c);
            }
            ',' if open.last() == Some(&0) => line(&mut out, depth),
            c if c.is_whitespace() => {
                if !out.ends_with([' ', '\n']) {
                    out.push(' ');
                }
            }
            c => {
                if let Some(n) = open.last_mut() {
                    *n += usize::from(matches!(c, '(' | '[' | '<'));
                    *n -= usize::from(matches!(c, ')' | ']' | '>'));
                }
                out.push(c);
            }
        }
    }
    out
}

/// A doc comment (its `/` already read), on one line when it fits on one.
fn comment(it: &mut Peekable<Chars<'_>>, depth: usize) -> String {
    let mut text = String::from("/");
    for c in it.by_ref() {
        text.push(c);
        if text.ends_with("*/") {
            break;
        }
    }
    let lines: Vec<&str> = text
        .trim_start_matches("/**")
        .trim_end_matches("*/")
        .lines()
        .map(|l| l.trim().trim_start_matches('*').trim())
        .filter(|l| !l.is_empty())
        .collect();
    match lines[..] {
        [one] => format!("/** {one} */"),
        _ => {
            let pad = "  ".repeat(depth);
            format!("/**\n{}{pad} */", lines.iter().map(|l| format!("{pad} * {l}\n")).collect::<String>())
        }
    }
}

#[test]
fn web_types_are_current() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../web/src/generated");
    let mut stale = vec![];
    for (name, types) in [
        ("automation-replies.ts", automation_replies()),
        ("plugin-replies.ts", plugin_replies()),
        ("dashboard-replies.ts", dashboard_replies()),
    ] {
        let path = dir.join(name);
        let text = format!(
            "// Written by crates/runewatt-server/src/web_types.rs from the types the server sends. Don't edit:\n\
             // change the type in Rust and run `cargo test -p runewatt-server web_types`.\n{types}"
        );
        let old = std::fs::read_to_string(&path).unwrap_or_default().replace("\r\n", "\n");
        if old != text {
            std::fs::write(&path, &text).unwrap();
            let lines = text.lines().zip(old.lines().chain(std::iter::repeat("")));
            let first = lines.enumerate().find(|(_, (new, old))| new != old);
            stale.push(format!("{name}, first at {first:?}"));
        }
    }
    assert!(stale.is_empty(), "out of date and rewritten in {}; check in: {stale:?}", dir.display());
}

#[test]
fn a_field_a_line() {
    assert_eq!(
        layout(
            "/**\n * What.\n */\nexport type A = { id: string, \n/**\n * Two\n * lines.\n */\nn?: { [key in string]: B<C, D> }, x: (E & { y: number, })[], };"
        ),
        "/** What. */\nexport type A = {\n  id: string\n  /**\n   * Two\n   * lines.\n   */\n  n?: { [key in string]: B<C, D> }\n  x: (E & {\n    y: number\n  })[]\n}"
    );
}
