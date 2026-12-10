//! Encoders for the common remote protocols. Address and command numbers
//! follow the Flipper Zero conventions, so its `.ir` files and code lists
//! built from them work unchanged.

use crate::frame::Frame;
use crate::{Error, Signal, err};

/// A protocol [`encode`] knows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Protocol {
    pub name: &'static str,
    /// Other names it goes by, lower case.
    pub aliases: &'static [&'static str],
    pub address_bits: u32,
    pub command_bits: u32,
    /// Carrier in Hz.
    pub frequency: u32,
}

const fn p(
    name: &'static str,
    aliases: &'static [&'static str],
    address_bits: u32,
    command_bits: u32,
    frequency: u32,
) -> Protocol {
    Protocol { name, aliases, address_bits, command_bits, frequency }
}

/// Every protocol [`encode`] knows.
pub const PROTOCOLS: &[Protocol] = &[
    p("NEC", &["nec1"], 8, 8, 38_000),
    p("NECext", &["necx", "nec2", "necx2"], 16, 16, 38_000),
    p("NEC42", &[], 13, 8, 38_000),
    p("NEC42ext", &[], 26, 16, 38_000),
    p("Samsung32", &["samsung"], 8, 8, 38_000),
    p("SIRC", &["sony", "sony12", "sirc12"], 5, 7, 40_000),
    p("SIRC15", &["sony15"], 8, 7, 40_000),
    p("SIRC20", &["sony20"], 13, 7, 40_000),
    p("RC5", &[], 5, 6, 36_000),
    p("RC5X", &[], 5, 7, 36_000),
    p("RC6", &["rc60", "rc6-0", "rc6-0-16"], 8, 8, 36_000),
    p("RCA", &[], 4, 8, 56_000),
    p("Panasonic", &[], 16, 8, 37_000),
    p("Kaseikyo", &[], 26, 10, 37_000),
    p("JVC", &[], 8, 8, 38_000),
    p("Pioneer", &[], 8, 8, 40_000),
];

/// Finds a protocol by name or alias, ignoring case, `-` and `_`.
pub fn find(name: &str) -> Option<&'static Protocol> {
    let key: String = name.chars().filter(|c| *c != '_').map(|c| c.to_ascii_lowercase()).collect();
    let bare: String = key.chars().filter(|c| *c != '-').collect();
    PROTOCOLS.iter().find(|p| {
        p.name.eq_ignore_ascii_case(&key)
            || p.name.eq_ignore_ascii_case(&bare)
            || p.aliases.iter().any(|a| *a == key || *a == bare)
    })
}

const NEC_PERIOD: u32 = 108_000;
const NEC_ZERO: (u32, u32) = (560, 560);
const NEC_ONE: (u32, u32) = (560, 1690);

