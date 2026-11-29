//! `runewatt:ble@0.1.0` capability grammar.
//!
//! The `runewatt:ble` extension (wit/ble/v0.1.0) gives plugins host-mediated access to
//! Bluetooth Low Energy devices near the host's adapter. Every call is checked against one of
//! these grants:
//!
//! | capability                          | grants |
//! |-------------------------------------|--------|
//! | `ble:scan:service:<uuid>`           | advertisements that carry service data for, or list, the service `<uuid>` |
//! | `ble:scan:manufacturer:<company>`   | advertisements with manufacturer data from `<company>` (a Bluetooth SIG company id: `0x0969` or `2409`) |
//! | `ble:scan:name:<prefix>`            | advertisements whose local name starts with `<prefix>` |
//! | `ble:connect:<target>`              | GATT connections to `<target>`: `{discovered}` (devices whose advertisements the plugin was given) or `{config.<key>}` (addresses the user typed) |
//!
//! A plugin sees only the advertisements its scan grants match, so a plugin for one kind of
//! sensor never learns which phones, watches and headphones are nearby. `<uuid>` is a 16-bit
//! (`fcd2`), 32-bit or 128-bit UUID; it's kept in its full 128-bit lowercase form.

use std::fmt;

/// The extension id a manifest lists in `extensions` to use these capabilities.
pub const EXTENSION: &str = "runewatt:ble@0.1.0";
/// WIT package name (`runewatt:ble/ble@0.1.0`).
pub const WIT_PACKAGE: &str = "runewatt:ble";

const BASE_UUID_SUFFIX: &str = "-0000-1000-8000-00805f9b34fb";

/// A UUID in its full 128-bit lowercase form: `fcd2` -> `0000fcd2-0000-1000-8000-00805f9b34fb`.
pub fn full_uuid(s: &str) -> Option<String> {
    let s = s.trim().to_ascii_lowercase();
    let s = s.strip_prefix("0x").unwrap_or(&s);
    let hex = |t: &str| !t.is_empty() && t.chars().all(|c| c.is_ascii_hexdigit());
    match s.len() {
        4 | 8 if hex(s) => Some(format!("{s:0>8}{BASE_UUID_SUFFIX}")),
        36 => {
            let parts: Vec<&str> = s.split('-').collect();
            let lens: Vec<usize> = parts.iter().map(|p| p.len()).collect();
            (lens == [8, 4, 4, 4, 12] && parts.iter().all(|p| hex(p))).then(|| s.to_string())
        }
        32 if hex(s) => Some(format!("{}-{}-{}-{}-{}", &s[..8], &s[8..12], &s[12..16], &s[16..20], &s[20..])),
        _ => None,
    }
}

/// The short form of a UUID on the Bluetooth base (`fcd2`), or the full one.
pub fn short_uuid(full: &str) -> String {
    match full.strip_suffix(BASE_UUID_SUFFIX) {
        Some(head) if head.starts_with("0000") => head[4..].to_string(),
        Some(head) => head.to_string(),
        None => full.to_string(),
    }
}

