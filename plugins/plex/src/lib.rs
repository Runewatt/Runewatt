//! Plex Media Server: what each Plex app is playing, as a media player per app, with pause,
//! seek, skip and stop for the apps that take remote commands; how many are watching; the
//! number of items in each library; and a button that scans the libraries for new files.
//!
//! The server's API on port 32400, asked for JSON, with an `X-Plex-Token` unless the server
//! lets Runewatt's address in without one (Settings › Network › "List of IP addresses and
//! networks that are allowed without auth"): `GET /identity` (open to all), `GET /` (its name),
//! `GET /status/sessions` (what plays), `GET /clients` (the apps that take commands),
//! `GET /library/sections` and `…/{key}/all` (counts), `GET /library/sections/all/refresh`
//! (scan), and `GET /player/playback/{play|pause|stop|skipNext|skipPrevious|seekTo}` with
//! `X-Plex-Target-Client-Identifier`, which the server passes on to the app.
//!
//! Servers are found with GDM, Plex's own discovery: `M-SEARCH * HTTP/1.1` multicast to
//! 239.0.0.250:32414, which each server answers with its name and port.
//!
//! Cover art lives on the server and needs the token, which must never be put in a picture's
//! address (anyone who can see the player could read it), so pictures are shown only when the
//! server lets Runewatt in without a token.

use runewatt_plugin_sdk::lan::Trust;
use runewatt_plugin_sdk::prelude::*;
use runewatt_plugin_sdk::services::ServiceDef;
use runewatt_plugin_sdk::udp::UdpSocket;
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};

const PORT: u16 = 32400;
const GDM_GROUP: &str = "239.0.0.250";
const GDM_PORT: u16 = 32414;
const TIMEOUT: Duration = Duration::from_secs(6);
/// Polls in a row a server can miss before its players show as unavailable.
const MISSES: u32 = 3;
/// Library counts change slowly: every this many polls.
const COUNTS_EVERY: u32 = 120;
/// Pause, seek, previous, next, stop, play. Plex doesn't report an app's volume, so there's
/// no slider.
const FEATURES: u32 = 1 | 2 | 16 | 32 | 4096 | 16384;
/// How this plugin introduces itself to the server.
const CLIENT_ID: &str = "runewatt";
/// Typed addresses not answering yet are tried again this often; GDM every tenth time.
const RETRY: Duration = Duration::from_secs(60);

#[derive(Deserialize)]
struct Cfg {
    #[serde(default)]
    hosts: Vec<String>,
    #[serde(default = "yes")]
    discover: bool,
    #[serde(default)]
    token: String,
    #[serde(default = "default_poll")]
    poll_seconds: u64,
}
fn yes() -> bool {
    true
}
fn default_poll() -> u64 {
    5
}

/// `http://host:32400` from what was typed: `192.168.1.5`, `plex.lan:32401`, `https://plex.home/`.
pub fn base_url(host: &str) -> Option<String> {
    let h = host.trim().trim_end_matches('/');
    let (scheme, rest) = match h.split_once("://") {
        Some((s, r)) if s.eq_ignore_ascii_case("http") || s.eq_ignore_ascii_case("https") => {
            (s.to_ascii_lowercase(), r)
        }
        Some(_) => return None,
        None => ("http".to_string(), h),
    };
    let authority = rest.split('/').next().unwrap_or("");
    if authority.is_empty() || authority.contains(char::is_whitespace) {
        return None;
    }
    let bare = !h.contains("://");
    let has_port = authority.rsplit_once(':').is_some_and(|(_, p)| p.chars().all(|c| c.is_ascii_digit()))
        && !authority.ends_with(']');
    let authority = if bare && !has_port { format!("{authority}:{PORT}") } else { authority.to_string() };
    Some(format!("{scheme}://{authority}"))
}

/// A slug for ids: lowercase letters and digits joined by `_`.
pub fn slug(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.ends_with('_') && !out.is_empty() {
            out.push('_');
        }
    }
    out.trim_end_matches('_').chars().take(48).collect()
}

