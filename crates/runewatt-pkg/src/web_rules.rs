//! Writes the limits and lists the web app checks with, from the constants the server checks
//! with, so each is written once: here in Rust. The files are `web/src/generated/*.ts`.
//!
//! `cargo test -p runewatt-pkg web_rules` rewrites a file that is out of date and fails once;
//! run it again and check the file in. CI fails while one is stale.
//!
//! To share another constant, add its name to the module's list below. A list or number the web
//! app needs must be a constant for that, not a literal inside a check.

use crate::dashboard_theme::CARD_TYPES;
use crate::{app_theme, code_card, dashboard, dashboard_calendar, dashboard_floorplan, dashboard_gauge};
use crate::{dashboard_home, dashboard_theme, pack_fonts, theme_text};
use std::fmt::Write;
use std::path::Path;

/// A constant's value as TypeScript.
trait Ts {
    fn ts(&self) -> String;
}

impl Ts for &str {
    fn ts(&self) -> String {
        assert!(!self.contains(['\'', '\\', '\n']), "{self:?} needs escaping");
        format!("'{self}'")
    }
}

impl Ts for &[&str] {
    fn ts(&self) -> String {
        format!("[{}] as const", self.iter().map(Ts::ts).collect::<Vec<_>>().join(", "))
    }
}

impl Ts for (f64, f64) {
    fn ts(&self) -> String {
        format!("[{}, {}] as const", self.0, self.1)
    }
}

macro_rules! ts_numbers {
    ($($t:ty),*) => { $(impl Ts for $t { fn ts(&self) -> String { self.to_string() } })* };
}
ts_numbers!(usize, u64, i64, f64);

/// `export const NAME = value` for each constant of a module, under the name it has in Rust.
macro_rules! consts {
    ($out:ident, $module:ident: $($name:ident),* $(,)?) => {
        writeln!($out, "\n// {}.rs", stringify!($module)).unwrap();
        $(writeln!($out, "export const {} = {}", stringify!($name), $module::$name.ts()).unwrap();)*
    };
}

/// What a function says of each card type, as an object: the types it says nothing of are left out.
fn by_card_type(out: &mut String, name: &str, of: impl Fn(&str) -> Option<String>) {
    writeln!(out, "export const {name} = {{").unwrap();
    for ty in CARD_TYPES {
        if let Some(value) = of(ty) {
            writeln!(out, "  '{ty}': {value},").unwrap();
        }
    }
    out.push_str("} as const\n");
}

fn themes() -> String {
    let mut out = String::new();
    consts!(out, dashboard_theme: PALETTE_KEYS);
    consts!(out, app_theme:
        EXTRA_TOKEN_KEYS, CONTROL_TOKEN_KEYS, CONTROL_FILLS, CAP_STYLES, MAX_CONTROL_EDGE, FONT_CHOICES,
        BACKDROP_PATTERNS, BORDER_STYLES, CORNER_SHAPES, PILL_SHAPES, DOT_SHAPES, SHADOW_STYLES, FOCUS_RINGS,
        HEADING_CASES, SELECTED_FILLS, LIT_STYLES, EDGE_COLORS, MAX_EDGE_CYCLE, GAUGE_STYLES, METER_STYLES,
        PICTURE_FRAMES, KEY_STYLES, SLIDER_STYLES, CHART_STYLES, TILE_TAGS, ACTION_STYLES, PHOTO_LAYOUTS,
        PHOTO_FRAMES, PHOTO_OVERLAYS, PHOTO_FALLBACKS, PHOTO_READINGS, DEFAULT_PHOTO_SHADE, MIN_PHOTO_SHADE,
        TEXTURE_FITS, MAX_TEXTURE_VEIL, NAV_MUTED, NAV_SELECTION, NAV_FRAMES, MAX_NAV_BLOCKS,
    );
    consts!(out, pack_fonts: FACE_SLOTS);
    consts!(out, theme_text: MARK_TOKENS, MAX_BRAND_LEN, MAX_SUBTITLE_LEN, MAX_TITLE_MARK_LEN, MIN_MARK_CONTRAST);
    out
}

fn dashboard_themes() -> String {
    let mut out = String::new();
    consts!(out, dashboard_theme:
        PALETTE_KEYS, PALETTE_EXTRA_KEYS, STATE_KEYS, FONT_CHOICES, ICON_STYLES, MOTION, DENSITY, IMAGE_FITS,
        MAX_SHADOWS, MAX_STOPS, MIN_TYPE_SCALE, MAX_TYPE_SCALE, MIN_IMAGE_DIM, MAX_THEME_BYTES,
    );
    out
}

