//! Where the home is, from whatever people paste: `52.37313, 4.89031` (what Google Maps copies
//! when you right-click a spot), a Google Maps, Apple Maps or OpenStreetMap link, degrees, minutes
//! and seconds (`52°22'23.3"N 4°53'25.1"E`) or a `geo:` URI.
//!
//! `web/src/settings/coordinates.ts` reads the same things, for the demo house and to answer
//! while typing. Their tests share the examples (`web/src/settings/coordinates-examples.json`).

use regex::Regex;
use std::sync::LazyLock;

const NUM: &str = r"[-+]?\d+(?:\.\d+)?";

/// Latitude and longitude, in degrees, rounded to 7 decimals (about a centimeter).
pub fn parse(input: &str) -> Option<(f64, f64)> {
    if input.len() > 4096 {
        return None;
    }
    let s = input
        .trim()
        .replace(['−', '–'], "-")
        .replace("%2C", ",")
        .replace("%2c", ",")
        .replace("%20", " ")
        .replace("%C2%B0", "°")
        .replace("%c2%b0", "°");
    if s.is_empty() {
        return None;
    }
    let (lat, lon) = from_link(&s).or_else(|| from_comma_decimals(&s)).or_else(|| from_text(&s))?;
    let round = |x: f64| (x * 1e7).round() / 1e7 + 0.0;
    ((-90.0..=90.0).contains(&lat) && (-180.0..=180.0).contains(&lon)).then(|| (round(lat), round(lon)))
}

/// As the setting shows it: `52.3731339, 4.8903147`.
pub fn format(lat: f64, lon: f64) -> String {
    format!("{lat}, {lon}")
}

/// A map link: a place's own pin first, then the point a link asks for, then the map's center.
fn from_link(s: &str) -> Option<(f64, f64)> {
    static LINKS: LazyLock<Vec<Regex>> = LazyLock::new(|| {
        [
            // Google Maps place: …/data=…!3d52.37!4d4.89
            format!(r"!3d({NUM})!4d({NUM})"),
            // ?q=52.37,4.89 (Google, Apple), ?ll= / ?sll= (Apple), ?query= / ?destination= (Google's
            // API links), geo:52.37,4.89
            format!(r"(?i)(?:[?&](?:q|query|ll|sll|center|daddr|destination)=|\bgeo:)\s*({NUM})\s*,\s*({NUM})"),
            // OpenStreetMap: ?mlat=52.37&mlon=4.89, then #map=15/52.37/4.89
            format!(r"[?&]mlat=({NUM})&mlon=({NUM})"),
            format!(r"#map=\d+(?:\.\d+)?/({NUM})/({NUM})"),
            // Google Maps view: …/@52.37,4.89,15z
            format!(r"@({NUM}),({NUM})"),
        ]
        .iter()
        .map(|r| Regex::new(r).expect("link pattern"))
        .collect()
    });
    LINKS.iter().find_map(|re| {
        let c = re.captures(s)?;
        Some((c[1].parse().ok()?, c[2].parse().ok()?))
    })
}

/// `52,3731 4,8903`: decimal commas, as typed where that's the custom.
fn from_comma_decimals(s: &str) -> Option<(f64, f64)> {
    static RE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^([-+]?\d+),(\d+)\s*[;\s]\s*([-+]?\d+),(\d+)$").expect("pattern"));
    let c = RE.captures(s)?;
    Some((format!("{}.{}", &c[1], &c[2]).parse().ok()?, format!("{}.{}", &c[3], &c[4]).parse().ok()?))
}

/// Two numbers, each maybe in degrees, minutes and seconds, each maybe with N, S, E or W.
fn from_text(s: &str) -> Option<(f64, f64)> {
    // The letter goes before each number ("N 52.37 E 4.89") or after it ("52.37 N 4.89 E"); which,
    // the start tells.
    const DMS: &str =
        r#"([-+]?\d+(?:\.\d+)?)\s*(?:[°º˚]\s*)?(?:(\d+(?:\.\d+)?)\s*['′’]\s*)?(?:(\d+(?:\.\d+)?)\s*(?:"|″|”|'')\s*)?"#;
    static BEFORE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(&format!(r"(?i)([NSEW])\s*{DMS}()")).expect("pattern"));
    static AFTER: LazyLock<Regex> = LazyLock::new(|| Regex::new(&format!(r"(?i)(){DMS}([NSEW])?")).expect("pattern"));
    static STARTS_WITH_LETTER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^[NSEW]\s*\d").expect("pattern"));
    static BETWEEN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[\s,;/()\[\]]*$").expect("pattern"));
    let part = if STARTS_WITH_LETTER.is_match(s) { &*BEFORE } else { &*AFTER };
    let mut parts = Vec::new();
    let mut last = 0;
    for c in part.captures_iter(s) {
        let m = c.get(0)?;
        // Only separators between the numbers: "Amsterdam 52.37 4.89" isn't a place.
        if !BETWEEN.is_match(&s[last..m.start()]) {
            return None;
        }
        last = m.end();
        let deg: f64 = c[2].parse().ok()?;
        let min: f64 = c.get(3).map_or(Some(0.0), |m| m.as_str().parse().ok())?;
        let sec: f64 = c.get(4).map_or(Some(0.0), |m| m.as_str().parse().ok())?;
        if min >= 60.0 || sec >= 60.0 || ((c.get(3).is_some() || c.get(4).is_some()) && deg.fract() != 0.0) {
            return None;
        }
        let hemi =
            [c.get(1), c.get(5)].into_iter().flatten().find(|m| !m.is_empty()).map(|m| m.as_str().to_ascii_uppercase());
        let size = deg.abs() + min / 60.0 + sec / 3600.0;
        let negative = c[2].starts_with('-') || matches!(hemi.as_deref(), Some("S" | "W"));
        if hemi.is_some() && c[2].starts_with('-') {
            return None;
        }
        parts.push((if negative { -size } else { size }, hemi));
    }
    if !BETWEEN.is_match(&s[last..]) {
        return None;
    }
    let [(a, ha), (b, hb)] = <[_; 2]>::try_from(parts).ok()?;
    let lat_hemi = |h: &Option<String>| h.as_deref().map(|h| h == "N" || h == "S");
    match (lat_hemi(&ha), lat_hemi(&hb)) {
        (Some(true), Some(true)) | (Some(false), Some(false)) => None,
        // E/W first: longitude first.
        (Some(false), _) | (_, Some(true)) => Some((b, a)),
        // Longitude first, as GeoJSON has it, shows when the first can't be a latitude.
        (None, None) if a.abs() > 90.0 && b.abs() <= 90.0 => Some((b, a)),
        _ => Some((a, b)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Shared with `web/src/settings/coordinates.test.ts`.
    fn examples() -> Vec<serde_json::Value> {
        let path =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../web/src/settings/coordinates-examples.json");
        serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
    }

    #[test]
    fn reads_what_people_paste() {
        let examples = examples();
        assert!(examples.len() > 30);
        for e in examples {
            let input = e["paste"].as_str().unwrap();
            let want = e["reads"].as_array().map(|p| (p[0].as_f64().unwrap(), p[1].as_f64().unwrap()));
            assert_eq!(parse(input), want, "{input}");
        }
    }

    #[test]
    fn the_shown_form_reads_back() {
        for (lat, lon) in [(52.3731339, 4.8903147), (-33.8688, 151.2093), (0.0, -0.5), (90.0, -180.0)] {
            assert_eq!(parse(&format(lat, lon)), Some((lat, lon)));
        }
    }
}
