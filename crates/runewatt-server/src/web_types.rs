//! Writes the web app's types for what the server sends from the Rust types it sends, so each is
//! written once: here in Rust. The file is `web/src/generated/automation-replies.ts`.
//!
//! `cargo test -p runewatt-server web_types` rewrites it when it is out of date and fails once;
//! run it again and check the file in. CI fails while it is stale. The limits and lists the app
//! checks with are written the same way by `web_rules.rs` in `runewatt-pkg`.
//!
//! To share another reply: make it a struct with
//! `#[cfg_attr(test, derive(ts_rs::TS))]` instead of a `json!`, and add it to the list below.
//! A field left out when empty (`skip_serializing_if`) needs `ts(optional)` too.

use crate::automations::replies::*;
use crate::automations::{Editor, Version};
use runewatt_automation::triggers::TriggerInfo;
use runewatt_automation::{Missing, Outcome, Problem, Severity, Status, Step, Trace, TraceSummary, replay};
use std::iter::Peekable;
use std::path::Path;
use std::str::Chars;
use ts_rs::{Config, TS};

/// `export type …` for each Rust type, with its docs.
macro_rules! types {
    ($($t:ty),* $(,)?) => {{
        let cfg = Config::new();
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
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../web/src/generated/automation-replies.ts");
    let text = format!(
        "// Written by crates/runewatt-server/src/web_types.rs from the types the server sends. Don't edit:\n\
         // change the type in Rust and run `cargo test -p runewatt-server web_types`.\n{}",
        automation_replies()
    );
    if std::fs::read_to_string(&path).unwrap_or_default().replace("\r\n", "\n") != text {
        std::fs::write(&path, &text).unwrap();
        panic!("out of date and rewritten; check it in: {}", path.display());
    }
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
