//! Broadlink IR packets: `0x26`, a repeat count, the length of the times
//! (two bytes, little-endian), then the times in ticks of 8192/269 µs (about
//! 30.45). A time over 255 ticks is written as `0x00` and two big-endian
//! bytes. Code lists store packets in base64 (they start `JgA`) or hex.

use crate::{DEFAULT_FREQUENCY, Error, Signal, base64, err};

const IR: u8 = 0x26;
const RF_433: u8 = 0xb2;
const RF_315: u8 = 0xd7;

fn ticks_to_us(ticks: u32) -> u32 {
    ((u64::from(ticks) * 8192 + 134) / 269) as u32
}

fn us_to_ticks(us: u32) -> u32 {
    ((u64::from(us) * 269 + 4096) / 8192) as u32
}

pub(crate) fn looks_like(code: &str) -> bool {
    let hex = code.len() >= 8
        && code.len().is_multiple_of(2)
        && code.bytes().all(|b| b.is_ascii_hexdigit())
        && code.starts_with("26");
    let b64 = code.len() >= 8
        && code.starts_with("Jg")
        && code.bytes().all(|b| b.is_ascii_alphanumeric() || b"+/=-_\r\n ".contains(&b));
    hex || b64
}

pub(crate) fn parse_text(code: &str) -> Result<Signal, Error> {
    let bytes = if code.bytes().all(|b| b.is_ascii_hexdigit()) && code.starts_with("26") {
        (0..code.len() / 2).map(|i| u8::from_str_radix(&code[2 * i..2 * i + 2], 16).unwrap_or(0)).collect()
    } else {
        base64::decode(code)?
    };
    parse(&bytes)
}

pub(crate) fn parse(packet: &[u8]) -> Result<Signal, Error> {
    if packet.len() < 4 {
        return err("the Broadlink packet is too short");
    }
    match packet[0] {
        IR => {}
        RF_433 | RF_315 => return err("that's a Broadlink radio (RF) code, not infrared"),
        t => return err(format!("Broadlink packet type {t:#04x} isn't infrared (0x26)")),
    }
    let repeats = usize::from(packet[1]);
    let len = usize::from(u16::from_le_bytes([packet[2], packet[3]]));
    let Some(data) = packet.get(4..4 + len) else {
        return err(format!("the Broadlink packet says it has {len} bytes of times but holds {}", packet.len() - 4));
    };
    let mut times = Vec::new();
    let mut i = 0;
    while i < data.len() {
        let ticks = if data[i] == 0 {
            if i + 2 >= data.len() {
                break;
            }
            let t = u32::from(u16::from_be_bytes([data[i + 1], data[i + 2]]));
            i += 3;
            t
        } else {
            i += 1;
            u32::from(data[i - 1])
        };
        if ticks == 0 {
            // Zero padding after the last time.
            break;
        }
        times.push(ticks_to_us(ticks));
    }
    let one = times.len();
    if one % 2 == 1 {
        times.push(crate::TRAILING_GAP);
    }
    if one == 0 {
        return err("the Broadlink packet has no times");
    }
    let press = times.clone();
    for _ in 0..repeats.min(16) {
        times.extend_from_slice(&press);
    }
    Signal::new(DEFAULT_FREQUENCY, times, Vec::new())
}

pub(crate) fn write(times: &[u32], repeats: u8) -> Vec<u8> {
    let mut out = vec![IR, repeats, 0, 0];
    for &t in times {
        let ticks = us_to_ticks(t).clamp(1, 0xffff);
        if ticks > 255 {
            out.push(0);
            out.extend_from_slice(&(ticks as u16).to_be_bytes());
        } else {
            out.push(ticks as u8);
        }
    }
    let len = (out.len() - 4) as u16;
    out[2..4].copy_from_slice(&len.to_le_bytes());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ticks_match_real_captures() {
        // A captured NEC leader: 0x128 and 0x93 ticks.
        assert!((9000..9060).contains(&ticks_to_us(0x128)));
        assert!((4450..4500).contains(&ticks_to_us(0x93)));
        assert_eq!(us_to_ticks(ticks_to_us(200)), 200);
    }

    #[test]
    fn round_trips_with_long_times() {
        let times = vec![9000, 4500, 560, 560, 560, 1690, 560, 101_000];
        let packet = write(&times, 0);
        assert_eq!(&packet[..4], &[0x26, 0, 12, 0]);
        assert_eq!(packet[4], 0);
        let back = parse(&packet).unwrap();
        assert_eq!(back.once.len(), times.len());
        for (a, b) in back.once.iter().zip(&times) {
            assert!(a.abs_diff(*b) <= 16, "{a} vs {b}");
        }
        let text = base64::encode(&packet);
        assert!(text.starts_with("JgA"));
        assert_eq!(parse_text(&text).unwrap(), back);
    }

    #[test]
    fn repeats_expand_and_padding_stops() {
        let mut packet = write(&[560, 560], 2);
        packet.extend_from_slice(&[0, 0, 0, 0]);
        let len = (packet.len() - 4) as u16;
        packet[2..4].copy_from_slice(&len.to_le_bytes());
        let s = parse(&packet).unwrap();
        assert_eq!(s.once.len(), 6);
    }

    #[test]
    fn rejects_radio_codes() {
        assert!(parse(&[0xb2, 0, 2, 0, 10, 10]).unwrap_err().0.contains("RF"));
        assert!(parse(&[0x26, 0, 9, 0, 10]).is_err());
    }
}
