//! UniFi Protect on the local console: cameras with snapshots and live video, motion and smart
//! detections, doorbell rings as device triggers, floodlights, sensors and chimes.
//!
//! It signs in one of two ways. A local account (username and password) gets a UniFi OS
//! session and reads Protect's own API ([`session`]); one WebSocket carries every change. An API
//! key reads the Integration API (`X-API-Key`); two WebSockets carry live events and device
//! changes. Either way a slow poll keeps everything honest when the streams drop, and a failed
//! or partial read never removes anything.
mod live;
mod model;
mod session;

use model::{DOMAIN, Dev, Item, Live, Spec};
use runewatt_plugin_sdk::{
    host_info,
    lan::Trust,
    prelude::*,
    services::{ResponseSupport, ServiceDef},
};
use serde::{Deserialize, Serialize};
use session::{API, Account};
use std::collections::{BTreeMap, BTreeSet};

const BASE: &str = "/proxy/protect/integration/v1";
/// Where Protect serves each camera's RTSP alias without encryption.
const RTSP_PORT: u16 = 7447;
/// How long a camera's stream alias read from Protect is reused. Every camera picture asks for
/// it, and asking Protect each time queued a dashboard of cameras up behind each other.
const ALIAS_TTL_MS: u64 = 5 * 60 * 1000;
const MAX_DEVICES: usize = 500;
const LISTS: [(&str, &str); 4] =
    [("camera", "/cameras"), ("light", "/lights"), ("sensor", "/sensors"), ("chime", "/chimes")];
const SETUP: &str =
    "Enter the username and password of a local account from UniFi Protect > People, or a Protect API key";
const KEY_HELP: &str = "Enter the API key from UniFi Protect > Settings > Control Plane > Integrations, or a local account's username and password instead";

#[derive(Deserialize)]
struct Cfg {
    host: String,
    #[serde(default)]
    api_key: String,
    #[serde(default)]
    username: String,
    #[serde(default)]
    password: String,
    #[serde(default = "default_poll")]
    poll_seconds: u64,
    #[serde(default = "default_quality")]
    stream_quality: String,
    #[serde(default = "default_true")]
    turn_on_streams: bool,
}
fn default_poll() -> u64 {
    60
}
fn default_quality() -> String {
    "high".into()
}
fn default_true() -> bool {
    true
}

/// The entities last published, so a restart can show them (unavailable) before Protect
/// answers, and the inventory can be owned again before reconciling.
#[derive(Serialize, Deserialize, Default)]
struct Saved {
    origin: String,
    devices: BTreeMap<String, Dev>,
    entities: Vec<Spec>,
    #[serde(default)]
    rang: BTreeSet<String>,
}

/// How the plugin signs in: a local account's session, or an Integration API key.
pub(crate) enum Auth {
    Key(String),
    Account(Account),
}

/// A full read: Protect's version, every device object by id, the console's id, and where the
/// account's updates stream picks up.
struct Read {
    version: String,
    objects: BTreeMap<String, Value>,
    nvr: Option<String>,
    update_id: Option<String>,
}

pub(crate) struct Protect {
    cfg: Cfg,
    auth: Auth,
    origin: String,
    /// The console's host, without a port, as it goes in a URL.
    host: String,
    status: Entity,
    /// What the connection sensor shows while connected.
    summary: Value,
    /// The API's objects by id, kept current by the device stream.
    objects: BTreeMap<String, Value>,
    nvr: Option<String>,
    devices: BTreeMap<String, Dev>,
    entities: BTreeMap<String, (Entity, Spec)>,
    live: Live,
    streams: live::Streams,
    /// The last full read worked; the streams only run while it holds.
    ok: bool,
    saved: Saved,
    /// Cameras whose stream couldn't be had, already said in the log: pictures ask every few seconds.
    told: BTreeSet<String>,
    /// Stream aliases by (camera, quality), with when they were read; cleared by each full read.
    aliases: BTreeMap<(String, String), (Option<String>, u64)>,
}

