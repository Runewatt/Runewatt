//! Dashboard themes: fine-grained, shareable, and *pure data*.
//!
//! A dashboard theme can restyle every card on a dashboard, so it is designed so that it
//! cannot be a vector for anything but looks. Every value is typed and range-checked here
//! (and again in the UI's compiler, `web/src/dashboards/theme.ts`, which shares this
//! module's JSON test vectors in `tests/fixtures/dashboard-themes/`):
//!
//! * no CSS text, selectors, `url()`, `@import` or remote resources: colors are hex only,
//!   lengths are bounded numbers, everything else is an enum;
//! * fonts from the built-in set, or (`type.faces`) families the theme's own pack declares,
//!   checked by [`crate::pack_fonts`] and served as bytes, never by URL;
//! * images only from the theme pack's own assets (re-encoded at install, see
//!   [`crate::theme_pack`]) or already-installed asset ids;
//! * contrast and minimum type-size floors, so a theme can't hide text or warnings;
//! * `text` is short plain text (a subtitle) and a palette token for a headline's marked span,
//!   checked by [`crate::theme_text`];
//! * bounded counts (shadows, gradient stops) so a theme can't be a rendering DoS.
//!
//! Unknown keys are errors (not warnings) so a theme never carries data we don't understand.

use serde_json::{Map, Value};

pub const THEME_FORMAT: u64 = 1;

/// The 13 required palette tokens (same names as the app theme).
pub const PALETTE_KEYS: &[&str] = &[
    "bg",
    "surface",
    "surface-2",
    "surface-3",
    "ink",
    "ink-muted",
    "line",
    "accent",
    "accent-ink",
    "on",
    "warn",
    "danger",
    "glow",
];
/// Optional palette tokens.
pub const PALETTE_EXTRA_KEYS: &[&str] = &[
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
/// Per-domain state colors (`states.<key>` overrides `palette.state-<key>`).
pub const STATE_KEYS: &[&str] = &["light", "heat", "cool", "open", "locked", "alarm", "motion"];
/// Built-in font choices (no font files from themes).
pub const FONT_CHOICES: &[&str] = &["bricolage", "hyperlegible", "system", "serif", "mono"];
/// Declarative card types (also the keys of `cards`, plus `default`).
pub const CARD_TYPES: &[&str] = &[
    "tile",
    "toggle",
    "slider",
    "gauge",
    "chart",
    "list",
    "button-row",
    "value-text",
    "image",
    "glance",
    "button",
    "area",
    "weather",
    "markdown",
    "logbook",
    "statistic",
    "alarm-panel",
    "clock",
    "map",
    "calendar",
    "coming-up",
    "code",
    "plugin",
    "climate",
    "mood",
    "slideshow",
    "todo",
    "people",
    "floorplan",
    "device",
    "power-flow",
];
/// The bar over a dashboard: its tabs, or a breadcrumb with the home's status (`bar`).
pub const BARS: &[&str] = &["tabs", "breadcrumb"];
pub const ICON_STYLES: &[&str] = &["outline", "filled", "duotone"];
pub const MOTION: &[&str] = &["none", "subtle", "lively"];
pub const DENSITY: &[&str] = &["compact", "comfortable", "spacious"];
pub const IMAGE_FITS: &[&str] = &["cover", "contain", "tile"];

pub const MAX_SHADOWS: usize = 3;
pub const MAX_STOPS: usize = 6;
pub const MIN_TYPE_SCALE: f64 = 0.875;
pub const MAX_TYPE_SCALE: f64 = 1.35;
/// Image backgrounds are always dimmed by at least this much of the bg color, so text over
/// them keeps a readable floor even though we can't measure an image's contrast.
pub const MIN_IMAGE_DIM: f64 = 0.35;
pub const MAX_THEME_BYTES: usize = 32 * 1024;

/// Validation outcome: the normalized theme (unknown/absent optional parts dropped) or errors.
pub type Checked = Result<Value, Vec<String>>;

/// Collects errors with a JSON-path prefix.
pub(crate) struct V {
    pub errors: Vec<String>,
}

impl V {
    pub fn new() -> Self {
        V { errors: Vec::new() }
    }
    pub fn err(&mut self, path: &str, msg: impl AsRef<str>) {
        if self.errors.len() < 64 {
            self.errors.push(format!("{path}: {}", msg.as_ref()));
        }
    }
    /// Reject keys outside `allowed`.
    pub fn only(&mut self, path: &str, obj: &Map<String, Value>, allowed: &[&str]) {
        for k in obj.keys() {
            if !allowed.contains(&k.as_str()) {
                self.err(path, format!("unknown key {:?}", truncate(k, 40)));
            }
        }
    }
    pub fn obj<'a>(&mut self, path: &str, v: &'a Value) -> Option<&'a Map<String, Value>> {
        match v {
            Value::Object(m) => Some(m),
            _ => {
                self.err(path, "must be an object");
                None
            }
        }
    }
    pub fn num(&mut self, path: &str, v: &Value, min: f64, max: f64) -> Option<f64> {
        match v.as_f64() {
            Some(n) if n.is_finite() && n >= min && n <= max => Some(n),
            _ => {
                self.err(path, format!("must be a number from {min} to {max}"));
                None
            }
        }
    }
    pub fn int(&mut self, path: &str, v: &Value, min: i64, max: i64) -> Option<i64> {
        match whole_number(v) {
            Some(n) if n >= min && n <= max => Some(n),
            _ => {
                self.err(path, format!("must be a whole number from {min} to {max}"));
                None
            }
        }
    }
    pub fn boolean(&mut self, path: &str, v: &Value) -> Option<bool> {
        match v {
            Value::Bool(b) => Some(*b),
            _ => {
                self.err(path, "must be true or false");
                None
            }
        }
    }
    pub fn choice(&mut self, path: &str, v: &Value, options: &[&str]) -> Option<String> {
        match v.as_str() {
            Some(s) if options.contains(&s) => Some(s.to_owned()),
            _ => {
                self.err(path, format!("must be one of {}", options.join(", ")));
                None
            }
        }
    }
    pub fn text(&mut self, path: &str, v: &Value, min: usize, max: usize) -> Option<String> {
        match v.as_str() {
            Some(s)
                if js_trim(s).chars().count() >= min
                    && s.chars().count() <= max
                    && !s.chars().any(char::is_control) =>
            {
                Some(js_trim(s).to_owned())
            }
            _ => {
                self.err(path, format!("must be text of {min} to {max} characters, without control characters"));
                None
            }
        }
    }
    pub fn color(&mut self, path: &str, v: &Value, alpha: bool) -> Option<String> {
        match v.as_str().and_then(|s| normalize_hex(s, alpha)) {
            Some(c) => Some(c),
            None => {
                self.err(
                    path,
                    if alpha {
                        "must be a hex color like #1a2b3c or #1a2b3c80"
                    } else {
                        "must be a hex color like #1a2b3c (no alpha)"
                    },
                );
                None
            }
        }
    }
}

