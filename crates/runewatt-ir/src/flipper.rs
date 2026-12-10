//! Flipper Zero `.ir` files: a header, then entries separated by `#` lines,
//! each `name:`, `type:` and either `protocol:`, `address:`, `command:`
//! (four little-endian hex bytes each) or `frequency:`, `duty_cycle:` and
//! `data:` (µs, mark first; long signals span several `data:` lines).

use crate::{Error, Signal, encode, err};

/// One button from a `.ir` file.
#[derive(Debug, Clone, PartialEq)]
pub struct FlipperEntry {
    pub name: String,
    pub code: FlipperCode,
}

#[derive(Debug, Clone, PartialEq)]
pub enum FlipperCode {
    Parsed { protocol: String, address: u32, command: u32 },
    Raw { frequency: u32, duty_cycle: f32, data: Vec<u32> },
}

impl FlipperEntry {
    /// The signal to send. Fails for protocols [`encode`] doesn't know yet.
    pub fn signal(&self) -> Result<Signal, Error> {
        match &self.code {
            FlipperCode::Parsed { protocol, address, command } => encode(protocol, *address, *command),
            FlipperCode::Raw { frequency, data, .. } => Signal::new(*frequency, data.clone(), Vec::new()),
        }
    }
}

#[derive(Default)]
struct Draft {
    name: String,
    kind: String,
    protocol: Option<String>,
    address: Option<u32>,
    command: Option<u32>,
    frequency: Option<u32>,
    duty_cycle: Option<f32>,
    data: Vec<u32>,
}

impl Draft {
    fn finish(self) -> Result<FlipperEntry, Error> {
        let name = self.name;
        let missing = |field: &str| Error(format!("\"{name}\" has no {field}"));
        let code = match self.kind.as_str() {
            "parsed" => FlipperCode::Parsed {
                protocol: self.protocol.ok_or_else(|| missing("protocol"))?,
                address: self.address.ok_or_else(|| missing("address"))?,
                command: self.command.ok_or_else(|| missing("command"))?,
            },
            "raw" => {
                if self.data.is_empty() {
                    return Err(missing("data"));
                }
                FlipperCode::Raw {
                    frequency: self.frequency.ok_or_else(|| missing("frequency"))?,
                    duty_cycle: self.duty_cycle.unwrap_or(0.33),
                    data: self.data,
                }
            }
            "" => return Err(missing("type")),
            other => return err(format!("\"{name}\" has an unknown type \"{other}\"")),
        };
        Ok(FlipperEntry { name, code })
    }
}

fn bytes_le(text: &str) -> Result<u32, Error> {
    let mut value = 0u32;
    for (i, b) in text.split_whitespace().enumerate() {
        let byte = u8::from_str_radix(b, 16).map_err(|_| Error(format!("\"{text}\" isn't a list of hex bytes")))?;
        if i >= 4 {
            return err(format!("\"{text}\" has more than four bytes"));
        }
        value |= u32::from(byte) << (8 * i);
    }
    Ok(value)
}

/// Reads every entry in a Flipper Zero `.ir` file (signals or library).
pub fn parse_flipper(text: &str) -> Result<Vec<FlipperEntry>, Error> {
    let mut entries = Vec::new();
    let mut draft: Option<Draft> = None;
    for (n, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((key, value)) = line.split_once(':') else {
            return err(format!("line {} isn't \"key: value\"", n + 1));
        };
        let value = value.trim();
        let bad = |what: &str| Error(format!("line {}: {what} \"{value}\" isn't valid", n + 1));
        match key.trim() {
            "Filetype" => {
                if !value.starts_with("IR ") {
                    return err(format!("this is a \"{value}\", not an IR file"));
                }
            }
            "Version" => {}
            "name" => {
                if let Some(d) = draft.take() {
                    entries.push(d.finish()?);
                }
                draft = Some(Draft { name: value.to_string(), ..Draft::default() });
            }
            key => {
                let Some(d) = draft.as_mut() else {
                    return err(format!("line {}: \"{key}\" comes before any name", n + 1));
                };
                match key {
                    "type" => d.kind = value.to_string(),
                    "protocol" => d.protocol = Some(value.to_string()),
                    "address" => d.address = Some(bytes_le(value)?),
                    "command" => d.command = Some(bytes_le(value)?),
                    "frequency" => d.frequency = Some(value.parse().map_err(|_| bad("frequency"))?),
                    "duty_cycle" => d.duty_cycle = Some(value.parse().map_err(|_| bad("duty cycle"))?),
                    "data" => {
                        for t in value.split_whitespace() {
                            d.data.push(t.parse().map_err(|_| bad("time"))?);
                        }
                    }
                    _ => {}
                }
            }
        }
    }
    if let Some(d) = draft {
        entries.push(d.finish()?);
    }
    Ok(entries)
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILE: &str = "Filetype: IR signals file
Version: 1
#
name: Power
type: parsed
protocol: NEC
address: 04 00 00 00
command: 08 00 00 00
#
name: Vol_up
type: parsed
protocol: NECext
address: 86 05 00 00
command: 0F F0 00 00
#
name: Input
type: raw
frequency: 38000
duty_cycle: 0.330000
data: 9024 4512 579 552
data: 579 1683 579
#
name: Mute
type: parsed
protocol: Kaseikyo
address: 41 54 32 00
command: 05 00 00 00
";

    #[test]
    fn reads_parsed_and_raw_entries() {
        let entries = parse_flipper(FILE).unwrap();
        assert_eq!(entries.len(), 4);
        assert_eq!(entries[0].name, "Power");
        assert_eq!(entries[0].signal().unwrap(), encode("NEC", 4, 8).unwrap());
        assert_eq!(
            entries[1].code,
            FlipperCode::Parsed { protocol: "NECext".into(), address: 0x0586, command: 0xF00F }
        );
        let raw = entries[2].signal().unwrap();
        assert_eq!(raw.once, vec![9024, 4512, 579, 552, 579, 1683, 579, crate::TRAILING_GAP]);
        // Known file, protocol not encodable yet.
        assert!(entries[3].signal().is_err());
    }

    #[test]
    fn rejects_other_files_and_broken_entries() {
        assert!(parse_flipper("Filetype: Flipper SubGhz Key File\n").is_err());
        assert!(parse_flipper("name: A\ntype: parsed\nprotocol: NEC\n").is_err());
        assert!(parse_flipper("type: raw\n").is_err());
        assert!(parse_flipper("name: A\ntype: raw\nfrequency: x\n").is_err());
    }
}