fn status_error(status: u16, account: bool) -> Error {
    match (status, account) {
        (401 | 403, false) => {
            return Error::needs_setup(
                "UniFi Protect rejected the API key. Create one in UniFi Protect under Settings > Control Plane > Integrations, or sign in with a local account's username and password instead",
            );
        }
        (401, true) => {
            return Error::needs_setup(
                "UniFi Protect signed the account in, then refused it. Use a local account added in UniFi Protect > People, with access to Protect",
            );
        }
        (403, true) => {
            return Error::needs_setup(
                "The account can't use UniFi Protect. In UniFi Protect > People, give it access to Protect",
            );
        }
        _ => {}
    }
    Error::msg(match status {
        404 if account => "UniFi Protect wasn't found on this console. Check the console address",
        404 => "UniFi Protect's Integration API wasn't found. Check the console address and update UniFi Protect",
        429 => "UniFi Protect rate limited requests. Increase the refresh interval",
        503 => "UniFi Protect isn't ready. Check that it is running on this console",
        300..=399 => "The console redirected the request. Enter its direct address; redirects are not followed",
        _ => "UniFi Protect could not complete the request. Check the console and try again",
    })
}

fn version(v: &Value) -> Result<String> {
    Ok(v.as_str()
        .filter(|v| !v.is_empty() && v.len() < 40)
        .ok_or("UniFi Protect didn't say its version; check the console address")?
        .to_owned())
}

impl Protect {
    fn account(&self) -> bool {
        matches!(self.auth, Auth::Account(_))
    }

    /// Send a request signed in: with the API key, or with the account's session, signing in
    /// first when there is none and once more when the session has run out (401).
    fn send(&mut self, request: Request) -> Result<Response> {
        let request = request.header("Accept", "application/json").timeout(Duration::from_secs(10));
        let raw = |r: Request| r.send_lan(Trust::TrustOnFirstUse).map_err(|_| session::offline());
        match &mut self.auth {
            Auth::Key(key) => raw(request.header("X-API-Key", key.as_str())),
            Auth::Account(a) => {
                let sign = |a: &Account, r: Request| a.headers().into_iter().fold(r, |r, (k, v)| r.header(k, v));
                if a.cookie.is_none() {
                    a.login(&self.origin)?;
                }
                let mut r = raw(sign(a, request.clone()))?;
                if r.status == 401 {
                    a.login(&self.origin)?;
                    r = raw(sign(a, request))?;
                }
                a.note(&r);
                Ok(r)
            }
        }
    }

    /// GET `path` (from the origin) as JSON.
    fn get(&mut self, path: &str) -> Result<Value> {
        let r = self.send(Request::get(format!("{}{path}", self.origin)))?;
        if r.status != 200 {
            return Err(status_error(r.status, self.account()));
        }
        // A console without Protect answers its web app's page instead.
        r.json().map_err(|_| Error::msg("This console doesn't run UniFi Protect, or it answered something else"))
    }

    fn read(&mut self) -> Result<Read> {
        let mut objects = BTreeMap::new();
        let mut take = |kind: &str, mut obj: Value| -> Result<()> {
            model::normalize(&mut obj);
            let id = obj["id"].as_str().filter(|s| model::ident(s)).ok_or("UniFi Protect returned an invalid id")?;
            if obj["modelKey"] != kind {
                bail!("UniFi Protect returned a {kind} list with something else in it");
            }
            if objects.insert(id.to_owned(), obj).is_some() || objects.len() > MAX_DEVICES {
                bail!("UniFi Protect returned duplicate or too many devices (maximum {MAX_DEVICES}); nothing changed");
            }
            Ok(())
        };
        if self.account() {
            // Everything at once, and where the updates stream picks up.
            let mut all = self.get(&format!("{API}/bootstrap"))?;
            let version = version(&all["nvr"]["version"])?;
            let nvr = all["nvr"].take();
            let nvr_id = nvr["id"].as_str().map(str::to_owned);
            take("nvr", nvr)?;
            for (kind, path) in LISTS {
                match all[&path[1..]].take() {
                    Value::Array(list) => list.into_iter().try_for_each(|obj| take(kind, obj))?,
                    Value::Null => {}
                    _ => bail!("UniFi Protect returned an invalid {kind} list"),
                }
            }
            let update_id = all["lastUpdateId"].as_str().filter(|s| model::ident(s)).map(str::to_owned);
            return Ok(Read { version, objects, nvr: nvr_id, update_id });
        }
        let version = version(&self.get(&format!("{BASE}/meta/info"))?["applicationVersion"])?;
        let nvr = self.get(&format!("{BASE}/nvrs"))?;
        let nvr_id = nvr["id"].as_str().map(str::to_owned);
        take("nvr", nvr)?;
        for (kind, path) in LISTS {
            let Value::Array(list) = self.get(&format!("{BASE}{path}"))? else {
                bail!("UniFi Protect returned an invalid {kind} list")
            };
            for obj in list {
                take(kind, obj)?;
            }
        }
        Ok(Read { version, objects, nvr: nvr_id, update_id: None })
    }

