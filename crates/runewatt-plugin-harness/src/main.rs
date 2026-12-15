//! runewatt-harness CLI.
//!
//!   runewatt-harness list
//!   runewatt-harness inspect <plugin>
//!   runewatt-harness run <plugin> --config cfg.json          # real devices (live network + clock)
//!   runewatt-harness run <plugin> --config-json '{"host":"192.168.1.50"}'
//!   runewatt-harness run <plugin> --demo                     # built-in fake device, virtual clock
//!   runewatt-harness settings                                # network settings for `run`
//!   runewatt-harness settings set advertise_ip 192.168.1.20
//!   runewatt-harness settings reset advertise_ip
//!
//! Inside `run`, type `help`. Plugin storage (pairing keys, tokens) is kept in
//! .runewatt-harness/<plugin>.storage.json so it survives between runs.
//!
//! Network settings for live runs (gateways, extra LAN hosts, the mDNS announce address, ...)
//! are saved in .runewatt-harness/settings.json by `settings set`; the same flags given to `run`
//! (`--advertise-ip 192.168.1.20`) apply to that run only.

use anyhow::{Context, Result, bail};
use runewatt_harness::fakes;
use runewatt_harness::*;
use std::io::BufRead;
use std::sync::mpsc;
use std::time::Duration;

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("list") => list(),
        Some("inspect") => inspect(args.get(1).context("usage: inspect <plugin>")?),
        Some("run") => run(&args[1..]),
        Some("settings") => settings(&args[1..]),
        _ => {
            eprintln!(
                "usage: runewatt-harness <list | inspect <plugin> | run <plugin> [--config f.json | --config-json JSON] [--demo] [settings flags] | settings [set <key> <value> | reset <key>]>"
            );
            std::process::exit(2)
        }
    }
}

/// The settings `run` uses against real devices: (key, what it does).
const SETTINGS: &[(&str, &str)] = &[
    ("gateways", "your router's addresses, besides the detected ones (comma-separated)"),
    ("self_ips", "this machine's addresses, besides the detected ones; never reachable (comma-separated)"),
    ("extra_lan", "host names or addresses to treat as LAN although they aren't private (comma-separated)"),
    ("listen_base", "first port plugin listeners get (default 21070)"),
    ("advertise_ip", "address announced over mDNS instead of this machine's own"),
    (
        "allow_self",
        "true: plugins may reach this machine, for stand-in devices running on it (the real host never allows this)",
    ),
];

/// Set one setting from text.
fn set_setting(s: &mut HarnessSettings, key: &str, value: &str) -> Result<()> {
    let list = || value.split(',').map(str::trim).filter(|x| !x.is_empty());
    let ips =
        || list().map(|x| x.parse().with_context(|| format!("{x:?} isn't an IP address"))).collect::<Result<Vec<_>>>();
    match key {
        "gateways" => s.gateways = ips()?,
        "self_ips" => s.self_ips = ips()?,
        "extra_lan" => s.extra_lan = list().map(String::from).collect(),
        "listen_base" => s.listen_base = Some(value.parse().context("listen_base is a port number")?),
        "advertise_ip" => {
            s.advertise_ip = Some(value.parse().with_context(|| format!("{value:?} isn't an IP address"))?);
        }
        "allow_self" => s.allow_self = value.parse().context("allow_self is true or false")?,
        other => bail!("unknown setting {other}; `runewatt-harness settings` lists them"),
    }
    Ok(())
}

fn settings(args: &[String]) -> Result<()> {
    let mut s = HarnessSettings::load()?;
    match (args.first().map(String::as_str), args.get(1), args.get(2)) {
        (None, ..) => {
            let v = serde_json::to_value(&s)?;
            println!("{}\n", HarnessSettings::path().display());
            for (k, help) in SETTINGS {
                let cur = match &v[k] {
                    Value::Null => "-".to_string(),
                    Value::Array(a) if a.is_empty() => "-".to_string(),
                    Value::Array(a) => a
                        .iter()
                        .map(|x| x.as_str().map(String::from).unwrap_or_else(|| x.to_string()))
                        .collect::<Vec<_>>()
                        .join(","),
                    Value::String(x) => x.clone(),
                    x => x.to_string(),
                };
                println!("{k:<13} {cur:<24} {help}");
            }
            return Ok(());
        }
        (Some("set"), Some(k), Some(v)) => set_setting(&mut s, k, v)?,
        (Some("reset"), Some(k), None) => {
            let mut d = serde_json::to_value(&s)?;
            if !SETTINGS.iter().any(|(x, _)| x == k) {
                bail!("unknown setting {k}; `runewatt-harness settings` lists them");
            }
            d[k.as_str()] = serde_json::to_value(HarnessSettings::default())?[k.as_str()].clone();
            s = serde_json::from_value(d)?;
        }
        _ => bail!("usage: settings | settings set <key> <value> | settings reset <key>"),
    }
    s.save()?;
    println!("saved {}", HarnessSettings::path().display());
    Ok(())
}

