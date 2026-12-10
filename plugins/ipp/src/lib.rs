//! Network printers over IPP: status, problems (jams, empty trays, open covers) and how much
//! ink or toner is left.
//!
//! Every network printer of the last fifteen years speaks IPP on port 631, and nearly all of
//! them announce themselves over mDNS as `_ipp._tcp` (AirPrint and IPP Everywhere need it).
//! One request, Get-Printer-Attributes, answers everything here: `printer-state`,
//! `printer-state-reasons`, and the `marker-*` lists (one entry per cartridge or toner). CUPS
//! print servers answer the same way for the printers they share.

mod proto;

use proto::{Answer, Severity};
use runewatt_plugin_sdk::lan::{Trust, browse_mdns};
use runewatt_plugin_sdk::prelude::*;
use runewatt_plugin_sdk::services::ServiceDef;
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};

const MDNS: &str = "_ipp._tcp.local.";
const TIMEOUT: Duration = Duration::from_secs(8);
/// Polls in a row a printer can miss (asleep, off) before it shows as unavailable.
const MISSES: u32 = 3;
const PORT: u16 = 631;
/// Where IPP Everywhere and AirPrint printers answer; CUPS uses `printers/<name>`.
const PATH: &str = "ipp/print";
const MAX_MARKERS: usize = 16;

const WANTED: &[&str] = &[
    "printer-state",
    "printer-state-reasons",
    "printer-state-message",
    "printer-info",
    "printer-name",
    "printer-location",
    "printer-make-and-model",
    "printer-device-id",
    "printer-uuid",
    "printer-firmware-string-version",
    "printer-impressions-completed",
    "marker-names",
    "marker-levels",
    "marker-low-levels",
    "marker-high-levels",
    "marker-colors",
    "marker-types",
];

#[derive(Deserialize)]
struct Cfg {
    #[serde(default)]
    hosts: Vec<String>,
    #[serde(default = "yes")]
    discover: bool,
    #[serde(default = "default_poll")]
    poll_seconds: u64,
}
fn yes() -> bool {
    true
}
fn default_poll() -> u64 {
    60
}

/// Where a printer answers: `host:port` and the resource path (no leading slash).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Target {
    pub host: String,
    pub path: String,
}

impl Target {
    /// From what someone typed: `10.0.0.5`, `10.0.0.5:631`, `ipp://printer.local/ipp/print`,
    /// `http://cups:631/printers/office`.
    pub fn parse(s: &str) -> Option<Target> {
        let s = s.trim();
        let s = ["ipp://", "http://", "ipps://", "https://"].iter().fold(s, |s, p| s.strip_prefix(p).unwrap_or(s));
        let (host, path) = s.split_once('/').unwrap_or((s, PATH));
        if host.is_empty() {
            return None;
        }
        // A bare IPv6 address has colons but no port; a bracketed one may have one after `]`.
        let has_port = if host.starts_with('[') { host.contains("]:") } else { host.matches(':').count() == 1 };
        let host = if has_port {
            host.to_string()
        } else if host.contains(':') && !host.starts_with('[') {
            format!("[{host}]:{PORT}")
        } else {
            format!("{host}:{PORT}")
        };
        Some(Target { host, path: path.trim_matches('/').to_string() })
    }

    fn url(&self) -> String {
        format!("http://{}/{}", self.host, self.path)
    }
    fn uri(&self) -> String {
        format!("ipp://{}/{}", self.host, self.path)
    }
}

/// A slug of `s` for ids: lowercase letters and digits joined by `_`.
pub fn slug(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.ends_with('_') && !out.is_empty() {
            out.push('_');
        }
    }
    out.trim_end_matches('_').chars().take(64).collect()
}

fn on_off(b: bool) -> &'static str {
    if b { "on" } else { "off" }
}

/// One supply as the printer lists it.
#[derive(Debug, PartialEq)]
pub struct Marker {
    pub key: String,
    pub name: String,
    pub level: Option<u8>,
    /// The printer says only that some is left (`-3`).
    pub some: bool,
    pub low_level: Option<i32>,
    pub color: String,
    pub kind: String,
}

impl Marker {
    pub fn low(&self) -> bool {
        matches!((self.level, self.low_level), (Some(l), Some(low)) if low > 0 && (l as i32) <= low)
    }
    pub fn ink(&self) -> bool {
        self.kind.contains("ink")
    }
}

