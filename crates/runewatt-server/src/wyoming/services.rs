//! The Wyoming services Runewatt knows (docs/voice.md): speech-to-text, text-to-speech and
//! wake-word servers, added by address or found on the LAN, with what each said it offers.
//!
//! Each gets an entity for each thing it does, as in HA: `stt.<name>` for speech-to-text,
//! `tts.<name>` for text-to-speech and `wake_word.<name>` for wake words (platform `wyoming`).
//! Pipelines name them.
//!
//! Kept in `<config>/.storage/runewatt.voice_services`. WebSocket, for admins:
//! `runewatt/voice/services/list`, `runewatt/voice/services/add`, `runewatt/voice/services/check`, `runewatt/voice/services/remove`,
//! `runewatt/voice/services/discover` (the LAN's `_wyoming._tcp` services), and `runewatt/voice/services/try`,
//! which says a sentence with one service and hears it back with another.

use super::{Audio, Info, Voice, describe, synthesize, transcribe, wav};
use base64::Engine as _;
use parking_lot::Mutex;
use runewatt_api::ext::{WsCommandSpec, WsError, WsExtension, WsFuture, WsRequest};
use runewatt_api::scope::Need;
use runewatt_core::storage::Store;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

pub const STORE_KEY: &str = "runewatt.voice_services";
const MAX_SERVICES: usize = 20;
/// The slowest audio Runewatt converts: below this, a little audio would make a lot.
pub const MIN_RATE: u32 = 8_000;
/// The most audio one conversion makes, so a format that claims a tiny rate can't ask for
/// gigabytes.
const MAX_CONVERTED: u64 = 64 << 20;
const MAX_NAME: usize = 64;
const MAX_HOST: usize = 253;
/// The longest sentence `runewatt/voice/services/try` says.
const MAX_TRY: usize = 200;
/// How long the LAN is listened to for services.
const DISCOVER_FOR: Duration = Duration::from_secs(3);
const SERVICE_TYPE: &str = "_wyoming._tcp.local.";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Service {
    pub id: String,
    pub name: String,
    pub host: String,
    pub port: u16,
    /// What it said it offers, when last asked.
    #[serde(default)]
    pub info: Info,
    /// When it was last asked (RFC 3339).
    #[serde(default)]
    pub checked_at: Option<String>,
    /// Why it couldn't be reached, the last time it was asked.
    #[serde(default)]
    pub problem: Option<String>,
}

impl Service {
    pub fn address(&self) -> String {
        address(&self.host, self.port)
    }

    /// What it does, for its default name: "faster-whisper", "piper + faster-whisper".
    fn offers(info: &Info) -> String {
        let names: Vec<&str> =
            (info.asr.iter().chain(&info.tts).chain(&info.wake).chain(&info.handle).chain(&info.intent))
                .map(|p| p.about.name.as_str())
                .filter(|n| !n.is_empty())
                .collect();
        names.join(" + ")
    }
}

fn address(host: &str, port: u16) -> String {
    if host.contains(':') && !host.starts_with('[') { format!("[{host}]:{port}") } else { format!("{host}:{port}") }
}

fn valid_host(h: &str) -> bool {
    !h.is_empty()
        && h.len() <= MAX_HOST
        && h.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | ':' | '[' | ']'))
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Data {
    #[serde(default)]
    items: Vec<Service>,
}

/// A service seen on the LAN.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Found {
    pub name: String,
    pub host: String,
    pub port: u16,
    /// Already one of [`Services`].
    pub added: bool,
}

pub struct Services {
    pocket: std::sync::OnceLock<super::pocket::Pocket>,
    store: Option<Store>,
    data: Mutex<Data>,
    runewatt: std::sync::OnceLock<runewatt_core::Runewatt>,
    /// Told when services come, go or change: satellites follow them.
    on_change: std::sync::OnceLock<Box<dyn Fn() + Send + Sync>>,
}

/// A satellite's entities, as HA gives them: the key in its unique id, the domain, the name
/// (none: the device's own) and the category.
pub const SATELLITE_ENTITIES: [(&str, &str, Option<&str>, Option<&str>); 4] = [
    ("satellite", "assist_satellite", None, None),
    ("assist_in_progress", "binary_sensor", Some("Assist in progress"), None),
    ("mute", "switch", Some("Mute"), Some("config")),
    ("pipeline", "select", Some("Assistant"), Some("config")),
];

