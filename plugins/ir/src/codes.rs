//! The `codes` setting: a section per device, then one command per line.
//!
//! ```text
//! # Anything after # is a comment.
//! [Living room TV] 192.168.1.90 1:3
//! power = NEC:0x04:0x08
//! volume_up = 0000 006D 0022 0002 0157 00AC ...
//!
//! [Soundbar]
//! power = JgBQAAABKJMSExI3EhMSExITEhMS...
//! ```
//!
//! After the device name come, both optional, the blaster to send with (its
//! address, name, MAC or dock id) and the connector: `module:port` for an iTach, the port
//! number for an Unfolded Circle dock.

use runewatt_ir::Signal;

#[derive(Debug, Clone, PartialEq)]
pub struct Device {
    pub name: String,
    pub blaster: Option<String>,
    pub connector: Option<String>,
    pub commands: Vec<(String, String)>,
}

/// An iTach connector (`1:3`) or an Unfolded Circle dock's port (`2`).
fn is_connector(t: &str) -> bool {
    (t.len() <= 2 && t.bytes().all(|b| b.is_ascii_digit()))
        || t.split_once(':').is_some_and(|(m, p)| {
            !m.is_empty() && !p.is_empty() && (m.to_owned() + p).bytes().all(|b| b.is_ascii_digit())
        })
}

/// The devices, and a note for every line that couldn't be used.
pub fn parse(text: &str) -> (Vec<Device>, Vec<String>) {
    let mut devices: Vec<Device> = Vec::new();
    let mut notes = Vec::new();
    for (n, raw) in text.lines().enumerate() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(rest) = line.strip_prefix('[') {
            let Some((name, extra)) = rest.split_once(']') else {
                notes.push(format!("line {}: a device name needs a closing ]", n + 1));
                continue;
            };
            let name = name.trim();
            if name.is_empty() {
                notes.push(format!("line {}: the device has no name", n + 1));
                continue;
            }
            let mut device = Device { name: name.to_string(), blaster: None, connector: None, commands: Vec::new() };
            for t in extra.split_whitespace() {
                if t.starts_with('#') {
                    break;
                }
                if is_connector(t) {
                    device.connector = Some(t.to_string());
                } else {
                    device.blaster = Some(t.to_string());
                }
            }
            if devices.iter().any(|d| same(&d.name, name)) {
                notes.push(format!("line {}: there's already a device called {name}", n + 1));
            }
            devices.push(device);
            continue;
        }
        let Some((command, code)) = line.split_once('=') else {
            notes.push(format!("line {}: expected \"command = code\"", n + 1));
            continue;
        };
        let (command, code) = (command.trim(), code.trim());
        let Some(device) = devices.last_mut() else {
            notes.push(format!("line {}: {command} comes before any [device] line", n + 1));
            continue;
        };
        if command.is_empty() {
            notes.push(format!("line {}: the command has no name", n + 1));
            continue;
        }
        if let Err(e) = Signal::parse(code) {
            notes.push(format!("line {}: {} {command}: {e}", n + 1, device.name));
            continue;
        }
        device.commands.push((command.to_string(), code.to_string()));
    }
    (devices, notes)
}

/// Names match ignoring case, and spaces, dashes and underscores are alike.
pub fn same(a: &str, b: &str) -> bool {
    norm(a) == norm(b)
}

fn norm(s: &str) -> String {
    s.trim().chars().map(|c| if matches!(c, ' ' | '-') { '_' } else { c.to_ascii_lowercase() }).collect()
}

/// A lower-case id from a name, for entity ids.
pub fn slug(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.ends_with('_') && !out.is_empty() {
            out.push('_');
        }
    }
    while out.ends_with('_') {
        out.pop();
    }
    if out.is_empty() { "ir".into() } else { out }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_sections_and_commands() {
        let (devices, notes) = parse(
            "# remotes\n[Living room TV] 192.168.1.90 1:3\npower = NEC:0x04:0x08\nvol up=sony12 1 18\n\n[Soundbar]\nmute = JgAMAAABKJMSExI3EgANBQ==\nbad = nonsense\n",
        );
        assert_eq!(devices.len(), 2);
        assert_eq!(devices[0].blaster.as_deref(), Some("192.168.1.90"));
        assert_eq!(devices[0].connector.as_deref(), Some("1:3"));
        assert_eq!(devices[0].commands[1].0, "vol up");
        assert_eq!(devices[1].commands, vec![("mute".to_string(), "JgAMAAABKJMSExI3EgANBQ==".to_string())]);
        assert_eq!(notes.len(), 1, "{notes:?}");
    }

    #[test]
    fn notes_lines_outside_devices() {
        let (devices, notes) = parse("power = NEC:1:2\n[ ]\n[TV\n");
        assert!(devices.is_empty());
        assert_eq!(notes.len(), 3);
    }

    #[test]
    fn names_and_slugs() {
        assert!(same("Volume Up", "volume_up"));
        assert!(same("vol-up", "VOL UP"));
        assert_eq!(slug("Living room TV!"), "living_room_tv");
        assert_eq!(slug("--"), "ir");
    }
}