fn plugin_names() -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(repo_root().join("plugins"))
        .map(|d| {
            d.filter_map(std::result::Result::ok)
                .filter(|e| e.path().join("pkg/runewatt-plugin.json").exists())
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    v.sort();
    v
}

fn list() -> Result<()> {
    for n in plugin_names() {
        let m = load_manifest(&n)?;
        let lan = match (m.has_extension(runewatt_lan::EXTENSION), m.has_extension(runewatt_lan::UDP_EXTENSION)) {
            (true, true) => "lan+udp",
            (true, false) => "lan",
            (false, true) => "udp",
            (false, false) => "-",
        };
        println!("{n:<22} {:<28} {:<8} {lan}", m.name, m.version);
    }
    Ok(())
}

fn inspect(name: &str) -> Result<()> {
    let m = load_manifest(name)?;
    println!("{} {} ({})\n{}\n", m.name, m.version, m.id, m.description);
    println!("api: {}  extensions: {:?}  domains: {:?}", m.api, m.extensions, m.domains);
    println!("capabilities:");
    for c in &m.capabilities {
        println!("  {:<48} {}", c.capability, c.reason);
    }
    if !m.network.allow.is_empty() {
        println!("network.allow: {:?}", m.network.allow);
    }
    println!("config schema: {}", serde_json::to_string_pretty(&m.config_schema)?);
    // Build without init to list component imports.
    let mut cfg = serde_json::Map::new();
    for k in m
        .config_schema
        .as_ref()
        .and_then(|s| s.get("required"))
        .and_then(|r| r.as_array())
        .into_iter()
        .flatten()
        .filter_map(|v| v.as_str())
    {
        cfg.insert(k.into(), json!("192.168.1.10"));
    }
    let h = Harness::new(name).config(Value::Object(cfg)).build()?;
    println!("\ncomponent imports:");
    for i in h.imports().iter().filter(|i| i.starts_with("runewatt:")) {
        println!("  {i}");
    }
    println!("loads without the LAN extension: {}", h.core_only());
    Ok(())
}

/// Built-in fake devices so `run <plugin> --demo` works without hardware.
fn demo(name: &str) -> Result<(Value, FakeNet)> {
    Ok(match name {
        "jvc-projector" => {
            let p = fakes::jvc::Projector::new();
            (json!({ "host": "192.168.1.50" }), FakeNet::new().tcp("192.168.1.50", 20554, p.factory()))
        }
        "iaqualink" => {
            let c = fakes::iaqualink::Cloud::new();
            let mut n = FakeNet::new();
            for h in fakes::iaqualink::HOSTS {
                n = n.http(h, c.clone());
            }
            (json!({ "email": "nick@example.com", "password": "hunter2" }), n)
        }
        "hue" => {
            let b = fakes::hue::Bridge::new();
            b.press_link_button();
            let n = FakeNet::new().http("192.168.1.30", b).mdns(MdnsService {
                instance_name: "Hue Bridge (demo)".into(),
                service_type: "_hue._tcp.local.".into(),
                hostname: "hue.local.".into(),
                addresses: vec!["192.168.1.30".into()],
                port: 443,
                txt: vec![],
            });
            println!("demo: link button is pressed; run `call hue.pair` first");
            (json!({}), n)
        }
        "ecobee" => {
            let e = fakes::ecobee::Ecobee::new();
            (
                json!({ "username": "nick@example.com", "password": "pa55word" }),
                FakeNet::new().http("auth.ecobee.com", e.clone()).http("api.ecobee.com", e),
            )
        }
        "wiz" => {
            use fakes::wiz::{Bulb, PORT};
            let (c, w) = (Bulb::rgb("a8bb5006033d"), Bulb::tunable("a8bb50e1f2a4"));
            (json!({}), FakeNet::new().udp("192.168.1.40", PORT, c.device()).udp("192.168.1.41", PORT, w.device()))
        }
        "govee" => {
            use fakes::govee::Light;
            let (a, b) = (
                Light::strip("192.168.1.70", "1F:80:C5:32:32:36:72:4E"),
                Light::strip("192.168.1.71", "AA:BB:CC:DD:EE:FF:00:11"),
            );
            (json!({}), b.register(a.register(FakeNet::new())))
        }
        "awair" => {
            use fakes::awair::Monitor;
            let (a, b) = (Monitor::element(5366), Monitor::omni(812));
            let n = FakeNet::new().http("192.168.1.80", a.clone()).http("192.168.1.81", b.clone());
            (json!({}), n.mdns(a.mdns("192.168.1.80")).mdns(b.mdns("192.168.1.81")))
        }
        "bacnet" => {
            use fakes::bacnet::{ANALOG_INPUT, BINARY_OUTPUT, Device, PORT, Site};
            let d = Device::new(1001, "AHU-1").analog(ANALOG_INPUT, 1, "Supply air temperature", 13.5, 62).binary(
                BINARY_OUTPUT,
                1,
                "Supply fan",
                true,
            );
            (json!({}), FakeNet::new().udp_replying_to("192.168.1.80", PORT, PORT, Site(vec![d]).responder()))
        }
        "shelly" => {
            use fakes::shelly::Device;
            let (a, b) = (Device::plus_1pm(1), Device::plus_2pm_cover(2));
            let n = FakeNet::new().http("192.168.1.120", a.clone()).http("192.168.1.121", b.clone());
            (json!({}), n.mdns(a.mdns("192.168.1.120")).mdns(b.mdns("192.168.1.121")))
        }
        "modbus" => {
            use fakes::modbus::Server;
            let n = FakeNet::new().tcp_with("192.168.1.150", 502, Server::fronius(1).factory());
            (json!({ "hosts": ["192.168.1.150"] }), n)
        }
        "nanoleaf" => {
            use fakes::nanoleaf::Panel;
            let p = Panel::canvas(1);
            p.hold_button();
            (json!({}), FakeNet::new().http("192.168.1.40", p.clone()).mdns(p.mdns("192.168.1.40")))
        }
        "onvif" => {
            use fakes::onvif::Camera;
            let c = Camera::ptz("DS-2DE2A404IW20221122");
            (
                json!({ "hosts": ["192.168.1.60"], "username": "admin", "password": "pa55word" }),
                FakeNet::new().http("192.168.1.60", c),
            )
        }
        "musiccast" => {
            use fakes::musiccast::Receiver;
            let r = Receiver::new("Living Room", "AC44F2A1B2C3");
            (json!({}), FakeNet::new().http("192.168.1.70", r.clone()).ssdp(r.ssdp("192.168.1.70")))
        }
        "bravia" => {
            let tv = fakes::bravia::Tv::new("KD-55X85J", "4012345", "1234");
            (json!({ "psk": "1234" }), FakeNet::new().http("192.168.1.70", tv.clone()).ssdp(tv.ssdp("192.168.1.70")))
        }
        "heos" => {
            let sys = fakes::heos::Heos::new();
            let n = sys.register(FakeNet::new(), "192.168.1.80").ssdp(fakes::heos::Heos::ssdp("192.168.1.80"));
            (json!({ "username": "me@example.com", "password": "secret&=pw" }), n)
        }
        "google-cast" => {
            use fakes::google_cast::Cast;
            let (tv, speaker) = (Cast::playing(), Cast::new());
            let n = tv.register(FakeNet::new(), "192.168.1.50", 8009).mdns(Cast::mdns(
                "192.168.1.50",
                8009,
                "4f1c2a9e7b3d",
                "Living Room TV",
                "Chromecast",
                4101,
            ));
            let n = speaker.register(n, "192.168.1.51", 8009).mdns(Cast::mdns(
                "192.168.1.51",
                8009,
                "77aa01bc23de",
                "Kitchen speaker",
                "Google Nest Mini",
                2052,
            ));
            (json!({}), n)
        }
        "apple-tv" => {
            let tv = fakes::apple_tv::AppleTv::new("Living Room");
            println!("demo: `call apple_tv.start_pairing`, then the PIN from the log as `pin` in a new config");
            let shown = tv.clone();
            std::thread::spawn(move || {
                loop {
                    std::thread::sleep(Duration::from_millis(500));
                    if let Some(pin) = shown.state().shown_pin.clone() {
                        println!("demo: the Apple TV shows the PIN {pin}");
                        while shown.state().shown_pin.is_some() {
                            std::thread::sleep(Duration::from_millis(500));
                        }
                    }
                }
            });
            (json!({}), tv.register(FakeNet::new(), "192.168.1.90", 49153))
        }
        "webos" => {
            use fakes::webos::{Prompt, Tv};
            let tv = Tv::new("192.168.1.75", "OLED65C1PUB", "a8:23:fe:12:34:56", Prompt::Accept);
            (json!({ "mac": "a8:23:fe:12:34:56" }), tv.register(FakeNet::new()))
        }
        "tuya" => {
            use fakes::tuya::Device;
            let d = Device::new(
                "192.168.1.40",
                "bf1234567890abcdef",
                "0123456789abcdef",
                "3.4",
                json!({ "1": true, "2": 0 }),
            );
            let config = json!({
                "hosts": ["192.168.1.40"],
                "devices": ["192.168.1.40 | bf1234567890abcdef | 0123456789abcdef | Desk lamp"],
            });
            (config, d.register(FakeNet::new()))
        }
        "roku" => {
            use fakes::roku::Device;
            let (tv, stick) =
                (Device::new("Living Room TV", "X00400ABCDEF", true), Device::new("Bedroom", "YN00AA112233", false));
            let n = FakeNet::new().http("192.168.1.60", tv.clone()).http("192.168.1.61", stick.clone());
            (json!({}), n.ssdp(tv.ssdp("192.168.1.60")).ssdp(stick.ssdp("192.168.1.61")))
        }
        "wled" => {
            use fakes::wled::Controller;
            let (a, b) =
                (Controller::new("Desk strip", "a8032a1b2c3d", false), Controller::new("Shelf", "a8032a4e5f60", true));
            let n = FakeNet::new().http("192.168.1.90", a.clone()).http("192.168.1.91", b.clone());
            (json!({}), n.mdns(a.mdns("192.168.1.90")).mdns(b.mdns("192.168.1.91")))
        }
        "yeelight" => {
            use fakes::yeelight::Bulb;
            let (c, w) = (
                Bulb::color("192.168.1.80", "0x000000000015243f").named("Desk"),
                Bulb::white("192.168.1.81", "0x0000000000abcdef"),
            );
            (json!({}), w.register(c.register(FakeNet::new())))
        }
        // Their devices are on the fake air instead (see `run`).
        "bthome" | "switchbot" | "ble-sensors" => (json!({}), FakeNet::new()),
        "knx" => {
            use fakes::knx::{Gateway, PORT, Val, dpt9};
            let g = Gateway::new();
            g.set("1/0/2", Val::Small(1)).set("3/0/1", dpt9(21.5)).link("1/0/1", "1/0/2");
            (
                json!({ "host": "192.168.1.30", "entities": [
                    "light | Kitchen | 1/0/1 | state=1/0/2",
                    "sensor | Living room | 3/0/1 | type=temperature",
                ] }),
                FakeNet::new().udp("192.168.1.30", PORT, g.device()),
            )
        }
        "lifx" => {
            use fakes::lifx::{Bulb, PORT};
            let (c, w) = (Bulb::color("d073d5112233", "Kitchen"), Bulb::white("d073d5445566", "Hall"));
            (json!({}), FakeNet::new().udp("192.168.1.50", PORT, c.device()).udp("192.168.1.51", PORT, w.device()))
        }
        "powerview" => {
            let h = fakes::powerview::Hub::new(3);
            (json!({ "host": "powerview-g3.local" }), FakeNet::new().http("powerview-g3.local", h))
        }
        "redfish" => {
            let b = fakes::redfish::Bmc::supermicro();
            let config = json!({ "hosts": ["192.168.0.127"], "username": "ADMIN", "password": "secret" });
            (config, FakeNet::new().http("192.168.0.127", b))
        }
        "sonos" => {
            let a = fakes::sonos::Player::new("192.168.1.21", "Living Room", "RINCON_DEMO1").playing(
                "Teardrop",
                "Massive Attack",
                "Mezzanine",
            );
            let b = fakes::sonos::Player::new("192.168.1.22", "Kitchen", "RINCON_DEMO2");
            (
                json!({}),
                FakeNet::new()
                    .http("192.168.1.21", a.clone())
                    .http("192.168.1.22", b.clone())
                    .ssdp(a.ssdp())
                    .ssdp(b.ssdp()),
            )
        }
        "lutron" => {
            let b = fakes::caseta::Bridge::new();
            b.press_button();
            println!("demo: the bridge button counts as pressed; run `call lutron.pair` then `tick` twice");
            (
                json!({ "host": "192.168.1.60" }),
                FakeNet::new().tcp_with("192.168.1.60", 8083, b.pairing()).tcp_with("192.168.1.60", 8081, b.leap()),
            )
        }
        "samsung-tv" => {
            let tv = fakes::samsung::Tv::new("on", fakes::samsung::Prompt::Accept);
            println!("demo: the TV accepts the prompt; run `call samsung_tv.pair` then `tick`");
            let net = FakeNet::new()
                .http("192.168.1.70", tv.clone())
                .tcp_with("192.168.1.70", 8002, tv.remote())
                .on_wol(fakes::samsung::MAC, tv.waker());
            (json!({ "host": "192.168.1.70", "mac": fakes::samsung::MAC }), net)
        }
        other => bail!("no demo device for {other}; use --config with a real device"),
    })
}

fn storage_path(name: &str) -> std::path::PathBuf {
    repo_root().join(".runewatt-harness").join(format!("{name}.storage.json"))
}

fn host_path(name: &str) -> std::path::PathBuf {
    repo_root().join(".runewatt-harness").join(format!("{name}.host.json"))
}

fn save_host(h: &Harness, name: &str) {
    // Pins, keystore (private keys: kept 0600) and listener ports, as the real host persists them.
    let saved = h.host().lan.export_state();
    let p = host_path(name);
    std::fs::create_dir_all(p.parent().unwrap()).ok();
    if std::fs::write(&p, serde_json::to_string_pretty(&saved).unwrap_or_default()).is_ok() {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o600)).ok();
        }
    }
}