/// Encodes `command` for `address` in `protocol` (see [`PROTOCOLS`]).
pub fn encode(protocol: &str, address: u32, command: u32) -> Result<Signal, Error> {
    let Some(proto) = find(protocol) else {
        let names: Vec<&str> = PROTOCOLS.iter().map(|p| p.name).collect();
        return err(format!("unknown protocol \"{protocol}\"; known ones are {}", names.join(", ")));
    };
    let fits = |v: u32, bits: u32| bits >= 32 || v < 1 << bits;
    if !fits(address, proto.address_bits) {
        return err(format!("{} addresses are {} bits; {address:#x} is too big", proto.name, proto.address_bits));
    }
    if !fits(command, proto.command_bits) {
        return err(format!("{} commands are {} bits; {command:#x} is too big", proto.name, proto.command_bits));
    }
    let (a, c) = (u64::from(address), u64::from(command));
    let (once, repeat) = match proto.name {
        "NEC" => nec(a | (!a & 0xff) << 8 | c << 16 | (!c & 0xff) << 24, 32),
        "NECext" => nec(a | c << 16, 32),
        "NEC42" => nec(a | (!a & 0x1fff) << 13 | c << 26 | (!c & 0xff) << 34, 42),
        "NEC42ext" => nec(a | c << 26, 42),
        "Samsung32" => {
            let mut f = Frame::new();
            f.mark(4500)
                .space(4500)
                .bits(a | a << 8 | c << 16 | (!c & 0xff) << 24, 32, false, NEC_ZERO, NEC_ONE)
                .mark(560)
                .pad_to(NEC_PERIOD);
            (f.finish(), f.finish())
        }
        "SIRC" | "SIRC15" | "SIRC20" => {
            let bits = 7 + proto.address_bits;
            let mut f = Frame::new();
            f.mark(2400).space(600).bits(c | a << 7, bits, false, (600, 600), (1200, 600)).pad_to(45_000);
            let frame = f.finish();
            // Sony sets want to see a frame at least three times.
            (frame.repeat(3), frame)
        }
        "RC5" | "RC5X" => {
            let field = if proto.name == "RC5X" { !c >> 6 & 1 } else { 1 };
            let value = 1 << 13 | field << 12 | a << 6 | (c & 0x3f);
            let mut f = Frame::new();
            f.biphase(value, 14, 889, false).pad_to(113_792);
            (f.finish(), f.finish())
        }
        "RC6" => {
            let mut f = Frame::new();
            f.mark(2664)
                .space(888)
                .biphase(1, 1, 444, true)
                .biphase(0, 3, 444, true)
                .biphase(0, 1, 888, true)
                .biphase(a << 8 | c, 16, 444, true)
                .pad_to(107_000);
            (f.finish(), f.finish())
        }
        "RCA" => {
            let value = a << 20 | c << 12 | (!a & 0xf) << 8 | (!c & 0xff);
            let mut f = Frame::new();
            f.mark(4000).space(4000).bits(value, 24, true, (500, 1000), (500, 2000)).mark(500).space(8000);
            (f.finish(), f.finish())
        }
        "Panasonic" => {
            let (d, s) = (a & 0xff, a >> 8);
            let check = d ^ s ^ c;
            let value = 0x02 | 0x20 << 8 | d << 16 | s << 24 | c << 32 | check << 40;
            let mut f = Frame::new();
            f.mark(3456).space(1728).bits(value, 48, false, (432, 432), (432, 1296)).mark(432).space(74_736);
            (f.finish(), f.finish())
        }
        "Kaseikyo" => {
            // Address: id (2 bits), vendor (16), genre 1 and 2 (4 each), as Flipper packs it.
            let (id, vendor, genre1, genre2) = (a >> 24 & 3, a >> 8 & 0xffff, a >> 4 & 0xf, a & 0xf);
            let mut b = [vendor & 0xff, vendor >> 8, 0, 0, 0, 0];
            let parity = b[0] ^ b[1];
            b[2] = ((parity & 0xf) ^ (parity >> 4)) | genre1 << 4;
            b[3] = genre2 | (c & 0xf) << 4;
            b[4] = id << 6 | c >> 4;
            b[5] = b[2] ^ b[3] ^ b[4];
            let value = b.iter().rev().fold(0, |v, byte| v << 8 | byte);
            let mut f = Frame::new();
            f.mark(3456).space(1728).bits(value, 48, false, (432, 432), (432, 1296)).mark(432).pad_to(130_000);
            (f.finish(), f.finish())
        }
        "Pioneer" => {
            let value = a | (!a & 0xff) << 8 | c << 16 | (!c & 0xff) << 24;
            let mut f = Frame::new();
            f.mark(8500).space(4225).bits(value, 32, false, (500, 500), (500, 1500)).mark(500).space(26_000);
            let frame = f.finish();
            // Pioneer receivers want the frame twice.
            (frame.repeat(2), frame)
        }
        "JVC" => {
            let mut body = Frame::new();
            body.bits(a | c << 8, 16, false, (525, 525), (525, 1575)).mark(525).space(23_625);
            let mut once = vec![8400, 4200];
            once.extend(body.finish());
            (once, body.finish())
        }
        _ => unreachable!("every protocol in PROTOCOLS has an encoder"),
    };
    Signal::new(proto.frequency, once, repeat)
}

/// The NEC family: leader, `bits` data bits, stop mark, then the short
/// repeat frame while held.
fn nec(value: u64, bits: u32) -> (Vec<u32>, Vec<u32>) {
    let mut f = Frame::new();
    f.mark(9000).space(4500).bits(value, bits, false, NEC_ZERO, NEC_ONE).mark(560).pad_to(NEC_PERIOD);
    let mut r = Frame::new();
    r.mark(9000).space(2250).mark(560).pad_to(NEC_PERIOD);
    (f.finish(), r.finish())
}

fn split(code: &str) -> Vec<&str> {
    code.split(|c: char| c == ':' || c == ',' || c.is_whitespace()).filter(|t| !t.is_empty()).collect()
}

pub(crate) fn looks_like(code: &str) -> bool {
    split(code).first().is_some_and(|name| find(name).is_some())
}

fn number(text: &str) -> Result<u32, Error> {
    let parsed = match text.strip_prefix("0x").or_else(|| text.strip_prefix("0X")) {
        Some(hex) => u32::from_str_radix(hex, 16),
        None => text.parse(),
    };
    parsed.map_err(|_| Error(format!("\"{text}\" isn't a number (use 0x for hex)")))
}

