//! USB radio sticks plugged into this machine: Zigbee and Z-Wave coordinators.
//!
//! Linux names every USB serial device in `/dev/serial/by-id` after its maker, product and
//! serial number (`usb-ITead_Sonoff_Zigbee_3.0_USB_Dongle_Plus_ce8a...-if00-port0`). That name
//! stays the same whichever port the stick is in, so it's what Runewatt finds sticks by and
//! what it hands Zigbee2MQTT and Z-Wave JS. In Docker the host's `/dev` can be mounted at
//! `/host/dev` instead, which keeps the container's own `/dev` intact (docs/radios.md).

use serde::Serialize;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

/// Where `/dev` may be: the container's (or host's) own, and the host's mounted in Docker.
pub const DEV_DIRS: &[&str] = &["/dev", "/host/dev"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Zigbee,
    Zwave,
    /// A USB serial adapter we can't place (a CP2102N or CH340 alone says nothing).
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Radio {
    /// The stable path (`.../serial/by-id/usb-...`).
    pub path: String,
    /// The device it points at now (`/dev/ttyUSB0`).
    pub tty: String,
    pub kind: Kind,
    /// Maker and product, from the name.
    pub name: String,
    /// Zigbee2MQTT's `serial.adapter` for it, when the stick says which chip it has.
    pub adapter: Option<&'static str>,
    /// Runewatt may open it (read and write).
    pub usable: bool,
    /// The device's group id, for `group_add` when it isn't usable.
    pub gid: Option<u32>,
}

/// What this machine's sticks are, from their by-id name: (kind, Zigbee2MQTT adapter).
pub fn classify(by_id: &str) -> (Kind, Option<&'static str>) {
    let n = by_id.to_ascii_lowercase();
    let has = |k: &[&str]| k.iter().any(|k| n.contains(k));
    // The Nortek HUSBZB-1 is both: Z-Wave on interface 0, Zigbee on 1.
    if n.contains("hubz") {
        return if n.contains("-if01") { (Kind::Zigbee, Some("ember")) } else { (Kind::Zwave, None) };
    }
    if has(&["z-wave", "zwave", "zst10", "zst39", "0658_0200", "zwa-2", "z-stick", "uzb", "smartstick"]) {
        return (Kind::Zwave, None);
    }
    if has(&["conbee", "raspbee"]) {
        return (Kind::Zigbee, Some("deconz"));
    }
    if has(&["zigate"]) {
        return (Kind::Zigbee, Some("zigate"));
    }
    if has(&["skyconnect", "zbt-1", "zbt-2", "dongle_plus_v2", "dongle_max", "dongle_lite", "slzb-07_", "slzb-06m"]) {
        return (Kind::Zigbee, Some("ember"));
    }
    if has(&["cc2531", "cc2652", "cc1352", "zig-a-zig-ah", "slzb-07p", "dongle_plus", "tubeszb", "zigstar"]) {
        return (Kind::Zigbee, Some("zstack"));
    }
    if has(&["zigbee", "slzb", "sonoff"]) {
        return (Kind::Zigbee, None);
    }
    (Kind::Unknown, None)
}

/// "ITead Sonoff Zigbee 3.0 USB Dongle Plus" from `usb-ITead_Sonoff_Zigbee_3.0_USB_Dongle_Plus_ce8a...-if00-port0`.
pub fn pretty(by_id: &str) -> String {
    let s = by_id.strip_prefix("usb-").unwrap_or(by_id);
    let s = s.find("-if").map_or(s, |i| &s[..i]);
    let mut words: Vec<&str> = s.split('_').filter(|w| !w.is_empty()).collect();
    // The serial number: long, with digits, at the end.
    if words.len() > 1
        && let Some(last) = words.last()
        && last.len() >= 8
        && last.bytes().any(|b| b.is_ascii_digit())
    {
        words.pop();
    }
    let name = words.join(" ");
    if name.is_empty() { by_id.to_string() } else { name }
}

/// The sticks under each of `dev_dirs`; the first directory that has a stick wins for it.
pub fn scan(dev_dirs: &[&str]) -> Vec<Radio> {
    let mut out: Vec<Radio> = vec![];
    for dir in dev_dirs {
        let by_id = Path::new(dir).join("serial/by-id");
        let Ok(rd) = std::fs::read_dir(&by_id) else { continue };
        let mut names: Vec<String> = rd.flatten().filter_map(|e| e.file_name().into_string().ok()).collect();
        names.sort();
        for name in names {
            if out.iter().any(|r| r.path.ends_with(&format!("/{name}"))) {
                continue;
            }
            let path = by_id.join(&name);
            let tty = std::fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
            let (kind, adapter) = classify(&name);
            out.push(Radio {
                path: slash(&path),
                tty: slash(&tty),
                kind,
                name: pretty(&name),
                adapter,
                usable: usable(&tty),
                gid: gid(&tty),
            });
        }
    }
    out
}

fn slash(p: &Path) -> String {
    p.to_string_lossy().replace('\\', "/")
}

#[cfg(unix)]
fn gid(p: &Path) -> Option<u32> {
    use std::os::unix::fs::MetadataExt;
    std::fs::metadata(p).ok().map(|m| m.gid())
}

#[cfg(not(unix))]
fn gid(_p: &Path) -> Option<u32> {
    None
}

/// Whether this process may read and write `p`, without opening it (opening a serial port
/// can reset the stick, or upset whatever already has it open).
#[cfg(unix)]
#[allow(unsafe_code, reason = "access(2) has no std equivalent")]
fn usable(p: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    let Ok(c) = std::ffi::CString::new(p.as_os_str().as_bytes()) else { return false };
    // SAFETY: `c` is a valid NUL-terminated path that outlives the call.
    unsafe { libc::access(c.as_ptr(), libc::R_OK | libc::W_OK) == 0 }
}

#[cfg(not(unix))]
fn usable(_p: &Path) -> bool {
    false
}

/// Where Runewatt runs, for the advice the Radios page gives.
pub fn place() -> &'static str {
    if !cfg!(target_os = "linux") {
        "other"
    } else if Path::new("/.dockerenv").exists() || Path::new("/run/.containerenv").exists() {
        "container"
    } else if std::env::var_os("INVOCATION_ID").is_some() {
        "systemd"
    } else {
        "linux"
    }
}

