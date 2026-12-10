//! Infrared codes for Runewatt.
//!
//! Everything turns into one [`Signal`]: a carrier frequency and the mark
//! and space times, in microseconds, for the part sent once and the part
//! repeated while a button is held. Codes come in many spellings, and
//! [`Signal::parse`] reads the common ones:
//!
//! - Pronto hex (`0000 006D 0022 0002 0157 00AC ...`), learned codes only.
//! - Global Caché `sendir` lines, compressed ones included.
//! - Broadlink packets, in base64 (`JgBQAAAB...`) or hex.
//! - Protocol codes such as `NEC:0x04:0x08` or `Sony12 1 21`, see [`encode`].
//! - Raw timings (`38000: +9000 -4500 +560 ...`).
//!
//! Flipper Zero `.ir` files are read by [`parse_flipper`]. The crate has no
//! dependencies, so plugins built for wasm use it as well as the server.

mod base64;
mod broadlink;
mod flipper;
mod frame;
mod gc;
mod pronto;
mod protocol;
mod raw;
pub mod rm;

pub use base64::{decode as base64_decode, encode as base64_encode};
pub use flipper::{FlipperCode, FlipperEntry, parse_flipper};
pub use protocol::{PROTOCOLS, encode};

/// The carrier most remotes use, and the one assumed when a format doesn't
/// carry one (Broadlink packets, raw timings without a frequency).
pub const DEFAULT_FREQUENCY: u32 = 38_000;

/// The quiet time added after a signal that ends with a mark.
pub const TRAILING_GAP: u32 = 40_000;

const MAX_DURATIONS: usize = 4096;
const MIN_FREQUENCY: u32 = 10_000;
const MAX_FREQUENCY: u32 = 500_000;

/// Why a code couldn't be read or written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error(pub String);

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Error {}

pub(crate) fn err<T>(message: impl Into<String>) -> Result<T, Error> {
    Err(Error(message.into()))
}

/// The spelling a code was written in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Pronto,
    GlobalCache,
    Broadlink,
    Protocol,
    Raw,
}

impl Format {
    /// A short name for people.
    pub fn label(self) -> &'static str {
        match self {
            Format::Pronto => "Pronto hex",
            Format::GlobalCache => "Global Caché sendir",
            Format::Broadlink => "Broadlink",
            Format::Protocol => "Protocol code",
            Format::Raw => "Raw timings",
        }
    }
}

/// One infrared signal: the carrier and the mark/space times, in µs.
///
/// Both lists start with a mark and alternate, so they always have an even
/// length and end with a space. A press sends `once`, then `repeat` as many
/// times as the button is held (see [`Signal::press`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Signal {
    /// Carrier frequency in Hz; 0 means unmodulated.
    pub frequency: u32,
    pub once: Vec<u32>,
    pub repeat: Vec<u32>,
}

impl Signal {
    /// Checks and tidies the parts: drops zero times, and adds a quiet gap
    /// when a part ends with a mark.
    pub fn new(frequency: u32, once: Vec<u32>, repeat: Vec<u32>) -> Result<Self, Error> {
        if frequency != 0 && !(MIN_FREQUENCY..=MAX_FREQUENCY).contains(&frequency) {
            return err(format!("a carrier of {frequency} Hz is out of range (10 to 500 kHz)"));
        }
        let once = tidy(once);
        let repeat = tidy(repeat);
        if once.is_empty() && repeat.is_empty() {
            return err("the code has no timings");
        }
        if once.len() + repeat.len() > MAX_DURATIONS {
            return err(format!("the code has {} timings; the most is {MAX_DURATIONS}", once.len() + repeat.len()));
        }
        Ok(Signal { frequency, once, repeat })
    }

    /// Reads a code in any of the formats this crate knows.
    pub fn parse(code: &str) -> Result<Self, Error> {
        let code = code.trim();
        match detect(code) {
            Some(Format::Pronto) => pronto::parse(code),
            Some(Format::GlobalCache) => gc::parse(code),
            Some(Format::Broadlink) => broadlink::parse_text(code),
            Some(Format::Protocol) => protocol::parse(code),
            Some(Format::Raw) => raw::parse(code),
            None => err(
                "not a code this knows: try Pronto hex, a Global Caché sendir line, a Broadlink code, a protocol code like NEC:4:8, or raw timings",
            ),
        }
    }

    /// How many times [`Signal::press`] repeats by default: none when there
    /// is a part sent once, otherwise one.
    pub fn default_repeats(&self) -> usize {
        usize::from(self.once.is_empty())
    }

    /// The times for one press: `once`, then `repeat` `repeats` times.
    pub fn press(&self, repeats: usize) -> Vec<u32> {
        let mut out = self.once.clone();
        for _ in 0..repeats {
            out.extend_from_slice(&self.repeat);
        }
        out
    }

