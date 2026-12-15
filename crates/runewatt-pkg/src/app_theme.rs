//! App themes carried by theme packs (`app-themes/*.json`).
//!
//! An app theme restyles the whole UI (Settings › Appearance), in the same JSON format the
//! Appearance page imports and exports (`web/src/themes/schema.ts`). A pack's copy is checked
//! here more strictly than an import, because it arrives from a catalog rather than from the
//! person choosing it:
//!
//! * unknown keys are errors, not warnings;
//! * colors are hex only (`#rgb` or `#rrggbb`, no alpha), never `rgb()`, `var()` or other CSS;
//! * fonts, patterns, borders, corners, pills, dots, shadows and focus rings come from the
//!   built-in lists (a face in `font.faces` must be one of the pack's own fonts); numbers are range-checked; the backdrop is a named pattern drawn by the
//!   app, never CSS or an image;
//! * text must stay readable: ink on the page, cards, raised surfaces, every backdrop field
//!   and glass over each, muted text on cards and text on accent buttons all have floors;
//! * `photos` says how area photos are framed (behind the text under a shade or tint, or a band
//!   at the card's top); a shade or tint is never so light that text over a photo goes unread;
//! * `nav` colors the navigation rail, its text and (optionally) its selected item and the text
//!   on it, with the same floors as the page; it may frame the rail with flat color `blocks`, each of which the
//!   nav text must read on too;
//! * `widgets` picks the form of tile gauges, key rows, sliders, charts, title tags and
//!   dashboard button rows from built-in lists, and `readout` colors inset readout windows, whose digits need 4.5:1;
//! * `text` may set a brand for the navigation rail, a subtitle under the page headline and the
//!   palette token that colors a headline's marked span, which must reach 3:1 on the page
//!   (`crate::theme_text`);
//! * `texture` lays one of the pack's own images (`assets/…`) behind the page, tiled or as
//!   artwork covering the window, under an optional veil of `bg`; the pack checks its size and
//!   that ink stays readable over it (`crate::theme_pack`).
//!
//! `tests::lists_match_the_web_schema` keeps the lists in step with the UI.

use crate::dashboard_theme::{Checked, PALETTE_KEYS, V, contrast, valid_asset_ref, valid_theme_id};
use serde_json::{Map, Value};

pub const MAX_APP_THEME_BYTES: usize = 16 * 1024;

/// Optional tokens (`EXTRA_TOKEN_KEYS` in the UI).
pub const EXTRA_TOKEN_KEYS: &[&str] = &[
    "selection",
    "selection-ink",
    "link",
    "notice",
    "notice-ink",
    "focus",
    "shadow",
    "state-light",
    "state-heat",
    "state-cool",
    "state-open",
    "state-locked",
    "state-alarm",
    "state-motion",
];
/// Optional colors for form controls and gauges (`CONTROL_TOKEN_KEYS` in the UI).
pub const CONTROL_TOKEN_KEYS: &[&str] = &[
    "control-on",
    "control-on-ink",
    "control-off",
    "control-knob",
    "control-edge",
    "gauge-track",
    "gauge-fill",
    "gauge-needle",
    "gauge-tick",
    "scrollbar",
];
/// How on controls are filled: solidly, or as a tint with the knob and tick in `control-on`.
pub const CONTROL_FILLS: &[&str] = &["solid", "tint"];
/// The ends of gauge arcs, meter bars, progress bars and slider tracks.
pub const CAP_STYLES: &[&str] = &["round", "square"];
/// The widest outline `controls.edge` may give tracks, boxes and radios, in px.
pub const MAX_CONTROL_EDGE: f64 = 3.0;
/// Self-hosted typefaces the UI ships. A pack's own fonts go in `font.faces`, with one of these
/// as the fallback.
pub const FONT_CHOICES: &[&str] = &[
    "bricolage",
    "hyperlegible",
    "system",
    "serif",
    "mono",
    "rounded",
    "comic",
    "deco",
    "slab",
    "pixel",
    "typewriter",
    "condensed",
    "geometric",
    "oldstyle",
    "wide",
    "grotesk",
    "script",
    "humanist",
];
pub const BACKDROP_PATTERNS: &[&str] = &[
    "mesh", "stars", "grid", "dots", "stripes", "checker", "sunset", "grain", "halftone", "shapes", "terrazzo",
    "sunburst", "waves", "columns", "cells", "bands", "skyscape",
];
pub const BORDER_STYLES: &[&str] = &["line", "bevel", "brutal", "double", "dashed", "engraved", "rule"];
/// `staggered` is a chamfer whose cut corners alternate from one card to the next.
pub const CORNER_SHAPES: &[&str] = &["round", "bevel", "notch", "scoop", "squircle", "leaf", "chamfer", "staggered"];
/// Pills: fully round, or with the theme's small radius and corner shape.
pub const PILL_SHAPES: &[&str] = &["round", "corners"];
/// Dots and round knobs: round, or square with the theme's small radius and corner shape.
pub const DOT_SHAPES: &[&str] = &["round", "square"];
pub const SHADOW_STYLES: &[&str] = &["soft", "hard", "long", "pressed", "gloss"];
pub const FOCUS_RINGS: &[&str] = &["solid", "double", "dashed", "dotted"];
pub const HEADING_CASES: &[&str] = &["normal", "upper", "small-caps"];
/// What fills selected tabs, chips and segments: the ink color or the theme's selection color.
pub const SELECTED_FILLS: &[&str] = &["ink", "selection"];
/// How lit controls show a light that is on: filled with `state-light`, or a soft tint of it with
/// the light color, deepened until it reads, as text.
pub const LIT_STYLES: &[&str] = &["fill", "tint"];
/// Colors card edges are drawn in (`EDGE_COLORS` in the UI).
pub const EDGE_COLORS: &[&str] = &["line", "accent", "glow", "on", "selection"];
/// The most edge colors `effects.edges` may list for cards to take in turn, at least 2
/// (`MAX_EDGE_CYCLE` in the UI).
pub const MAX_EDGE_CYCLE: usize = 4;
/// How a thermostat draws its scale: a smooth arc with a knob, or a ruled dial with ticks.
pub const GAUGE_STYLES: &[&str] = &["arc", "ticks"];
/// How dashboard gauge cards draw their value: a smooth arc, a ruled arc of ticks, a row of LED
/// segments, or a flat bar (`METER_STYLES` in the UI).
pub const METER_STYLES: &[&str] = &["arc", "ticks", "segments", "bar"];
/// How a hero picture card frames its artwork: plain, or a HUD with a grid, a veil, a vignette
/// and corner brackets (`PICTURE_FRAMES` in the UI).
pub const PICTURE_FRAMES: &[&str] = &["plain", "hud"];
/// Rows of keys on tiles: separate rounded keys, or a joined bank of square keys.
pub const KEY_STYLES: &[&str] = &["separate", "bank", "rounded"];
/// Sliders: a round knob on a smooth track, or a flat bar on a stepped track.
pub const SLIDER_STYLES: &[&str] = &["round", "bar"];
/// Tile history charts: a smooth line, steps, or bars.
pub const CHART_STYLES: &[&str] = &["line", "steps", "bars"];
/// A tag on tile titles: none, or a short code made from the entity.
pub const TILE_TAGS: &[&str] = &["none", "code"];
/// How a dashboard's button-row cards draw their actions unless a card picks: small chips in a
/// row, or big tiles (icon, title, subtitle) in a grid.
pub const ACTION_STYLES: &[&str] = &["chips", "tiles"];
/// Where an area's photo goes on its card: behind the text, a band at the top, or nowhere.
pub const PHOTO_LAYOUTS: &[&str] = &["cover", "top", "hidden"];
/// How a top band is framed: edge to edge, inset with rounded corners, or an arch.
pub const PHOTO_FRAMES: &[&str] = &["flush", "inset", "arch"];
/// What darkens a cover photo under the text: black, or the theme's accent.
pub const PHOTO_OVERLAYS: &[&str] = &["shade", "tint"];
/// What a top band shows for an area without a photo: nothing, or the area's icon on a tint or
/// on the theme's texture.
pub const PHOTO_FALLBACKS: &[&str] = &["none", "tint", "texture"];
/// Where a top band's card shows the area's temperature: on the line under the name, or as a
/// badge on the band (the line then counts the area's devices).
pub const PHOTO_READINGS: &[&str] = &["line", "badge"];
/// The shade over a cover photo when the theme gives none.
pub const DEFAULT_PHOTO_SHADE: f64 = 0.62;
/// How a texture lies behind the page: tiled, or covering the window as artwork.
pub const TEXTURE_FITS: &[&str] = &["tile", "cover"];
/// The most of `bg` a texture's veil lays over it (`MAX_TEXTURE_VEIL` in the UI).
pub const MAX_TEXTURE_VEIL: f64 = 0.95;
/// Muted nav text is the nav ink this much over the nav background (`NAV_MUTED` in the UI).
pub const NAV_MUTED: f64 = 0.74;
/// The selected nav item is the nav ink this much over the nav background (`NAV_SELECTION`).
pub const NAV_SELECTION: f64 = 0.14;
/// How the navigation is framed: a plain column, or flat color blocks on the page joined by a
/// rounded corner to a bar across its top (`NAV_FRAMES` in the UI).
pub const NAV_FRAMES: &[&str] = &["none", "elbow"];
/// The most colors `nav.blocks` may list (`MAX_NAV_BLOCKS` in the UI).
pub const MAX_NAV_BLOCKS: usize = 6;
/// The smallest shade over a cover photo: white text on black at this opacity over a white
/// photo still reads at 4.5:1.
pub const MIN_PHOTO_SHADE: f64 = 0.55;

