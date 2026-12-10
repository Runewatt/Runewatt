//! Raw timings: an optional carrier (`38000:` or `38k:`), then mark and
//! space times in µs, separated by spaces or commas. Signs are optional; when
//! given, two times with the same sign in a row are added together.

use crate::{DEFAULT_FREQUENCY, Error, Signal, err};

pub(crate) fn parse(code: &str) -> Result<Signal, Error> {
    let (frequency, body) = match code.split_once(':') {
        Some((f, body)) => (frequency(f.trim())?, body),
        None => (DEFAULT_FREQUENCY, code),
    };
    let mut times: Vec<u32> = Vec::new();
    let mut last_sign: Option<char> = None;
    for token in body.split(|c: char| c.is_whitespace() || c == ',' || c == ';') {
        if token.is_empty() {
            continue;
        }
        let (sign, digits) = match token.chars().next() {
            Some(c @ ('+' | '-')) => (Some(c), &token[1..]),
            _ => (None, token),
        };
        let value: f64 = digits.parse().map_err(|_| Error(format!("\"{token}\" isn't a time in µs")))?;
        if !(0.0..=10_000_000.0).contains(&value) {
            return err(format!("the time {token} is out of range"));
        }
        let value = value.round() as u32;
        if times.is_empty() && sign == Some('-') {
            // Leading quiet time.
            continue;
        }
        if sign.is_some()
            && sign == last_sign
            && let Some(t) = times.last_mut()
        {
            *t = t.saturating_add(value);
            continue;
        }
        last_sign = sign;
        times.push(value);
    }
    Signal::new(frequency, times, Vec::new())
}

fn frequency(text: &str) -> Result<u32, Error> {
    let lower = text.to_ascii_lowercase();
    let (number, scale) = if let Some(n) = lower.strip_suffix("khz") {
        (n, 1000.0)
    } else if let Some(n) = lower.strip_suffix('k') {
        (n, 1000.0)
    } else if let Some(n) = lower.strip_suffix("hz") {
        (n, 1.0)
    } else {
        (lower.as_str(), 1.0)
    };
    let value: f64 = number.trim().parse().map_err(|_| Error(format!("\"{text}\" isn't a carrier frequency")))?;
    Ok((value * scale).round() as u32)
}

pub(crate) fn write(frequency: u32, times: &[u32]) -> String {
    let mut out = format!("{frequency}:");
    for (i, t) in times.iter().enumerate() {
        out.push_str(if i % 2 == 0 { " +" } else { " -" });
        out.push_str(&t.to_string());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_signed_and_plain_times() {
        let s = parse("38k: +9000 -4500 +560 -560").unwrap();
        assert_eq!(s.frequency, 38_000);
        assert_eq!(s.once, vec![9000, 4500, 560, 560]);
        let s = parse("9000, 4500, 560").unwrap();
        assert_eq!(s.once, vec![9000, 4500, 560, crate::TRAILING_GAP]);
        let s = parse("36000Hz: -100 +500 -200 -300 +400 -50").unwrap();
        assert_eq!(s.frequency, 36_000);
        assert_eq!(s.once, vec![500, 500, 400, 50]);
        assert!(parse("38000: 1 x 2").is_err());
    }

    #[test]
    fn writes_and_reads_back() {
        let text = write(38_000, &[9000, 4500, 560, 40000]);
        assert_eq!(text, "38000: +9000 -4500 +560 -40000");
        assert_eq!(parse(&text).unwrap().once, vec![9000, 4500, 560, 40000]);
    }
}