/// A media server's answer to GDM: its name and port. Players answer GDM too (on other
/// ports), and say so in `Content-Type`.
pub fn gdm_reply(data: &[u8]) -> Option<(String, u16)> {
    let text = String::from_utf8_lossy(data);
    let mut lines = text.lines();
    if !lines.next()?.contains("200") {
        return None;
    }
    let (mut name, mut port, mut server) = (String::new(), PORT, false);
    for l in lines {
        let Some((k, v)) = l.split_once(':') else { continue };
        let v = v.trim();
        match k.trim().to_ascii_lowercase().as_str() {
            "content-type" => server = v.eq_ignore_ascii_case("plex/media-server"),
            "name" => name = v.to_string(),
            "port" => port = v.parse().ok()?,
            _ => {}
        }
    }
    server.then_some((name, port))
}

/// One app playing something, from `/status/sessions`.
pub struct Playing {
    /// The app's `machineIdentifier`.
    pub client: String,
    /// What the app calls itself ("Living Room TV", "Chrome").
    pub name: String,
    /// The Plex app ("Plex for Android (TV)", "Plex Web").
    pub product: String,
    pub state: &'static str,
    /// `video` or `music`, for the commands' `type`.
    pub kind: &'static str,
    /// Who is watching and what, for the server's sensor.
    pub summary: String,
    pub attrs: Value,
}

/// What a session item plays, with its picture when the server's pictures are `open` at `base`.
pub fn playing(m: &Value, base: &str, open: bool) -> Option<Playing> {
    let p = &m["Player"];
    let client = p["machineIdentifier"].as_str().filter(|s| !s.is_empty())?.to_string();
    let state = match p["state"].as_str().unwrap_or("") {
        "paused" => "paused",
        "buffering" => "buffering",
        _ => "playing",
    };
    let typ = m["type"].as_str().unwrap_or("");
    let mut a = json!({ "app_name": "Plex" });
    a["media_content_type"] = json!(match typ {
        "movie" => "movie",
        "episode" => "episode",
        "track" => "music",
        "photo" => "image",
        _ if m["live"].as_i64() == Some(1) || m["live"] == "1" => "channel",
        _ => "video",
    });
    let s = |k: &str| m[k].as_str().filter(|s| !s.is_empty());
    let title = s("title").unwrap_or("");
    if !title.is_empty() {
        a["media_title"] = json!(title);
    }
    match typ {
        "episode" => {
            if let Some(show) = s("grandparentTitle") {
                a["media_series_title"] = json!(show);
            }
            if let Some(n) = m["parentIndex"].as_i64() {
                a["media_season"] = json!(n.to_string());
            }
            if let Some(n) = m["index"].as_i64() {
                a["media_episode"] = json!(n.to_string());
            }
        }
        "track" => {
            // `originalTitle` is the track's own artist on a compilation.
            if let Some(artist) = s("originalTitle").or(s("grandparentTitle")) {
                a["media_artist"] = json!(artist);
            }
            if let Some(album) = s("parentTitle") {
                a["media_album_name"] = json!(album);
            }
        }
        _ => {}
    }
    if let Some(k) = s("ratingKey") {
        a["media_content_id"] = json!(k);
    }
    if let Some(d) = m["duration"].as_f64().filter(|d| *d > 0.0) {
        a["media_duration"] = json!((d / 1000.0).round());
    }
    if let Some(o) = m["viewOffset"].as_f64() {
        a["media_position"] = json!((o / 1000.0).round());
    }
    let user = m["User"]["title"].as_str().unwrap_or("").to_string();
    if !user.is_empty() {
        a["user"] = json!(user);
    }
    if open && let Some(thumb) = ["thumb", "parentThumb", "grandparentThumb"].iter().find_map(|k| s(k)) {
        if thumb.starts_with('/') {
            a["entity_picture"] = json!(format!("{base}{thumb}"));
        } else if thumb.starts_with("http://") || thumb.starts_with("https://") {
            a["entity_picture"] = json!(thumb);
        }
    }
    let name = p["title"].as_str().filter(|s| !s.is_empty()).or(p["product"].as_str()).unwrap_or("Plex").to_string();
    let what = match a["media_series_title"].as_str() {
        Some(show) => format!("{show}: {title}"),
        None => title.to_string(),
    };
    let summary = if user.is_empty() { format!("{what} on {name}") } else { format!("{user}: {what} on {name}") };
    Some(Playing {
        client,
        name,
        product: p["product"].as_str().unwrap_or("").to_string(),
        state,
        kind: if typ == "track" { "music" } else { "video" },
        summary,
        attrs: a,
    })
}