/// A Bluetooth device address, `AA:BB:CC:DD:EE:FF` (uppercase).
pub fn normalize_address(s: &str) -> Option<String> {
    let s = s.trim().to_ascii_uppercase().replace('-', ":");
    let parts: Vec<&str> = s.split(':').collect();
    (parts.len() == 6 && parts.iter().all(|p| p.len() == 2 && p.chars().all(|c| c.is_ascii_hexdigit()))).then_some(s)
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum BleCapability {
    /// A full 128-bit service UUID.
    ScanService(String),
    ScanManufacturer(u16),
    ScanName(String),
    Connect(BleTarget),
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum BleTarget {
    Config(String),
    Discovered,
}

/// What an advertisement carries, for matching against scan grants.
pub struct AdView<'a> {
    pub name: Option<&'a str>,
    pub company_ids: &'a [u16],
    /// Full 128-bit lowercase UUIDs, from service data and the service list.
    pub services: &'a [String],
}

impl BleCapability {
    /// Parse the part after `ble:`.
    pub fn parse(rest: &str) -> Result<Self, String> {
        let bad = || format!("unknown capability \"ble:{rest}\"");
        if let Some(arg) = rest.strip_prefix("scan:service:") {
            return full_uuid(arg)
                .map(BleCapability::ScanService)
                .ok_or_else(|| format!("ble:scan:service needs a UUID (fcd2, or 128-bit), not \"{arg}\""));
        }
        if let Some(arg) = rest.strip_prefix("scan:manufacturer:") {
            let id = match arg.strip_prefix("0x").or_else(|| arg.strip_prefix("0X")) {
                Some(h) => u16::from_str_radix(h, 16).ok(),
                None => arg.parse().ok(),
            };
            return id
                .map(BleCapability::ScanManufacturer)
                .ok_or_else(|| format!("ble:scan:manufacturer needs a company id (0x0969 or 2409), not \"{arg}\""));
        }
        if let Some(arg) = rest.strip_prefix("scan:name:") {
            if arg.is_empty() || arg.len() > 32 || arg.chars().any(char::is_control) {
                return Err("ble:scan:name needs a name prefix of 1 to 32 characters".into());
            }
            return Ok(BleCapability::ScanName(arg.into()));
        }
        if let Some(arg) = rest.strip_prefix("connect:") {
            if arg == "{discovered}" {
                return Ok(BleCapability::Connect(BleTarget::Discovered));
            }
            let key = arg.strip_prefix("{config.").and_then(|k| k.strip_suffix('}'));
            return match key {
                Some(k)
                    if !k.is_empty() && k.len() <= 64 && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') =>
                {
                    Ok(BleCapability::Connect(BleTarget::Config(k.into())))
                }
                _ => Err("ble:connect needs {discovered} or {config.<key>}".into()),
            };
        }
        Err(bad())
    }

    pub fn kind(&self) -> &'static str {
        match self {
            BleCapability::ScanService(_) => "ble:scan:service",
            BleCapability::ScanManufacturer(_) => "ble:scan:manufacturer",
            BleCapability::ScanName(_) => "ble:scan:name",
            BleCapability::Connect(_) => "ble:connect",
        }
    }

    pub fn describe(&self) -> String {
        match self {
            BleCapability::ScanService(u) => {
                format!("Hear Bluetooth devices nearby that announce the {} service", short_uuid(u))
            }
            BleCapability::ScanManufacturer(c) => {
                format!("Hear Bluetooth devices nearby made by company {c:#06x}")
            }
            BleCapability::ScanName(n) => format!("Hear Bluetooth devices nearby whose names start with \"{n}\""),
            BleCapability::Connect(BleTarget::Discovered) => {
                "Connect to and control the Bluetooth devices it finds".into()
            }
            BleCapability::Connect(BleTarget::Config(k)) => {
                format!("Connect to and control the Bluetooth devices whose addresses you enter in \"{k}\"")
            }
        }
    }

    pub fn risk(&self) -> crate::capability::Risk {
        use crate::capability::Risk;
        match self {
            BleCapability::Connect(_) => Risk::Review,
            _ => Risk::Low,
        }
    }

    /// Whether this scan grant lets a plugin see an advertisement.
    pub fn admits(&self, ad: &AdView<'_>) -> bool {
        match self {
            BleCapability::ScanService(u) => ad.services.iter().any(|s| s == u),
            BleCapability::ScanManufacturer(c) => ad.company_ids.contains(c),
            BleCapability::ScanName(p) => ad.name.is_some_and(|n| n.starts_with(p.as_str())),
            BleCapability::Connect(_) => false,
        }
    }
}