fn dashboards() -> String {
    let mut out = String::new();
    consts!(out, dashboard_theme: CARD_TYPES);
    consts!(out, dashboard:
        MAX_DASHBOARD_BYTES, MAX_SECTIONS, MAX_CARDS_PER_SECTION, MAX_CARDS, MAX_ACTIONS, MAX_CARD_ENTITIES,
        MAX_TEMPLATE_LEN, MAX_TEMPLATE_PLACEHOLDERS, MAX_MARKDOWN_LEN, MAX_CONDITIONS, MAX_BADGES, MAX_SUBTITLE_LEN,
        IMAGE_LAYOUTS, ACTION_LAYOUTS, MAX_ACTION_SUBTITLE_LEN, SENSITIVE_SERVICES, SENSITIVE_DOMAINS, SAFE_SERVICES,
        TARGET_KEYS, TODO_SERVICES, TOGGLE_DOMAINS, SLIDER_ATTRS, IMAGE_DOMAINS, GAUGE_DOMAINS, TAP_TOGGLE_DOMAINS,
        TAP_TYPES, ALARM_MODES, NEEDS_ENTITY, NEEDS_ENTITIES, ART_KINDS, POWER_FLOW_SPOTS, MIN_SLIDE_SECONDS,
        MAX_SLIDE_SECONDS, SLIDE_ORDERS,
    );
    consts!(out, dashboard_home:
        MAX_EYEBROW_LEN, MAX_TAGLINE_LEN, MAX_CHIP_LEN, MAX_CLIMATE_SENSORS, MAX_MOOD_OPTIONS, MAX_MOOD_LABEL_LEN,
        MAX_OPTION_LEN, MOOD_SELECT_DOMAINS, MOOD_ENTITY_DOMAINS, SUMMARY_PARTS, MAX_SUMMARY_IGNORE,
    );
    consts!(out, dashboard_gauge: SEVERITY_ENDS, ENTITY_COLOR);
    consts!(out, dashboard_floorplan:
        MAX_PLAN_ITEMS, MAX_PLAN_ROOMS, MAX_ROOM_POINTS, MAX_ITEM_LABEL_LEN, ITEM_SHOWS, ROOM_TINTS, IMAGE_KINDS,
        PLAN_WIDTH_M, MAX_OPENINGS, MAX_FURNITURE, MAX_CURVE, ROOM_FLOORS,
    );
    out.push_str("\n/** The option keys each card type accepts. */\n");
    by_card_type(&mut out, "OPTION_KEYS", |ty| Some(dashboard::option_keys(ty).ts()));
    out.push_str("/** Domains a card's `entity` may be in (types not listed take any). */\n");
    by_card_type(&mut out, "ENTITY_DOMAINS", |ty| dashboard::entity_domains(ty).map(|d| d.ts()));
    out.push_str("/** Domains a card's `entities` may be in (types not listed take any). */\n");
    by_card_type(&mut out, "LIST_DOMAINS", |ty| dashboard_calendar::list_domains(ty).map(|d| d.ts()));
    out.push_str("/** The most `entities` a card shows, where that's fewer than MAX_CARD_ENTITIES. */\n");
    by_card_type(&mut out, "MAX_ENTITIES", |ty| {
        Some(dashboard::max_entities(ty)).filter(|n| *n < dashboard::MAX_CARD_ENTITIES).map(|n| n.ts())
    });
    out
}

fn code_cards() -> String {
    let mut out = String::new();
    consts!(out, code_card:
        MAX_SOURCE, MAX_GRANTS, DEFAULT_HEIGHT, MAX_CONFIG, KEYS, INDIRECT_DOMAINS, INDIRECT_SERVICES,
    );
    out
}

#[test]
fn web_rules_are_current() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../web/src/generated");
    let mut stale = Vec::new();
    for (file, body) in [
        ("themes.ts", themes()),
        ("dashboard-themes.ts", dashboard_themes()),
        ("dashboards.ts", dashboards()),
        ("code-cards.ts", code_cards()),
    ] {
        let text = format!(
            "// Written by crates/runewatt-pkg/src/web_rules.rs from the server's own constants. Don't edit:\n\
             // change the constant in Rust and run `cargo test -p runewatt-pkg web_rules`.\n{body}"
        );
        let path = dir.join(file);
        if std::fs::read_to_string(&path).unwrap_or_default().replace("\r\n", "\n") != text {
            std::fs::write(&path, &text).unwrap();
            stale.push(path.display().to_string());
        }
    }
    assert!(stale.is_empty(), "out of date and rewritten; check them in: {}", stale.join(", "));
}
