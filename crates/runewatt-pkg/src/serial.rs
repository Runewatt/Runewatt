//! `runewatt:serial@0.1.0` capability grammar.
//!
//! The `runewatt:serial` extension (wit/serial/v0.1.0) gives plugins host-mediated access to
//! serial ports: USB sticks (EnOcean, Insteon, a modem), RS-485 and RS-232 adapters. Every
//! open is checked against one of these grants:
//!
//! | capability                        | grants |
//! |-----------------------------------|--------|
//! | `dev:serial:usb:<vid>:<pid>`      | any serial port whose USB vendor and product ids are `<vid>:<pid>` (4 hex digits each) |
//! | `dev:serial:{config.<key>}`       | the port whose path the user typed into that config field |
//!
//! A plugin never sees or opens other ports. The host also refuses ports another plugin has
//! open, and the sticks Runewatt runs its own radios on (Zigbee, Z-Wave).

use std::fmt;

/// The extension id a manifest lists in `extensions` to use these capabilities.
pub const EXTENSION: &str = "runewatt:serial@0.1.0";
/// WIT package name (`runewatt:serial/serial@0.1.0`).
pub const WIT_PACKAGE: &str = "runewatt:serial";
/// The prefix every serial capability starts with.
pub const PREFIX: &str = "dev:serial:";

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum SerialCapability {
    /// Ports on a USB device with these vendor and product ids.
    Usb { vid: u16, pid: u16 },
    /// The port at the path the user typed into this config field.
    Config(String),
}

/// `0403:6001` -> (0x0403, 0x6001); exactly 4 hex digits each.
pub fn parse_usb_ids(s: &str) -> Option<(u16, u16)> {
    let (v, p) = s.split_once(':')?;
    let id = |t: &str| {
        (t.len() == 4 && t.chars().all(|c| c.is_ascii_hexdigit())).then(|| u16::from_str_radix(t, 16).ok()).flatten()
    };
    Some((id(v)?, id(p)?))
}

impl SerialCapability {
    /// Parse the part after `dev:serial:`.
    pub fn parse(rest: &str) -> Result<Self, String> {
        if let Some(ids) = rest.strip_prefix("usb:") {
            return parse_usb_ids(ids).map(|(vid, pid)| SerialCapability::Usb { vid, pid }).ok_or_else(|| {
                format!(
                    "dev:serial:usb needs a USB vendor and product id, 4 hex digits each (0403:6001), not \"{ids}\""
                )
            });
        }
        let key = rest.strip_prefix("{config.").and_then(|k| k.strip_suffix('}'));
        match key {
            Some(k) if !k.is_empty() && k.len() <= 64 && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') => {
                Ok(SerialCapability::Config(k.into()))
            }
            _ => Err(format!("dev:serial needs usb:<vid>:<pid> or {{config.<key>}}, not \"{rest}\"")),
        }
    }

    /// The kind the web app's copy and risk are keyed by.
    pub fn kind(&self) -> &'static str {
        "dev:serial"
    }

    /// The argument after the kind: `usb:0403:6001` or `{config.port}`.
    pub fn scope(&self) -> String {
        match self {
            SerialCapability::Usb { vid, pid } => format!("usb:{vid:04x}:{pid:04x}"),
            SerialCapability::Config(k) => format!("{{config.{k}}}"),
        }
    }

    pub fn describe(&self) -> String {
        match self {
            SerialCapability::Usb { vid, pid } => {
                format!("Use the serial port of the USB device with ids {vid:04x}:{pid:04x}")
            }
            SerialCapability::Config(k) => format!("Use the serial port you enter in \"{k}\""),
        }
    }

    pub fn risk(&self) -> crate::capability::Risk {
        crate::capability::Risk::Review
    }

    /// Whether this grant admits a port with these USB ids (none: not a USB port) whose path
    /// is the same device as `config_has(key)` says.
    pub fn admits(&self, ids: Option<(u16, u16)>, config_has: impl Fn(&str) -> bool) -> bool {
        match self {
            SerialCapability::Usb { vid, pid } => ids == Some((*vid, *pid)),
            SerialCapability::Config(k) => config_has(k),
        }
    }
}

impl fmt::Display for SerialCapability {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{PREFIX}{}", self.scope())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::capability::{Capability, Risk};

    #[test]
    fn grammar() {
        let p = SerialCapability::parse;
        assert_eq!(p("usb:0403:6001").unwrap(), SerialCapability::Usb { vid: 0x0403, pid: 0x6001 });
        assert_eq!(p("usb:10C4:EA60").unwrap(), SerialCapability::Usb { vid: 0x10c4, pid: 0xea60 });
        assert_eq!(p("{config.port}").unwrap(), SerialCapability::Config("port".into()));
        for bad in [
            "usb:403:6001",
            "usb:0403:60011",
            "usb:0403",
            "usb:04g3:6001",
            "usb:0x03:6001",
            "/dev/ttyUSB0",
            "{config.}",
            "{config.a-b}",
            "{discovered}",
            "",
        ] {
            assert!(p(bad).is_err(), "{bad}");
        }
        for s in ["dev:serial:usb:0403:6001", "dev:serial:{config.port}"] {
            let c: Capability = s.parse().unwrap();
            assert_eq!(c.to_string(), s);
            assert_eq!(c.risk(), Risk::Review);
            assert_eq!(c.extension(), Some(EXTENSION));
        }
        assert_eq!(p("usb:10C4:EA60").unwrap().to_string(), "dev:serial:usb:10c4:ea60");
        assert!("dev:serial:usb:0403".parse::<Capability>().is_err());
        assert!("dev:usb:0403:6001".parse::<Capability>().is_err());
    }

    #[test]
    fn grants_admit_only_their_ports() {
        let usb = SerialCapability::parse("usb:0403:6001").unwrap();
        assert!(usb.admits(Some((0x0403, 0x6001)), |_| false));
        assert!(!usb.admits(Some((0x0403, 0x6015)), |_| true));
        assert!(!usb.admits(None, |_| true));
        let cfg = SerialCapability::parse("{config.port}").unwrap();
        assert!(cfg.admits(None, |k| k == "port"));
        assert!(!cfg.admits(Some((0x0403, 0x6001)), |k| k == "other"));
        assert_eq!(cfg.describe(), "Use the serial port you enter in \"port\"");
        assert_eq!(usb.describe(), "Use the serial port of the USB device with ids 0403:6001");
    }
}