/// The entity domains a service's programs get, and whether it has each.
type Has = fn(&Info) -> bool;
const ENTITIES: [(&str, Has); 3] =
    [("stt", |i| !i.asr.is_empty()), ("tts", |i| !i.tts.is_empty()), ("wake_word", |i| !i.wake.is_empty())];
const PLATFORM: &str = "wyoming";

fn new_id() -> String {
    hex::encode(rand::random::<[u8; 8]>())
}

fn now() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

impl Services {
    pub fn load(config_dir: Option<&Path>) -> Arc<Self> {
        let store = Store::new(config_dir, STORE_KEY, 1, 1);
        let data = match store.as_ref().map(Store::load_or_default::<Data>) {
            Some(Ok(d)) => d,
            Some(Err(e)) => {
                tracing::error!("couldn't read the voice services ({e}); starting with none");
                Data::default()
            }
            None => Data::default(),
        };
        Arc::new(Services {
            pocket: Default::default(),
            store,
            data: Mutex::new(data),
            runewatt: Default::default(),
            on_change: Default::default(),
        })
    }

    /// Register packaged speech without persisting it as a user-managed network service.
    pub fn with_bundled_tts(&self) {
        if let Some(pocket) = super::pocket::Pocket::discover() {
            let _ = self.pocket.set(pocket);
            self.sync_entities();
        }
    }

    pub async fn synthesize(&self, service: &Service, text: &str, voice: &Voice) -> Result<Audio, super::Error> {
        if service.id == super::pocket::ID {
            return self
                .pocket
                .get()
                .ok_or_else(|| super::Error::Service("bundled speech is unavailable".into()))?
                .synthesize(text, voice)
                .await;
        }
        synthesize(&service.address(), None, text, voice).await
    }

    /// Add a service as it is, without asking it anything: for tests elsewhere.
    #[cfg(test)]
    pub(crate) fn insert(&self, s: Service) {
        self.data.lock().items.push(s);
        self.sync_entities();
    }

    /// Give each service its entities, now and as services come and go.
    pub fn with_entities(&self, runewatt: &runewatt_core::Runewatt) {
        let _ = self.runewatt.set(runewatt.clone());
        self.sync_entities();
    }

    /// Call `f` whenever services come, go or change.
    pub fn on_change(&self, f: impl Fn() + Send + Sync + 'static) {
        let _ = self.on_change.set(Box::new(f));
    }

    /// The device a satellite is.
    pub fn device_of(&self, id: &str) -> Option<String> {
        let rw = self.runewatt.get()?;
        let info = runewatt_core::registry::DeviceInfo {
            identifiers: vec![(PLATFORM.into(), id.into())],
            ..Default::default()
        };
        rw.registries.devices.find(&info).map(|d| d.id)
    }

    /// One of a satellite's entities, by its key (`satellite`, `mute`, …).
    pub fn satellite_entity(&self, id: &str, key: &str) -> Option<runewatt_core::EntityId> {
        let rw = self.runewatt.get()?;
        let (_, domain, _, _) = SATELLITE_ENTITIES.iter().find(|(k, ..)| *k == key)?;
        rw.registries.entities.get_entity_id(domain, PLATFORM, &format!("{id}-{key}"))
    }

    /// The service, and which of its programs, an entity (`stt.*`, `tts.*`) stands for.
    pub fn for_entity(&self, entity_id: &str) -> Option<Service> {
        let rw = self.runewatt.get()?;
        let entry = rw.registries.entities.get(&runewatt_core::EntityId::new(entity_id).ok()?)?;
        if entry.platform != PLATFORM {
            return None;
        }
        let id = entry.unique_id.rsplit_once('-')?.0;
        self.items().into_iter().find(|s| s.id == id)
    }

    /// A service as the WebSocket shows it: with its entities (`entities.stt`, …; a satellite's
    /// `entities.satellite`, `mute`, `pipeline` and `assist_in_progress`).
    fn shown(&self, s: &Service) -> Value {
        let mut v = json!(s);
        let mut entities: serde_json::Map<String, Value> =
            ENTITIES.iter().filter_map(|(d, _)| Some((d.to_string(), json!(self.entity_of(s, d)?)))).collect();
        for (key, ..) in SATELLITE_ENTITIES {
            if let Some(e) = self.satellite_entity(&s.id, key) {
                entities.insert(key.into(), json!(e));
            }
        }
        v["entities"] = Value::Object(entities);
        if s.id == super::pocket::ID {
            v["bundled"] = json!(true);
            v["voices"] = json!(self.pocket.get().map(super::pocket::Pocket::voices));
        }
        v
    }

