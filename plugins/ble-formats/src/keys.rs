//! Bindkeys for devices that encrypt their readings, from the plugins' settings: a list of
//! devices, each with its address and bindkey, and the older text setting (one device per
//! line, `<address> <bindkey>`) that saved settings from before the list may still hold.

use crate::address;
use runewatt_plugin_sdk::prelude::*;
use serde::Deserialize;
use std::collections::BTreeMap;

/// One encrypted device in the list setting. Other fields (a name to tell entries apart)
/// are for the settings form only.
#[derive(Deserialize, Debug, Clone)]
pub struct Bindkey {
    pub address: String,
    pub bindkey: String,
}

/// Which bindkeys a plugin takes.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Keys {
    /// 32 hex digits only (BTHome).
    Full,
    /// 32 hex digits, or 24 for devices with the older MiBeacon encryption (Yeelight remotes
    /// and dimmers), made into the 16-byte key they use.
    WithOlder,
}

/// One device's address and bindkey, checked: the address as `AA:BB:CC:DD:EE:FF` and the
/// 16-byte key.
pub fn bindkey(address_text: &str, key: &str, keys: Keys) -> Result<(String, [u8; 16])> {
    let (a, k) = (address_text.trim(), key.trim());
    let a = address(a).ok_or_else(|| Error::invalid(format!("\"{a}\" isn't a Bluetooth address")))?;
    let lengths: &[usize] = if keys == Keys::WithOlder { &[24, 32] } else { &[32] };
    if !lengths.contains(&k.len()) || !k.chars().all(|c| c.is_ascii_hexdigit()) {
        match keys {
            Keys::WithOlder => bail!("the bindkey for {a} should be 32 hex digits (24 for older devices)"),
            Keys::Full => bail!("the bindkey for {a} should be 32 hex digits"),
        }
    }
    let bytes: Vec<u8> = (0..k.len() / 2).map(|i| u8::from_str_radix(&k[2 * i..2 * i + 2], 16).unwrap_or(0)).collect();
    let key: [u8; 16] = if bytes.len() == 12 {
        [&bytes[..6], &[0x8d, 0x3d, 0x3c, 0x97], &bytes[6..]].concat().try_into().expect("16 bytes")
    } else {
        bytes.try_into().expect("16 bytes")
    };
    Ok((a, key))
}

/// The older text setting: `<address> <bindkey>` (or `=` between them), one per line.
pub fn parse_lines(lines: &[String], keys: Keys) -> Result<BTreeMap<String, [u8; 16]>> {
    let mut out = BTreeMap::new();
    for line in lines.iter().flat_map(|l| l.lines()).map(str::trim).filter(|l| !l.is_empty()) {
        let mut parts = line.split(|c: char| c.is_whitespace() || c == '=').filter(|p| !p.is_empty());
        let (Some(a), Some(k), None) = (parts.next(), parts.next(), parts.next()) else {
            bail!("\"{line}\": write a device's address, a space and its bindkey");
        };
        let (a, key) = bindkey(a, k, keys)?;
        out.insert(a, key);
    }
    Ok(out)
}

/// Bindkeys in the older text form, with 24-digit keys for older devices too.
pub fn parse_keys(lines: &[String]) -> Result<BTreeMap<String, [u8; 16]>> {
    parse_lines(lines, Keys::WithOlder)
}

/// Every bindkey the settings give: the older text setting's and the list's together. The
/// list wins for an address in both.
pub fn bindkeys(older: &[String], list: &[Bindkey], keys: Keys) -> Result<BTreeMap<String, [u8; 16]>> {
    let mut out = parse_lines(older, keys)?;
    for d in list {
        let (a, key) = bindkey(&d.address, &d.bindkey, keys)?;
        out.insert(a, key);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const MAC: &str = "54:48:E6:8F:80:A5";
    const KEY: &str = "231d39c1d7cc1ab1aee224cd096db932";
    const OTHER: &str = "b853075158487ca39a5b5ea9b4f18f9c";

    fn entry(address: &str, bindkey: &str) -> Bindkey {
        Bindkey { address: address.into(), bindkey: bindkey.into() }
    }

    #[test]
    fn older_lines() {
        assert_eq!(address("54-48-e6-8f-80-a5").as_deref(), Some(MAC));
        assert_eq!(address("5448E68F80A5").as_deref(), Some(MAC));
        assert_eq!(address("54:48"), None);
        let k = parse_lines(&[format!("{MAC}={KEY}\n\n aa:bb:cc:dd:ee:ff  {KEY}")], Keys::Full).unwrap();
        assert_eq!(k.len(), 2);
        assert!(parse_lines(&[format!("{MAC} 1234")], Keys::Full).is_err());
        assert!(parse_lines(&["hello".into()], Keys::Full).is_err());
        // 24 digits only where older devices are heard.
        let short = format!("{MAC} b853075158487ca39a5b5ea9");
        assert!(parse_keys(std::slice::from_ref(&short)).is_ok());
        let e = parse_lines(&[short], Keys::Full).unwrap_err().to_string();
        assert!(e.contains("32 hex digits") && !e.contains("24"), "{e}");
    }

    #[test]
    fn the_list_and_older_lines_together() {
        let older = [format!("{MAC} {OTHER}"), format!("AA:BB:CC:DD:EE:FF {KEY}")];
        let list = [entry(" 54-48-e6-8f-80-a5 ", &format!(" {KEY} ")), entry("112233445566", OTHER)];
        let k = bindkeys(&older, &list, Keys::Full).unwrap();
        assert_eq!(k.keys().map(String::as_str).collect::<Vec<_>>(), ["11:22:33:44:55:66", MAC, "AA:BB:CC:DD:EE:FF"]);
        // The list wins for the same address.
        assert_eq!(k[MAC], bindkey(MAC, KEY, Keys::Full).unwrap().1);
        assert_eq!(bindkeys(&[], &list, Keys::Full).unwrap().len(), 2);
        assert_eq!(bindkeys(&older, &[], Keys::Full).unwrap().len(), 2);

        let e = bindkeys(&[], &[entry("54:48", KEY)], Keys::Full).unwrap_err().to_string();
        assert!(e.contains("isn't a Bluetooth address"), "{e}");
        let e = bindkeys(&[], &[entry(MAC, "1234")], Keys::WithOlder).unwrap_err().to_string();
        assert!(e.contains("24 for older"), "{e}");
    }
}
