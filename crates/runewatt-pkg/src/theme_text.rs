//! Theme text: a few short lines a theme may set as pure data, and the colored span of a
//! dashboard's headline.
//!
//! An app theme's `text` may carry a `brand` (shown at the top of the navigation rail, in the
//! nav ink), a `subtitle` (shown under the page headline, in ink) and a `mark` (the palette
//! token that colors the marked span of a dashboard's title). A dashboard theme's `text` takes
//! `subtitle` and `mark` (it has no rail). Which span is marked is the dashboard's own data
//! (`title_mark`, crate::dashboard), so a person's words and a theme's colors never mix: the
//! theme only says what color a marked span is.
//!
//! All of it is plain text on one line with a bounded length; the UI writes it as text nodes,
//! never markup. The brand and subtitle are drawn in inks whose floors the themes already meet
//! (nav ink on the rail, ink on the page); the mark is a palette token from a fixed list and must
//! reach [`MIN_MARK_CONTRAST`] on the page, as large text.

use crate::dashboard_theme::{V, js_trim};
use serde_json::{Map, Value};

/// Palette tokens a theme may color a headline's marked span with (`MARK_TOKENS` in the UI).
pub const MARK_TOKENS: &[&str] = &["accent", "on", "warn", "danger", "glow"];
pub const MAX_BRAND_LEN: usize = 24;
pub const MAX_SUBTITLE_LEN: usize = 80;
/// A dashboard title is at most 60 characters, and so is the span of it that is marked.
pub const MAX_TITLE_MARK_LEN: usize = 60;
/// The marked span is headline-sized: the large-text floor applies.
pub const MIN_MARK_CONTRAST: f64 = 3.0;

/// Characters that are invisible or reorder the text around them: controls, bidirectional
/// marks, embeddings and isolates, line and paragraph separators, and the byte-order mark.
fn hidden(c: char) -> bool {
    c.is_control()
        || matches!(c, '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' | '\u{2028}' | '\u{2029}' | '\u{FEFF}')
}

/// Plain text on one line: 1 to `max` characters, no spaces at either end, and nothing hidden.
pub fn plain_text(s: &str, max: usize) -> bool {
    let n = s.chars().count();
    (1..=max).contains(&n) && js_trim(s) == s && !s.chars().any(hidden)
}

/// Check one plain-text field, reporting it under `path`.
pub(crate) fn text_field(v: &mut V, path: &str, x: &Value, max: usize) -> Option<String> {
    match x.as_str() {
        Some(s) if plain_text(s, max) => Some(s.to_owned()),
        _ => {
            v.err(
                path,
                format!("must be plain text of 1 to {max} characters on one line, without spaces at either end or hidden characters"),
            );
            None
        }
    }
}

/// Validate a theme's `text` object. `brand` says whether the theme may carry a brand (app
/// themes) or not (dashboard themes). Returns the normalized object and its mark token.
pub(crate) fn theme_text(v: &mut V, x: &Value, brand: bool) -> Option<(Value, Option<String>)> {
    let o = v.obj("text", x)?;
    v.only("text", o, if brand { &["brand", "subtitle", "mark"] } else { &["subtitle", "mark"] });
    let mut m = Map::new();
    if brand
        && let Some(b) = o.get("brand")
        && let Some(b) = text_field(v, "text.brand", b, MAX_BRAND_LEN)
    {
        m.insert("brand".into(), b.into());
    }
    if let Some(s) = o.get("subtitle")
        && let Some(s) = text_field(v, "text.subtitle", s, MAX_SUBTITLE_LEN)
    {
        m.insert("subtitle".into(), s.into());
    }
    let mut mark = None;
    if let Some(k) = o.get("mark")
        && let Some(k) = v.choice("text.mark", k, MARK_TOKENS)
    {
        m.insert("mark".into(), k.clone().into());
        mark = Some(k);
    }
    Some((Value::Object(m), mark))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_text_is_one_bounded_line() {
        assert!(plain_text("hana home", MAX_BRAND_LEN));
        assert!(plain_text("おかえりなさい", MAX_BRAND_LEN));
        assert!(plain_text(&"あ".repeat(24), MAX_BRAND_LEN), "length counts characters, not bytes");
        for bad in [
            "",
            " padded",
            "padded ",
            "two\nlines",
            "tab\there",
            "\u{202E}reversed",
            "isolate\u{2066}x",
            "mark\u{200F}",
            "line\u{2028}sep",
            "\u{FEFF}bom",
            "nul\u{0}",
        ] {
            assert!(!plain_text(bad, MAX_BRAND_LEN), "{bad:?}");
        }
        assert!(!plain_text(&"a".repeat(25), MAX_BRAND_LEN));
    }

    #[test]
    fn theme_text_takes_brand_only_where_allowed() {
        let mut v = V::new();
        let x = serde_json::json!({"brand": "hana home", "subtitle": "おかえりなさい", "mark": "on"});
        let (out, mark) = theme_text(&mut v, &x, true).unwrap();
        assert!(v.errors.is_empty());
        assert_eq!(out, x);
        assert_eq!(mark.as_deref(), Some("on"));
        let mut v = V::new();
        theme_text(&mut v, &x, false);
        assert_eq!(v.errors.len(), 1, "{:?}", v.errors);
        let mut v = V::new();
        theme_text(&mut v, &serde_json::json!({"mark": "ink", "subtitle": "<b>x</b>\n"}), true);
        assert_eq!(v.errors.len(), 2, "{:?}", v.errors);
    }
}