    /// The entity a service has for `domain` (`stt`, `tts`, `wake_word`).
    pub fn entity_of(&self, s: &Service, domain: &str) -> Option<String> {
        let rw = self.runewatt.get()?;
        rw.registries.entities.get_entity_id(domain, PLATFORM, &format!("{}-{domain}", s.id)).map(|e| e.to_string())
    }

    fn sync_entities(&self) {
        let Some(rw) = self.runewatt.get() else { return };
        let items = self.items();
        let mut wanted = std::collections::HashSet::new();
        let mut devices = std::collections::HashSet::new();
        for s in items.iter().filter(|s| s.info.satellite.is_some()) {
            let about = s.info.satellite.as_ref();
            let text = |k: &str| about.and_then(|m| m.get(k)).and_then(Value::as_str).map(str::to_owned);
            let info = runewatt_core::registry::DeviceInfo {
                identifiers: vec![(PLATFORM.into(), s.id.clone())],
                name: Some(s.name.clone()),
                manufacturer: Some("Wyoming".into()),
                model: Some(text("description").unwrap_or_else(|| "Voice satellite".into())),
                sw_version: text("version"),
                ..Default::default()
            };
            let device = match rw.registries.devices.get_or_create(info) {
                Ok(d) => d.id,
                Err(e) => {
                    tracing::warn!("couldn't add the satellite {} as a device: {e}", s.name);
                    continue;
                }
            };
            devices.insert(device.clone());
            let slug = runewatt_core::entity_id::slugify(&s.name);
            for (key, domain, name, category) in SATELLITE_ENTITIES {
                let unique_id = format!("{}-{key}", s.id);
                let reg = runewatt_core::registry::EntityRegistration {
                    domain: domain.into(),
                    platform: PLATFORM.into(),
                    unique_id: unique_id.clone(),
                    suggested_object_id: Some(if key == "satellite" { slug.clone() } else { format!("{slug}_{key}") }),
                    original_name: name.map(str::to_owned),
                    device_id: Some(device.clone()),
                    entity_category: category.map(str::to_owned),
                    has_entity_name: true,
                    ..Default::default()
                };
                wanted.insert(unique_id);
                if let Err(e) = rw.registries.entities.get_or_create(reg) {
                    tracing::warn!("couldn't give the satellite {} its {domain} entity: {e}", s.name);
                }
            }
        }
        for s in items.iter().filter(|s| s.info.satellite.is_none()) {
            for (domain, has) in ENTITIES {
                if !has(&s.info) {
                    continue;
                }
                let unique_id = format!("{}-{domain}", s.id);
                let reg = runewatt_core::registry::EntityRegistration {
                    domain: domain.into(),
                    platform: PLATFORM.into(),
                    unique_id: unique_id.clone(),
                    suggested_object_id: Some(runewatt_core::entity_id::slugify(&s.name)),
                    original_name: Some(s.name.clone()),
                    ..Default::default()
                };
                wanted.insert(unique_id);
                let entry = match rw.registries.entities.get_or_create(reg) {
                    Ok(e) => e,
                    Err(e) => {
                        tracing::warn!("couldn't give {} its {domain} entity: {e}", s.name);
                        continue;
                    }
                };
                let mut attrs = serde_json::Map::new();
                attrs.insert("friendly_name".into(), json!(s.name));
                // Its state is when it was last used. The placeholder put up at startup
                // (`unavailable`, `restored`) isn't one: the service is here now.
                let state = rw
                    .states
                    .get(&entry.entity_id)
                    .filter(|st| !(st.state == "unavailable" && st.attributes.get("restored") == Some(&json!(true))))
                    .map_or_else(|| "unknown".into(), |st| st.state.clone());
                let _ = rw.states.set(entry.entity_id.clone(), &state, attrs, Default::default());
            }
        }
        for e in rw.registries.entities.list() {
            if e.platform == PLATFORM && !wanted.contains(&e.unique_id) {
                let _ = rw.registries.entities.remove(&e.entity_id);
                rw.states.remove(&e.entity_id, None);
            }
        }
        for d in rw.registries.devices.list() {
            if d.identifiers.iter().any(|(dom, _)| dom == PLATFORM) && !devices.contains(&d.id) {
                let _ = rw.registries.devices.remove(&d.id);
            }
        }
        if let Some(f) = self.on_change.get() {
            f();
        }
    }