/// `runewatt/radios/list`.
pub fn view() -> Value {
    let radios = scan(DEV_DIRS);
    // Some serial device directory exists at all: the stick list is worth believing.
    let sees_serial = DEV_DIRS.iter().any(|d| PathBuf::from(d).join("serial").is_dir());
    json!({ "radios": radios, "sees_serial": sees_serial, "place": place() })
}

/// The Zigbee stick to use: `path` if it's a Zigbee stick here, else the first one Runewatt may
/// open (or the first at all, so the error says why).
pub fn zigbee_stick(radios: &[Radio], path: Option<&str>) -> Result<Radio, String> {
    let zigbee = || radios.iter().filter(|r| r.kind != Kind::Zwave);
    if let Some(p) = path {
        return zigbee().find(|r| r.path == p).cloned().ok_or_else(|| format!("there's no Zigbee stick at {p}"));
    }
    radios
        .iter()
        .filter(|r| r.kind == Kind::Zigbee)
        .max_by_key(|r| r.usable)
        .cloned()
        .ok_or_else(|| "No Zigbee stick is plugged in".to_string())
}

/// The Z-Wave stick to use: `path` if it's a Z-Wave stick here, else the first one Runewatt
/// may open.
pub fn zwave_stick(radios: &[Radio], path: Option<&str>) -> Result<Radio, String> {
    if let Some(p) = path {
        return radios
            .iter()
            .filter(|r| r.kind != Kind::Zigbee)
            .find(|r| r.path == p)
            .cloned()
            .ok_or_else(|| format!("there's no Z-Wave stick at {p}"));
    }
    radios
        .iter()
        .filter(|r| r.kind == Kind::Zwave)
        .max_by_key(|r| r.usable)
        .cloned()
        .ok_or_else(|| "No Z-Wave stick is plugged in".to_string())
}

/// The sticks Zigbee2MQTT and Z-Wave JS run on while they're on, kept from `runewatt:serial`
/// plugins: a plugin opening one would take it from under them.
pub struct RadioSticks {
    pub zigbee: std::sync::Arc<crate::zigbee::Zigbee>,
    pub zwave: std::sync::Arc<crate::zwave::Zwave>,
}

impl runewatt_lan::ReservedPorts for RadioSticks {
    fn reserved(&self) -> Vec<(String, String)> {
        let zigbee = self.zigbee.stick_in_use().map(|s| (s, "Zigbee2MQTT".to_string()));
        let zwave = self.zwave.stick_in_use().map(|s| (s, "Z-Wave JS".to_string()));
        zigbee.into_iter().chain(zwave).collect()
    }
}

