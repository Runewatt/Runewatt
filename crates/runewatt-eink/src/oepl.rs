//! OpenEPaperLink: open firmware for electronic shelf labels, whose access point (an ESP32 on
//! the home network) keeps the tags supplied with pictures over its radio. Runewatt talks to the
//! access point's HTTP API, the way its own web page and other home servers do:
//!
//! - `GET /get_db` lists the tags (`{"tags": [...], "continu": n}`, paged with `?pos=n`).
//! - `GET /tagtypes/<hwType as two hex digits>.json` gives a tag type's size and colors.
//! - `POST /imgupload` (multipart: `mac`, `dither`, `file`) takes a baseline JPEG of exactly the
//!   tag's size. The access point reduces it to the tag's inks, dithering when asked, and hands
//!   it over at the tag's next check-in (about a minute).
//!
//! This module only builds and reads those messages; the server sends them.

use image::RgbImage;
use serde_json::Value;

/// Pages of `get_db` read at most (each holds about 5 KB of tags).
pub const MAX_PAGES: usize = 20;

/// A tag the access point knows.
#[derive(Debug, Clone, PartialEq)]
pub struct Tag {
    /// As the access point writes it: 16 hex digits.
    pub mac: String,
    pub alias: String,
    pub hw_type: u16,
    /// Unix time of its last check-in.
    pub last_seen: Option<i64>,
    pub battery_mv: Option<u32>,
    pub rssi: Option<i32>,
    /// Pictures waiting for its next check-in.
    pub pending: u32,
}

/// One page of `get_db`, and the `pos` of the next page if there is one.
pub fn parse_tags(v: &Value) -> (Vec<Tag>, Option<u64>) {
    let tags = v
        .get("tags")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|t| {
            let mac = normalize_mac(t.get("mac")?.as_str()?)?;
            let num = |k: &str| t.get(k).and_then(Value::as_i64);
            Some(Tag {
                mac,
                alias: t.get("alias").and_then(Value::as_str).unwrap_or("").trim().chars().take(80).collect(),
                hw_type: u16::try_from(num("hwType")?).ok()?,
                last_seen: num("lastseen").filter(|s| *s > 0),
                battery_mv: num("batteryMv").and_then(|v| u32::try_from(v).ok()).filter(|v| *v > 0),
                rssi: num("RSSI").and_then(|v| i32::try_from(v).ok()).filter(|v| *v != 0),
                pending: num("pending").and_then(|v| u32::try_from(v).ok()).unwrap_or(0),
            })
        })
        .collect();
    (tags, v.get("continu").and_then(Value::as_u64))
}

/// Where the access point keeps a tag type's description.
pub fn tag_type_path(hw_type: u16) -> String {
    if hw_type > 0xff { format!("/tagtypes/{hw_type:04X}.json") } else { format!("/tagtypes/{hw_type:02X}.json") }
}

/// What a tag type is: its name, panel size and inks.
#[derive(Debug, Clone, PartialEq)]
pub struct TagType {
    pub name: String,
    pub width: u32,
    pub height: u32,
    /// Ink names (`white`, `black`, `red`, `yellow`, ...).
    pub colors: Vec<String>,
}

pub fn parse_tag_type(v: &Value) -> Option<TagType> {
    let dim = |k: &str| v.get(k).and_then(Value::as_u64).and_then(|n| u32::try_from(n).ok()).filter(|n| *n > 0);
    Some(TagType {
        name: v.get("name").and_then(Value::as_str).unwrap_or("").chars().take(80).collect(),
        width: dim("width")?,
        height: dim("height")?,
        colors: v
            .get("colortable")
            .and_then(Value::as_object)
            .map(|m| m.keys().take(16).cloned().collect())
            .unwrap_or_default(),
    })
}

/// A tag's MAC address as the access point writes it (16 upper-case hex digits), from that or
/// the 6-byte form, with or without separators.
pub fn normalize_mac(s: &str) -> Option<String> {
    let hex: String = s.chars().filter(|c| !matches!(c, ':' | '-' | ' ')).collect();
    if !hex.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    match hex.len() {
        16 => Some(hex.to_ascii_uppercase()),
        12 => Some(format!("0000{}", hex.to_ascii_uppercase())),
        _ => None,
    }
}

/// `http://host[:port]` for an access point address an admin typed (`192.168.1.40`,
/// `oepl.lan:8080`, `http://192.168.1.40/`); `None` for anything else.
pub fn base_url(addr: &str) -> Option<String> {
    let a = addr.trim();
    let a = a.strip_prefix("http://").unwrap_or(a).trim_end_matches('/');
    let (host, port) = match a.rsplit_once(':') {
        Some((h, p)) => (h, Some(p.parse::<u16>().ok().filter(|p| *p > 0)?)),
        None => (a, None),
    };
    let ok = !host.is_empty()
        && host.len() <= 253
        && host.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-')
        && !host.starts_with(['.', '-']);
    ok.then(|| match port {
        Some(p) => format!("http://{host}:{p}"),
        None => format!("http://{host}"),
    })
}

/// The picture for a tag: baseline JPEG at high quality, so text and dither patterns come
/// through for the access point to reduce to the tag's inks.
pub fn jpeg(img: &RgbImage) -> Vec<u8> {
    crate::render::encode_jpeg(img, 95)
}

/// The `multipart/form-data` body of an `/imgupload`, and its content type.
pub fn upload_body(mac: &str, dither: bool, jpeg: &[u8], boundary: &str) -> (String, Vec<u8>) {
    let mut b = Vec::with_capacity(jpeg.len() + 512);
    for (name, value) in [("mac", mac), ("dither", if dither { "1" } else { "0" })] {
        b.extend_from_slice(
            format!("--{boundary}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n").as_bytes(),
        );
    }
    b.extend_from_slice(
        format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"runewatt.jpg\"\r\nContent-Type: image/jpeg\r\n\r\n"
        )
        .as_bytes(),
    );
    b.extend_from_slice(jpeg);
    b.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    (format!("multipart/form-data; boundary={boundary}"), b)
}

