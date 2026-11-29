//! Finding devices by what they announce: every few seconds a Tuya device broadcasts its id,
//! address and version to UDP port 6667 (encrypted with a key every device shares: the MD5
//! of `yGAdlopoPVldABfn`), or to 6666 in the clear on old firmware. 3.5 devices use their
//! own frame (AES-GCM). The host passes broadcasts on for ten seconds after this plugin's
//! own, so the plugin broadcasts once and listens.

use crate::proto::{Codec, Ver, frame_len};
use runewatt_plugin_sdk::serde_json::{self, Value};

/// Where devices announce themselves: in the clear, and encrypted.
pub const PORTS: [u16; 2] = [6666, 6667];

/// MD5 of `yGAdlopoPVldABfn`.
pub const UDP_KEY: [u8; 16] = [108, 30, 200, 226, 187, 155, 181, 154, 181, 11, 13, 175, 100, 155, 65, 10];

/// What one announcement says.
#[derive(Clone, Debug, PartialEq)]
pub struct Heard {
    pub id: String,
    pub ver: Option<Ver>,
    pub product: String,
}

fn json_of(p: &[u8]) -> Option<Value> {
    let start = p.iter().position(|b| *b == b'{')?;
    let end = p.iter().rposition(|b| *b == b'}')?;
    serde_json::from_slice(p.get(start..=end)?).ok()
}

/// An announcement's contents, or None for anything else.
pub fn parse(data: &[u8]) -> Option<Heard> {
    let len = frame_len(data)?.ok()?;
    let f = data.get(..len)?;
    let v = match f[..4] {
        [0, 0, 0x66, 0x99] => Codec::new(Ver::V35, UDP_KEY).decode(f).ok().and_then(|(_, p)| json_of(&p)),
        _ => match Codec::new(Ver::V33, UDP_KEY).decode(f) {
            Ok((_, p)) => json_of(&p),
            // Old firmware: the same frame with the JSON in the clear.
            Err(_) => f.get(16..f.len().checked_sub(8)?).and_then(json_of),
        }
        .or_else(|| f.get(16..f.len().checked_sub(8)?).and_then(json_of)),
    }?;
    let id = v["gwId"].as_str().or_else(|| v["devId"].as_str())?.trim().to_string();
    if id.is_empty() {
        return None;
    }
    Some(Heard {
        id,
        ver: v["version"].as_str().and_then(Ver::parse),
        product: v["productKey"].as_str().unwrap_or("").to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const ANNOUNCE: &[u8] =
        br#"{"ip":"192.168.1.40","gwId":"bf1234567890abcdef","active":2,"ability":0,"mode":0,"encrypt":true,"productKey":"keyjup78v54myhan","version":"3.3"}"#;

    #[test]
    fn reads_announcements_in_every_form() {
        let mut c = Codec::new(Ver::V33, UDP_KEY);
        c.device = true;
        let f = c.encode(0x13, ANNOUNCE, [0; 12]);
        let h = parse(&f).unwrap();
        assert_eq!(
            h,
            Heard { id: "bf1234567890abcdef".into(), ver: Some(Ver::V33), product: "keyjup78v54myhan".into() }
        );

        let v35 = String::from_utf8_lossy(ANNOUNCE).replace("3.3", "3.5");
        let mut c = Codec::new(Ver::V35, UDP_KEY);
        c.device = true;
        let f = c.encode(0x13, v35.as_bytes(), [5; 12]);
        assert_eq!(parse(&f).unwrap().ver, Some(Ver::V35));

        // In the clear, on port 6666.
        let mut f = vec![0, 0, 0x55, 0xAA, 0, 0, 0, 0, 0, 0, 0, 0x12];
        f.extend(((4 + ANNOUNCE.len() + 8) as u32).to_be_bytes());
        f.extend([0, 0, 0, 0]);
        f.extend(ANNOUNCE);
        f.extend([0, 0, 0, 0, 0, 0, 0xAA, 0x55]);
        assert_eq!(parse(&f).unwrap().id, "bf1234567890abcdef");

        assert_eq!(parse(b"runewatt"), None);
        assert_eq!(parse(&[0, 0, 0x55, 0xAA, 1, 2, 3]), None);
    }
}