/// `runewatt/radios/*`: the sticks, and Zigbee2MQTT and Z-Wave JS UI run by Runewatt.
pub struct RadiosExt {
    pub zigbee: std::sync::Arc<crate::zigbee::Zigbee>,
    pub zwave: std::sync::Arc<crate::zwave::Zwave>,
}

impl runewatt_api::ext::WsExtension for RadiosExt {
    fn commands(&self) -> Vec<runewatt_api::ext::WsCommandSpec> {
        use runewatt_api::ext::WsCommandSpec;
        use runewatt_api::scope::Need;
        vec![
            WsCommandSpec::new(
                "runewatt/radios/list",
                Need::Admin,
                "Zigbee and Z-Wave USB sticks on this machine, what each is, whether Runewatt may use it, and how Zigbee and Z-Wave are doing",
            ),
            WsCommandSpec::new(
                "runewatt/radios/zigbee/start",
                Need::Admin,
                "Run Zigbee2MQTT for a Zigbee stick (path, or the first one found), downloading it first",
            ),
            WsCommandSpec::new("runewatt/radios/zigbee/stop", Need::Admin, "Stop Zigbee2MQTT; paired devices are kept"),
            WsCommandSpec::new(
                "runewatt/radios/zigbee/permit_join",
                Need::Admin,
                "Let new Zigbee devices join for seconds (up to 254; 0 stops it)",
            ),
            WsCommandSpec::new("runewatt/radios/zigbee/log", Need::Admin, "Zigbee2MQTT's recent output"),
            WsCommandSpec::new(
                "runewatt/radios/zwave/start",
                Need::Admin,
                "Run Z-Wave JS UI for a Z-Wave stick (path, or the first one found), downloading it first",
            ),
            WsCommandSpec::new(
                "runewatt/radios/zwave/stop",
                Need::Admin,
                "Stop Z-Wave JS UI; paired devices stay paired",
            ),
            WsCommandSpec::new(
                "runewatt/radios/zwave/add",
                Need::Admin,
                "Start adding a Z-Wave device (secure if it can be)",
            ),
            WsCommandSpec::new(
                "runewatt/radios/zwave/remove",
                Need::Admin,
                "Start removing a Z-Wave device (exclusion; also resets one paired with another hub)",
            ),
            WsCommandSpec::new("runewatt/radios/zwave/stop_pairing", Need::Admin, "Stop adding or removing a device"),
            WsCommandSpec::new(
                "runewatt/radios/zwave/grant",
                Need::Admin,
                "Grant a secure device being added these security classes (classes: from those it asked for)",
            ),
            WsCommandSpec::new(
                "runewatt/radios/zwave/pin",
                Need::Admin,
                "The 5-digit PIN of a secure device being added (pin), from its label or QR code",
            ),
            WsCommandSpec::new(
                "runewatt/radios/zwave/add_qr",
                Need::Admin,
                "Add a device by its QR code's text (code): an S2 code adds it now, a SmartStart code lists it to join when powered; returns the status with added: now | listed",
            ),
            WsCommandSpec::new("runewatt/radios/zwave/log", Need::Admin, "Z-Wave JS UI's recent output"),
            WsCommandSpec::new(
                "runewatt/radios/zigbee/ui",
                Need::Admin,
                "Retired: use POST /api/radios/zigbee/session over HTTPS",
            ),
            WsCommandSpec::new(
                "runewatt/radios/zwave/ui",
                Need::Admin,
                "Retired: use POST /api/radios/zwave/session over HTTPS",
            ),
        ]
    }