/// The supplies in an answer, keyed by name (made unique by position if two share one).
pub fn markers(a: &Answer) -> Vec<Marker> {
    let names = a.texts("marker-names");
    let levels = a.ints("marker-levels");
    let lows = a.ints("marker-low-levels");
    let colors = a.texts("marker-colors");
    let kinds = a.texts("marker-types");
    let mut seen = BTreeSet::new();
    let mut out = vec![];
    for (i, name) in names.iter().enumerate().take(MAX_MARKERS) {
        let name = if name.trim().is_empty() { format!("Supply {}", i + 1) } else { name.trim().to_string() };
        let mut key = slug(&name);
        if key.is_empty() || !seen.insert(key.clone()) {
            key = format!("marker_{}", i + 1);
            seen.insert(key.clone());
        }
        let raw = levels.get(i).copied().flatten();
        out.push(Marker {
            key,
            name,
            level: proto::level(raw),
            some: raw == Some(-3),
            low_level: lows.get(i).copied().flatten(),
            color: colors.get(i).map(|c| c.trim().to_string()).unwrap_or_default(),
            kind: kinds.get(i).map(|c| c.trim().to_string()).unwrap_or_default(),
        });
    }
    out
}

struct Printer {
    target: Target,
    name: String,
    key: String,
    info: DeviceInfo,
    status: Entity,
    problem: Entity,
    markers: BTreeMap<String, Entity>,
    pages: Option<Entity>,
    misses: u32,
}

struct Printers {
    cfg: Cfg,
    /// By key (the printer's uuid).
    printers: BTreeMap<String, Printer>,
    next_id: u32,
}

impl Printers {
    fn ask(&mut self, t: &Target) -> Result<Answer> {
        self.next_id = self.next_id.wrapping_add(1).max(1);
        let body = proto::get_printer_attributes(self.next_id, &t.uri(), WANTED);
        let r = Request::post(t.url())
            .header("Content-Type", "application/ipp")
            .body(body)
            .timeout(TIMEOUT)
            .send_lan(Trust::PublicRoots)?;
        if r.status == 404 {
            bail!("{} answers, but has no printer at /{} (check the path)", t.host, t.path);
        }
        let r = r.error_for_status()?;
        let a = proto::parse(&r.body).map_err(|e| Error::msg(format!("{}: {e}", t.host)))?;
        if !a.ok() {
            bail!("{}", proto::status_text(a.status));
        }
        Ok(a)
    }

    fn add(&mut self, t: Target, announced: Option<&str>) -> Result<()> {
        let a = self.ask(&t)?;
        let uuid = a.text("printer-uuid").map(|u| u.trim_start_matches("urn:uuid:").to_ascii_lowercase());
        let key = match uuid.as_deref().map(slug).filter(|k| k.len() >= 8) {
            Some(k) => k,
            None => slug(&format!("{} {}", t.host, t.path)),
        };
        if let Some(p) = self.printers.get_mut(&key) {
            if p.target != t {
                info!("{} moved to {}", p.name, t.host);
                p.target = t;
            }
            return Ok(());
        }
        let make_model = a.text("printer-make-and-model").map(str::to_string);
        let device_id = a.text("printer-device-id").unwrap_or("").to_string();
        let name = a
            .text("printer-info")
            .or(announced)
            .or(make_model.as_deref())
            .or(a.text("printer-name"))
            .unwrap_or("Printer")
            .to_string();
        let mut info = DeviceInfo::new(format!("ipp:{key}"), &name);
        let manufacturer = proto::device_id(&device_id, &["MANUFACTURER", "MFG"])
            .or_else(|| make_model.as_deref().and_then(|m| m.split_whitespace().next()).map(str::to_string));
        if let Some(m) = manufacturer {
            info = info.manufacturer(m);
        }
        if let Some(m) = make_model.or_else(|| proto::device_id(&device_id, &["MODEL", "MDL"])) {
            info = info.model(m);
        }
        if let Some(s) = proto::device_id(&device_id, &["SN", "SERN", "SERIALNUMBER"]) {
            info = info.serial_number(s);
        }
        if let Some(fw) = a.text("printer-firmware-string-version") {
            info = info.sw_version(fw);
        }
        if let Some(loc) = a.text("printer-location") {
            info = info.area(loc);
        }
        let status = Entity::register(
            EntityDescription::new("sensor", format!("{key}_status"))
                .name("Status")
                .device(&info)
                .device_class("enum")
                .icon("mdi:printer"),
            "unknown",
            json!({ "options": proto::STATES }),
        )?;
        let problem = Entity::register(
            EntityDescription::new("binary_sensor", format!("{key}_problem"))
                .name("Problem")
                .device(&info)
                .device_class("problem"),
            "off",
            json!({}),
        )?;
        let mut p = Printer {
            target: t,
            name,
            key: key.clone(),
            info,
            status,
            problem,
            markers: BTreeMap::new(),
            pages: None,
            misses: 0,
        };
        p.update(&a)?;
        info!("{} at {} ({} supplies)", p.name, p.target.host, p.markers.len());
        self.printers.insert(key, p);
        Ok(())
    }