/// Trim the way JavaScript's `String.prototype.trim` does, so the server and the UI agree on
/// what's blank: Rust's `trim` keeps U+FEFF, which JS strips (v0.3 review L5).
pub fn js_trim(s: &str) -> &str {
    s.trim_matches(|c: char| c.is_whitespace() || c == '\u{feff}')
}

/// A JSON whole number. `16.0` and `8e0` count, as they do in the UI, where JSON numbers are
/// all doubles (v0.3 review L5).
pub fn whole_number(v: &Value) -> Option<i64> {
    v.as_i64().or_else(|| {
        let f = v.as_f64()?;
        (f.fract() == 0.0 && f.abs() <= 9_007_199_254_740_991.0).then_some(f as i64)
    })
}

pub(crate) fn truncate(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

/// `#rgb` / `#rrggbb` (and `#rrggbbaa` when `alpha`) → lowercase `#rrggbb[aa]`.
pub fn normalize_hex(s: &str, alpha: bool) -> Option<String> {
    let h = js_trim(s).strip_prefix('#')?;
    if !h.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let h = h.to_ascii_lowercase();
    match h.len() {
        3 => Some(format!("#{}", h.chars().flat_map(|c| [c, c]).collect::<String>())),
        6 => Some(format!("#{h}")),
        8 if alpha => Some(format!("#{h}")),
        _ => None,
    }
}

/// Any color [`normalize_hex`] accepts; anything else counts as black. Never panics: `contrast`
/// is public, and the fuzzer found `&hex[1..7]` panicking on a two-character string.
fn rgb(hex: &str) -> [f64; 3] {
    let n = normalize_hex(hex, true).and_then(|h| u32::from_str_radix(&h[1..7], 16).ok()).unwrap_or(0);
    [((n >> 16) & 255) as f64, ((n >> 8) & 255) as f64, (n & 255) as f64]
}

pub(crate) fn luminance(c: [f64; 3]) -> f64 {
    let ch = |v: f64| {
        let s = v / 255.0;
        if s <= 0.03928 { s / 12.92 } else { ((s + 0.055) / 1.055).powf(2.4) }
    };
    0.2126 * ch(c[0]) + 0.7152 * ch(c[1]) + 0.0722 * ch(c[2])
}

/// WCAG contrast ratio of two normalized hex colors (alpha ignored).
pub fn contrast(a: &str, b: &str) -> f64 {
    let (la, lb) = (luminance(rgb(a)), luminance(rgb(b)));
    (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
}

fn slug_ok(s: &str, max: usize) -> bool {
    let b = s.as_bytes();
    (2..=max).contains(&b.len())
        && (b[0].is_ascii_lowercase() || b[0].is_ascii_digit())
        && b.iter().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'-')
}

/// Is `s` a theme id (`midnight-garden`)?
pub fn valid_theme_id(s: &str) -> bool {
    slug_ok(s, 41)
}

/// An image reference: a path inside the theme pack (`assets/x.png`) or an installed asset
/// id (`asset:<sha256 hex>`). Nothing else: no URLs of any kind.
pub fn valid_asset_ref(s: &str) -> bool {
    if let Some(h) = s.strip_prefix("asset:") {
        return h.len() == 64 && h.chars().all(|c| c.is_ascii_digit() || ('a'..='f').contains(&c));
    }
    let Some(rest) = s.strip_prefix("assets/") else { return false };
    let lower = rest.to_ascii_lowercase();
    rest.len() <= 120
        && !rest.contains("..")
        && rest.split('/').all(|seg| {
            !seg.is_empty() && seg.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
        })
        && [".png", ".webp", ".jpg", ".jpeg"].iter().any(|e| lower.ends_with(e))
}

pub(crate) fn shadows(v: &mut V, path: &str, val: &Value) -> Option<Value> {
    let Value::Array(items) = val else {
        v.err(path, "must be a list of shadows");
        return None;
    };
    if items.len() > MAX_SHADOWS {
        v.err(path, format!("at most {MAX_SHADOWS} shadows"));
        return None;
    }
    let mut out = Vec::new();
    for (i, s) in items.iter().enumerate() {
        let p = format!("{path}[{i}]");
        let Some(o) = v.obj(&p, s) else { continue };
        v.only(&p, o, &["x", "y", "blur", "spread", "color", "inset"]);
        let mut m = Map::new();
        for (k, lo, hi) in [("x", -32, 32), ("y", -32, 32), ("blur", 0, 64), ("spread", -16, 16)] {
            let n = match o.get(k) {
                Some(x) => v.int(&format!("{p}.{k}"), x, lo, hi),
                None => Some(0),
            };
            if let Some(n) = n {
                m.insert(k.into(), n.into());
            }
        }
        match o.get("color") {
            Some(c) => {
                if let Some(c) = v.color(&format!("{p}.color"), c, true) {
                    m.insert("color".into(), c.into());
                }
            }
            None => v.err(&p, "color is required"),
        }
        if let Some(b) = o.get("inset")
            && let Some(b) = v.boolean(&format!("{p}.inset"), b)
        {
            m.insert("inset".into(), b.into());
        }
        out.push(Value::Object(m));
    }
    Some(Value::Array(out))
}

/// A card style (`cards.<type>` in a theme, `card` in an override).
pub(crate) fn card_style(v: &mut V, path: &str, val: &Value) -> Option<Map<String, Value>> {
    let o = v.obj(path, val)?;
    v.only(path, o, &["surface", "ink", "ink_muted", "border", "border_width", "radius", "shadow", "blur"]);
    let mut m = Map::new();
    for k in ["surface", "ink", "ink_muted"] {
        if let Some(c) = o.get(k)
            && let Some(c) = v.color(&format!("{path}.{k}"), c, false)
        {
            m.insert(k.into(), c.into());
        }
    }
    if let Some(c) = o.get("border")
        && let Some(c) = v.color(&format!("{path}.border"), c, true)
    {
        m.insert("border".into(), c.into());
    }
    if let Some(n) = o.get("border_width")
        && let Some(n) = v.int(&format!("{path}.border_width"), n, 0, 4)
    {
        m.insert("border_width".into(), n.into());
    }
    if let Some(n) = o.get("radius")
        && let Some(n) = v.int(&format!("{path}.radius"), n, 0, 40)
    {
        m.insert("radius".into(), n.into());
    }
    if let Some(n) = o.get("blur")
        && let Some(n) = v.int(&format!("{path}.blur"), n, 0, 24)
    {
        m.insert("blur".into(), n.into());
    }
    if let Some(s) = o.get("shadow")
        && let Some(s) = shadows(v, &format!("{path}.shadow"), s)
    {
        m.insert("shadow".into(), s);
    }
    Some(m)
}

/// `background`: solid, a structured gradient, or (when `allow_image`) an image asset.
pub(crate) fn background(v: &mut V, path: &str, val: &Value, allow_image: bool) -> Option<Value> {
    let o = v.obj(path, val)?;
    let kind = o.get("kind").and_then(Value::as_str).unwrap_or("");
    let mut m = Map::new();
    match kind {
        "solid" => {
            v.only(path, o, &["kind", "color"]);
            let c = v.color(&format!("{path}.color"), o.get("color").unwrap_or(&Value::Null), false)?;
            m.insert("kind".into(), "solid".into());
            m.insert("color".into(), c.into());
        }
        "gradient" => {
            v.only(path, o, &["kind", "angle", "stops"]);
            let angle = match o.get("angle") {
                Some(a) => v.int(&format!("{path}.angle"), a, 0, 360)?,
                None => 180,
            };
            let Some(Value::Array(stops)) = o.get("stops") else {
                v.err(path, "stops must be a list");
                return None;
            };
            if stops.len() < 2 || stops.len() > MAX_STOPS {
                v.err(&format!("{path}.stops"), format!("needs 2 to {MAX_STOPS} stops"));
                return None;
            }
            let mut out = Vec::new();
            let mut last = -1i64;
            for (i, s) in stops.iter().enumerate() {
                let p = format!("{path}.stops[{i}]");
                let so = v.obj(&p, s)?;
                v.only(&p, so, &["color", "at"]);
                let c = v.color(&format!("{p}.color"), so.get("color").unwrap_or(&Value::Null), false);
                let at = v.int(&format!("{p}.at"), so.get("at").unwrap_or(&Value::Null), 0, 100);
                if let (Some(c), Some(at)) = (c, at) {
                    if at < last {
                        v.err(&p, "stops must be in ascending order of `at`");
                    }
                    last = at;
                    out.push(serde_json::json!({"color": c, "at": at}));
                }
            }
            m.insert("kind".into(), "gradient".into());
            m.insert("angle".into(), angle.into());
            m.insert("stops".into(), Value::Array(out));
        }
        "image" if allow_image => {
            v.only(path, o, &["kind", "asset", "fit", "dim"]);
            let asset = o.get("asset").and_then(Value::as_str).unwrap_or("");
            if !valid_asset_ref(asset) {
                v.err(
                    &format!("{path}.asset"),
                    "must be a PNG, WebP or JPEG inside the pack (assets/…) or an installed asset id; URLs are never allowed",
                );
                return None;
            }
            let fit = match o.get("fit") {
                Some(f) => v.choice(&format!("{path}.fit"), f, IMAGE_FITS)?,
                None => "cover".into(),
            };
            let dim = match o.get("dim") {
                Some(d) => v.num(&format!("{path}.dim"), d, MIN_IMAGE_DIM, 0.9)?,
                None => 0.5,
            };
            m.insert("kind".into(), "image".into());
            m.insert("asset".into(), asset.into());
            m.insert("fit".into(), fit.into());
            m.insert("dim".into(), dim.into());
        }
        "image" => {
            v.err(path, "image backgrounds are only allowed at the theme level");
            return None;
        }
        _ => {
            v.err(
                path,
                if allow_image { "kind must be solid, gradient or image" } else { "kind must be solid or gradient" },
            );
            return None;
        }
    }
    Some(Value::Object(m))
}

/// Check the readable-text floors for a fully resolved palette + card styles.
fn contrast_floors(
    v: &mut V,
    palette: &Map<String, Value>,
    cards: &Map<String, Value>,
    bg: Option<&Value>,
    mark: Option<&str>,
) {
    let get = |m: &Map<String, Value>, k: &str| m.get(k).and_then(Value::as_str).map(str::to_owned);
    let (Some(ink), Some(bgc), Some(surface)) = (get(palette, "ink"), get(palette, "bg"), get(palette, "surface"))
    else {
        return;
    };
    let muted = get(palette, "ink-muted").unwrap_or(ink.clone());
    let mut need = |label: &str, fg: &str, bgx: &str, min: f64| {
        let r = contrast(fg, bgx);
        if r + 1e-9 < min {
            v.err(label, format!("contrast {r:.2}:1 is below the {min}:1 floor"));
        }
    };
    need("palette.ink on palette.bg", &ink, &bgc, 4.5);
    need("palette.ink on palette.surface", &ink, &surface, 4.5);
    need("palette.ink-muted on palette.surface", &muted, &surface, 3.0);
    if let (Some(a), Some(ai)) = (get(palette, "accent"), get(palette, "accent-ink")) {
        need("palette.accent-ink on palette.accent", &ai, &a, 4.5);
    }
    for (ty, style) in cards {
        let Some(s) = style.as_object() else { continue };
        let surf = get(s, "surface").unwrap_or(surface.clone());
        let ci = get(s, "ink").unwrap_or(ink.clone());
        let cm = get(s, "ink_muted").unwrap_or(muted.clone());
        need(&format!("cards.{ty} ink on surface"), &ci, &surf, 4.5);
        need(&format!("cards.{ty} muted ink on surface"), &cm, &surf, 3.0);
    }
    // The headline's marked span is large text on the page.
    let mark = mark.and_then(|k| get(palette, k).map(|c| (k, c)));
    let min = crate::theme_text::MIN_MARK_CONTRAST;
    if let Some((k, c)) = &mark {
        need(&format!("text.mark (palette.{k}) on palette.bg"), c, &bgc, min);
    }
    // Section titles and the hero are drawn straight on the dashboard background.
    if let Some(b) = bg.and_then(Value::as_object) {
        match b.get("kind").and_then(Value::as_str) {
            Some("solid") => {
                if let Some(c) = get(b, "color") {
                    need("background.color behind palette.ink", &ink, &c, 4.5);
                    if let Some((k, m)) = &mark {
                        need(&format!("background.color behind text.mark (palette.{k})"), m, &c, min);
                    }
                }
            }
            Some("gradient") => {
                for (i, s) in b.get("stops").and_then(Value::as_array).into_iter().flatten().enumerate() {
                    if let Some(c) = s.get("color").and_then(Value::as_str) {
                        need(&format!("background.stops[{i}] behind palette.ink"), &ink, c, 4.5);
                        if let Some((k, m)) = &mark {
                            need(&format!("background.stops[{i}] behind text.mark (palette.{k})"), m, c, min);
                        }
                    }
                }
            }
            _ => {}
        }
    }
}

/// Validate and normalize a dashboard theme. `pack_files` lists the files of the theme pack
/// the theme came from (to check `assets/…` references exist); `None` for user themes, which
/// may only reference installed `asset:<id>`s.
pub fn validate_theme(input: &Value, pack_files: Option<&[String]>) -> Checked {
    let mut v = V::new();
    if serde_json::to_vec(input).map(|b| b.len()).unwrap_or(usize::MAX) > MAX_THEME_BYTES {
        return Err(vec![format!("theme: larger than {MAX_THEME_BYTES} bytes")]);
    }
    let Some(o) = v.obj("theme", input) else { return Err(v.errors) };
    v.only(
        "theme",
        o,
        &[
            "format",
            "id",
            "name",
            "description",
            "family",
            "variant",
            "scheme",
            "palette",
            "radius",
            "type",
            "spacing",
            "effects",
            "cards",
            "states",
            "background",
            "icons",
            "motion",
            "text",
            "bar",
            "dark",
        ],
    );
    let mut out = Map::new();
    match whole_number(o.get("format").unwrap_or(&Value::Null)).map(|n| n as u64) {
        Some(THEME_FORMAT) => {
            out.insert("format".into(), THEME_FORMAT.into());
        }
        _ => v.err("format", format!("must be {THEME_FORMAT}")),
    }
    match o.get("id").and_then(Value::as_str) {
        Some(id) if valid_theme_id(id) => {
            out.insert("id".into(), id.into());
        }
        _ => v.err("id", "must be 2–41 lowercase letters, numbers or dashes"),
    }
    if let Some(n) = v.text("name", o.get("name").unwrap_or(&Value::Null), 1, 48) {
        out.insert("name".into(), n.into());
    }
    for key in ["family", "variant"] {
        if let Some(value) = o.get(key)
            && let Some(text) = v.text(key, value, 1, 48)
        {
            out.insert(key.into(), text.into());
        }
    }
    if let Some(d) = o.get("description")
        && let Some(d) = v.text("description", d, 0, 120)
    {
        out.insert("description".into(), d.into());
    }
    let scheme = v.choice("scheme", o.get("scheme").unwrap_or(&Value::Null), &["light", "dark"]);
    if let Some(s) = &scheme {
        out.insert("scheme".into(), s.clone().into());
    }
    if let Some(b) = o.get("bar")
        && let Some(b) = v.choice("bar", b, BARS)
    {
        out.insert("bar".into(), b.into());
    }
    // A light theme's twin for dark mode: another theme of the same pack, by id.
    if let Some(d) = o.get("dark") {
        match d.as_str() {
            Some(id) if valid_theme_id(id) && Some(id) != o.get("id").and_then(Value::as_str) => {
                if scheme.as_deref() == Some("dark") {
                    v.err("dark", "only a light theme names a dark twin");
                } else {
                    out.insert("dark".into(), id.into());
                }
            }
            _ => v.err("dark", "must be the id of another theme in the same pack"),
        }
    }

    let mut palette = Map::new();
    match o.get("palette") {
        Some(p) => {
            if let Some(po) = v.obj("palette", p) {
                let mut allowed: Vec<&str> = PALETTE_KEYS.to_vec();
                allowed.extend_from_slice(PALETTE_EXTRA_KEYS);
                v.only("palette", po, &allowed);
                for k in PALETTE_KEYS {
                    match po.get(*k) {
                        Some(c) => {
                            if let Some(c) = v.color(&format!("palette.{k}"), c, false) {
                                palette.insert((*k).into(), c.into());
                            }
                        }
                        None => v.err(&format!("palette.{k}"), "is required"),
                    }
                }
                for k in PALETTE_EXTRA_KEYS {
                    if let Some(c) = po.get(*k)
                        && let Some(c) = v.color(&format!("palette.{k}"), c, false)
                    {
                        palette.insert((*k).into(), c.into());
                    }
                }
            }
        }
        None => v.err("palette", "is required"),
    }

    if let Some(r) = o.get("radius")
        && let Some(ro) = v.obj("radius", r)
    {
        v.only("radius", ro, &["s", "m", "l"]);
        let mut m = Map::new();
        for k in ["s", "m", "l"] {
            if let Some(n) = ro.get(k)
                && let Some(n) = v.int(&format!("radius.{k}"), n, 0, 48)
            {
                m.insert(k.into(), n.into());
            }
        }
        out.insert("radius".into(), Value::Object(m));
    }

    if let Some(t) = o.get("type")
        && let Some(to) = v.obj("type", t)
    {
        v.only(
            "type",
            to,
            &["display", "body", "mono", "faces", "scale", "display_weight", "body_weight", "tracking", "title_case"],
        );
        let mut m = Map::new();
        // `mono` is optional: captions and eyebrows keep the body face without it.
        for k in ["display", "body", "mono"] {
            if let Some(f) = to.get(k)
                && let Some(f) = v.choice(&format!("type.{k}"), f, FONT_CHOICES)
            {
                m.insert(k.into(), f.into());
            }
        }
        // A pack's own fonts, before the built-in face they fall back to. Which families the pack
        // declares is checked with the pack (`crate::pack_fonts::check_theme_faces`).
        if let Some(faces) = to.get("faces")
            && let Some(faces) = v.obj("type.faces", faces)
        {
            v.only("type.faces", faces, crate::pack_fonts::FACE_SLOTS);
            let mut out = Map::new();
            for k in crate::pack_fonts::FACE_SLOTS {
                match faces.get(*k) {
                    None => {}
                    Some(Value::String(name)) if crate::pack_fonts::valid_family(name) => {
                        out.insert((*k).into(), name.clone().into());
                    }
                    Some(_) => v.err(
                        &format!("type.faces.{k}"),
                        "must be a font family the pack declares: letters, numbers, single spaces and dashes, up to 40 characters",
                    ),
                }
            }
            m.insert("faces".into(), Value::Object(out));
        }
        if let Some(s) = to.get("scale")
            && let Some(s) = v.num("type.scale", s, MIN_TYPE_SCALE, MAX_TYPE_SCALE)
        {
            m.insert("scale".into(), s.into());
        }
        if let Some(w) = to.get("display_weight")
            && let Some(w) = v.int("type.display_weight", w, 300, 900)
        {
            m.insert("display_weight".into(), w.into());
        }
        if let Some(w) = to.get("body_weight")
            && let Some(w) = v.int("type.body_weight", w, 300, 700)
        {
            m.insert("body_weight".into(), w.into());
        }
        if let Some(t) = to.get("tracking")
            && let Some(t) = v.num("type.tracking", t, -0.05, 0.1)
        {
            m.insert("tracking".into(), t.into());
        }
        if let Some(c) = to.get("title_case")
            && let Some(c) = v.choice("type.title_case", c, &["none", "upper"])
        {
            m.insert("title_case".into(), c.into());
        }
        out.insert("type".into(), Value::Object(m));
    }

    if let Some(s) = o.get("spacing")
        && let Some(so) = v.obj("spacing", s)
    {
        v.only("spacing", so, &["density", "gap", "padding"]);
        let mut m = Map::new();
        if let Some(d) = so.get("density")
            && let Some(d) = v.choice("spacing.density", d, DENSITY)
        {
            m.insert("density".into(), d.into());
        }
        if let Some(g) = so.get("gap")
            && let Some(g) = v.int("spacing.gap", g, 4, 32)
        {
            m.insert("gap".into(), g.into());
        }
        if let Some(p) = so.get("padding")
            && let Some(p) = v.int("spacing.padding", p, 8, 32)
        {
            m.insert("padding".into(), p.into());
        }
        out.insert("spacing".into(), Value::Object(m));
    }

    if let Some(e) = o.get("effects")
        && let Some(eo) = v.obj("effects", e)
    {
        v.only("effects", eo, &["glow", "outline", "elevation", "corners", "pills", "dots", "meter"]);
        let mut m = Map::new();
        // The app themes' corner shapes (`crate::app_theme`), sized by `radius`.
        for (k, list) in [
            ("corners", crate::app_theme::CORNER_SHAPES),
            ("pills", crate::app_theme::PILL_SHAPES),
            ("dots", crate::app_theme::DOT_SHAPES),
            // How gauge cards draw their value, as the app themes' `widgets.meter`.
            ("meter", crate::app_theme::METER_STYLES),
        ] {
            if let Some(c) = eo.get(k)
                && let Some(c) = v.choice(&format!("effects.{k}"), c, list)
            {
                m.insert(k.into(), c.into());
            }
        }
        if let Some(g) = eo.get("glow")
            && let Some(g) = v.num("effects.glow", g, 0.0, 2.0)
        {
            m.insert("glow".into(), g.into());
        }
        if let Some(b) = eo.get("outline")
            && let Some(b) = v.boolean("effects.outline", b)
        {
            m.insert("outline".into(), b.into());
        }
        if let Some(l) = eo.get("elevation")
            && let Some(l) = v.int("effects.elevation", l, 0, 2)
        {
            m.insert("elevation".into(), l.into());
        }
        out.insert("effects".into(), Value::Object(m));
    }

    let mut cards = Map::new();
    if let Some(c) = o.get("cards")
        && let Some(co) = v.obj("cards", c)
    {
        let mut allowed = vec!["default"];
        allowed.extend_from_slice(CARD_TYPES);
        v.only("cards", co, &allowed);
        for (k, style) in co {
            if !allowed.contains(&k.as_str()) {
                continue;
            }
            if let Some(m) = card_style(&mut v, &format!("cards.{k}"), style) {
                cards.insert(k.clone(), Value::Object(m));
            }
        }
    }

    if let Some(s) = o.get("states")
        && let Some(so) = v.obj("states", s)
    {
        v.only("states", so, STATE_KEYS);
        let mut m = Map::new();
        for k in STATE_KEYS {
            if let Some(c) = so.get(*k)
                && let Some(c) = v.color(&format!("states.{k}"), c, false)
            {
                m.insert((*k).into(), c.into());
            }
        }
        out.insert("states".into(), Value::Object(m));
    }

    let mut bg_out = None;
    if let Some(b) = o.get("background")
        && let Some(b) = background(&mut v, "background", b, true)
    {
        if let (Some(files), Some(asset)) = (pack_files, b.get("asset").and_then(Value::as_str))
            && asset.starts_with("assets/")
            && !files.iter().any(|f| f == asset)
        {
            v.err("background.asset", format!("{asset} is not in the theme pack"));
        }
        if pack_files.is_none() && b.get("asset").and_then(Value::as_str).is_some_and(|a| a.starts_with("assets/")) {
            v.err("background.asset", "user themes may only use images from installed theme packs (asset:<id>)");
        }
        bg_out = Some(b);
    }
    if let Some(i) = o.get("icons")
        && let Some(i) = v.choice("icons", i, ICON_STYLES)
    {
        out.insert("icons".into(), i.into());
    }
    if let Some(m) = o.get("motion")
        && let Some(m) = v.choice("motion", m, MOTION)
    {
        out.insert("motion".into(), m.into());
    }

    let mut mark = None;
    if let Some(x) = o.get("text")
        && let Some((t, m)) = crate::theme_text::theme_text(&mut v, x, false)
    {
        out.insert("text".into(), t);
        mark = m;
    }

    if v.errors.is_empty() {
        contrast_floors(&mut v, &palette, &cards, bg_out.as_ref(), mark.as_deref());
    }
    if !v.errors.is_empty() {
        return Err(v.errors);
    }
    out.insert("palette".into(), Value::Object(palette));
    if !cards.is_empty() {
        out.insert("cards".into(), Value::Object(cards));
    }
    if let Some(b) = bg_out {
        out.insert("background".into(), b);
    }
    Ok(Value::Object(out))
}

/// Validate a section/card-level override (a subset of a theme). Contrast for overrides is
/// re-checked by the UI compiler against the effective theme (it drops an override that
/// would break a floor); here we check structure and any self-contained pair.
pub fn validate_override(input: &Value, path: &str) -> Checked {
    let mut v = V::new();
    let Some(o) = v.obj(path, input) else { return Err(v.errors) };
    v.only(path, o, &["palette", "card", "background", "scale"]);
    let mut out = Map::new();
    if let Some(p) = o.get("palette")
        && let Some(po) = v.obj(&format!("{path}.palette"), p)
    {
        let mut allowed: Vec<&str> = PALETTE_KEYS.to_vec();
        allowed.extend_from_slice(PALETTE_EXTRA_KEYS);
        v.only(&format!("{path}.palette"), po, &allowed);
        let mut m = Map::new();
        for (k, c) in po {
            if allowed.contains(&k.as_str())
                && let Some(c) = v.color(&format!("{path}.palette.{k}"), c, false)
            {
                m.insert(k.clone(), c.into());
            }
        }
        if let (Some(i), Some(s)) = (m.get("ink").and_then(Value::as_str), m.get("surface").and_then(Value::as_str))
            && contrast(i, s) < 4.5
        {
            v.err(&format!("{path}.palette"), "ink on surface is below the 4.5:1 floor");
        }
        out.insert("palette".into(), Value::Object(m));
    }
    if let Some(c) = o.get("card")
        && let Some(m) = card_style(&mut v, &format!("{path}.card"), c)
    {
        if let (Some(i), Some(s)) = (m.get("ink").and_then(Value::as_str), m.get("surface").and_then(Value::as_str))
            && contrast(i, s) < 4.5
        {
            v.err(&format!("{path}.card"), "ink on surface is below the 4.5:1 floor");
        }
        out.insert("card".into(), Value::Object(m));
    }
    if let Some(b) = o.get("background")
        && let Some(b) = background(&mut v, &format!("{path}.background"), b, false)
    {
        out.insert("background".into(), b);
    }
    if let Some(s) = o.get("scale")
        && let Some(s) = v.num(&format!("{path}.scale"), s, MIN_TYPE_SCALE, MAX_TYPE_SCALE)
    {
        out.insert("scale".into(), s.into());
    }
    if v.errors.is_empty() { Ok(Value::Object(out)) } else { Err(v.errors) }
}

/// Rewrite `assets/…` image references to installed asset ids (`asset:<sha256>`), using the
/// mapping produced when the pack's images were re-encoded.
pub fn rewrite_assets(theme: &mut Value, map: &std::collections::BTreeMap<String, String>) {
    if let Some(a) = theme.pointer_mut("/background/asset")
        && let Some(s) = a.as_str()
        && let Some(id) = map.get(s)
    {
        *a = Value::String(format!("asset:{id}"));
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn contrast_never_panics_on_malformed_colors() {
        use super::contrast;
        // Found by the dashboard_theme fuzzer (fuzz/regressions/dashboard_theme/).
        for bad in ["at", "", "#", "#ab", "#ééé", "#12345", "not a color at all"] {
            assert_eq!(contrast(bad, "#000000"), 1.0, "{bad:?} counts as black");
        }
        assert_eq!(contrast("#fff", "#ffffff"), 1.0, "short form is understood");
        assert!((contrast("#ffffff", "#000000") - 21.0).abs() < 1e-9);
    }

    use super::*;
    use std::path::PathBuf;

    fn fixtures(kind: &str) -> Vec<(String, Value)> {
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/dashboard-themes").join(kind);
        let mut out: Vec<(String, Value)> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| {
                let p = e.unwrap().path();
                let v: Value = serde_json::from_slice(&std::fs::read(&p).unwrap()).unwrap();
                (p.file_name().unwrap().to_string_lossy().to_string(), v)
            })
            .collect();
        out.sort_by(|a, b| a.0.cmp(&b.0));
        assert!(!out.is_empty(), "no fixtures in {}", dir.display());
        out
    }

    /// Shared with the UI validator (`web/src/dashboards/theme.test.ts`): both must agree.
    #[test]
    fn shared_vectors_valid() {
        for (name, v) in fixtures("valid") {
            let files: Vec<String> = vec!["assets/bg.png".into()];
            if let Err(e) = validate_theme(&v, Some(&files)) {
                panic!("{name} should be valid: {e:?}");
            }
        }
    }

    #[test]
    fn shared_vectors_invalid() {
        for (name, v) in fixtures("invalid") {
            let files: Vec<String> = vec!["assets/bg.png".into()];
            assert!(validate_theme(&v, Some(&files)).is_err(), "{name} should be rejected");
        }
    }

    #[test]
    fn asset_refs() {
        assert!(valid_asset_ref("assets/bg.png"));
        assert!(valid_asset_ref(&format!("asset:{}", "a".repeat(64))));
        for bad in [
            "https://evil.example/x.png",
            "assets/../x.png",
            "assets/x.svg",
            "data:image/png;base64,AAAA",
            "assets/x.png?y",
            "/assets/x.png",
            "javascript:alert(1)",
            "assets/x.png) ; background:url(//evil",
        ] {
            assert!(!valid_asset_ref(bad), "{bad}");
        }
    }

    #[test]
    fn hex_only() {
        assert_eq!(normalize_hex("#ABC", false).as_deref(), Some("#aabbcc"));
        assert!(normalize_hex("#aabbcc80", false).is_none());
        assert!(normalize_hex("#aabbcc80", true).is_some());
        for bad in ["red", "rgb(1,2,3)", "#12", "#1234567", "#ggg", "#fff;}", "var(--x)", "expression(alert(1))"] {
            assert!(normalize_hex(bad, true).is_none(), "{bad}");
        }
    }
}