/// The backdrop colors that fill areas text can sit on (`backdropFields` in the UI): the rest
/// only draw thin marks.
pub fn backdrop_fields(pattern: &str, colors: &[String]) -> Vec<String> {
    match pattern {
        "grain" | "terrazzo" => vec![],
        "stars" | "grid" | "dots" | "halftone" | "sunburst" | "waves" | "columns" | "cells" => {
            colors.iter().skip(1).cloned().collect()
        }
        "sunset" if colors.len() > 1 => colors[..colors.len() - 1].to_vec(),
        _ => colors.to_vec(),
    }
}

fn rgb(hex: &str) -> [f64; 3] {
    let n = u32::from_str_radix(hex.get(1..7).unwrap_or("000000"), 16).unwrap_or(0);
    [((n >> 16) & 255) as f64, ((n >> 8) & 255) as f64, (n & 255) as f64]
}

/// `a` laid over `b` at `opacity`, as hex (`mixOver` in the UI).
pub fn mix_over(a: &str, b: &str, opacity: f64) -> String {
    let (x, y) = (rgb(a), rgb(b));
    let ch = |i: usize| (x[i] * opacity + y[i] * (1.0 - opacity)).round().clamp(0.0, 255.0) as u8;
    format!("#{:02x}{:02x}{:02x}", ch(0), ch(1), ch(2))
}

fn number(v: &mut V, out: &mut Map<String, Value>, o: &Map<String, Value>, path: &str, key: &str, lo: f64, hi: f64) {
    if let Some(x) = o.get(key)
        && let Some(n) = v.num(&format!("{path}.{key}"), x, lo, hi)
    {
        out.insert(key.into(), n.into());
    }
}

fn pick(v: &mut V, out: &mut Map<String, Value>, o: &Map<String, Value>, path: &str, key: &str, options: &[&str]) {
    if let Some(x) = o.get(key)
        && let Some(s) = v.choice(&format!("{path}.{key}"), x, options)
    {
        out.insert(key.into(), s.into());
    }
}

