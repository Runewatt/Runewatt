//! Global Caché `sendir`: `sendir,<module>:<port>,<id>,<freq>,<repeat>,<offset>,<on>,<off>,...`
//! with times in carrier cycles. `offset` (odd, 1-based) is where the part
//! sent again on repeats starts. Times can be compressed: the first fifteen
//! distinct on/off pairs are named A to O and a letter stands for its pair.

use crate::{DEFAULT_FREQUENCY, Error, Signal, err};

pub(crate) fn parse(code: &str) -> Result<Signal, Error> {
    let rest = code.trim();
    let rest =
        rest.strip_prefix("sendir").or_else(|| rest.strip_prefix("SENDIR")).unwrap_or(rest).trim_start_matches(',');
    let mut fields = rest.splitn(2, ',');
    let first = fields.next().unwrap_or_default().trim();
    // `sendir,1:1,ID,...` names the connector and an id; skip both.
    let rest = if first.contains(':') {
        let after = fields.next().unwrap_or_default();
        match after.split_once(',') {
            Some((_, r)) => r,
            None => return err("the sendir line stops after the connector"),
        }
    } else {
        rest
    };
    let mut head = rest.splitn(4, ',');
    let mut number = |what: &str| -> Result<u32, Error> {
        let f = head.next().unwrap_or_default().trim();
        f.parse().map_err(|_| Error(format!("the {what} \"{f}\" isn't a number")))
    };
    let frequency = number("frequency")?;
    let _repeat = number("repeat count")?;
    let offset = number("offset")? as usize;
    let times = cycles(head.next().unwrap_or_default())?;
    if times.is_empty() {
        return err("the sendir line has no times");
    }
    if frequency == 0 {
        return err("the sendir frequency is 0");
    }
    if offset == 0 || offset > times.len() {
        return err(format!("the offset {offset} is outside the {} times", times.len()));
    }
    let us: Vec<u32> = times.iter().map(|&c| (u64::from(c) * 1_000_000 / u64::from(frequency)) as u32).collect();
    let (once, repeat) = us.split_at(offset - 1);
    Signal::new(frequency, once.to_vec(), repeat.to_vec())
}

/// Reads the cycle counts, expanding compression letters.
fn cycles(text: &str) -> Result<Vec<u32>, Error> {
    let mut out: Vec<u32> = Vec::new();
    let mut pairs: Vec<(u32, u32)> = Vec::new();
    let mut number: Option<u32> = None;
    let push = |out: &mut Vec<u32>, n: u32, pairs: &mut Vec<(u32, u32)>| {
        out.push(n);
        if out.len().is_multiple_of(2) {
            let pair = (out[out.len() - 2], n);
            if pairs.len() < 15 && !pairs.contains(&pair) {
                pairs.push(pair);
            }
        }
    };
    for c in text.chars() {
        match c {
            '0'..='9' => {
                let d = c as u32 - '0' as u32;
                number = Some(number.unwrap_or(0).saturating_mul(10).saturating_add(d));
            }
            'A'..='O' => {
                if let Some(n) = number.take() {
                    push(&mut out, n, &mut pairs);
                }
                if !out.len().is_multiple_of(2) {
                    return err(format!("the letter {c} comes in the middle of a pair"));
                }
                let Some(&(on, off)) = pairs.get(c as usize - 'A' as usize) else {
                    return err(format!("the letter {c} names a pair that hasn't appeared"));
                };
                out.push(on);
                out.push(off);
            }
            ',' | ' ' | '\t' | '\r' | '\n' => {
                if let Some(n) = number.take() {
                    push(&mut out, n, &mut pairs);
                }
            }
            _ => return err(format!("unexpected \"{c}\" in the sendir times")),
        }
    }
    if let Some(n) = number {
        push(&mut out, n, &mut pairs);
    }
    Ok(out)
}

pub(crate) fn write(signal: &Signal, connector: &str, id: u16, repeat: u8) -> String {
    let frequency = if signal.frequency == 0 { DEFAULT_FREQUENCY } else { signal.frequency };
    let (times, offset): (Vec<u32>, usize) = if signal.once.is_empty() || signal.repeat.is_empty() {
        (signal.press(signal.default_repeats()), 1)
    } else {
        (signal.press(1), signal.once.len() + 1)
    };
    let mut line = format!("sendir,{connector},{id},{frequency},{},{offset}", repeat.clamp(1, 50));
    for t in times {
        let c = (u64::from(t) * u64::from(frequency) + 500_000) / 1_000_000;
        line.push(',');
        line.push_str(&c.max(1).to_string());
    }
    line
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_plain_line() {
        let s = parse("sendir,1:1,7,38000,1,1,342,171,21,21,21,64,21,1520").unwrap();
        assert_eq!(s.frequency, 38_000);
        assert!(s.once.is_empty());
        assert_eq!(s.repeat.len(), 8);
        assert_eq!(s.repeat[0], 342 * 1_000_000 / 38_000);
    }

    #[test]
    fn reads_offsets_and_compression() {
        let s = parse("sendir,1:1,1,40000,3,5,96,24,48,24,24,24B,A").unwrap();
        assert_eq!(s.once, vec![2400, 600, 1200, 600]);
        assert_eq!(s.repeat, vec![600, 600, 1200, 600, 2400, 600]);
        assert!(parse("sendir,1:1,1,40000,1,1,96,24,Q").is_err());
        assert!(parse("sendir,1:1,1,40000,1,1,96,C").is_err());
    }

    #[test]
    fn reads_lines_without_the_prefix() {
        let s = parse("38000,1,1,342,171,21,1520").unwrap();
        assert_eq!(s.repeat.len(), 4);
    }

    #[test]
    fn writes_and_reads_back() {
        let s = Signal::new(38_000, vec![9000, 4500, 560, 40000], vec![9000, 2250, 560, 96000]).unwrap();
        let line = write(&s, "1:3", 2, 1);
        assert!(line.starts_with("sendir,1:3,2,38000,1,5,342,171,21,1520,"), "{line}");
        let back = parse(&line).unwrap();
        assert_eq!(back.once.len(), 4);
        assert_eq!(back.repeat.len(), 4);
    }
}