    pub fn items(&self) -> Vec<Service> {
        let mut items = self.data.lock().items.clone();
        if let Some(pocket) = self.pocket.get() {
            items.insert(
                0,
                Service {
                    id: super::pocket::ID.into(),
                    name: "Pocket TTS".into(),
                    host: "bundled".into(),
                    port: 0,
                    info: pocket.info(),
                    checked_at: None,
                    problem: None,
                },
            );
        }
        items
    }

    fn save(&self, d: &Data) {
        if let Some(s) = &self.store
            && let Err(e) = s.save(d)
        {
            tracing::error!("couldn't save the voice services: {e}");
        }
    }

    /// Add the service at `host:port`, once it has said what it offers.
    pub async fn add(&self, host: &str, port: u16, name: Option<&str>) -> Result<Service, WsError> {
        let host = host.trim();
        if !valid_host(host) || port == 0 {
            return Err(WsError::invalid("give a host name or IP address, and a port"));
        }
        if name.is_some_and(|n| n.chars().count() > MAX_NAME) {
            return Err(WsError::invalid("that name is too long"));
        }
        {
            let d = self.data.lock();
            if d.items.iter().any(|s| s.host.eq_ignore_ascii_case(host) && s.port == port) {
                return Err(WsError::invalid("that service is already added"));
            }
            if d.items.len() >= MAX_SERVICES {
                return Err(WsError::invalid(format!("at most {MAX_SERVICES} voice services")));
            }
        }
        let info = describe(&address(host, port))
            .await
            .map_err(|e| WsError::new("unavailable", format!("{}: {e}", address(host, port))))?;
        let offers = Service::offers(&info);
        let name = match name.map(str::trim).filter(|n| !n.is_empty()) {
            Some(n) => n.to_owned(),
            None if offers.is_empty() => host.to_owned(),
            None => offers.chars().take(MAX_NAME).collect(),
        };
        let s =
            Service { id: new_id(), name, host: host.to_owned(), port, info, checked_at: Some(now()), problem: None };
        let mut d = self.data.lock();
        if d.items.len() >= MAX_SERVICES {
            return Err(WsError::invalid(format!("at most {MAX_SERVICES} voice services")));
        }
        d.items.push(s.clone());
        self.save(&d);
        drop(d);
        self.sync_entities();
        Ok(s)
    }

    fn get(&self, id: &str) -> Result<Service, WsError> {
        self.items().into_iter().find(|s| s.id == id).ok_or_else(|| WsError::not_found("no such service"))
    }

    /// Ask a service again what it offers.
    pub async fn check(&self, id: &str) -> Result<Service, WsError> {
        let s = self.get(id)?;
        if id == super::pocket::ID {
            return Ok(s);
        }
        let asked = describe(&s.address()).await;
        let mut d = self.data.lock();
        let s = d.items.iter_mut().find(|s| s.id == id).ok_or_else(|| WsError::not_found("no such service"))?;
        s.checked_at = Some(now());
        match asked {
            Ok(info) => {
                s.info = info;
                s.problem = None;
            }
            Err(e) => s.problem = Some(e.to_string()),
        }
        let out = s.clone();
        self.save(&d);
        drop(d);
        self.sync_entities();
        Ok(out)
    }

    pub fn remove(&self, id: &str) -> Result<(), WsError> {
        if id == super::pocket::ID {
            return Err(WsError::invalid(
                "bundled speech cannot be removed; choose another pipeline voice to stop using it",
            ));
        }
        let mut d = self.data.lock();
        let before = d.items.len();
        d.items.retain(|s| s.id != id);
        if d.items.len() == before {
            return Err(WsError::not_found("no such service"));
        }
        self.save(&d);
        drop(d);
        self.sync_entities();
        Ok(())
    }

    /// The services the LAN announces.
    pub async fn discover(&self) -> Vec<Found> {
        let seen = tokio::task::spawn_blocking(|| {
            use runewatt_lan::Network as _;
            runewatt_lan::LiveNet::new().browse_mdns(SERVICE_TYPE, DISCOVER_FOR)
        })
        .await
        .unwrap_or_default();
        self.found(seen)
    }