impl fmt::Display for BleCapability {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            BleCapability::ScanService(u) => write!(f, "ble:scan:service:{}", short_uuid(u)),
            BleCapability::ScanManufacturer(c) => write!(f, "ble:scan:manufacturer:{c:#06x}"),
            BleCapability::ScanName(n) => write!(f, "ble:scan:name:{n}"),
            BleCapability::Connect(BleTarget::Discovered) => write!(f, "ble:connect:{{discovered}}"),
            BleCapability::Connect(BleTarget::Config(k)) => write!(f, "ble:connect:{{config.{k}}}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::capability::Risk;

    #[test]
    fn uuids() {
        assert_eq!(full_uuid("FCD2").unwrap(), "0000fcd2-0000-1000-8000-00805f9b34fb");
        assert_eq!(full_uuid("0xfcd2").unwrap(), "0000fcd2-0000-1000-8000-00805f9b34fb");
        let long = "cba20d00-224d-11e6-9fb8-0002a5d5c51b";
        assert_eq!(full_uuid(&long.to_uppercase()).unwrap(), long);
        assert_eq!(full_uuid("cba20d00224d11e69fb80002a5d5c51b").unwrap(), long);
        assert!(full_uuid("xyz").is_none() && full_uuid("123").is_none());
        assert_eq!(short_uuid("0000fcd2-0000-1000-8000-00805f9b34fb"), "fcd2");
        assert_eq!(short_uuid(long), long);
        assert_eq!(normalize_address("a4:c1:38:0a:1b:2c").unwrap(), "A4:C1:38:0A:1B:2C");
        assert!(normalize_address("a4:c1:38:0a:1b").is_none());
    }

    #[test]
    fn grammar() {
        let p = BleCapability::parse;
        assert_eq!(p("scan:service:fcd2").unwrap(), BleCapability::ScanService(full_uuid("fcd2").unwrap()));
        assert_eq!(p("scan:manufacturer:0x0969").unwrap(), BleCapability::ScanManufacturer(0x0969));
        assert_eq!(p("scan:manufacturer:2409").unwrap(), BleCapability::ScanManufacturer(0x0969));
        assert_eq!(p("scan:name:GVH5").unwrap(), BleCapability::ScanName("GVH5".into()));
        assert_eq!(p("connect:{discovered}").unwrap(), BleCapability::Connect(BleTarget::Discovered));
        assert_eq!(p("connect:{config.address}").unwrap(), BleCapability::Connect(BleTarget::Config("address".into())));
        for bad in ["scan:service:zz", "scan:manufacturer:0x10000", "scan:name:", "connect:AA:BB", "listen:x"] {
            assert!(p(bad).is_err(), "{bad}");
        }
        for s in
            ["ble:scan:service:fcd2", "ble:scan:manufacturer:0x0969", "ble:scan:name:GVH5", "ble:connect:{discovered}"]
        {
            assert_eq!(p(&s[4..]).unwrap().to_string(), s);
        }
        assert_eq!(p("scan:service:fcd2").unwrap().risk(), Risk::Low);
        assert_eq!(p("connect:{discovered}").unwrap().risk(), Risk::Review);
    }

    #[test]
    fn scan_grants_admit_only_their_advertisements() {
        let services = vec![full_uuid("fcd2").unwrap()];
        let ad = AdView { name: Some("GVH5075_1A2B"), company_ids: &[0xec88], services: &services };
        assert!(BleCapability::parse("scan:service:fcd2").unwrap().admits(&ad));
        assert!(BleCapability::parse("scan:manufacturer:0xec88").unwrap().admits(&ad));
        assert!(BleCapability::parse("scan:name:GVH5").unwrap().admits(&ad));
        assert!(!BleCapability::parse("scan:name:LYWSD").unwrap().admits(&ad));
        assert!(!BleCapability::parse("scan:manufacturer:0x0969").unwrap().admits(&ad));
        assert!(!BleCapability::parse("connect:{discovered}").unwrap().admits(&ad));
    }
}