    /// The console's IPv4 address, when that is what was entered.
    fn address(&self) -> Option<&str> {
        self.host.parse::<std::net::Ipv4Addr>().is_ok().then_some(self.host.as_str())
    }

    fn device(&self, obj: &Value) -> Option<Dev> {
        model::device(obj, self.nvr.as_deref(), self.address())
    }

    /// Publish what `ids` (every object when None) are now. A full publish also drops the
    /// entities nothing produced any more.
    fn publish(&mut self, ids: Option<&BTreeSet<String>>) -> Result<()> {
        let mut made = BTreeSet::new();
        let mut changed = false;
        let objects: Vec<(String, Value)> = match ids {
            Some(ids) => ids.iter().filter_map(|id| self.objects.get(id).map(|o| (id.clone(), o.clone()))).collect(),
            None => self.objects.iter().map(|(k, v)| (k.clone(), v.clone())).collect(),
        };
        for (id, obj) in objects {
            let Some(dev) = self.device(&obj) else { continue };
            let items = model::items(&obj, &dev, &self.live);
            let renamed = self.devices.get(&id) != Some(&dev);
            for Item { spec, state, attrs } in items {
                made.insert(spec.uid.clone());
                match self.entities.get_mut(&spec.uid) {
                    Some((entity, old)) if *old == spec && !renamed => {
                        entity.set(&state, attrs)?;
                    }
                    _ => {
                        let entity = Entity::register(spec.description(&dev), &state, attrs)?;
                        self.entities.insert(spec.uid.clone(), (entity, spec));
                        changed = true;
                    }
                }
            }
            if renamed {
                self.devices.insert(id, dev);
                changed = true;
            }
        }
        if ids.is_none() {
            let gone: Vec<_> = self.entities.keys().filter(|u| !made.contains(*u)).cloned().collect();
            for uid in gone {
                if let Some((entity, _)) = self.entities.remove(&uid) {
                    runewatt_plugin_sdk::entity::remove(&entity.id)?;
                }
                changed = true;
            }
            self.devices.retain(|id, _| self.objects.contains_key(id));
        }
        if changed {
            self.save()?;
        }
        Ok(())
    }

    /// Forget a device the console removed.
    fn drop_device(&mut self, id: &str) -> Result<()> {
        self.objects.remove(id);
        self.devices.remove(id);
        let gone: Vec<_> = self.entities.iter().filter(|(_, (_, s))| s.device == id).map(|(u, _)| u.clone()).collect();
        for uid in gone {
            if let Some((entity, _)) = self.entities.remove(&uid) {
                runewatt_plugin_sdk::entity::remove(&entity.id)?;
            }
            self.live.holds.remove(&uid);
            self.live.last.remove(&uid);
        }
        self.live.rang.remove(id);
        self.save()
    }

    fn save(&mut self) -> Result<()> {
        self.saved = Saved {
            origin: self.origin.clone(),
            devices: self.devices.clone(),
            entities: self.entities.values().map(|(_, s)| s.clone()).collect(),
            rang: self.live.rang.clone(),
        };
        storage::set_json("inventory", &self.saved)
    }

    // The registry outlives the plugin: own last run's entities again (unavailable) so they
    // can be updated, or removed once a full read shows they're gone.
    fn restore(&mut self) -> Result<()> {
        if self.saved.origin != self.origin {
            return Ok(());
        }
        self.live.rang = self.saved.rang.clone();
        for spec in &self.saved.entities {
            let Some(dev) = self.saved.devices.get(&spec.device) else { continue };
            let entity = Entity::register(spec.description(dev), "unavailable", json!({}))?;
            self.entities.insert(spec.uid.clone(), (entity, spec.clone()));
        }
        self.devices = self.saved.devices.clone();
        Ok(())
    }