    fn found(&self, seen: Vec<runewatt_lan::MdnsService>) -> Vec<Found> {
        let items = self.items();
        let mut out: Vec<Found> = Vec::new();
        for m in seen {
            // An IPv4 address if it has one: what services usually listen on.
            let mut addrs = m.addresses.clone();
            addrs.sort_by_key(|a| a.contains(':'));
            let Some(host) = addrs.into_iter().next().filter(|h| valid_host(h)) else { continue };
            let name = m.instance_name.split("._wyoming").next().unwrap_or(&m.instance_name).to_owned();
            let added = items
                .iter()
                .any(|s| s.port == m.port && (s.host == host || s.host == m.hostname.trim_end_matches('.')));
            if !out.iter().any(|f| f.host == host && f.port == m.port) {
                out.push(Found { name, host, port: m.port, added });
            }
        }
        out
    }

    /// Say `text` with a text-to-speech service and hear it back with a speech-to-text one:
    /// the first of each, unless named, in the service's own voice unless one of its voices is
    /// named. Returns what was heard, and the audio as a WAV.
    pub async fn try_speech(
        &self,
        text: &str,
        tts: Option<&str>,
        asr: Option<&str>,
        voice: Option<&str>,
    ) -> Result<Value, WsError> {
        let text = text.trim();
        if text.is_empty() || text.chars().count() > MAX_TRY {
            return Err(WsError::invalid(format!("say something, up to {MAX_TRY} characters")));
        }
        let items = self.items();
        let pick = |id: Option<&str>, has: fn(&Info) -> bool, what: &str| -> Result<Service, WsError> {
            match id {
                Some(id) => {
                    let s = items.iter().find(|s| s.id == id).ok_or_else(|| WsError::not_found("no such service"))?;
                    if has(&s.info) {
                        Ok(s.clone())
                    } else {
                        Err(WsError::invalid(format!("{} has no {what}", s.name)))
                    }
                }
                None => items
                    .iter()
                    .find(|s| has(&s.info))
                    .cloned()
                    .ok_or_else(|| WsError::invalid(format!("add a service with {what} first"))),
            }
        };
        let speaker = pick(tts, |i| !i.tts.is_empty(), "text-to-speech")?;
        let listener = if asr.is_some() || items.iter().any(|s| !s.info.asr.is_empty()) {
            Some(pick(asr, |i| !i.asr.is_empty(), "speech-to-text")?)
        } else {
            None
        };
        let voice = match voice.filter(|v| !v.is_empty()) {
            Some(v) if speaker.info.tts.iter().flat_map(|p| &p.voices).any(|x| x.name == v) => {
                Voice { name: Some(v.to_owned()), ..Voice::default() }
            }
            Some(_) => return Err(WsError::invalid(format!("{} has no such voice", speaker.name))),
            None => Voice::default(),
        };
        let failed = |s: &Service, e: super::Error| WsError::new("unavailable", format!("{}: {e}", s.name));
        let said = self.synthesize(&speaker, text, &voice).await.map_err(|e| failed(&speaker, e))?;
        let heard_from =
            to_16k_mono(&said).ok_or_else(|| WsError::invalid("that voice's audio format isn't one Runewatt reads"))?;
        let heard = if let Some(listener) = &listener {
            Some(transcribe(&listener.address(), None, None, &heard_from).await.map_err(|e| failed(listener, e))?)
        } else {
            None
        };
        Ok(json!({
            "said": text,
            "heard": heard,
            "tts": speaker.id,
            "voice": voice.name,
            "asr": listener.map(|s| s.id),
            "seconds": said.duration().as_secs_f64(),
            "wav": base64::engine::general_purpose::STANDARD.encode(wav::encode(&said)),
        }))
    }
}

/// Audio as speech-to-text expects it: 16 kHz, 16-bit, mono. Only 16-bit audio is read.
pub fn to_16k_mono(a: &Audio) -> Option<Audio> {
    convert(a, 16_000, 1)
}