    /// How long a press with the default repeats takes, in µs.
    pub fn duration(&self) -> u64 {
        self.press(self.default_repeats()).iter().map(|&d| u64::from(d)).sum()
    }

    /// Pronto hex, the format most code lists use.
    pub fn to_pronto(&self) -> String {
        pronto::write(self)
    }

    /// A Global Caché `sendir` command for `connector` (like `1:1`), with
    /// command id `id`, sent `repeat` times (1 to 50).
    pub fn to_sendir(&self, connector: &str, id: u16, repeat: u8) -> String {
        gc::write(self, connector, id, repeat)
    }

    /// A Broadlink packet for one press, which the device sends
    /// `1 + repeats` times.
    pub fn to_broadlink(&self, repeats: u8) -> Vec<u8> {
        broadlink::write(&self.press(self.default_repeats()), repeats)
    }

    /// [`Signal::to_broadlink`] in base64, the way code lists store it.
    pub fn to_broadlink_base64(&self, repeats: u8) -> String {
        base64::encode(&self.to_broadlink(repeats))
    }

    /// Reads a Broadlink packet.
    pub fn from_broadlink(packet: &[u8]) -> Result<Self, Error> {
        broadlink::parse(packet)
    }

    /// Raw timings, `38000: +9000 -4500 ...`, for one default press.
    pub fn to_raw(&self) -> String {
        raw::write(self.frequency, &self.press(self.default_repeats()))
    }
}

/// Works out which format a code is written in, without reading it fully.
pub fn detect(code: &str) -> Option<Format> {
    let code = code.trim();
    if code.is_empty() {
        return None;
    }
    let lower = code.to_ascii_lowercase();
    if lower.starts_with("sendir") {
        return Some(Format::GlobalCache);
    }
    let words: Vec<&str> = code.split_whitespace().collect();
    if words.len() >= 4 && words.iter().all(|w| w.len() == 4 && w.bytes().all(|b| b.is_ascii_hexdigit())) {
        return Some(Format::Pronto);
    }
    if protocol::looks_like(code) {
        return Some(Format::Protocol);
    }
    if broadlink::looks_like(code) {
        return Some(Format::Broadlink);
    }
    if code.bytes().any(|b| b.is_ascii_digit()) {
        return Some(Format::Raw);
    }
    None
}

/// Drops zero times (merging their neighbors) and pads to an even length.
fn tidy(times: Vec<u32>) -> Vec<u32> {
    let mut out: Vec<u32> = Vec::with_capacity(times.len() + 1);
    let mut skip_merge = false;
    for t in times {
        if t == 0 {
            skip_merge = true;
            continue;
        }
        if skip_merge && !out.is_empty() {
            // A zero between two times of the same kind joins them.
            skip_merge = false;
            let last = out.len() - 1;
            out[last] = out[last].saturating_add(t);
            continue;
        }
        skip_merge = false;
        out.push(t);
    }
    if !out.len().is_multiple_of(2) {
        out.push(TRAILING_GAP);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_each_format() {
        assert_eq!(detect("0000 006D 0002 0000 0157 00AC 0015 0689"), Some(Format::Pronto));
        assert_eq!(detect("sendir,1:1,1,38000,1,1,342,171,21,1520"), Some(Format::GlobalCache));
        assert_eq!(detect("JgAMAAABKJMSExI3EgANBQ=="), Some(Format::Broadlink));
        assert_eq!(detect("260008000001289312131237"), Some(Format::Broadlink));
        assert_eq!(detect("NEC:0x04:0x08"), Some(Format::Protocol));
        assert_eq!(detect("sony12 1 21"), Some(Format::Protocol));
        assert_eq!(detect("38000: +9000 -4500 +560 -560"), Some(Format::Raw));
        assert_eq!(detect("hello"), None);
    }

    #[test]
    fn new_pads_odd_lists_and_drops_zeros() {
        let s = Signal::new(38_000, vec![9000, 4500, 560], vec![]).unwrap();
        assert_eq!(s.once, vec![9000, 4500, 560, TRAILING_GAP]);
        let s = Signal::new(38_000, vec![500, 0, 500, 700], vec![]).unwrap();
        assert_eq!(s.once, vec![1000, 700]);
        assert!(Signal::new(38_000, vec![], vec![]).is_err());
        assert!(Signal::new(5, vec![1, 1], vec![]).is_err());
    }

    #[test]
    fn press_repeats_the_repeat_part() {
        let s = Signal::new(38_000, vec![1, 2], vec![3, 4]).unwrap();
        assert_eq!(s.press(2), vec![1, 2, 3, 4, 3, 4]);
        assert_eq!(s.default_repeats(), 0);
        let s = Signal::new(38_000, vec![], vec![3, 4]).unwrap();
        assert_eq!(s.press(s.default_repeats()), vec![3, 4]);
    }
}
