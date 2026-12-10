//! The TRMNL device protocol, which TRMNL publishes so frames can use a server of their owner's
//! choosing ("bring your own server"). A frame pointed at a server's address calls:
//!
//! - `GET /api/setup` once, with its MAC address in `ID`. The answer gives it an `api_key`
//!   (sent back on every later call as `Access-Token`) and a short `friendly_id` it can show.
//! - `GET /api/display` each time it wakes. The answer says which picture to show
//!   (`image_url`, whose `filename` changes only when the picture does) and how many seconds to
//!   sleep (`refresh_rate`). A `status` of 202 means "not added yet": the frame shows its
//!   friendly id and asks again soon.
//! - `POST /api/log` with what went wrong, if anything did.
//!
//! The original TRMNL takes 800×480 pictures as 1-bit PNG or BMP, up to 90 KB.

/// The biggest picture a frame downloads.
pub const MAX_IMAGE_BYTES: usize = 90_000;
/// A frame's filename is kept in a 32-byte buffer.
pub const MAX_FILENAME: usize = 31;

/// What a frame says about itself on each call (its request headers).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Report {
    /// The MAC address, as `AA:BB:CC:DD:EE:FF`.
    pub mac: Option<String>,
    pub access_token: Option<String>,
    pub firmware: Option<String>,
    /// `og`, `x`, ...
    pub model: Option<String>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub battery_voltage: Option<f32>,
    pub rssi: Option<i32>,
    /// Seconds between wakes, as the frame has it now.
    pub refresh_rate: Option<u32>,
}

impl Report {
    /// Read the headers through `get` (header name → value).
    pub fn from_headers<'a>(get: impl Fn(&str) -> Option<&'a str>) -> Self {
        let num = |k: &str| get(k).and_then(|v| v.trim().parse::<f64>().ok()).filter(|v| v.is_finite());
        let text = |k: &str| get(k).map(str::trim).filter(|v| !v.is_empty() && v.len() <= 64).map(str::to_owned);
        Self {
            mac: get("ID").and_then(normalize_mac),
            access_token: text("Access-Token"),
            firmware: text("FW-Version"),
            model: text("Model"),
            width: num("Width").filter(|v| (1.0..=10_000.0).contains(v)).map(|v| v as u32),
            height: num("Height").filter(|v| (1.0..=10_000.0).contains(v)).map(|v| v as u32),
            battery_voltage: num("Battery-Voltage").filter(|v| (0.0..=10.0).contains(v)).map(|v| v as f32),
            rssi: num("RSSI").filter(|v| (-200.0..=0.0).contains(v)).map(|v| v as i32),
            refresh_rate: num("Refresh-Rate").filter(|v| *v >= 0.0 && *v <= 1e7).map(|v| v as u32),
        }
    }
}

/// `aa-bb-cc-dd-ee-ff`, `aabbccddeeff` and the like as `AA:BB:CC:DD:EE:FF`.
pub fn normalize_mac(s: &str) -> Option<String> {
    let hex: String = s.chars().filter(|c| !matches!(c, ':' | '-' | '.' | ' ')).collect();
    if hex.len() != 12 || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let hex = hex.to_ascii_uppercase();
    Some((0..6).map(|i| &hex[i * 2..i * 2 + 2]).collect::<Vec<_>>().join(":"))
}

/// Letters and digits that can't be mistaken for one another on a small screen.
const FRIENDLY: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";

/// A six-character code from six random bytes.
pub fn friendly_id(random: [u8; 6]) -> String {
    random.iter().map(|b| FRIENDLY[usize::from(*b) % FRIENDLY.len()] as char).collect()
}

/// A filename that changes whenever `fingerprint` does, and fits the frame's buffer.
pub fn filename(fingerprint: u64, ext: &str) -> String {
    let mut f = format!("rw-{fingerprint:016x}.{ext}");
    f.truncate(MAX_FILENAME);
    f
}

/// A rough charge for a single lithium cell's voltage.
pub fn battery_percent(volts: f32) -> u8 {
    // Resting voltage → charge, from typical LiPo discharge curves.
    const CURVE: [(f32, f32); 8] =
        [(3.0, 0.0), (3.45, 5.0), (3.6, 15.0), (3.7, 35.0), (3.8, 55.0), (3.9, 70.0), (4.0, 82.0), (4.2, 100.0)];
    if volts <= CURVE[0].0 {
        return 0;
    }
    for pair in CURVE.windows(2) {
        let ((v0, p0), (v1, p1)) = (pair[0], pair[1]);
        if volts <= v1 {
            return (p0 + (volts - v0) / (v1 - v0) * (p1 - p0)).round() as u8;
        }
    }
    100
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    #[test]
    fn reads_what_a_frame_sends() {
        let h: HashMap<&str, &str> = [
            ("ID", "a1:b2:c3:d4:e5:f6"),
            ("Access-Token", "k3y"),
            ("FW-Version", "1.6.2"),
            ("Model", "og"),
            ("Width", "800"),
            ("Height", "480"),
            ("Battery-Voltage", "4.01"),
            ("RSSI", "-61"),
            ("Refresh-Rate", "900"),
        ]
        .into();
        let r = Report::from_headers(|k| h.get(k).copied());
        assert_eq!(r.mac.as_deref(), Some("A1:B2:C3:D4:E5:F6"));
        assert_eq!(r.access_token.as_deref(), Some("k3y"));
        assert_eq!((r.width, r.height), (Some(800), Some(480)));
        assert_eq!(r.rssi, Some(-61));
        assert_eq!(r.refresh_rate, Some(900));
        assert!((r.battery_voltage.unwrap() - 4.01).abs() < 1e-6);
        let junk: HashMap<&str, &str> = [("ID", "nope"), ("Width", "-3"), ("RSSI", "NaN")].into();
        assert_eq!(Report::from_headers(|k| junk.get(k).copied()), Report::default());
    }

    #[test]
    fn macs_codes_and_names() {
        assert_eq!(normalize_mac("aabbccddeeff").as_deref(), Some("AA:BB:CC:DD:EE:FF"));
        assert_eq!(normalize_mac("AA-BB-CC-DD-EE-0F").as_deref(), Some("AA:BB:CC:DD:EE:0F"));
        assert_eq!(normalize_mac("AA:BB:CC:DD:EE"), None);
        let id = friendly_id([0, 31, 32, 200, 7, 255]);
        assert_eq!(id.len(), 6);
        assert!(!id.contains(['0', 'O', '1', 'I']));
        let f = filename(u64::MAX, "png");
        assert!(f.len() <= MAX_FILENAME, "{f}");
        assert_ne!(filename(1, "png"), filename(2, "png"));
    }

    #[test]
    fn battery() {
        assert_eq!(battery_percent(2.5), 0);
        assert_eq!(battery_percent(4.3), 100);
        assert_eq!(battery_percent(3.8), 55);
        assert!(battery_percent(3.75) > 35 && battery_percent(3.75) < 55);
    }
}