/// A tag's charge from its cell voltage: tags run on coin cells or two AAs, 3 V fresh and done
/// by about 2.4 V.
pub fn battery_percent(mv: u32) -> u8 {
    let pct = (f64::from(mv.clamp(2400, 3000)) - 2400.0) / 6.0;
    pct.round() as u8
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn tags_are_read_from_a_get_db_page() {
        let page = json!({"tags": [
            {"mac": "00000197E5CB3B38", "alias": "Kitchen", "hwType": 1, "lastseen": 1765400000, "batteryMv": 2950, "RSSI": -61, "pending": 0},
            {"mac": "0000021A2B3C4D5E", "alias": "", "hwType": 51, "lastseen": 0, "batteryMv": 0, "RSSI": 0, "pending": 1},
            {"mac": "not a mac", "hwType": 1},
            {"mac": "0000021A2B3C4D5F"}
        ], "continu": 4});
        let (tags, next) = parse_tags(&page);
        assert_eq!(next, Some(4));
        assert_eq!(tags.len(), 2);
        assert_eq!(
            tags[0],
            Tag {
                mac: "00000197E5CB3B38".into(),
                alias: "Kitchen".into(),
                hw_type: 1,
                last_seen: Some(1_765_400_000),
                battery_mv: Some(2950),
                rssi: Some(-61),
                pending: 0,
            }
        );
        assert_eq!((tags[1].hw_type, tags[1].last_seen, tags[1].battery_mv, tags[1].rssi), (51, None, None, None));
        assert_eq!(parse_tags(&json!({"tags": []})).1, None);
    }

    #[test]
    fn tag_types_give_size_and_inks() {
        assert_eq!(tag_type_path(1), "/tagtypes/01.json");
        assert_eq!(tag_type_path(0x33), "/tagtypes/33.json");
        assert_eq!(tag_type_path(0xb0), "/tagtypes/B0.json");
        assert_eq!(tag_type_path(0x1234), "/tagtypes/1234.json");
        let t = parse_tag_type(&json!({"version": 6, "name": "M2 2.9\"", "width": 296, "height": 128,
            "rotatebuffer": 1, "bpp": 2, "colortable": {"white": [255,255,255], "black": [0,0,0], "red": [255,0,0]}}))
        .unwrap();
        assert_eq!((t.name.as_str(), t.width, t.height), ("M2 2.9\"", 296, 128));
        assert_eq!(t.colors.len(), 3);
        assert!(t.colors.contains(&"red".to_string()));
        assert_eq!(parse_tag_type(&json!({"name": "no size"})), None);
    }

    #[test]
    fn macs_and_addresses_are_tidied() {
        assert_eq!(normalize_mac("00000197e5cb3b38").as_deref(), Some("00000197E5CB3B38"));
        assert_eq!(normalize_mac("01:97:E5:CB:3B:38").as_deref(), Some("00000197E5CB3B38"));
        assert_eq!(normalize_mac("0197E5CB3B"), None);
        assert_eq!(normalize_mac("0197E5CB3BZZ"), None);
        assert_eq!(base_url("192.168.1.40").as_deref(), Some("http://192.168.1.40"));
        assert_eq!(base_url(" http://oepl.lan:8080/ ").as_deref(), Some("http://oepl.lan:8080"));
        for bad in ["", "http://", "a b", "x.lan/get_db", "user@host", "host:0", "host:99999", "https://x", "-x"] {
            assert_eq!(base_url(bad), None, "{bad}");
        }
    }

    #[test]
    fn uploads_are_multipart_forms() {
        let (ct, body) = upload_body("00000197E5CB3B38", true, b"\xff\xd8jpeg\xff\xd9", "rwBOUNDARY");
        assert_eq!(ct, "multipart/form-data; boundary=rwBOUNDARY");
        let text = String::from_utf8_lossy(&body);
        assert!(
            text.starts_with(
                "--rwBOUNDARY\r\nContent-Disposition: form-data; name=\"mac\"\r\n\r\n00000197E5CB3B38\r\n"
            )
        );
        assert!(text.contains("name=\"dither\"\r\n\r\n1\r\n"));
        assert!(text.contains("name=\"file\"; filename=\"runewatt.jpg\"\r\nContent-Type: image/jpeg\r\n\r\n"));
        assert!(body.windows(8).any(|w| w == b"\xff\xd8jpeg\xff\xd9"));
        assert!(text.ends_with("\r\n--rwBOUNDARY--\r\n"));
    }

    #[test]
    fn coin_cells_read_as_a_charge() {
        assert_eq!(battery_percent(3100), 100);
        assert_eq!(battery_percent(3000), 100);
        assert_eq!(battery_percent(2700), 50);
        assert_eq!(battery_percent(2400), 0);
        assert_eq!(battery_percent(1800), 0);
    }

    #[test]
    fn pictures_are_baseline_jpegs_of_the_tag_size() {
        let img = RgbImage::from_pixel(296, 128, image::Rgb([255, 255, 255]));
        let j = jpeg(&img);
        assert_eq!(&j[..2], &[0xff, 0xd8]);
        // SOF0 (baseline), not SOF2 (progressive).
        assert!(j.windows(2).any(|w| w == [0xff, 0xc0]));
        assert!(!j.windows(2).any(|w| w == [0xff, 0xc2]));
        let back = image::load_from_memory(&j).unwrap();
        assert_eq!((back.width(), back.height()), (296, 128));
    }
}