/// Reads `PROTOCOL:ADDRESS:COMMAND`; spaces or commas work too.
pub(crate) fn parse(code: &str) -> Result<Signal, Error> {
    let tokens = split(code);
    let [name, address, command] = tokens[..] else {
        return err("a protocol code is a name, an address and a command, like NEC:0x04:0x08");
    };
    encode(name, number(address)?, number(command)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn total(times: &[u32]) -> u32 {
        times.iter().sum()
    }

    #[test]
    fn nec_frames_take_108_ms() {
        let s = encode("NEC", 0x04, 0x08).unwrap();
        assert_eq!(s.frequency, 38_000);
        assert_eq!(s.once.len(), 68);
        assert_eq!(&s.once[..2], &[9000, 4500]);
        assert_eq!(total(&s.once), 108_000);
        assert_eq!(s.repeat, vec![9000, 2250, 560, 108_000 - 11_810]);
        // Address 0x04 LSB first: 0,0,1,... then its inverse.
        assert_eq!(&s.once[2..8], &[560, 560, 560, 560, 560, 1690]);
        // Command byte (bit 16 on) is 0x08: the fourth command bit is a one.
        let bit = |i: usize| s.once[3 + 2 * i] == 1690;
        assert!(bit(19) && !bit(16) && !bit(18));
        assert!(bit(24) && !bit(27));
    }

    #[test]
    fn checks_sizes_and_names() {
        assert!(encode("NEC", 0x100, 1).is_err());
        assert!(encode("NEC", 1, 0x100).is_err());
        assert!(encode("bogus", 1, 1).unwrap_err().0.contains("NECext"));
        assert_eq!(find("sony-12").unwrap().name, "SIRC");
        assert_eq!(find("rc6-0-16").unwrap().name, "RC6");
        assert_eq!(find("necext").unwrap().name, "NECext");
    }

    #[test]
    fn sony_power_sends_three_frames() {
        // Sony TV power: address 1, command 21.
        let s = encode("sony12", 1, 21).unwrap();
        assert_eq!(s.frequency, 40_000);
        assert_eq!(s.once.len(), 3 * 26);
        assert_eq!(total(&s.once), 3 * 45_000);
        let bits: Vec<bool> = (0..12).map(|i| s.once[2 + 2 * i] == 1200).collect();
        // 21 = 1010100 LSB first, then address 1 = 10000.
        assert_eq!(bits, [true, false, true, false, true, false, false, true, false, false, false, false]);
    }

    #[test]
    fn rc5_starts_with_a_mark_and_merges_halves() {
        let s = encode("RC5", 0, 12).unwrap();
        assert_eq!(s.once[0], 889);
        assert!(s.once.iter().all(|t| [889, 1778].contains(t) || *t > 50_000));
        assert_eq!(total(&s.once), 113_792);
    }

    #[test]
    fn rc6_has_its_leader_and_wide_toggle() {
        let s = encode("RC6", 0, 0x0c).unwrap();
        assert_eq!(&s.once[..2], &[2664, 888]);
        assert_eq!(total(&s.once), 107_000);
        // Start bit, three mode bits, then the double-width toggle.
        assert_eq!(&s.once[..11], &[2664, 888, 444, 888, 444, 444, 444, 444, 444, 888, 888]);
    }

    #[test]
    fn other_protocols_encode() {
        for p in PROTOCOLS {
            let s = encode(p.name, 1, 1).unwrap();
            assert_eq!(s.frequency, p.frequency, "{}", p.name);
            assert!(s.once.len().is_multiple_of(2) && s.repeat.len().is_multiple_of(2), "{}", p.name);
        }
        // Flipper's Kaseikyo: Panasonic's vendor 0x2002, genres 0 and 1, command 0x3d.
        let k = encode("Kaseikyo", 0x0020_0201, 0x3d).unwrap();
        let bits: Vec<u32> = k.once[2..98].chunks(2).map(|p| u32::from(p[1] > 800)).collect();
        let byte = |i: usize| bits[i * 8..i * 8 + 8].iter().rev().fold(0, |v, b| v << 1 | b);
        assert_eq!((0..6).map(byte).collect::<Vec<_>>(), vec![0x02, 0x20, 0x00, 0xd1, 0x03, 0xd2]);
        assert_eq!(k.once.iter().sum::<u32>(), 130_000);
        let pioneer = encode("Pioneer", 0xa5, 0x1c).unwrap();
        assert_eq!(pioneer.once.len(), 2 * pioneer.repeat.len());
        assert_eq!(&pioneer.repeat[..4], &[8500, 4225, 500, 1500]);
        let jvc = encode("JVC", 3, 4).unwrap();
        assert_eq!(&jvc.once[..2], &[8400, 4200]);
        assert_eq!(jvc.repeat[0], 525);
    }

    #[test]
    fn parses_text_codes() {
        assert_eq!(parse("NEC:0x04:0x08").unwrap(), encode("NEC", 4, 8).unwrap());
        assert_eq!(parse("sony12 1 21").unwrap(), encode("SIRC", 1, 21).unwrap());
        assert!(parse("NEC:4").is_err());
        assert!(parse("NEC:4:zz").is_err());
    }
}