/// Validate and normalize an app theme from a theme pack.
pub fn validate_app_theme(input: &Value) -> Checked {
    let mut v = V::new();
    if serde_json::to_vec(input).map(|b| b.len()).unwrap_or(usize::MAX) > MAX_APP_THEME_BYTES {
        return Err(vec![format!("theme: larger than {MAX_APP_THEME_BYTES} bytes")]);
    }
    let Some(o) = v.obj("theme", input) else { return Err(v.errors) };
    v.only(
        "theme",
        o,
        &[
            "id",
            "name",
            "scheme",
            "description",
            "tokens",
            "radius",
            "font",
            "effects",
            "headings",
            "weights",
            "labels",
            "backdrop",
            "glass",
            "photos",
            "nav",
            "texture",
            "widgets",
            "readout",
            "text",
            "family",
            "controls",
        ],
    );
    let mut out = Map::new();
    match o.get("id").and_then(Value::as_str) {
        Some(id) if valid_theme_id(id) => {
            out.insert("id".into(), id.into());
        }
        _ => v.err("id", "must be 2–41 lowercase letters, numbers or dashes"),
    }
    if let Some(n) = v.text("name", o.get("name").unwrap_or(&Value::Null), 1, 48) {
        out.insert("name".into(), n.into());
    }
    if let Some(s) = v.choice("scheme", o.get("scheme").unwrap_or(&Value::Null), &["light", "dark"]) {
        out.insert("scheme".into(), s.into());
    }
    // A palette of another app theme in the same pack (checked with the pack, `crate::theme_pack`).
    if let Some(f) = o.get("family") {
        match f.as_str() {
            Some(f) if valid_theme_id(f) => {
                out.insert("family".into(), f.into());
            }
            _ => v.err("family", "must be the id of another app theme in the pack"),
        }
    }
    if let Some(d) = o.get("description")
        && let Some(d) = v.text("description", d, 0, 120)
        && !d.is_empty()
    {
        out.insert("description".into(), d.into());
    }

    let mut tokens = Map::new();
    if let Some(t) = v.obj("tokens", o.get("tokens").unwrap_or(&Value::Null)) {
        let allowed: Vec<&str> =
            PALETTE_KEYS.iter().chain(EXTRA_TOKEN_KEYS).chain(CONTROL_TOKEN_KEYS).copied().collect();
        v.only("tokens", t, &allowed);
        for key in &allowed {
            match t.get(*key) {
                None if PALETTE_KEYS.contains(key) => v.err(&format!("tokens.{key}"), "is missing"),
                None => {}
                Some(c) => {
                    if let Some(c) = v.color(&format!("tokens.{key}"), c, false) {
                        tokens.insert((*key).into(), c.into());
                    }
                }
            }
        }
    }

    if let Some(r) = o.get("radius")
        && let Some(r) = v.obj("radius", r)
    {
        v.only("radius", r, &["s", "m", "l"]);
        let mut m = Map::new();
        for k in ["s", "m", "l"] {
            number(&mut v, &mut m, r, "radius", k, 0.0, 48.0);
        }
        out.insert("radius".into(), m.into());
    }
    if let Some(f) = o.get("font")
        && let Some(f) = v.obj("font", f)
    {
        v.only("font", f, &["display", "body", "mono", "faces"]);
        let mut m = Map::new();
        // `mono` is optional: eyebrows, captions and code tags keep the other faces without it.
        for k in ["display", "body", "mono"] {
            pick(&mut v, &mut m, f, "font", k, FONT_CHOICES);
        }
        // Faces the pack carries (`crate::pack_fonts`): which ones it declares is checked with
        // the pack; here only that each is a plain family name.
        if let Some(faces) = f.get("faces")
            && let Some(faces) = v.obj("font.faces", faces)
        {
            v.only("font.faces", faces, crate::pack_fonts::FACE_SLOTS);
            let mut out = Map::new();
            for k in crate::pack_fonts::FACE_SLOTS {
                match faces.get(*k) {
                    None => {}
                    Some(Value::String(name)) if crate::pack_fonts::valid_family(name) => {
                        out.insert((*k).into(), name.as_str().into());
                    }
                    Some(_) => v.err(&format!("font.faces.{k}"), "must be a font family the pack declares"),
                }
            }
            m.insert("faces".into(), out.into());
        }
        out.insert("font".into(), m.into());
    }
    if let Some(e) = o.get("effects")
        && let Some(e) = v.obj("effects", e)
    {
        let keys = [
            "glow",
            "outline",
            "elevation",
            "border",
            "edge",
            "edges",
            "textGlow",
            "scanlines",
            "corners",
            "pills",
            "dots",
            "shadow",
            "focusRing",
            "iconStroke",
            "selected",
            "lit",
        ];
        v.only("effects", e, &keys);
        let mut m = Map::new();
        number(&mut v, &mut m, e, "effects", "glow", 0.0, 2.0);
        number(&mut v, &mut m, e, "effects", "elevation", 0.0, 2.0);
        number(&mut v, &mut m, e, "effects", "textGlow", 0.0, 1.0);
        number(&mut v, &mut m, e, "effects", "iconStroke", 1.0, 3.0);
        for k in ["outline", "scanlines"] {
            if let Some(x) = e.get(k)
                && let Some(b) = v.boolean(&format!("effects.{k}"), x)
            {
                m.insert(k.into(), b.into());
            }
        }
        pick(&mut v, &mut m, e, "effects", "border", BORDER_STYLES);
        pick(&mut v, &mut m, e, "effects", "corners", CORNER_SHAPES);
        pick(&mut v, &mut m, e, "effects", "pills", PILL_SHAPES);
        pick(&mut v, &mut m, e, "effects", "dots", DOT_SHAPES);
        pick(&mut v, &mut m, e, "effects", "shadow", SHADOW_STYLES);
        pick(&mut v, &mut m, e, "effects", "focusRing", FOCUS_RINGS);
        pick(&mut v, &mut m, e, "effects", "selected", SELECTED_FILLS);
        pick(&mut v, &mut m, e, "effects", "lit", LIT_STYLES);
        pick(&mut v, &mut m, e, "effects", "edge", EDGE_COLORS);
        if let Some(list) = e.get("edges") {
            match list.as_array() {
                Some(list)
                    if (2..=MAX_EDGE_CYCLE).contains(&list.len())
                        && list.iter().all(|x| x.as_str().is_some_and(|x| EDGE_COLORS.contains(&x))) =>
                {
                    m.insert("edges".into(), list.clone().into());
                }
                _ => v.err(
                    "effects.edges",
                    format!("must be a list of 2 to {MAX_EDGE_CYCLE} of: {}", EDGE_COLORS.join(", ")),
                ),
            }
        }
        out.insert("effects".into(), m.into());
    }
    if let Some(h) = o.get("headings")
        && let Some(h) = v.obj("headings", h)
    {
        v.only("headings", h, &["case", "tracking", "weight", "icons", "bar", "rule"]);
        let mut m = Map::new();
        for k in ["icons", "bar", "rule"] {
            if let Some(b) = h.get(k).and_then(|x| v.boolean(&format!("headings.{k}"), x)) {
                m.insert(k.into(), b.into());
            }
        }
        pick(&mut v, &mut m, h, "headings", "case", HEADING_CASES);
        number(&mut v, &mut m, h, "headings", "tracking", -0.05, 0.3);
        number(&mut v, &mut m, h, "headings", "weight", 300.0, 900.0);
        out.insert("headings".into(), m.into());
    }
    if let Some(w) = o.get("weights")
        && let Some(w) = v.obj("weights", w)
    {
        v.only("weights", w, &["body", "label", "strong"]);
        let mut m = Map::new();
        number(&mut v, &mut m, w, "weights", "body", 300.0, 500.0);
        number(&mut v, &mut m, w, "weights", "label", 400.0, 700.0);
        number(&mut v, &mut m, w, "weights", "strong", 500.0, 800.0);
        out.insert("weights".into(), m.into());
    }
    if let Some(l) = o.get("labels")
        && let Some(l) = v.obj("labels", l)
    {
        v.only("labels", l, &["case", "tracking", "font"]);
        let mut m = Map::new();
        pick(&mut v, &mut m, l, "labels", "case", HEADING_CASES);
        number(&mut v, &mut m, l, "labels", "tracking", -0.05, 0.3);
        pick(&mut v, &mut m, l, "labels", "font", crate::pack_fonts::FACE_SLOTS);
        out.insert("labels".into(), m.into());
    }
    let mut fields: Vec<String> = Vec::new();
    if let Some(b) = o.get("backdrop")
        && let Some(b) = v.obj("backdrop", b)
    {
        v.only("backdrop", b, &["pattern", "colors", "size"]);
        let mut m = Map::new();
        let pattern = v.choice("backdrop.pattern", b.get("pattern").unwrap_or(&Value::Null), BACKDROP_PATTERNS);
        let mut colors = Vec::new();
        match b.get("colors").and_then(Value::as_array) {
            Some(list) if (1..=4).contains(&list.len()) => {
                for (i, c) in list.iter().enumerate() {
                    if let Some(c) = v.color(&format!("backdrop.colors[{i}]"), c, false) {
                        colors.push(c);
                    }
                }
            }
            _ => v.err("backdrop.colors", "must be a list of 1 to 4 colors"),
        }
        number(&mut v, &mut m, b, "backdrop", "size", 8.0, 160.0);
        if let Some(p) = pattern {
            fields = backdrop_fields(&p, &colors);
            m.insert("pattern".into(), p.into());
        }
        m.insert("colors".into(), colors.into_iter().map(Value::from).collect::<Vec<_>>().into());
        out.insert("backdrop".into(), m.into());
    }
    let mut glass = None;
    if let Some(g) = o.get("glass")
        && let Some(g) = v.obj("glass", g)
    {
        v.only("glass", g, &["opacity", "blur"]);
        let opacity = v.num("glass.opacity", g.get("opacity").unwrap_or(&Value::Null), 0.4, 0.95);
        let blur = v.num("glass.blur", g.get("blur").unwrap_or(&Value::Null), 0.0, 32.0);
        if let (Some(opacity), Some(blur)) = (opacity, blur) {
            glass = Some(opacity);
            out.insert("glass".into(), serde_json::json!({"opacity": opacity, "blur": blur}));
        }
    }

    let mut tint = None;
    if let Some(p) = o.get("photos")
        && let Some(p) = v.obj("photos", p)
    {
        v.only("photos", p, &["layout", "frame", "height", "shade", "overlay", "fallback", "reading"]);
        let mut m = Map::new();
        pick(&mut v, &mut m, p, "photos", "layout", PHOTO_LAYOUTS);
        pick(&mut v, &mut m, p, "photos", "frame", PHOTO_FRAMES);
        pick(&mut v, &mut m, p, "photos", "overlay", PHOTO_OVERLAYS);
        pick(&mut v, &mut m, p, "photos", "fallback", PHOTO_FALLBACKS);
        pick(&mut v, &mut m, p, "photos", "reading", PHOTO_READINGS);
        number(&mut v, &mut m, p, "photos", "height", 72.0, 240.0);
        number(&mut v, &mut m, p, "photos", "shade", MIN_PHOTO_SHADE, 0.85);
        if m.get("overlay").and_then(Value::as_str) == Some("tint") {
            tint = Some(m.get("shade").and_then(Value::as_f64).unwrap_or(DEFAULT_PHOTO_SHADE));
        }
        out.insert("photos".into(), m.into());
    }
    let mut nav = None;
    if let Some(n) = o.get("nav")
        && let Some(n) = v.obj("nav", n)
    {
        v.only("nav", n, &["bg", "ink", "selected", "selectedInk", "frame", "blocks"]);
        let bg = v.color("nav.bg", n.get("bg").unwrap_or(&Value::Null), false);
        let ink = v.color("nav.ink", n.get("ink").unwrap_or(&Value::Null), false);
        let selected = n.get("selected").map(|x| v.color("nav.selected", x, false));
        let selected_ink = n.get("selectedInk").map(|x| v.color("nav.selectedInk", x, false));
        let frame = n.get("frame").map(|x| v.choice("nav.frame", x, NAV_FRAMES));
        let mut blocks = Vec::new();
        if let Some(b) = n.get("blocks") {
            match b.as_array() {
                Some(list) if (1..=MAX_NAV_BLOCKS).contains(&list.len()) => {
                    for (i, c) in list.iter().enumerate() {
                        if let Some(c) = v.color(&format!("nav.blocks[{i}]"), c, false) {
                            blocks.push(c);
                        }
                    }
                }
                _ => v.err("nav.blocks", format!("must be a list of 1 to {MAX_NAV_BLOCKS} colors")),
            }
        }
        if let (Some(bg), Some(ink), None | Some(Some(_)), None | Some(Some(_))) = (bg, ink, &selected, &selected_ink) {
            let (selected, selected_ink) = (selected.flatten(), selected_ink.flatten());
            let mut m = serde_json::json!({"bg": bg, "ink": ink});
            if let Some(s) = &selected {
                m["selected"] = s.clone().into();
            }
            if let Some(s) = &selected_ink {
                m["selectedInk"] = s.clone().into();
            }
            if let Some(Some(f)) = frame {
                m["frame"] = f.into();
            }
            if !blocks.is_empty() {
                m["blocks"] = blocks.iter().cloned().map(Value::from).collect::<Vec<_>>().into();
            }
            out.insert("nav".into(), m);
            nav = Some((bg, ink, selected, selected_ink, blocks));
        }
    }

    if let Some(c) = o.get("controls")
        && let Some(c) = v.obj("controls", c)
    {
        v.only("controls", c, &["fill", "glow", "edge", "caps"]);
        let mut m = Map::new();
        pick(&mut v, &mut m, c, "controls", "fill", CONTROL_FILLS);
        pick(&mut v, &mut m, c, "controls", "caps", CAP_STYLES);
        number(&mut v, &mut m, c, "controls", "glow", 0.0, 1.0);
        number(&mut v, &mut m, c, "controls", "edge", 0.0, MAX_CONTROL_EDGE);
        out.insert("controls".into(), m.into());
    }
    if let Some(w) = o.get("widgets")
        && let Some(w) = v.obj("widgets", w)
    {
        v.only("widgets", w, &["gauge", "keys", "slider", "chart", "tag", "actions", "meter", "picture"]);
        let mut m = Map::new();
        pick(&mut v, &mut m, w, "widgets", "gauge", GAUGE_STYLES);
        pick(&mut v, &mut m, w, "widgets", "keys", KEY_STYLES);
        pick(&mut v, &mut m, w, "widgets", "slider", SLIDER_STYLES);
        pick(&mut v, &mut m, w, "widgets", "chart", CHART_STYLES);
        pick(&mut v, &mut m, w, "widgets", "tag", TILE_TAGS);
        pick(&mut v, &mut m, w, "widgets", "actions", ACTION_STYLES);
        pick(&mut v, &mut m, w, "widgets", "meter", METER_STYLES);
        pick(&mut v, &mut m, w, "widgets", "picture", PICTURE_FRAMES);
        out.insert("widgets".into(), m.into());
    }
    let mut readout = None;
    if let Some(r) = o.get("readout")
        && let Some(r) = v.obj("readout", r)
    {
        v.only("readout", r, &["bg", "ink"]);
        let bg = v.color("readout.bg", r.get("bg").unwrap_or(&Value::Null), false);
        let ink = v.color("readout.ink", r.get("ink").unwrap_or(&Value::Null), false);
        if let (Some(bg), Some(ink)) = (bg, ink) {
            out.insert("readout".into(), serde_json::json!({"bg": bg, "ink": ink}));
            readout = Some((bg, ink));
        }
    }

    let mut textured = false;
    if let Some(x) = o.get("texture")
        && let Some(x) = v.obj("texture", x)
    {
        v.only("texture", x, &["image", "size", "fit", "veil"]);
        let mut m = Map::new();
        match x.get("image").and_then(Value::as_str) {
            Some(s) if valid_asset_ref(s) => {
                m.insert("image".into(), s.into());
                textured = true;
            }
            _ => v.err("texture.image", "must be a PNG, WebP or JPEG under assets/ in the pack"),
        }
        number(&mut v, &mut m, x, "texture", "size", 16.0, 512.0);
        pick(&mut v, &mut m, x, "texture", "fit", TEXTURE_FITS);
        number(&mut v, &mut m, x, "texture", "veil", 0.0, MAX_TEXTURE_VEIL);
        out.insert("texture".into(), m.into());
    }
    let mut mark = None;
    if let Some(x) = o.get("text")
        && let Some((t, m)) = crate::theme_text::theme_text(&mut v, x, true)
    {
        out.insert("text".into(), t);
        mark = m;
    }

    if !textured && out.get("photos").and_then(|p| p.get("fallback")).and_then(Value::as_str) == Some("texture") {
        v.err("photos.fallback", "texture needs the theme's texture");
    }

    if v.errors.is_empty() {
        let tok = |k: &str| tokens.get(k).and_then(Value::as_str).unwrap_or("#000000").to_owned();
        let floor = |v: &mut V, fg: &str, fg_c: &str, bg: &str, bg_c: &str, min: f64| {
            let r = contrast(fg_c, bg_c);
            if r < min {
                v.err("tokens", format!("{fg} on {bg} has contrast {r:.1}:1 (at least {min}:1 needed)"));
            }
        };
        for (fg, bg, min) in [
            ("ink", "bg", 4.5),
            ("ink", "surface", 4.5),
            ("ink", "surface-2", 4.5),
            ("ink-muted", "surface", 3.0),
            ("accent-ink", "accent", 3.0),
        ] {
            floor(&mut v, fg, &tok(fg), bg, &tok(bg), min);
        }
        // Controls drawn in their own colors stay visible on cards, and so do their knobs and ticks.
        let control_on = tokens.get("control-on").and_then(Value::as_str).map(str::to_owned);
        if let Some(c) = &control_on {
            floor(&mut v, "control-on", c, "surface", &tok("surface"), 3.0);
        }
        if let Some(k) = tokens.get("control-on-ink").and_then(Value::as_str) {
            let on = control_on.clone().unwrap_or_else(|| tok("on"));
            floor(&mut v, "control-on-ink", k, "control-on", &on, 3.0);
        }
        if let Some(c) = tokens.get("gauge-fill").and_then(Value::as_str) {
            floor(&mut v, "gauge-fill", c, "surface", &tok("surface"), 3.0);
        }
        let ink = tok("ink");
        for c in &fields {
            floor(&mut v, "ink", &ink, &format!("backdrop color {c}"), c, 4.5);
        }
        if let Some(op) = glass {
            let surface = tok("surface");
            for (label, under) in
                std::iter::once(("bg".to_owned(), tok("bg"))).chain(fields.iter().map(|c| (c.clone(), c.clone())))
            {
                floor(&mut v, "ink", &ink, &format!("glass over {label}"), &mix_over(&surface, &under, op), 4.5);
            }
        }
        // A tint lies over photos of any color: its text must read over the darkest and the
        // lightest.
        if let Some(shade) = tint {
            let (accent, on) = (tok("accent"), tok("accent-ink"));
            for under in ["#000000", "#ffffff"] {
                let label = format!("the photo tint over {under}");
                floor(&mut v, "accent-ink", &on, &label, &mix_over(&accent, under, shade), 4.5);
            }
        }
        if let Some((bg, ink, selected, selected_ink, blocks)) = &nav {
            floor(&mut v, "nav.ink", ink, "nav.bg", bg, 4.5);
            floor(&mut v, "nav.ink muted", &mix_over(ink, bg, NAV_MUTED), "nav.bg", bg, 4.5);
            let selected = selected.clone().unwrap_or_else(|| mix_over(ink, bg, NAV_SELECTION));
            match selected_ink {
                Some(on) => floor(&mut v, "nav.selectedInk", on, "the selected nav item", &selected, 4.5),
                None => floor(&mut v, "nav.ink", ink, "the selected nav item", &selected, 4.5),
            }
            for (i, c) in blocks.iter().enumerate() {
                floor(&mut v, "nav.ink", ink, &format!("nav.blocks[{i}]"), c, 4.5);
            }
        }
        if let Some((bg, ink)) = &readout {
            floor(&mut v, "readout.ink", ink, "readout.bg", bg, 4.5);
        }
        // The headline's marked span is large text on the page and its backdrop.
        if let Some(k) = &mark {
            let c = tok(k);
            let min = crate::theme_text::MIN_MARK_CONTRAST;
            floor(&mut v, &format!("text.mark ({k})"), &c, "bg", &tok("bg"), min);
            for f in &fields {
                floor(&mut v, &format!("text.mark ({k})"), &c, &format!("backdrop color {f}"), f, min);
            }
        }
    }
    if !v.errors.is_empty() {
        return Err(v.errors);
    }
    out.insert("tokens".into(), tokens.into());
    Ok(Value::Object(out))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::path::PathBuf;

    fn base() -> Value {
        json!({
            "id": "putty", "name": "Putty", "scheme": "light",
            "tokens": {
                "bg": "#e9e2d0", "surface": "#f6f1e4", "surface-2": "#ece5d3", "surface-3": "#ddd4bd",
                "ink": "#26221b", "ink-muted": "#5a5244", "line": "#b9ad92", "accent": "#a2430c",
                "accent-ink": "#ffffff", "on": "#2f6b2a", "warn": "#8a5a00", "danger": "#a3241c", "glow": "#f0a030"
            }
        })
    }

    #[test]
    fn accepts_and_normalizes() {
        let mut t = base();
        t["tokens"]["bg"] = "#E9E2D0".into();
        t["effects"] = json!({"border": "bevel", "corners": "bevel", "pills": "corners", "dots": "square", "scanlines": false, "iconStroke": 2.25});
        t["backdrop"] = json!({"pattern": "bands", "colors": ["#f3d9b5", "#ead2ab"], "size": 14});
        t["font"] = json!({"display": "wide", "mono": "typewriter", "faces": {"display": "Panel Sans", "numbers": "Panel Sans 2", "mono": "Panel Mono"}});
        let out = validate_app_theme(&t).unwrap();
        assert_eq!(
            out["font"],
            json!({"display": "wide", "mono": "typewriter", "faces": {"display": "Panel Sans", "numbers": "Panel Sans 2", "mono": "Panel Mono"}})
        );
        assert_eq!(out["tokens"]["bg"], "#e9e2d0");
        assert_eq!(out["backdrop"]["pattern"], "bands");
        assert_eq!(
            (out["effects"]["pills"].as_str(), out["effects"]["dots"].as_str()),
            (Some("corners"), Some("square"))
        );
        t["effects"]["corners"] = "chamfer".into();
        assert_eq!(validate_app_theme(&t).unwrap()["effects"]["corners"], "chamfer");
        t["effects"]["corners"] = "staggered".into();
        assert_eq!(validate_app_theme(&t).unwrap()["effects"]["corners"], "staggered");
        t["effects"]["edge"] = "glow".into();
        assert_eq!(validate_app_theme(&t).unwrap()["effects"]["edge"], "glow");
        t["effects"]["edges"] = json!(["accent", "glow", "on"]);
        assert_eq!(validate_app_theme(&t).unwrap()["effects"]["edges"], json!(["accent", "glow", "on"]));
        for bad in [
            json!([]),
            json!(["glow"]),
            json!(["accent", "glow", "on", "line", "accent"]),
            json!(["glow", "#ff00ff"]),
            json!(["glow", "var(--x)"]),
            json!("glow"),
        ] {
            t["effects"]["edges"] = bad.clone();
            let err = validate_app_theme(&t).unwrap_err().join("; ");
            assert!(err.contains("effects.edges: must be a list of 2 to 4 of"), "{bad}: {err}");
        }
    }

    #[test]
    fn refuses_css_unknown_keys_and_unreadable_text() {
        type Change = Box<dyn Fn(&mut Value)>;
        let cases: Vec<Change> = vec![
            Box::new(|t| t["tokens"]["bg"] = "var(--x)".into()),
            Box::new(|t| t["tokens"]["bg"] = "rgb(1,2,3)".into()),
            Box::new(|t| t["tokens"]["accent"] = "#a2430c80".into()),
            Box::new(|t| t["tokens"]["ink"] = "#e0d9c6".into()),
            Box::new(|t| t["css"] = "body{}".into()),
            Box::new(|t| t["tokens"]["extra"] = "#000000".into()),
            Box::new(|t| t["font"] = json!({"display": "url(https://example.com/x.woff2)"})),
            Box::new(|t| t["font"] = json!({"faces": {"display": "X'; src: url(https://example.com/x)"}})),
            Box::new(|t| t["font"] = json!({"faces": {"heading": "Panel Sans"}})),
            Box::new(|t| t["font"] = json!({"faces": {"body": 4}})),
            Box::new(|t| t["font"] = json!({"faces": "Panel Sans"})),
            Box::new(|t| t["font"] = json!({"mono": "courier"})),
            Box::new(|t| t["font"] = json!({"mono": "'Courier'; src: url(https://example.com/x)"})),
            Box::new(|t| t["font"] = json!({"faces": {"mono": "Panel Mono; color: red"}})),
            Box::new(|t| t["font"] = json!({"faces": {"code": "Panel Mono"}})),
            Box::new(|t| t["effects"] = json!({"glow": 9})),
            Box::new(|t| t["effects"] = json!({"pills": "square"})),
            Box::new(|t| t["effects"] = json!({"dots": "corners"})),
            Box::new(|t| t["effects"] = json!({"edge": "#ff00ff"})),
            Box::new(|t| t["backdrop"] = json!({"pattern": "image", "colors": ["#ffffff"]})),
            Box::new(|t| t["backdrop"] = json!({"pattern": "bands", "colors": ["#26221b"]})),
            Box::new(|t| t["backdrop"] = json!({"pattern": "mesh", "colors": []})),
            Box::new(|t| t["glass"] = json!({"opacity": 0.1, "blur": 4})),
            Box::new(|t| t["photos"] = json!({"layout": "behind"})),
            Box::new(|t| t["photos"] = json!({"shade": 0.3})),
            Box::new(|t| t["photos"] = json!({"height": 600})),
            Box::new(|t| t["photos"] = json!({"css": "x"})),
            // A light accent's tint can't keep white text readable over a white photo.
            Box::new(|t| t["photos"] = json!({"overlay": "tint", "shade": 0.55})),
            Box::new(|t| t["nav"] = json!({"bg": "#434e3d"})),
            Box::new(|t| t["nav"] = json!({"bg": "#434e3d", "ink": "#5a6650"})),
            Box::new(|t| t["nav"] = json!({"bg": "rgb(0,0,0)", "ink": "#ffffff"})),
            Box::new(|t| t["nav"] = json!({"bg": "#1a1f19", "ink": "#efeee3", "selected": "#a0a890"})),
            Box::new(|t| t["nav"] = json!({"bg": "#1a1f19", "ink": "#efeee3", "selected": "olive"})),
            Box::new(|t| t["nav"] = json!({"bg": "#ffbc80", "ink": "#000000", "frame": "corner"})),
            Box::new(|t| t["nav"] = json!({"bg": "#ffbc80", "ink": "#000000", "frame": "elbow", "blocks": []})),
            Box::new(|t| t["nav"] = json!({"bg": "#ffbc80", "ink": "#000000", "blocks": "#c2a2e7"})),
            Box::new(|t| t["nav"] = json!({"bg": "#ffbc80", "ink": "#000000", "blocks": ["#c2a2e7", "#000000"]})),
            Box::new(|t| t["nav"] = json!({"bg": "#ffbc80", "ink": "#000000", "blocks": vec!["#c2a2e7"; 7]})),
            // Light ink on a bright selected block, or dark ink on a dark one, doesn't read.
            Box::new(|t| t["nav"] = json!({"bg": "#0c111b", "ink": "#f1f5f4", "selected": "#e1ff47"})),
            Box::new(|t| t["nav"] = json!({"bg": "#0c111b", "ink": "#f1f5f4", "selectedInk": "#101a0b"})),
            Box::new(|t| t["nav"] = json!({"bg": "#0c111b", "ink": "#f1f5f4", "selectedInk": "black"})),
            Box::new(|t| t["texture"] = json!({"image": "https://example.com/x.png"})),
            Box::new(|t| t["texture"] = json!({"image": "assets/x.svg"})),
            Box::new(|t| t["texture"] = json!({"image": "assets/../x.png"})),
            Box::new(|t| t["texture"] = json!({"image": "assets/x.png", "size": 4})),
            Box::new(|t| t["texture"] = json!({"image": "assets/x.png", "fit": "stretch"})),
            Box::new(|t| t["texture"] = json!({"image": "assets/x.png", "fit": "cover", "veil": 1})),
            Box::new(|t| t["photos"] = json!({"layout": "top", "fallback": "texture"})),
            Box::new(|t| t["weights"] = json!({"body": 200})),
            Box::new(|t| t["weights"] = json!({"strong": 900})),
            Box::new(|t| t["weights"] = json!({"bold": 600})),
            Box::new(|t| t["labels"] = json!({"case": "lower"})),
            Box::new(|t| t["labels"] = json!({"tracking": 0.5})),
            Box::new(|t| t["labels"] = json!({"font": "code"})),
            Box::new(|t| t["labels"] = json!({"size": 12})),
            Box::new(|t| t["labels"] = json!("upper")),
            Box::new(|t| t["widgets"] = json!({"gauge": "needle"})),
            Box::new(|t| t["widgets"] = json!({"keys": "pills"})),
            Box::new(|t| t["widgets"] = json!({"slider": "square"})),
            Box::new(|t| t["widgets"] = json!({"chart": "area"})),
            Box::new(|t| t["widgets"] = json!({"tag": "id"})),
            Box::new(|t| t["widgets"] = json!({"actions": "cards"})),
            Box::new(|t| t["widgets"] = json!({"knobs": "bar"})),
            Box::new(|t| t["readout"] = json!({"bg": "#1a120b"})),
            Box::new(|t| t["readout"] = json!({"bg": "#1a120b", "ink": "#3a2a1c"})),
            Box::new(|t| t["readout"] = json!({"bg": "#1a120b", "ink": "amber"})),
            Box::new(|t| t["readout"] = json!({"bg": "#1a120b", "ink": "#f4bc62", "glow": 1})),
            Box::new(|t| t["headings"] = json!({"icons": "no"})),
            Box::new(|t| t["headings"] = json!({"bar": "yes"})),
            Box::new(|t| t["headings"] = json!({"rule": 1})),
            Box::new(|t| t["effects"] = json!({"selected": "accent"})),
            Box::new(|t| t["effects"] = json!({"lit": "glow"})),
            Box::new(|t| t["photos"] = json!({"reading": "corner"})),
            Box::new(|t| t["id"] = "Bad Id".into()),
            Box::new(|t| t["description"] = "x".repeat(200).into()),
            Box::new(|t| t["description"] = json!("tab\there")),
        ];
        for (i, f) in cases.iter().enumerate() {
            let mut t = base();
            f(&mut t);
            assert!(validate_app_theme(&t).is_err(), "case {i} should be refused");
        }
        let mut big = base();
        big["description"] = "x".repeat(MAX_APP_THEME_BYTES).into();
        assert!(validate_app_theme(&big).is_err());
    }

    #[test]
    fn text_weights_heading_icons_and_selected_fill() {
        let mut t = base();
        t["weights"] = json!({"body": 400, "label": 500, "strong": 550});
        t["headings"] = json!({"weight": 450, "icons": false, "bar": true, "rule": true});
        t["effects"] = json!({"selected": "selection", "lit": "tint"});
        let out = validate_app_theme(&t).unwrap();
        assert_eq!(out["weights"], json!({"body": 400.0, "label": 500.0, "strong": 550.0}));
        assert_eq!(out["headings"]["icons"], false);
        assert_eq!(out["headings"]["bar"], true);
        assert_eq!(out["headings"]["rule"], true);
        assert_eq!(out["effects"]["selected"], "selection");
        assert_eq!(out["effects"]["lit"], "tint");
    }

    #[test]
    fn control_colors_looks_and_palette_family() {
        let mut t = base();
        t["family"] = "putty-base".into();
        t["tokens"]["control-on"] = "#2F6B2A".into();
        t["tokens"]["control-on-ink"] = "#ffffff".into();
        t["tokens"]["gauge-fill"] = "#a2430c".into();
        t["tokens"]["scrollbar"] = "#b9ad92".into();
        t["controls"] = json!({"fill": "tint", "glow": 0.6, "edge": 1.5, "caps": "square"});
        let out = validate_app_theme(&t).unwrap();
        assert_eq!(out["family"], "putty-base");
        assert_eq!(out["tokens"]["control-on"], "#2f6b2a");
        assert_eq!(out["controls"], json!({"fill": "tint", "glow": 0.6, "edge": 1.5, "caps": "square"}));
        type Change = Box<dyn Fn(&mut Value)>;
        let bad: Vec<Change> = vec![
            Box::new(|t| t["controls"] = json!({"fill": "neon"})),
            Box::new(|t| t["controls"] = json!({"caps": "butt"})),
            Box::new(|t| t["controls"] = json!({"glow": 2})),
            Box::new(|t| t["controls"] = json!({"edge": 4})),
            Box::new(|t| t["controls"] = json!({"shape": "round"})),
            Box::new(|t| t["controls"] = json!("tint")),
            Box::new(|t| t["family"] = "Not An Id".into()),
            Box::new(|t| t["family"] = json!(3)),
            Box::new(|t| t["tokens"]["control-on"] = "rgb(0,0,0)".into()),
            // A pale control on a pale card, and a knob that doesn't show on its fill.
            Box::new(|t| t["tokens"]["control-on"] = "#ece5d3".into()),
            Box::new(|t| t["tokens"]["control-on-ink"] = "#2f6b2a".into()),
            Box::new(|t| t["tokens"]["gauge-fill"] = "#f6f1e4".into()),
        ];
        for (i, f) in bad.iter().enumerate() {
            let mut x = base();
            f(&mut x);
            assert!(validate_app_theme(&x).is_err(), "case {i} should be refused");
        }
    }

    #[test]
    fn caption_labels() {
        let mut t = base();
        t["labels"] = json!({"case": "upper", "tracking": 0.12, "font": "numbers"});
        let out = validate_app_theme(&t).unwrap();
        assert_eq!(out["labels"], json!({"case": "upper", "tracking": 0.12, "font": "numbers"}));
        t["labels"]["font"] = "mono".into();
        assert_eq!(validate_app_theme(&t).unwrap()["labels"]["font"], "mono");
    }

    #[test]
    fn theme_text_and_its_mark() {
        let mut t = base();
        t["text"] = json!({"brand": "putty works", "subtitle": "おかえりなさい", "mark": "accent"});
        let out = validate_app_theme(&t).unwrap();
        assert_eq!(out["text"], t["text"]);
        // A mark too faint on the page is refused, as large text (3:1).
        let mut faint = base();
        faint["tokens"]["glow"] = "#f0e8d8".into();
        faint["text"] = json!({"mark": "glow"});
        let errs = validate_app_theme(&faint).unwrap_err();
        assert!(errs.iter().any(|e| e.contains("text.mark (glow)")), "{errs:?}");
        for bad in [
            json!({"brand": "a".repeat(25)}),
            json!({"subtitle": "x".repeat(81)}),
            json!({"brand": "two\nlines"}),
            json!({"subtitle": "\u{202e}reversed"}),
            json!({"subtitle": " padded"}),
            json!({"mark": "ink"}),
            json!({"mark": "#ff0000"}),
            json!({"title": "x"}),
            json!("hana"),
        ] {
            let mut x = base();
            x["text"] = bad.clone();
            assert!(validate_app_theme(&x).is_err(), "{bad}");
        }
    }

    #[test]
    fn widget_forms_and_readouts() {
        let mut t = base();
        t["widgets"] = json!({"gauge": "ticks", "keys": "bank", "slider": "bar", "chart": "steps", "tag": "code", "actions": "tiles"});
        t["readout"] = json!({"bg": "#1A120B", "ink": "#F4BC62"});
        let out = validate_app_theme(&t).unwrap();
        assert_eq!(
            out["widgets"],
            json!({"gauge": "ticks", "keys": "bank", "slider": "bar", "chart": "steps", "tag": "code", "actions": "tiles"})
        );
        assert_eq!(out["readout"], json!({"bg": "#1a120b", "ink": "#f4bc62"}));
        // Keys may also sit in one rounded track.
        let mut r = base();
        r["widgets"] = json!({"keys": "rounded"});
        assert_eq!(validate_app_theme(&r).unwrap()["widgets"], json!({"keys": "rounded"}));
        // Gauge cards take a look too.
        r["widgets"] = json!({"meter": "segments"});
        assert_eq!(validate_app_theme(&r).unwrap()["widgets"], json!({"meter": "segments"}));
        r["widgets"] = json!({"meter": "dial"});
        assert!(validate_app_theme(&r).is_err());
        // And hero pictures a HUD.
        r["widgets"] = json!({"picture": "hud"});
        assert_eq!(validate_app_theme(&r).unwrap()["widgets"], json!({"picture": "hud"}));
        r["widgets"] = json!({"picture": "neon"});
        assert!(validate_app_theme(&r).is_err());
    }

    #[test]
    fn photos_and_nav() {
        let mut t = base();
        t["photos"] = json!({"layout": "top", "frame": "arch", "height": 140, "fallback": "tint", "reading": "badge"});
        t["nav"] = json!({"bg": "#434E3D", "ink": "#f6f5eb"});
        let out = validate_app_theme(&t).unwrap();
        assert_eq!(out["photos"]["frame"], "arch");
        assert_eq!(out["photos"]["reading"], "badge");
        assert_eq!(out["nav"], json!({"bg": "#434e3d", "ink": "#f6f5eb"}));
        t["nav"] = json!({"bg": "#1A1F19", "ink": "#EFEEE3", "selected": "#3B4832"});
        let out = validate_app_theme(&t).unwrap();
        assert_eq!(out["nav"]["selected"], "#3b4832");
        // A framed rail: the nav text reads on every block.
        t["nav"] = json!({"bg": "#FFBC80", "ink": "#000000", "selected": "#f2decd", "frame": "elbow", "blocks": ["#C2A2E7", "#9aaee8"]});
        let out = validate_app_theme(&t).unwrap();
        assert_eq!(out["nav"]["frame"], "elbow");
        assert_eq!(out["nav"]["blocks"], json!(["#c2a2e7", "#9aaee8"]));
        // Dark text on a bright selected block.
        t["nav"] = json!({"bg": "#0c111b", "ink": "#f1f5f4", "selected": "#E1FF47", "selectedInk": "#101A0B"});
        let out = validate_app_theme(&t).unwrap();
        assert_eq!(out["nav"]["selectedInk"], "#101a0b");
        // A deep accent's tint keeps its white ink readable over any photo.
        t["photos"] = json!({"layout": "cover", "overlay": "tint", "shade": 0.85});
        assert!(validate_app_theme(&t).is_ok());
        t["photos"] = json!({"layout": "top", "fallback": "texture"});
        t["texture"] = json!({"image": "assets/plaster.png", "size": 240});
        assert_eq!(validate_app_theme(&t).unwrap()["texture"], json!({"image": "assets/plaster.png", "size": 240.0}));
        t["texture"] = json!({"image": "assets/city.webp", "fit": "cover", "veil": 0.7});
        assert_eq!(
            validate_app_theme(&t).unwrap()["texture"],
            json!({"image": "assets/city.webp", "fit": "cover", "veil": 0.7})
        );
    }

    #[test]
    fn glass_must_keep_text_readable() {
        let mut t = base();
        t["backdrop"] = json!({"pattern": "mesh", "colors": ["#e9e2d0"]});
        t["glass"] = json!({"opacity": 0.6, "blur": 12});
        assert!(validate_app_theme(&t).is_ok());
        t["backdrop"] = json!({"pattern": "grid", "colors": ["#000000", "#e9e2d0"]});
        assert!(validate_app_theme(&t).is_ok(), "grid lines are marks, not fields");
    }

    /// The UI's lists (`web/src/themes/schema.ts`) and these must agree, or a pack theme the UI
    /// can draw would be refused here (or the reverse).
    #[test]
    fn lists_match_the_web_schema() {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../web/src/themes/schema.ts");
        let src = std::fs::read_to_string(&path).unwrap();
        let list = |name: &str| -> Vec<String> {
            let start = src.find(&format!("export const {name} = [")).unwrap_or_else(|| panic!("{name} not found"));
            let body = &src[start..];
            let body = &body[body.find('[').unwrap() + 1..body.find("] as const").unwrap()];
            body.lines()
                .map(|l| l.split("//").next().unwrap_or(""))
                .flat_map(|l| l.split(','))
                .map(|s| s.trim().trim_matches('\'').to_owned())
                .filter(|s| !s.is_empty())
                .collect()
        };
        let own = |l: &[&str]| l.iter().map(ToString::to_string).collect::<Vec<_>>();
        assert_eq!(list("TOKEN_KEYS"), own(PALETTE_KEYS));
        assert_eq!(list("EXTRA_TOKEN_KEYS"), own(EXTRA_TOKEN_KEYS));
        assert_eq!(list("CONTROL_TOKEN_KEYS"), own(CONTROL_TOKEN_KEYS));
        assert_eq!(list("CONTROL_FILLS"), own(CONTROL_FILLS));
        assert_eq!(list("CAP_STYLES"), own(CAP_STYLES));
        assert_eq!(list("FONT_CHOICES"), own(FONT_CHOICES));
        assert_eq!(list("BACKDROP_PATTERNS"), own(BACKDROP_PATTERNS));
        assert_eq!(list("BORDER_STYLES"), own(BORDER_STYLES));
        assert_eq!(list("CORNER_SHAPES"), own(CORNER_SHAPES));
        assert_eq!(list("PILL_SHAPES"), own(PILL_SHAPES));
        assert_eq!(list("DOT_SHAPES"), own(DOT_SHAPES));
        assert_eq!(list("FACE_SLOTS"), own(crate::pack_fonts::FACE_SLOTS));
        assert_eq!(list("SHADOW_STYLES"), own(SHADOW_STYLES));
        assert_eq!(list("FOCUS_RINGS"), own(FOCUS_RINGS));
        assert_eq!(list("HEADING_CASES"), own(HEADING_CASES));
        assert_eq!(list("SELECTED_FILLS"), own(SELECTED_FILLS));
        assert_eq!(list("LIT_STYLES"), own(LIT_STYLES));
        assert_eq!(list("EDGE_COLORS"), own(EDGE_COLORS));
        assert_eq!(list("PHOTO_READINGS"), own(PHOTO_READINGS));
        assert_eq!(list("PHOTO_LAYOUTS"), own(PHOTO_LAYOUTS));
        assert_eq!(list("PHOTO_FRAMES"), own(PHOTO_FRAMES));
        assert_eq!(list("PHOTO_OVERLAYS"), own(PHOTO_OVERLAYS));
        assert_eq!(list("PHOTO_FALLBACKS"), own(PHOTO_FALLBACKS));
        assert_eq!(list("NAV_FRAMES"), own(NAV_FRAMES));
        assert_eq!(list("GAUGE_STYLES"), own(GAUGE_STYLES));
        assert_eq!(list("KEY_STYLES"), own(KEY_STYLES));
        assert_eq!(list("SLIDER_STYLES"), own(SLIDER_STYLES));
        assert_eq!(list("CHART_STYLES"), own(CHART_STYLES));
        assert_eq!(list("TILE_TAGS"), own(TILE_TAGS));
        assert_eq!(list("ACTION_STYLES"), own(ACTION_STYLES));
        assert_eq!(list("TEXTURE_FITS"), own(TEXTURE_FITS));
        assert_eq!(list("MARK_TOKENS"), own(crate::theme_text::MARK_TOKENS));
        let number = |name: &str| -> f64 {
            let start = src.find(&format!("export const {name} = ")).unwrap_or_else(|| panic!("{name} not found"));
            let rest = &src[start + name.len() + 16..];
            rest[..rest.find('\n').unwrap()].trim().parse().unwrap()
        };
        assert_eq!(number("DEFAULT_PHOTO_SHADE"), DEFAULT_PHOTO_SHADE);
        assert_eq!(number("MIN_PHOTO_SHADE"), MIN_PHOTO_SHADE);
        assert_eq!(number("NAV_MUTED"), NAV_MUTED);
        assert_eq!(number("NAV_SELECTION"), NAV_SELECTION);
        assert_eq!(number("MAX_NAV_BLOCKS"), MAX_NAV_BLOCKS as f64);
        assert_eq!(number("MAX_EDGE_CYCLE"), MAX_EDGE_CYCLE as f64);
        assert_eq!(number("MAX_CONTROL_EDGE"), MAX_CONTROL_EDGE);
        assert_eq!(number("MAX_TEXTURE_VEIL"), MAX_TEXTURE_VEIL);
        assert_eq!(number("MAX_BRAND_LEN"), crate::theme_text::MAX_BRAND_LEN as f64);
        assert_eq!(number("MAX_SUBTITLE_LEN"), crate::theme_text::MAX_SUBTITLE_LEN as f64);
        assert_eq!(number("MAX_TITLE_MARK_LEN"), crate::theme_text::MAX_TITLE_MARK_LEN as f64);
        assert_eq!(number("MIN_MARK_CONTRAST"), crate::theme_text::MIN_MARK_CONTRAST);
    }

    /// Every app theme shipped in the official packs passes.
    #[test]
    fn official_pack_app_themes_are_valid() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../plugins/themes");
        let mut seen = 0;
        for pack in std::fs::read_dir(&root).unwrap() {
            let dir = pack.unwrap().path().join("pkg/app-themes");
            let Ok(entries) = std::fs::read_dir(&dir) else { continue };
            for e in entries {
                let p = e.unwrap().path();
                let raw = std::fs::read(&p).unwrap();
                assert!(raw.len() <= MAX_APP_THEME_BYTES, "{}", p.display());
                let t: Value = serde_json::from_slice(&raw).unwrap();
                if let Err(e) = validate_app_theme(&t) {
                    panic!("{}: {e:?}", p.display());
                }
                seen += 1;
            }
        }
        let _ = seen;
    }
}