    fn sync(&mut self) -> Result<Value> {
        let Read { version, objects, nvr, update_id } = self.read()?;
        if self.saved.origin != self.origin {
            // Another console: nothing from the last one carries over.
            for (entity, _) in self.entities.values() {
                runewatt_plugin_sdk::entity::remove(&entity.id)?;
            }
            self.entities.clear();
            self.devices.clear();
            self.live = Live::default();
        }
        self.objects = objects;
        self.aliases.clear();
        self.nvr = nvr;
        self.streams.update_id = update_id;
        self.publish(None)?;
        self.save()?;
        let mut keep = vec![self.status.id.clone()];
        keep.extend(self.entities.values().map(|(e, _)| e.id.clone()));
        runewatt_plugin_sdk::inventory::reconcile(&keep)?;
        self.ok = true;
        let count = |kind: &str| self.objects.values().filter(|o| o["modelKey"] == kind).count();
        let result = json!({
            "version": version,
            "console": self.nvr.as_ref().and_then(|id| self.devices.get(id)).map(|d| &d.name),
            "cameras": count("camera"), "lights": count("light"), "sensors": count("sensor"), "chimes": count("chime"),
            "live_updates": self.streams.up(),
        });
        self.status.set("connected", result.clone())?;
        self.summary = result.clone();
        Ok(result)
    }

    fn refresh(&mut self) -> Result<Value> {
        match self.sync() {
            Ok(v) => Ok(v),
            Err(e) => {
                self.ok = false;
                self.streams.close();
                self.live.holds.clear();
                self.told.clear();
                self.aliases.clear();
                for (entity, _) in self.entities.values_mut() {
                    entity.unavailable()?;
                }
                let (state, error) = match e.setup_reason() {
                    Some(why) => ("needs_setup", why.to_string()),
                    None => ("unavailable", e.to_string()),
                };
                self.status.set(state, json!({ "error": error }))?;
                Err(e)
            }
        }
    }

    /// The camera behind a camera entity: (Protect id, whether it's the package camera).
    fn camera_for(&self, entity_id: &str) -> Result<(String, bool)> {
        self.entities
            .values()
            .find(|(e, s)| e.id == entity_id && s.domain == "camera")
            .map(|(_, s)| (s.device.clone(), s.uid.ends_with(":package_camera")))
            .ok_or_else(|| Error::invalid("Select a UniFi Protect camera"))
    }

    /// The camera's RTSP alias for `quality`, turning the stream on when allowed: from what the
    /// device stream keeps current when it's there, else Protect's answer of the last few minutes.
    fn rtsp_alias(&mut self, camera: &str, quality: &str) -> Result<Option<String>> {
        if let Some(a) = self.known_alias(camera, quality) {
            return Ok(Some(a));
        }
        let key = (camera.to_owned(), quality.to_owned());
        let now = timers::now_ms();
        if let Some((a, at)) = self.aliases.get(&key)
            && now.saturating_sub(*at) < ALIAS_TTL_MS
        {
            return Ok(a.clone());
        }
        let a = self.read_alias(camera, quality)?;
        self.aliases.insert(key, (a.clone(), now));
        Ok(a)
    }

    /// The alias the camera object already has (signed in with an account, whose full read and
    /// device stream carry each channel), when that channel's stream is on.
    fn known_alias(&self, camera: &str, quality: &str) -> Option<String> {
        let want = session::channel(quality);
        let c = self.objects.get(camera)?["channels"].as_array()?.iter().find(|c| c["id"].as_u64() == Some(want))?;
        if c["isRtspEnabled"] != true {
            return None;
        }
        c["rtspAlias"].as_str().filter(|a| model::ident(a)).map(str::to_owned)
    }

    fn read_alias(&mut self, camera: &str, quality: &str) -> Result<Option<String>> {
        if self.account() {
            return self.channel_alias(camera, quality);
        }
        let url = format!("{}{BASE}/cameras/{camera}/rtsps-stream", self.origin);
        let r = self.send(Request::get(&url))?;
        if r.status != 200 {
            return Err(status_error(r.status, false));
        }
        let mut streams: Value = r.json().map_err(|_| Error::msg("UniFi Protect returned invalid stream details"))?;
        if !streams[quality].is_string() && self.cfg.turn_on_streams {
            let r = self.send(Request::post(&url).json(&json!({ "qualities": [quality] }))?)?;
            if r.status != 200 {
                return Err(status_error(r.status, false));
            }
            streams = r.json().map_err(|_| Error::msg("UniFi Protect returned invalid stream details"))?;
        }
        Ok(streams[quality].as_str().and_then(alias))
    }