/// A library's icon by its type.
fn library_icon(kind: &str) -> &'static str {
    match kind {
        "movie" => "mdi:movie-open",
        "show" => "mdi:television-classic",
        "artist" => "mdi:music",
        "photo" => "mdi:image-multiple",
        _ => "mdi:folder-play",
    }
}

struct Player {
    entity: Entity,
    client: String,
    /// It takes commands through the server.
    remote: bool,
    /// Something plays on it now.
    active: bool,
    kind: &'static str,
}

struct Server {
    base: String,
    /// Its `machineIdentifier`, slugged.
    key: String,
    name: String,
    info: DeviceInfo,
    /// Pictures load without the token.
    open: bool,
    players: BTreeMap<String, Player>,
    watching: Entity,
    scan: Entity,
    libraries: Vec<(String, Entity)>,
    misses: u32,
    polls: u32,
    /// Plex wants each command numbered.
    commands: u64,
}

fn request(base: &str, path: &str, token: &str) -> Request {
    let mut r = Request::get(format!("{base}{path}"))
        .timeout(TIMEOUT)
        .header("Accept", "application/json")
        .header("X-Plex-Client-Identifier", CLIENT_ID)
        .header("X-Plex-Product", "Runewatt")
        .header("X-Plex-Version", env!("CARGO_PKG_VERSION"));
    if !token.is_empty() {
        r = r.header("X-Plex-Token", token);
    }
    r
}

fn send(r: Request, base: &str) -> Result<Response> {
    let resp = r.send_lan(Trust::TrustOnFirstUse)?;
    match resp.status {
        401 | 403 => Err(Error::invalid(format!(
            "Plex at {base} wants a token: in Plex Web, open any item's ⋯ › Get Info › View XML, and copy the \
             X-Plex-Token=… value from the address bar"
        ))),
        _ => resp.error_for_status(),
    }
}

fn get(base: &str, path: &str, token: &str) -> Result<Value> {
    let v: Value = send(request(base, path, token), base)?.json()?;
    Ok(v["MediaContainer"].clone())
}

impl Server {
    fn get(&self, path: &str, token: &str) -> Result<Value> {
        get(&self.base, path, token)
    }

    /// The apps that take commands through the server.
    fn remotes(&self, token: &str) -> BTreeSet<String> {
        let Ok(c) = self.get("/clients", token) else { return BTreeSet::new() };
        c["Server"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|s| s["protocolCapabilities"].as_str().unwrap_or("").split(',').any(|c| c.trim() == "playback"))
            .filter_map(|s| s["machineIdentifier"].as_str().map(str::to_string))
            .collect()
    }