    fn scan(&mut self) -> Result<()> {
        let mut found: Vec<(Target, Option<String>)> =
            self.cfg.hosts.iter().filter_map(|h| Target::parse(h)).map(|t| (t, None)).collect();
        if self.cfg.discover {
            match browse_mdns(MDNS, Duration::from_secs(3)) {
                Ok(services) => {
                    for s in services {
                        // An IPv4 address where there is one: the same printer answers on both.
                        let Some(ip) = s.addresses.iter().find(|a| !a.contains(':')).or(s.addresses.first()) else {
                            continue;
                        };
                        let txt =
                            |k: &str| s.txt.iter().find(|(n, _)| n.eq_ignore_ascii_case(k)).map(|(_, v)| v.clone());
                        let host = if ip.contains(':') { format!("[{ip}]") } else { ip.clone() };
                        let port = if s.port == 0 { PORT } else { s.port };
                        let path = txt("rp").unwrap_or_else(|| PATH.into()).trim_matches('/').to_string();
                        found.push((Target { host: format!("{host}:{port}"), path }, Some(s.instance_name.clone())));
                    }
                }
                Err(e) => warn!("looking for printers: {e}"),
            }
        }
        let mut seen = BTreeSet::new();
        for (t, announced) in found {
            if !seen.insert(t.clone()) || self.printers.values().any(|p| p.target == t) {
                continue;
            }
            if let Err(e) = self.add(t.clone(), announced.as_deref()) {
                warn!("{}: {e}", t.host);
            }
        }
        Ok(())
    }

    fn refresh(&mut self, key: &str) -> Result<()> {
        let t = self.printers[key].target.clone();
        let answer = self.ask(&t);
        let p = self.printers.get_mut(key).expect("printer");
        match answer {
            Ok(a) => {
                p.misses = 0;
                p.update(&a)
            }
            Err(e) => {
                p.misses += 1;
                if p.misses == MISSES {
                    warn!("{} at {} isn't answering: {e}", p.name, p.target.host);
                }
                if p.misses >= MISSES { p.unavailable() } else { Ok(()) }
            }
        }
    }
}

impl Printer {
    fn update(&mut self, a: &Answer) -> Result<()> {
        let reasons: Vec<&str> = a.texts("printer-state-reasons");
        let of = |s: Severity| -> Vec<String> {
            reasons.iter().filter(|r| proto::severity(r) == s).map(|r| proto::reason_words(r)).collect()
        };
        let (errors, warnings) = (of(Severity::Error), of(Severity::Warning));
        let message = a.text("printer-state-message").unwrap_or("");
        let mut attrs = json!({ "options": proto::STATES, "reasons": reasons });
        if !message.is_empty() {
            attrs["message"] = json!(message);
        }
        self.status.set(proto::state(a.int("printer-state")), attrs)?;
        self.problem.set(on_off(!errors.is_empty()), json!({ "errors": errors, "warnings": warnings }))?;

        for m in markers(a) {
            if !self.markers.contains_key(&m.key) {
                let d = EntityDescription::new("sensor", format!("{}_{}", self.key, m.key))
                    .name(m.name.as_str())
                    .device(&self.info)
                    .unit("%")
                    .state_class("measurement")
                    .icon(if m.ink() { "mdi:water" } else { "mdi:printer-pos" });
                self.markers.insert(m.key.clone(), Entity::register(d, "unknown", json!({}))?);
            }
            let mut attrs = json!({ "unit_of_measurement": "%", "state_class": "measurement", "low": m.low() });
            if !m.color.is_empty() {
                attrs["color"] = json!(m.color);
            }
            if !m.kind.is_empty() {
                attrs["type"] = json!(m.kind);
            }
            if m.some {
                attrs["remaining"] = json!("some");
            }
            let state = m.level.map(|l| l.to_string()).unwrap_or_else(|| "unknown".into());
            self.markers.get_mut(&m.key).expect("registered").set(&state, attrs)?;
        }

        if let Some(n) = a.int("printer-impressions-completed").filter(|n| *n >= 0) {
            if self.pages.is_none() {
                let d = EntityDescription::new("sensor", format!("{}_pages", self.key))
                    .name("Pages printed")
                    .device(&self.info)
                    .state_class("total_increasing")
                    .icon("mdi:counter")
                    .diagnostic();
                self.pages = Some(Entity::register(d, "unknown", json!({}))?);
            }
            self.pages
                .as_mut()
                .expect("registered")
                .set(&n.to_string(), json!({ "state_class": "total_increasing" }))?;
        }
        Ok(())
    }