fn run(args: &[String]) -> Result<()> {
    let name = args.first().context("usage: run <plugin> ...")?.clone();
    let mut config = json!({});
    let mut demo_mode = false;
    // Saved settings, with this run's flags on top.
    let mut net_settings = HarnessSettings::load()?;
    let mut i = 1;
    while i < args.len() {
        let value = |i: usize| args.get(i + 1).with_context(|| format!("{} needs a value", args[i]));
        match args[i].as_str() {
            "--config" => {
                config = serde_json::from_str(&std::fs::read_to_string(value(i)?)?)?;
                i += 1;
            }
            "--config-json" => {
                config = serde_json::from_str(value(i)?)?;
                i += 1;
            }
            "--demo" => demo_mode = true,
            "--allow-self" => net_settings.allow_self = true,
            flag if flag.starts_with("--") && SETTINGS.iter().any(|(k, _)| k.replace('_', "-") == flag[2..]) => {
                set_setting(&mut net_settings, &flag[2..].replace('-', "_"), value(i)?)?;
                i += 1;
            }
            other => bail!("unknown flag {other}"),
        }
        i += 1;
    }
    let mut b = Harness::new(&name).echo_logs();
    if demo_mode {
        let (cfg, net) = demo(&name)?;
        b = b.config(cfg).net(net);
        match name.as_str() {
            "bthome" => b = b.ble(&fakes::bthome::demo()),
            "switchbot" => b = b.ble(&fakes::switchbot::demo()),
            "ble-sensors" => b = b.ble(&fakes::ble_sensors::demo()),
            _ => {}
        }
    } else {
        b = b.config(config).live().settings(&net_settings);
    }
    let mut h = b.build()?;
    let sp = storage_path(&name);
    if !demo_mode && let Ok(text) = std::fs::read_to_string(&sp) {
        let m: std::collections::BTreeMap<String, String> = serde_json::from_str(&text)?;
        h.host_mut().storage = m.into_iter().map(|(k, v)| (k, v.into_bytes())).collect();
    }
    // Host-owned state (certificate pins, keystore) survives between runs, like on the real host.
    if !demo_mode && let Ok(text) = std::fs::read_to_string(host_path(&name)) {
        let saved: runewatt_lan::LanState = serde_json::from_str(&text)?;
        h.host_mut().lan.import_state(saved);
    }
    match h.init() {
        Ok(()) => println!("init ok. {} entities. Type `help`.", h.entity_ids().len()),
        Err(e) => println!("init failed: {e}\n(services registered before the failure still work; type `help`)"),
    }
    print!("{}", h.dump());

    let (tx, rx) = mpsc::channel::<String>();
    std::thread::spawn(move || {
        for line in std::io::stdin().lock().lines().map_while(Result::ok) {
            if tx.send(line).is_err() {
                break;
            }
        }
    });
    loop {
        let mut wait = if demo_mode { Duration::from_secs(3600) } else { h.run_due_timers() };
        if !h.host().lan.open_listeners.is_empty() {
            // A real host wakes the plugin from its event loop; the CLI polls quickly instead.
            if let Err(e) = h.poll_network() {
                eprintln!("[lan] {e}");
            }
            wait = wait.min(Duration::from_millis(20));
        }
        let line = match rx.recv_timeout(wait) {
            Ok(l) => l,
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        };
        let line = line.trim();
        let (cmd, rest) = line.split_once(' ').unwrap_or((line, ""));
        match cmd {
            "" => {}
            "help" => println!(
                "states | call <domain.service> [entity_id,...] [json] | advance <secs> (demo) | tick | logs [n] | http [n] | tcp [n] | events [n] | audit | storage | pins | restart | quit"
            ),
            "states" | "s" => print!("{}", h.dump()),
            "call" | "c" => {
                let mut parts = rest.splitn(3, ' ');
                let svc = parts.next().unwrap_or("");
                let (targets, data) = match (parts.next(), parts.next()) {
                    (Some(t), d) if !t.starts_with('{') => {
                        (t.split(',').map(String::from).collect::<Vec<_>>(), d.unwrap_or("{}"))
                    }
                    (Some(d), None) => (vec![], d),
                    _ => (vec![], "{}"),
                };
                let t: Vec<&str> = targets.iter().map(String::as_str).collect();
                match serde_json::from_str::<Value>(data) {
                    Ok(d) => match h.call(svc, &t, d) {
                        Ok(r) => println!("ok {}", r.map(|v| v.to_string()).unwrap_or_default()),
                        Err(e) => println!("error: {e}"),
                    },
                    Err(e) => println!("bad json: {e}"),
                }
            }
            "advance" | "a" => {
                let secs: u64 = rest.parse().unwrap_or(30);
                if let Err(e) = h.advance(Duration::from_secs(secs)) {
                    println!("error: {e}");
                }
                for e in h.timer_errors.drain(..) {
                    println!("timer error: {e}");
                }
                print!("{}", h.dump());
            }
            "tick" => {
                if let Err(e) = h.tick() {
                    println!("error: {e}");
                }
                print!("{}", h.dump());
            }
            "logs" => tail(h.host().logs.iter().map(|(l, m)| format!("{l:?} {m}")), rest),
            "http" => tail(
                h.host().http_log.iter().map(|x| {
                    format!(
                        "{} {} -> {:?} {}",
                        x.method,
                        x.url,
                        x.status,
                        x.response_body.chars().take(160).collect::<String>()
                    )
                }),
                rest,
            ),
            "tcp" => tail(h.host().lan.tcp_log.iter().cloned(), rest),
            "events" => tail(h.host().fired.iter().map(|(t, d)| format!("{t} {d}")), rest),
            "audit" => {
                for e in h.host().lan.audit.0.values() {
                    println!("{:<5} {:<24} {:<16} port {:<5} x{}", e.kind, e.host, e.ip, e.port, e.count);
                }
            }
            "pins" => {
                for (k, v) in &h.host().lan.pins {
                    println!("{k} sha256 {v}");
                }
            }
            "storage" => {
                for (k, v) in &h.host().storage {
                    println!("{k} = {}", String::from_utf8_lossy(v).chars().take(80).collect::<String>());
                }
            }
            "restart" => match h.restart() {
                Ok(()) => print!("{}", h.dump()),
                Err(e) => println!("error: {e}"),
            },
            "quit" | "q" | "exit" => break,
            other => println!("unknown command {other}; try help"),
        }
        if !demo_mode {
            let m: std::collections::BTreeMap<String, String> =
                h.host().storage.iter().map(|(k, v)| (k.clone(), String::from_utf8_lossy(v).into_owned())).collect();
            std::fs::create_dir_all(sp.parent().unwrap()).ok();
            std::fs::write(&sp, serde_json::to_string_pretty(&m)?).ok();
            save_host(&h, &name);
        }
    }
    h.shutdown();
    Ok(())
}

fn tail(it: impl Iterator<Item = String>, n: &str) {
    let all: Vec<String> = it.collect();
    let n: usize = n.parse().unwrap_or(20);
    for l in &all[all.len().saturating_sub(n)..] {
        println!("{l}");
    }
}