    fn command(&self, ty: &str, req: runewatt_api::ext::WsRequest) -> Option<runewatt_api::ext::WsFuture> {
        use futures::FutureExt;
        use runewatt_api::ext::WsError;
        let z = self.zigbee.clone();
        let w = self.zwave.clone();
        let fail = |e: anyhow::Error| WsError::new("unknown_error", format!("{e:#}"));
        match ty {
            "runewatt/radios/list" => Some(
                async move {
                    let mut v = tokio::task::spawn_blocking(view).await.unwrap_or(Value::Null);
                    v["zigbee"] = z.status();
                    v["zwave"] = w.status();
                    Ok(v)
                }
                .boxed(),
            ),
            "runewatt/radios/zigbee/start" => Some(
                async move {
                    let path = req.str("path").map(str::to_owned);
                    let radios = tokio::task::spawn_blocking(|| scan(DEV_DIRS)).await.unwrap_or_default();
                    let stick = zigbee_stick(&radios, path.as_deref()).map_err(WsError::invalid)?;
                    z.start(stick.path, stick.adapter.map(str::to_owned)).map_err(fail)?;
                    Ok(z.status())
                }
                .boxed(),
            ),
            "runewatt/radios/zigbee/stop" => Some(
                async move {
                    z.stop().map_err(fail)?;
                    Ok(z.status())
                }
                .boxed(),
            ),
            "runewatt/radios/zigbee/permit_join" => Some(
                async move {
                    let seconds =
                        req.msg.get("seconds").and_then(Value::as_u64).unwrap_or(crate::zigbee::MAX_PERMIT_JOIN);
                    z.permit_join(seconds).map_err(fail)?;
                    Ok(z.status())
                }
                .boxed(),
            ),
            "runewatt/radios/zigbee/log" => Some(async move { Ok(json!({ "lines": z.log() })) }.boxed()),
            "runewatt/radios/zwave/start" => Some(
                async move {
                    let path = req.str("path").map(str::to_owned);
                    let radios = tokio::task::spawn_blocking(|| scan(DEV_DIRS)).await.unwrap_or_default();
                    let stick = zwave_stick(&radios, path.as_deref()).map_err(WsError::invalid)?;
                    w.start(stick.path).map_err(fail)?;
                    Ok(w.status())
                }
                .boxed(),
            ),
            "runewatt/radios/zwave/stop" => Some(async move { w.stop().map(|()| w.status()).map_err(fail) }.boxed()),
            "runewatt/radios/zwave/add" => Some(async move { w.add().map(|()| w.status()).map_err(fail) }.boxed()),
            "runewatt/radios/zwave/remove" => {
                Some(async move { w.remove().map(|()| w.status()).map_err(fail) }.boxed())
            }
            "runewatt/radios/zwave/stop_pairing" => {
                Some(async move { w.stop_pairing().map(|()| w.status()).map_err(fail) }.boxed())
            }
            "runewatt/radios/zwave/grant" => Some(
                async move {
                    let classes: Vec<u8> = req
                        .msg
                        .get("classes")
                        .and_then(Value::as_array)
                        .ok_or_else(|| WsError::invalid("classes is required"))?
                        .iter()
                        .filter_map(|c| c.as_u64().and_then(|c| u8::try_from(c).ok()))
                        .collect();
                    w.grant(&classes).map_err(fail)?;
                    Ok(w.status())
                }
                .boxed(),
            ),
            "runewatt/radios/zwave/pin" => Some(
                async move {
                    let pin = req.str("pin").ok_or_else(|| WsError::invalid("pin is required"))?.to_owned();
                    w.pin(&pin).map_err(fail)?;
                    Ok(w.status())
                }
                .boxed(),
            ),
            "runewatt/radios/zwave/add_qr" => Some(
                async move {
                    let code = req.str("code").ok_or_else(|| WsError::invalid("code is required"))?.to_owned();
                    let added = w.add_qr(&code).map_err(fail)?;
                    let mut v = w.status();
                    v["added"] = json!(added);
                    Ok(v)
                }
                .boxed(),
            ),
            "runewatt/radios/zwave/log" => Some(async move { Ok(json!({ "lines": w.log() })) }.boxed()),
            "runewatt/radios/zigbee/ui" => {
                Some(
                    async move {
                        Err(WsError::invalid("Open the radio page using POST /api/radios/zigbee/session over HTTPS"))
                    }
                    .boxed(),
                )
            }
            "runewatt/radios/zwave/ui" => {
                Some(
                    async move {
                        Err(WsError::invalid("Open the radio page using POST /api/radios/zwave/session over HTTPS"))
                    }
                    .boxed(),
                )
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knows_common_sticks() {
        let cases = [
            (
                "usb-ITead_Sonoff_Zigbee_3.0_USB_Dongle_Plus_ce8aa0b1ad4bed11a4cf2b5e8b5f1234-if00-port0",
                Kind::Zigbee,
                Some("zstack"),
            ),
            ("usb-ITEAD_SONOFF_Zigbee_3.0_USB_Dongle_Plus_V2_20230601123456-if00", Kind::Zigbee, Some("ember")),
            ("usb-Nabu_Casa_SkyConnect_v1.0_3c6a8f0e1d2a-if00-port0", Kind::Zigbee, Some("ember")),
            ("usb-Nabu_Casa_ZBT-2_1C2D3E4F5A6B-if00", Kind::Zigbee, Some("ember")),
            ("usb-dresden_elektronik_ingenieurtechnik_GmbH_ConBee_II_DE2412345-if00", Kind::Zigbee, Some("deconz")),
            ("usb-SMLIGHT_SMLIGHT_SLZB-07_a4b5c6d7e8f9-if00-port0", Kind::Zigbee, Some("ember")),
            ("usb-Texas_Instruments_TI_CC2531_USB_CDC___0X00124B0018E1A2B3-if00", Kind::Zigbee, Some("zstack")),
            ("usb-Zooz_800_Z-Wave_Stick_533D004242-if00", Kind::Zwave, None),
            ("usb-Silicon_Labs_Zooz_ZST10_700_Z-Wave_Stick_0001-if00-port0", Kind::Zwave, None),
            ("usb-0658_0200-if00", Kind::Zwave, None),
            ("usb-Nabu_Casa_ZWA-2_80B54EE5E010-if00", Kind::Zwave, None),
            ("usb-Silicon_Labs_HubZ_Smart_Home_Controller_C1300B71-if00-port0", Kind::Zwave, None),
            ("usb-Silicon_Labs_HubZ_Smart_Home_Controller_C1300B71-if01-port0", Kind::Zigbee, Some("ember")),
            ("usb-Silicon_Labs_CP2102N_USB_to_UART_Bridge_Controller_7a3f5e2b-if00-port0", Kind::Unknown, None),
            ("usb-1a86_USB_Serial-if00-port0", Kind::Unknown, None),
        ];
        for (name, kind, adapter) in cases {
            assert_eq!(classify(name), (kind, adapter), "{name}");
        }
    }

    #[test]
    fn names_without_serial_numbers() {
        assert_eq!(
            pretty("usb-ITead_Sonoff_Zigbee_3.0_USB_Dongle_Plus_ce8aa0b1ad4bed11a4cf2b5e8b5f1234-if00-port0"),
            "ITead Sonoff Zigbee 3.0 USB Dongle Plus"
        );
        assert_eq!(pretty("usb-Zooz_800_Z-Wave_Stick_533D004242-if00"), "Zooz 800 Z-Wave Stick");
        assert_eq!(pretty("usb-0658_0200-if00"), "0658 0200");
    }

    #[test]
    fn picks_a_zigbee_stick() {
        let stick = |path: &str, kind, usable| Radio {
            path: path.into(),
            tty: String::new(),
            kind,
            name: String::new(),
            adapter: None,
            usable,
            gid: None,
        };
        let radios = [
            stick("/dev/serial/by-id/zwave", Kind::Zwave, true),
            stick("/dev/serial/by-id/blocked", Kind::Zigbee, false),
            stick("/dev/serial/by-id/ok", Kind::Zigbee, true),
            stick("/dev/serial/by-id/cp2102", Kind::Unknown, true),
        ];
        assert_eq!(zigbee_stick(&radios, None).unwrap().path, "/dev/serial/by-id/ok");
        assert_eq!(zigbee_stick(&radios, Some("/dev/serial/by-id/cp2102")).unwrap().path, "/dev/serial/by-id/cp2102");
        assert!(zigbee_stick(&radios, Some("/dev/serial/by-id/zwave")).is_err());
        assert!(zigbee_stick(&radios[..1], None).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn scans_by_id_links() {
        let dir = tempfile::tempdir().unwrap();
        let dev = dir.path();
        std::fs::create_dir_all(dev.join("serial/by-id")).unwrap();
        std::fs::write(dev.join("ttyUSB0"), b"").unwrap();
        std::fs::write(dev.join("ttyACM0"), b"").unwrap();
        std::os::unix::fs::symlink(
            "../../ttyUSB0",
            dev.join("serial/by-id/usb-ITead_Sonoff_Zigbee_3.0_USB_Dongle_Plus_ce8aa0b1-if00-port0"),
        )
        .unwrap();
        std::os::unix::fs::symlink("../../ttyACM0", dev.join("serial/by-id/usb-Zooz_800_Z-Wave_Stick_533D0042-if00"))
            .unwrap();
        let d = dev.to_str().unwrap();
        let found = scan(&[d, d]);
        assert_eq!(found.len(), 2, "{found:?}");
        assert_eq!((found[0].kind, found[1].kind), (Kind::Zigbee, Kind::Zwave));
        assert!(found[0].tty.ends_with("/ttyUSB0"));
        assert!(found[0].usable, "a file this test made is readable and writable");
    }
}