    /// The same through Protect's own API, where each quality is one of the camera's channels:
    /// its `rtspAlias`, once `isRtspEnabled`. Turning one on saves the camera's channels.
    fn channel_alias(&mut self, camera: &str, quality: &str) -> Result<Option<String>> {
        let url = format!("{}{API}/cameras/{camera}", self.origin);
        let want = session::channel(quality);
        // (position, on, alias) of the channel.
        let find = |cam: &Value| -> Option<(usize, bool, Option<String>)> {
            let list = cam["channels"].as_array()?;
            let i = list.iter().position(|c| c["id"].as_u64() == Some(want))?;
            let alias = list[i]["rtspAlias"].as_str().filter(|a| model::ident(a)).map(str::to_owned);
            Some((i, list[i]["isRtspEnabled"] == true, alias))
        };
        let invalid = || Error::msg("UniFi Protect returned invalid camera details");
        let r = self.send(Request::get(&url))?;
        if r.status != 200 {
            return Err(status_error(r.status, true));
        }
        let cam: Value = r.json().map_err(|_| invalid())?;
        let Some((i, on, alias)) = find(&cam) else { return Ok(None) };
        if on || !self.cfg.turn_on_streams {
            return Ok(alias.filter(|_| on));
        }
        let mut channels = cam["channels"].clone();
        channels[i]["isRtspEnabled"] = json!(true);
        let r = self.send(Request::new("PATCH", &url).json(&json!({ "channels": channels }))?)?;
        match r.status {
            200 => {}
            403 => bail!(
                "The UniFi Protect account may not change cameras, so Runewatt can't turn on this camera's stream. Give it full management in UniFi Protect > People, turn the stream on yourself, or turn off Turn on video streams as needed"
            ),
            s => return Err(status_error(s, true)),
        }
        let cam: Value = r.json().map_err(|_| invalid())?;
        Ok(find(&cam).filter(|(_, on, _)| *on).and_then(|(_, _, a)| a))
    }

    fn stream_source(&mut self, call: &ServiceCall) -> Result<Value> {
        let [entity_id] = call.entity_ids.as_slice() else { bail!("Select one UniFi Protect camera") };
        let (camera, package) = self.camera_for(entity_id)?;
        if !self.ok || !self.objects.get(&camera).is_some_and(model::connected) {
            bail!("The camera is offline or UniFi Protect isn't connected");
        }
        let quality = if package { "package".to_owned() } else { self.cfg.stream_quality.clone() };
        let mut answer = json!({});
        // A stream that can't be had still leaves the camera's pictures.
        let mut stream_error = None;
        match self.rtsp_alias(&camera, &quality) {
            Ok(Some(a)) => answer["stream_url"] = json!(format!("rtsp://{}:{RTSP_PORT}/{a}", self.host)),
            Ok(None) => {
                if self.told.insert(camera.clone()) {
                    info!("No {quality} RTSP stream is on for camera {camera}; turn it on in UniFi Protect")
                }
            }
            Err(e) => stream_error = Some(e),
        }
        match &self.auth {
            // The session cookie; reading a picture needs no CSRF token.
            Auth::Account(a) => {
                if let Some(cookie) = &a.cookie {
                    let path = if package { "package-snapshot" } else { "snapshot" };
                    answer["snapshot_url"] = json!(format!("{}{API}/cameras/{camera}/{path}?force=true", self.origin));
                    answer["snapshot_headers"] = json!({ "Cookie": cookie });
                }
            }
            Auth::Key(key) if host_info::has_feature("camera-snapshot-api-key") => {
                let channel = if package { "?channel=package" } else { "" };
                answer["snapshot_url"] = json!(format!("{}{BASE}/cameras/{camera}/snapshot{channel}", self.origin));
                answer["snapshot_headers"] = json!({ "X-API-Key": key });
            }
            Auth::Key(_) => {}
        }
        if answer.as_object().is_some_and(|o| o.is_empty()) {
            if let Some(e) = stream_error {
                return Err(e);
            }
            bail!(
                "No live stream is on for this camera. Turn on its RTSP stream in UniFi Protect, or allow it in settings"
            );
        }
        if let Some(e) = stream_error
            && self.told.insert(camera.clone())
        {
            warn!("Camera {camera} shows pictures but no live video: {e}");
        }
        Ok(answer)
    }
}

/// The alias out of Protect's `rtsps://<host>:7441/<alias>?enableSrtp`.
fn alias(url: &str) -> Option<String> {
    let u = url::Url::parse(url).ok()?;
    let a = u.path().trim_matches('/');
    (u.scheme().starts_with("rtsp") && model::ident(a)).then(|| a.to_owned())
}

