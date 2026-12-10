//! Pronto hex: four-digit hex words. Word 0 is the type (only 0000, a
//! learned code, is read), word 1 the carrier as a period count, words 2 and
//! 3 the number of mark/space pairs sent once and repeated, then the times
//! in carrier periods.

use crate::{DEFAULT_FREQUENCY, Error, Signal, err};

/// One Pronto clock tick, in µs.
const TICK: f64 = 0.241_246;

pub(crate) fn parse(code: &str) -> Result<Signal, Error> {
    let mut words = Vec::new();
    for w in code.split_whitespace() {
        match u16::from_str_radix(w, 16) {
            Ok(v) if w.len() == 4 => words.push(v),
            _ => return err(format!("\"{w}\" isn't a four-digit hex word")),
        }
    }
    if words.len() < 4 {
        return err("a Pronto code needs at least four words");
    }
    match words[0] {
        0x0000 => {}
        0x0100 => return err("unmodulated Pronto codes (0100) aren't supported"),
        t => {
            return err(format!("Pronto type {t:04X} isn't supported; only learned codes (0000) are"));
        }
    }
    let code_word = words[1];
    let period = if code_word == 0 { 1e6 / f64::from(DEFAULT_FREQUENCY) } else { f64::from(code_word) * TICK };
    let frequency = (1e6 / period).round() as u32;
    let once_n = usize::from(words[2]) * 2;
    let repeat_n = usize::from(words[3]) * 2;
    let body = &words[4..];
    if body.len() < once_n + repeat_n {
        return err(format!("the code says it has {} times but holds {}", once_n + repeat_n, body.len()));
    }
    let us = |c: &u16| (f64::from(*c) * period).round() as u32;
    let once = body[..once_n].iter().map(us).collect();
    let repeat = body[once_n..once_n + repeat_n].iter().map(us).collect();
    Signal::new(frequency, once, repeat)
}

pub(crate) fn write(signal: &Signal) -> String {
    let frequency = if signal.frequency == 0 { DEFAULT_FREQUENCY } else { signal.frequency };
    let code_word = (1e6 / (f64::from(frequency) * TICK)).round().clamp(1.0, 65535.0);
    let period = code_word * TICK;
    let mut words: Vec<u16> =
        vec![0, code_word as u16, (signal.once.len() / 2) as u16, (signal.repeat.len() / 2) as u16];
    for &t in signal.once.iter().chain(&signal.repeat) {
        words.push((f64::from(t) / period).round().clamp(1.0, 65535.0) as u16);
    }
    words.iter().map(|w| format!("{w:04X}")).collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    // An NEC code as code lists print it (address 0x04, command 0x08 cut short).
    const NEC: &str = "0000 006D 0004 0002 0157 00AC 0015 0016 0015 0041 0015 0689 0157 0056 0015 0E94";

    #[test]
    fn reads_a_learned_code() {
        let s = parse(NEC).unwrap();
        assert_eq!(s.frequency, 38_029);
        assert_eq!(s.once.len(), 8);
        assert_eq!(s.repeat.len(), 4);
        assert!((9000..9050).contains(&s.once[0]), "{}", s.once[0]);
        assert!((4500..4550).contains(&s.once[1]), "{}", s.once[1]);
    }

    #[test]
    fn round_trips() {
        let s = parse(NEC).unwrap();
        assert_eq!(write(&s), NEC);
    }

    #[test]
    fn rejects_other_types_and_short_codes() {
        assert!(parse("5000 0073 0000 0001 0001 000C").is_err());
        assert!(parse("0000 006D 0004 0000 0157 00AC").is_err());
        assert!(parse("0000 006D 00").is_err());
    }
}