    fn sessions(&mut self, token: &str) -> Result<()> {
        let list = self.get("/status/sessions", token)?;
        let mut now: Vec<Playing> = vec![];
        for m in list["Metadata"].as_array().into_iter().flatten() {
            if let Some(p) = playing(m, &self.base, self.open)
                && !now.iter().any(|q| q.client == p.client)
            {
                now.push(p);
            }
        }
        let remotes = if now.iter().any(|p| !self.players.contains_key(&slug(&p.client))) {
            Some(self.remotes(token))
        } else {
            None
        };
        for p in &now {
            let id = slug(&p.client);
            if id.is_empty() {
                continue;
            }
            if !self.players.contains_key(&id) {
                let remote = remotes.as_ref().is_some_and(|r| r.contains(&p.client));
                let dev = DeviceInfo::new(format!("plex:{}:{id}", self.key), &p.name)
                    .manufacturer("Plex")
                    .model(p.product.clone())
                    .via(format!("plex:{}", self.key));
                let d = EntityDescription::new("media_player", format!("plex-{}-{id}", self.key))
                    .name(&p.name)
                    .device(&dev)
                    .features(if remote { FEATURES } else { 0 });
                info!(
                    "Plex app {} \"{}\" on {}{}",
                    p.product,
                    p.name,
                    self.name,
                    if remote { "" } else { " (watch only)" }
                );
                let entity = Entity::register(d, "unknown", json!({}))?;
                self.players.insert(
                    id.clone(),
                    Player { entity, client: p.client.clone(), remote, active: false, kind: "video" },
                );
            }
            let pl = self.players.get_mut(&id).expect("inserted");
            pl.active = true;
            pl.kind = p.kind;
            pl.entity.set(p.state, p.attrs.clone())?;
        }
        for pl in self.players.values_mut() {
            if !now.iter().any(|p| p.client == pl.client) {
                pl.active = false;
                pl.entity.set("idle", json!({ "app_name": "Plex" }))?;
            }
        }
        let summary: Vec<&str> = now.iter().map(|p| p.summary.as_str()).collect();
        self.watching.set(&now.len().to_string(), json!({ "unit_of_measurement": "watching", "playing": summary }))?;
        Ok(())
    }

    fn library(&mut self, token: &str) -> Result<()> {
        let sections = self.get("/library/sections", token)?;
        for d in sections["Directory"].as_array().into_iter().flatten() {
            let (Some(key), Some(title)) = (d["key"].as_str(), d["title"].as_str()) else { continue };
            let size = self
                .get(&format!("/library/sections/{key}/all?X-Plex-Container-Start=0&X-Plex-Container-Size=0"), token)?;
            let Some(n) = size["totalSize"].as_u64().or(size["size"].as_u64()) else { continue };
            if !self.libraries.iter().any(|(k, _)| k == key) {
                let e = EntityDescription::new("sensor", format!("plex-{}-library-{}", self.key, slug(key)))
                    .name(title)
                    .device(&self.info)
                    .icon(library_icon(d["type"].as_str().unwrap_or("")))
                    .state_class("measurement");
                self.libraries.push((key.to_string(), Entity::register(e, "unknown", json!({}))?));
            }
            if let Some((_, e)) = self.libraries.iter_mut().find(|(k, _)| k == key) {
                e.set(&n.to_string(), json!({ "unit_of_measurement": "items" }))?;
            }
        }
        Ok(())
    }

    fn poll(&mut self, token: &str) -> Result<()> {
        self.polls = self.polls.wrapping_add(1);
        if let Err(e) = self.sessions(token) {
            self.misses += 1;
            if self.misses == MISSES {
                warn!("Plex {} at {} isn't answering: {e}", self.name, self.base);
                for pl in self.players.values_mut() {
                    pl.active = false;
                    pl.entity.unavailable()?;
                }
                self.watching.unavailable()?;
                for (_, e) in &mut self.libraries {
                    e.unavailable()?;
                }
            }
            return Ok(());
        }
        let back = self.misses >= MISSES;
        if back {
            info!("Plex {} at {} answers again", self.name, self.base);
        }
        self.misses = 0;
        if back || self.polls.is_multiple_of(COUNTS_EVERY) {
            self.library(token)?;
        }
        Ok(())
    }

    /// Sends a playback command to an app through the server.
    fn command(&mut self, token: &str, client: &str, kind: &str, cmd: &str, extra: &str) -> Result<()> {
        self.commands += 1;
        let path = format!("/player/playback/{cmd}?type={kind}&commandID={}{extra}", self.commands);
        let r = request(&self.base, &path, token).header("X-Plex-Target-Client-Identifier", client);
        send(r, &self.base)?;
        Ok(())
    }
}

struct PlexPlugin {
    cfg: Cfg,
    /// By the slug of the `machineIdentifier`.
    servers: BTreeMap<String, Server>,
    ticks: u32,
}