    fn unavailable(&mut self) -> Result<()> {
        self.status.unavailable()?;
        self.problem.unavailable()?;
        for e in self.markers.values_mut() {
            e.unavailable()?;
        }
        if let Some(e) = &mut self.pages {
            e.unavailable()?;
        }
        Ok(())
    }
}

impl Plugin for Printers {
    fn init(config: Config) -> Result<Self> {
        let cfg: Cfg = config.de()?;
        if !cfg.discover && cfg.hosts.iter().all(|h| h.trim().is_empty()) {
            bail!("discovery is off and no printer addresses are set: turn discovery on or add an address");
        }
        if let Some(bad) = cfg.hosts.iter().find(|h| !h.trim().is_empty() && Target::parse(h).is_none()) {
            return Err(Error::invalid(format!("{bad:?} isn't a printer address")));
        }
        ServiceDef::new("ipp", "discover").description("Look for new printers on the network.").register()?;
        let mut me = Printers { cfg, printers: BTreeMap::new(), next_id: 0 };
        me.scan()?;
        info!("{} printers", me.printers.len());
        timers::every("poll", Duration::from_secs(me.cfg.poll_seconds.max(15)))?;
        timers::every("discover", Duration::from_secs(600))?;
        Ok(me)
    }

    fn on_timer(&mut self, timer: &str) -> Result<()> {
        if timer == "discover" {
            return self.scan();
        }
        let keys: Vec<String> = self.printers.keys().cloned().collect();
        for k in keys {
            self.refresh(&k)?;
        }
        Ok(())
    }

    fn on_service_call(&mut self, call: ServiceCall) -> Result<Option<Value>> {
        if call.is("ipp", "discover") {
            let before = self.printers.len();
            self.scan()?;
            return Ok(Some(json!({ "found": self.printers.len() - before, "printers": self.printers.len() })));
        }
        Err(call.unsupported())
    }
}

export_plugin!(Printers);

#[cfg(test)]
mod tests {
    use super::*;
    use proto::tests::answer;

    #[test]
    fn parses_typed_addresses() {
        let t = |s| Target::parse(s).map(|t| (t.host, t.path));
        assert_eq!(t("10.0.0.5"), Some(("10.0.0.5:631".into(), "ipp/print".into())));
        assert_eq!(t(" 10.0.0.5:8631 "), Some(("10.0.0.5:8631".into(), "ipp/print".into())));
        assert_eq!(t("ipp://printer.local/ipp/print"), Some(("printer.local:631".into(), "ipp/print".into())));
        assert_eq!(t("http://cups:631/printers/office/"), Some(("cups:631".into(), "printers/office".into())));
        assert_eq!(t("fd00::5"), Some(("[fd00::5]:631".into(), "ipp/print".into())));
        assert_eq!(t("[fd00::5]:631/ipp"), Some(("[fd00::5]:631".into(), "ipp".into())));
        assert_eq!(t("ipp:///x"), None);
        let tg = Target::parse("10.0.0.5").unwrap();
        assert_eq!(tg.url(), "http://10.0.0.5:631/ipp/print");
        assert_eq!(tg.uri(), "ipp://10.0.0.5:631/ipp/print");
    }

    #[test]
    fn reads_supplies() {
        let i = |v: i32| v.to_be_bytes();
        let b = answer(
            0,
            1,
            &[
                (0x41, "marker-names", b"Black Cartridge"),
                (0x41, "", b"Cyan Cartridge"),
                (0x41, "", b"Cyan Cartridge"),
                (0x21, "marker-levels", &i(12)),
                (0x21, "", &i(-3)),
                (0x21, "", &i(70)),
                (0x21, "marker-low-levels", &i(15)),
                (0x21, "", &i(15)),
                (0x21, "", &i(15)),
                (0x41, "marker-colors", b"#000000"),
                (0x41, "", b"#00FFFF"),
                (0x41, "", b"#00FFFF"),
                (0x44, "marker-types", b"ink-cartridge"),
                (0x44, "", b"ink-cartridge"),
                (0x44, "", b"toner"),
            ],
        );
        let m = markers(&proto::parse(&b).unwrap());
        assert_eq!(m.len(), 3);
        assert_eq!(m[0].key, "black_cartridge");
        assert_eq!(m[0].level, Some(12));
        assert!(m[0].low() && m[0].ink());
        assert_eq!(m[1].level, None);
        assert!(m[1].some && !m[1].low());
        assert_eq!(m[2].key, "marker_3");
        assert!(!m[2].ink() && !m[2].low());
        assert_eq!(m[2].color, "#00FFFF");
    }
}