/// 16-bit audio at another rate and channel count: channels are mixed to one, resampled
/// linearly, then copied to each channel asked for. Only 16-bit audio is read, at
/// [`MIN_RATE`] or more, and none is made past [`MAX_CONVERTED`].
pub fn convert(a: &Audio, rate: u32, channels: u16) -> Option<Audio> {
    if a.width != 2 || a.channels == 0 || a.rate < MIN_RATE || rate < MIN_RATE || channels == 0 {
        return None;
    }
    let frames = (a.samples.len() / (2 * a.channels as usize)) as u64;
    if frames * rate as u64 / a.rate as u64 * 2 * channels as u64 > MAX_CONVERTED {
        return None;
    }
    if a.rate == rate && a.channels == channels {
        return Some(a.clone());
    }
    let ch = a.channels as usize;
    let mono: Vec<f32> = a
        .samples
        .chunks_exact(2 * ch)
        .map(|frame| frame.as_chunks::<2>().0.iter().map(|s| i16::from_le_bytes(*s) as f32).sum::<f32>() / ch as f32)
        .collect();
    let n = (mono.len() as u64 * rate as u64 / a.rate as u64) as usize;
    let step = a.rate as f64 / rate as f64;
    let mut samples = Vec::with_capacity(n * 2 * channels as usize);
    for i in 0..n {
        let at = i as f64 * step;
        let j = at as usize;
        let frac = (at - j as f64) as f32;
        let (x, y) = (mono[j], *mono.get(j + 1).unwrap_or(&mono[j]));
        let v = (x + (y - x) * frac).round().clamp(i16::MIN as f32, i16::MAX as f32) as i16;
        for _ in 0..channels {
            samples.extend_from_slice(&v.to_le_bytes());
        }
    }
    Some(Audio { rate, width: 2, channels, samples })
}

/// The `runewatt/voice/services/*` WebSocket commands.
pub struct ServicesExt(pub Arc<Services>);

impl WsExtension for ServicesExt {
    fn commands(&self) -> Vec<WsCommandSpec> {
        let id =
            json!({"type": "object", "required": ["service_id"], "properties": {"service_id": {"type": "string"}}});
        vec![
            WsCommandSpec::new(
                "runewatt/voice/services/list",
                Need::Admin,
                "The Wyoming speech services Runewatt knows, and what each offers",
            ),
            WsCommandSpec::new(
                "runewatt/voice/services/add",
                Need::Admin,
                "Add a Wyoming speech service by address, once it answers",
            )
            .params(json!({
                "type": "object", "required": ["host", "port"],
                "properties": {"host": {"type": "string"}, "port": {"type": "integer"}, "name": {"type": "string"}},
            })),
            WsCommandSpec::new(
                "runewatt/voice/services/check",
                Need::Admin,
                "Ask a speech service again what it offers",
            )
            .params(id.clone()),
            WsCommandSpec::new("runewatt/voice/services/remove", Need::Admin, "Forget a speech service").params(id),
            WsCommandSpec::new(
                "runewatt/voice/services/discover",
                Need::Admin,
                "The Wyoming services the LAN announces",
            ),
            WsCommandSpec::new(
                "runewatt/voice/services/try",
                Need::Admin,
                "Say a sentence with a text-to-speech service and hear it back with a speech-to-text one",
            )
            .params(json!({
                "type": "object", "required": ["text"],
                "properties": {
                    "text": {"type": "string"}, "tts": {"type": "string"}, "asr": {"type": "string"},
                    "voice": {"type": "string"},
                },
            })),
        ]
    }

    fn command(&self, ty: &str, req: WsRequest) -> Option<WsFuture> {
        let me = self.0.clone();
        let id = |req: &WsRequest| {
            req.str("service_id").map(str::to_owned).ok_or_else(|| WsError::invalid("service_id is required"))
        };
        match ty {
            "runewatt/voice/services/list" => {
                Some(Box::pin(async move { Ok(json!(me.items().iter().map(|s| me.shown(s)).collect::<Vec<_>>())) }))
            }
            "runewatt/voice/services/add" => Some(Box::pin(async move {
                let host = req.str("host").ok_or_else(|| WsError::invalid("host is required"))?;
                let port = req.msg.get("port").and_then(Value::as_u64).and_then(|p| u16::try_from(p).ok());
                let port = port.ok_or_else(|| WsError::invalid("port is a number from 1 to 65535"))?;
                Ok(me.shown(&me.add(host, port, req.str("name")).await?))
            })),
            "runewatt/voice/services/check" => {
                Some(Box::pin(async move { Ok(me.shown(&me.check(&id(&req)?).await?)) }))
            }
            "runewatt/voice/services/remove" => Some(Box::pin(async move {
                me.remove(&id(&req)?)?;
                Ok(Value::Null)
            })),
            "runewatt/voice/services/discover" => Some(Box::pin(async move { Ok(json!(me.discover().await)) })),
            "runewatt/voice/services/try" => Some(Box::pin(async move {
                let text = req.str("text").ok_or_else(|| WsError::invalid("text is required"))?;
                me.try_speech(text, req.str("tts"), req.str("asr"), req.str("voice")).await
            })),
            _ => None,
        }
    }
}