/// Servers that answer GDM: (address, name).
fn gdm() -> Vec<(String, String)> {
    let sock = match UdpSocket::open() {
        Ok(s) => s,
        Err(e) => {
            warn!("looking for Plex: {e}");
            return vec![];
        }
    };
    if let Err(e) = sock.multicast(GDM_GROUP, GDM_PORT, b"M-SEARCH * HTTP/1.1\r\n\r\n") {
        warn!("looking for Plex: {e}");
        return vec![];
    }
    sock.collect(Duration::from_secs(2), 2048)
        .into_iter()
        .filter_map(|d| {
            let (name, port) = gdm_reply(&d.data)?;
            let host = if d.address.contains(':') { format!("[{}]", d.address) } else { d.address.clone() };
            Some((format!("http://{host}:{port}"), name))
        })
        .collect()
}

impl PlexPlugin {
    fn token(&self) -> &str {
        self.cfg.token.trim()
    }

    fn add(&mut self, base: &str, found_as: &str) -> Result<()> {
        if self.servers.values().any(|s| s.base == base) {
            return Ok(());
        }
        let token = self.cfg.token.trim().to_string();
        let identity = get(base, "/identity", "")?;
        let Some(id) = identity["machineIdentifier"].as_str().filter(|s| !s.is_empty()) else {
            bail!("{base} doesn't look like a Plex Media Server");
        };
        let key = slug(id);
        if self.servers.contains_key(&key) {
            return Ok(());
        }
        // Asks for the token when one is needed.
        let root = get(base, "/", &token)?;
        let name = root["friendlyName"]
            .as_str()
            .map(str::trim)
            .filter(|n| !n.is_empty())
            .or(Some(found_as).filter(|n| !n.is_empty()))
            .unwrap_or("Plex")
            .to_string();
        let version = identity["version"].as_str().or(root["version"].as_str()).unwrap_or("").to_string();
        let open = token.is_empty() || get(base, "/library/sections", "").is_ok();
        let info = DeviceInfo::new(format!("plex:{key}"), &name)
            .manufacturer("Plex")
            .model("Plex Media Server")
            .sw_version(version.clone());
        let watching = Entity::register(
            EntityDescription::new("sensor", format!("plex-{key}-watching"))
                .name("Watching")
                .device(&info)
                .icon("mdi:play-network")
                .state_class("measurement"),
            "unknown",
            json!({}),
        )?;
        let scan = Entity::register(
            EntityDescription::new("button", format!("plex-{key}-scan"))
                .name("Scan libraries")
                .device(&info)
                .icon("mdi:folder-refresh"),
            "unknown",
            json!({}),
        )?;
        info!(
            "Plex {version} \"{name}\" at {base}{}",
            if open { "" } else { " (pictures need the token, so none are shown)" }
        );
        let mut s = Server {
            base: base.to_string(),
            key: key.clone(),
            name,
            info,
            open,
            players: BTreeMap::new(),
            watching,
            scan,
            libraries: vec![],
            misses: 0,
            polls: 0,
            commands: 0,
        };
        if let Err(e) = s.sessions(&token) {
            warn!("{base}: {e}");
        }
        if let Err(e) = s.library(&token) {
            warn!("{base}: {e}");
        }
        self.servers.insert(key, s);
        Ok(())
    }

    /// Adds what answers; the first trouble, for settings to show.
    fn scan(&mut self, discover: bool) -> Option<Error> {
        let mut found: Vec<(String, String)> =
            self.cfg.hosts.iter().filter_map(|h| base_url(h)).map(|b| (b, String::new())).collect();
        if discover && self.cfg.discover {
            found.extend(gdm());
        }
        let mut first = None;
        for (b, name) in found {
            if let Err(e) = self.add(&b, &name) {
                warn!("{b}: {e}");
                first.get_or_insert(e);
            }
        }
        first
    }

    fn find(&self, entity_id: &str) -> Option<(String, String)> {
        self.servers.iter().find_map(|(k, s)| {
            s.players.iter().find(|(_, p)| p.entity.id == entity_id).map(|(pk, _)| (k.clone(), pk.clone()))
        })
    }