impl Plugin for Protect {
    fn init(config: Config) -> Result<Self> {
        let mut cfg: Cfg = config.de()?;
        cfg.host = cfg.host.trim().to_lowercase();
        if cfg.host.is_empty() || cfg.host.chars().any(|c| c.is_whitespace() || "/\\?#@".contains(c) || c.is_control())
        {
            bail!("Enter the console's hostname or IP, with an optional port, without https:// or a path");
        }
        let url = url::Url::parse(&format!("https://{}/", cfg.host))
            .map_err(|_| Error::invalid("Enter a valid console address"))?;
        let host = url.host_str().ok_or_else(|| Error::invalid("Enter a valid console address"))?.to_owned();
        // A local account when one is entered, otherwise the API key.
        let username = cfg.username.trim().to_owned();
        let auth = if !username.is_empty() || !cfg.password.is_empty() {
            if username.is_empty() {
                return Err(Error::needs_setup("Enter the username of the UniFi Protect account, with its password"));
            }
            if cfg.password.is_empty() {
                return Err(Error::needs_setup("Enter the password of the UniFi Protect account"));
            }
            let bad = |s: &str, max: usize| s.len() > max || s.chars().any(char::is_control);
            if bad(&username, 256) || bad(&cfg.password, 1024) {
                bail!("Enter the username and password of a local account from UniFi Protect > People");
            }
            Auth::Account(Account::new(username, cfg.password.clone()))
        } else {
            if cfg.api_key.is_empty() {
                return Err(Error::needs_setup(SETUP));
            }
            if cfg.api_key.len() > 8192 || cfg.api_key.bytes().any(|b| !b.is_ascii_graphic()) {
                bail!("{KEY_HELP}");
            }
            Auth::Key(cfg.api_key.clone())
        };
        if !matches!(cfg.stream_quality.as_str(), "high" | "medium" | "low") {
            bail!("Choose high, medium or low stream quality");
        }
        if !(10..=3600).contains(&cfg.poll_seconds) {
            bail!("The refresh interval must be between 10 and 3600 seconds");
        }
        ServiceDef::new(DOMAIN, "test_connection")
            .name("Test connection")
            .description("Check the sign-in and refresh cameras, lights, sensors and chimes.")
            .response(ResponseSupport::Optional)
            .register()?;
        let status = Entity::register(
            EntityDescription::new("sensor", "connection").name("UniFi Protect connection").diagnostic(),
            "connecting",
            json!({}),
        )?;
        let port = url.port_or_known_default().unwrap_or(443);
        let links = if matches!(auth, Auth::Account(_)) { 1 } else { 2 };
        let mut me = Self {
            cfg,
            auth,
            origin: url.origin().ascii_serialization(),
            streams: live::Streams::new(&host, port, links),
            host,
            status,
            summary: json!({}),
            objects: BTreeMap::new(),
            nvr: None,
            devices: BTreeMap::new(),
            entities: BTreeMap::new(),
            live: Live::default(),
            ok: false,
            told: BTreeSet::new(),
            aliases: BTreeMap::new(),
            saved: storage::get_json::<Saved>("inventory")?.unwrap_or_default(),
        };
        me.restore()?;
        // Waiting for setup isn't a failure: the connection sensor asks for it.
        if let Err(e) = me.refresh()
            && !e.is_needs_setup()
        {
            warn!("{e}");
        }
        timers::every("poll", Duration::from_secs(me.cfg.poll_seconds))?;
        timers::every("listen", Duration::from_secs(1))?;
        Ok(me)
    }

    fn on_timer(&mut self, timer: &str) -> Result<()> {
        if timer == "listen" {
            return self.listen();
        }
        if let Err(e) = self.refresh()
            && !e.is_needs_setup()
        {
            warn!("{e}");
        }
        Ok(())
    }

    fn on_service_call(&mut self, call: ServiceCall) -> Result<Option<Value>> {
        if call.is(DOMAIN, "test_connection") {
            // Asked for: try a refused sign-in again.
            if let Auth::Account(a) = &mut self.auth {
                a.refused = None;
            }
            return self.refresh().map(Some);
        }
        if call.is("camera", "stream_source") {
            return self.stream_source(&call).map(Some);
        }
        Err(call.unsupported())
    }
}

export_plugin!(Protect);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aliases_come_out_of_protects_stream_urls() {
        assert_eq!(alias("rtsps://192.168.1.1:7441/5nPr7RCmueGTKMP7?enableSrtp").as_deref(), Some("5nPr7RCmueGTKMP7"));
        assert_eq!(alias("rtsp://192.168.1.1:7447/abc").as_deref(), Some("abc"));
        assert_eq!(alias("https://x/abc"), None);
        assert_eq!(alias("rtsps://x/a/b"), None);
        assert_eq!(alias("not a url"), None);
    }
}