    fn rescan(&mut self, entity_ids: &[String], library: Option<&str>) -> Result<()> {
        let token = self.token().to_string();
        for s in self.servers.values() {
            if !entity_ids.is_empty() && !entity_ids.contains(&s.scan.id) {
                continue;
            }
            let key = match library.map(str::trim).filter(|l| !l.is_empty()) {
                None => "all".to_string(),
                Some(want) => {
                    let sections = s.get("/library/sections", &token)?;
                    sections["Directory"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .find(|d| d["title"].as_str().is_some_and(|t| t.eq_ignore_ascii_case(want)))
                        .and_then(|d| d["key"].as_str())
                        .ok_or_else(|| Error::invalid(format!("{} has no library called \"{want}\"", s.name)))?
                        .to_string()
                }
            };
            send(request(&s.base, &format!("/library/sections/{key}/refresh"), &token), &s.base)?;
            info!("scanning {} on Plex {}", if key == "all" { "every library" } else { "a library" }, s.name);
        }
        Ok(())
    }

    fn media(&mut self, call: &ServiceCall, eid: &str) -> Result<()> {
        let token = self.token().to_string();
        let Some((sk, pk)) = self.find(eid) else { return Ok(()) };
        let server = self.servers.get_mut(&sk).expect("found");
        let pl = &server.players[&pk];
        if !pl.remote {
            bail!("{eid}'s Plex app doesn't take commands from elsewhere");
        }
        if !pl.active {
            bail!("nothing is playing on {eid}");
        }
        let (client, kind, playing) = (pl.client.clone(), pl.kind, pl.entity.state() == Some("playing"));
        let (cmd, extra) = match call.service.as_str() {
            "media_play" => ("play", String::new()),
            "media_pause" => ("pause", String::new()),
            "media_play_pause" => (if playing { "pause" } else { "play" }, String::new()),
            "media_stop" => ("stop", String::new()),
            "media_next_track" => ("skipNext", String::new()),
            "media_previous_track" => ("skipPrevious", String::new()),
            "media_seek" => {
                let at = call.f64("seek_position").ok_or_else(|| Error::invalid("media_seek needs `seek_position`"))?;
                ("seekTo", format!("&offset={}", (at.max(0.0) * 1000.0).round() as u64))
            }
            _ => return Err(call.unsupported()),
        };
        server.command(&token, &client, kind, cmd, &extra)
    }
}

impl Plugin for PlexPlugin {
    fn init(config: Config) -> Result<Self> {
        let cfg: Cfg = config.de()?;
        if !cfg.discover && cfg.hosts.iter().all(|h| h.trim().is_empty()) {
            bail!("discovery is off and no addresses are set: turn discovery on or add an address");
        }
        if let Some(bad) = cfg.hosts.iter().find(|h| !h.trim().is_empty() && base_url(h).is_none()) {
            return Err(Error::invalid(format!("{bad:?} isn't a Plex address (like 192.168.1.5 or plex.lan:32400)")));
        }
        let mut me = PlexPlugin { cfg, servers: BTreeMap::new(), ticks: 0 };
        // A missing or wrong token is a settings problem: say so now rather than as a log line.
        if let Some(e) = me.scan(true)
            && me.servers.is_empty()
            && e.to_string().contains("wants a token")
        {
            return Err(e);
        }
        info!("{} Plex servers", me.servers.len());
        ServiceDef::new("plex", "scan_libraries")
            .description("Look for new files in a library (by name), or in every library.")
            .schema(json!({ "type": "object", "properties": { "library": { "type": "string" } } }))
            .register()?;
        ServiceDef::new("plex", "discover").description("Look for Plex servers on the network again.").register()?;
        timers::every("poll", Duration::from_secs(me.cfg.poll_seconds.max(2)))?;
        timers::every("discover", RETRY)?;
        Ok(me)
    }

    fn on_timer(&mut self, timer: &str) -> Result<()> {
        if timer == "discover" {
            self.ticks = self.ticks.wrapping_add(1);
            self.scan(self.ticks.is_multiple_of(10));
            return Ok(());
        }
        let token = self.token().to_string();
        for s in self.servers.values_mut() {
            s.poll(&token)?;
        }
        Ok(())
    }

    fn on_service_call(&mut self, call: ServiceCall) -> Result<Option<Value>> {
        if call.is("plex", "discover") {
            let before = self.servers.len();
            self.scan(true);
            return Ok(Some(json!({ "found": self.servers.len() - before, "servers": self.servers.len() })));
        }
        if call.is("plex", "scan_libraries") {
            let ids: Vec<String> = call.entity_ids.clone();
            self.rescan(&ids, call.str("library"))?;
            return Ok(None);
        }
        if call.is("button", "press") {
            self.rescan(&call.entity_ids, None)?;
            return Ok(None);
        }
        if call.domain != "media_player" {
            return Err(call.unsupported());
        }
        for eid in call.entity_ids.clone() {
            self.media(&call, &eid)?;
        }
        // Apps report back a moment later; show what the server says now.
        let token = self.token().to_string();
        for s in self.servers.values_mut() {
            let _ = s.sessions(&token);
        }
        Ok(None)
    }
}

export_plugin!(PlexPlugin);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses() {
        assert_eq!(base_url("192.168.1.5").as_deref(), Some("http://192.168.1.5:32400"));
        assert_eq!(base_url("plex.lan:32401").as_deref(), Some("http://plex.lan:32401"));
        assert_eq!(base_url("https://plex.home/").as_deref(), Some("https://plex.home"));
        assert_eq!(base_url("ftp://x"), None);
        assert_eq!(slug("4f8a2c1D-77e0"), "4f8a2c1d_77e0");
    }

    #[test]
    fn gdm_answers() {
        let server = b"HTTP/1.0 200 OK\r\nContent-Type: plex/media-server\r\nResource-Identifier: abc\r\nName: Den\r\nPort: 32400\r\nVersion: 1.41.3\r\n\r\n";
        assert_eq!(gdm_reply(server), Some(("Den".into(), 32400)));
        let player = b"HTTP/1.0 200 OK\r\nContent-Type: plex/media-player\r\nName: TV\r\nPort: 32500\r\n\r\n";
        assert_eq!(gdm_reply(player), None);
        assert_eq!(gdm_reply(b"M-SEARCH * HTTP/1.1\r\n\r\n"), None);
    }

    #[test]
    fn reads_sessions() {
        let ep = json!({ "type": "episode", "title": "Pilot", "grandparentTitle": "Show", "parentIndex": 1, "index": 2,
            "duration": 2_600_000, "viewOffset": 600_000, "ratingKey": "42", "thumb": "/library/metadata/42/thumb/1",
            "User": { "title": "sam" },
            "Player": { "machineIdentifier": "tv-1", "title": "Living Room TV", "product": "Plex for Android (TV)", "state": "paused" } });
        let p = playing(&ep, "http://p:32400", true).unwrap();
        assert_eq!(
            (p.client.as_str(), p.name.as_str(), p.state, p.kind),
            ("tv-1", "Living Room TV", "paused", "video")
        );
        assert_eq!(p.attrs["media_content_type"], "episode");
        assert_eq!(p.attrs["media_series_title"], "Show");
        assert_eq!(p.attrs["media_season"], "1");
        assert_eq!(p.attrs["media_episode"], "2");
        assert_eq!(p.attrs["media_position"], 600.0);
        assert_eq!(p.attrs["media_duration"], 2600.0);
        assert_eq!(p.attrs["entity_picture"], "http://p:32400/library/metadata/42/thumb/1");
        assert_eq!(p.summary, "sam: Show: Pilot on Living Room TV");
        assert!(playing(&ep, "http://p:32400", false).unwrap().attrs.get("entity_picture").is_none());

        let track = json!({ "type": "track", "title": "Song", "grandparentTitle": "Various", "originalTitle": "Band",
            "parentTitle": "Album", "Player": { "machineIdentifier": "web", "product": "Plex Web", "state": "playing" } });
        let p = playing(&track, "", false).unwrap();
        assert_eq!((p.name.as_str(), p.kind), ("Plex Web", "music"));
        assert_eq!(p.attrs["media_artist"], "Band");
        assert_eq!(p.attrs["media_album_name"], "Album");
        assert!(playing(&json!({ "type": "movie", "Player": {} }), "", false).is_none());
    }
}
