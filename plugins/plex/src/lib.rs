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
//!
//! When a server wants a token and none works, the plugin keeps running and its setup shows a
//! sign-in code for plex.tv/link ([`pin`]); once the code is entered it keeps the token and
//! carries on. A token pasted in the settings still works, and wins.

mod pin;

use pin::{Check, Pin};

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
/// How this install introduces itself to Plex: its own random identifier, which a token from
/// signing in belongs to. Set once in `init`.
static CLIENT: std::sync::OnceLock<String> = std::sync::OnceLock::new();
fn client() -> &'static str {
    CLIENT.get().map_or("runewatt", String::as_str)
}
/// This install's identifier, made the first time.
fn client_id() -> Result<String> {
    if let Some(id) = storage::get("client_id")?.and_then(|b| String::from_utf8(b).ok()).filter(|s| !s.is_empty()) {
        return Ok(id);
    }
    let mut b = [0u8; 16];
    getrandom::fill(&mut b).map_err(|e| Error::msg(format!("random: {e}")))?;
    let id = format!("runewatt-{}", b.iter().map(|x| format!("{x:02x}")).collect::<String>());
    storage::set("client_id", id.as_bytes())?;
    Ok(id)
}
/// Where a token comes from, besides signing in.
const PASTE: &str = "in Plex Web, open any item's ⋯ › Get Info › View XML, and copy the X-Plex-Token=… value from \
                     the address bar into the plugin's settings";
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
        .header("X-Plex-Client-Identifier", client())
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
        401 | 403 => Err(Error::needs_setup(format!(
            "Plex at {base} wants a token: sign in with the code in the plugin's setup, or {PASTE}"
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
            // The token was refused (signed out, revoked): unavailable at once, and the plugin
            // asks for a sign-in.
            let refused = e.is_needs_setup();
            let was = self.misses;
            self.misses = if refused { was.max(MISSES) } else { was + 1 };
            if was < MISSES && self.misses >= MISSES {
                if !refused {
                    warn!("Plex {} at {} isn't answering: {e}", self.name, self.base);
                }
                for pl in self.players.values_mut() {
                    pl.active = false;
                    pl.entity.unavailable()?;
                }
                self.watching.unavailable()?;
                for (_, e) in &mut self.libraries {
                    e.unavailable()?;
                }
            }
            return if refused { Err(e) } else { Ok(()) };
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
    /// The setup status: connected, or a sign-in code while a server wants a token.
    status: Entity,
    /// The token in use: the one in the settings, or the one from signing in.
    token: String,
    /// The token from signing in, kept in storage.
    signed_in: String,
    /// The server that wants a token, while none works.
    wants: Option<String>,
    /// The sign-in code showing.
    pin: Option<Pin>,
    /// Codes that ran out unused in a row.
    lapsed: u32,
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
        &self.token
    }

    /// Tokens to try: the settings' first, then the one from signing in.
    fn tokens(&self) -> Vec<String> {
        let mut v: Vec<String> = Vec::new();
        for t in [self.cfg.token.trim(), self.signed_in.as_str()] {
            if !t.is_empty() && !v.iter().any(|x| x == t) {
                v.push(t.to_string());
            }
        }
        v
    }

    /// Say how things stand after looking for servers, given the first trouble and where.
    fn settle(&mut self, first: Option<(String, Error)>) -> Result<()> {
        if !self.servers.is_empty() {
            self.wants = None;
            self.forget_code()?;
            self.status.set("connected", json!({}))?;
            return Ok(());
        }
        match first {
            Some((base, e)) if e.is_needs_setup() => self.wants_token(base),
            Some((_, e)) => {
                self.status.set("unavailable", json!({ "error": e.to_string() }))?;
                Ok(())
            }
            None => {
                self.status.set(
                    "unavailable",
                    json!({ "error": "No Plex server has answered yet. It keeps looking on the network; or enter its address in the settings." }),
                )?;
                Ok(())
            }
        }
    }

    /// A server wants a token and none works: forget a refused sign-in and show a code.
    fn wants_token(&mut self, base: String) -> Result<()> {
        if !self.signed_in.is_empty() && self.token == self.signed_in {
            info!("Plex refused the token from signing in; asking to sign in again");
            storage::delete("token")?;
            self.signed_in.clear();
        }
        self.wants = Some(base);
        if self.pin.is_none() && self.lapsed >= pin::MAX_LAPSED {
            return Ok(());
        }
        self.show_code()
    }

    /// Show the waiting code, or a new one. Without plex.tv (not allowed), the only way is a
    /// pasted token: a `needs_setup` error, which stops the plugin until its settings change.
    fn show_code(&mut self) -> Result<()> {
        // A shown code that ran out before its check noticed counts as lapsed here too, so a
        // reconnect in between doesn't hand out codes past the limit.
        if self.pin.as_ref().is_some_and(|p| timers::now_ms() >= p.expires_at) {
            self.forget_code()?;
            self.lapsed += 1;
            if self.lapsed >= pin::MAX_LAPSED {
                return self.ran_out();
            }
        }
        let base = self.wants.clone().unwrap_or_default();
        let kept = self.pin.clone().filter(|p| timers::now_ms() < p.expires_at).or_else(Pin::load);
        let pin = match kept {
            Some(p) => p,
            None => match Pin::create(client()) {
                Ok(p) => p,
                Err(e) if e.is_denied() => {
                    let why = format!(
                        "Plex at {base} wants a token: {PASTE}. To sign in with a code instead, allow the plugin to reach plex.tv"
                    );
                    self.status.set("needs_setup", json!({ "error": why }))?;
                    return Err(Error::needs_setup(why));
                }
                Err(e) => {
                    warn!("can't start a Plex sign-in: {e}");
                    let why = format!(
                        "Plex at {base} wants you to sign in, but plex.tv didn't answer ({e}); it tries again. Or {PASTE}."
                    );
                    self.status.set("needs_setup", json!({ "error": why }))?;
                    return Ok(());
                }
            },
        };
        let shown = pin.sign_in();
        let minutes = pin.expires_at.saturating_sub(timers::now_ms()).div_ceil(60_000);
        self.status.set(
            "needs_setup",
            json!({
                "sign_in": shown.to_value(),
                "error": format!(
                    "Plex at {base} wants you to sign in: open plex.tv/link and enter the code {} within {minutes} minutes. Or {PASTE}.",
                    pin.code
                ),
            }),
        )?;
        timers::after(pin::TIMER, pin::EVERY)?;
        self.pin = Some(pin);
        Ok(())
    }

    /// Codes kept running out unused: wait for "Get a new code".
    fn ran_out(&mut self) -> Result<()> {
        self.status.set(
            "needs_setup",
            json!({ "error": format!("The sign-in code ran out. Choose Get a new code to sign in to Plex, or {PASTE}.") }),
        )?;
        Ok(())
    }

    fn forget_code(&mut self) -> Result<()> {
        if self.pin.take().is_some() {
            timers::cancel(pin::TIMER)?;
        }
        Pin::forget()
    }

    /// On the sign-in timer: ask plex.tv whether the code was entered.
    fn check_code(&mut self) -> Result<()> {
        let Some(pin) = self.pin.clone() else { return Ok(()) };
        match pin.check(client()) {
            Err(e) => {
                debug!("asking plex.tv about the sign-in: {e}");
                timers::after(pin::TIMER, pin::EVERY)
            }
            Ok(Check::Waiting) => timers::after(pin::TIMER, pin::EVERY),
            Ok(Check::Gone) => {
                self.forget_code()?;
                self.lapsed += 1;
                if self.lapsed < pin::MAX_LAPSED {
                    return self.show_code();
                }
                self.ran_out()
            }
            Ok(Check::Token(t)) => {
                self.forget_code()?;
                self.lapsed = 0;
                storage::set("token", t.as_bytes())?;
                info!("signed in to Plex");
                self.signed_in = t.clone();
                self.token = t;
                self.wants = None;
                let first = self.scan(true);
                self.settle(first)
            }
        }
    }

    fn add(&mut self, base: &str, found_as: &str) -> Result<()> {
        if self.servers.values().any(|s| s.base == base) {
            return Ok(());
        }
        let mut token = self.token.clone();
        let identity = get(base, "/identity", "")?;
        let Some(id) = identity["machineIdentifier"].as_str().filter(|s| !s.is_empty()) else {
            bail!("{base} doesn't look like a Plex Media Server");
        };
        let key = slug(id);
        if self.servers.contains_key(&key) {
            return Ok(());
        }
        // Asks for the token when one is needed; then the other token, if there is one.
        let mut tried = vec![token.clone()];
        let root = loop {
            match get(base, "/", &token) {
                Ok(r) => break r,
                Err(e) if e.is_needs_setup() => match self.tokens().into_iter().find(|t| !tried.contains(t)) {
                    Some(t) => {
                        tried.push(t.clone());
                        token = t;
                    }
                    None => return Err(e),
                },
                Err(e) => return Err(e),
            }
        };
        self.token = token.clone();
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

    /// Adds what answers; the first trouble and where, for setup to show.
    fn scan(&mut self, discover: bool) -> Option<(String, Error)> {
        let mut found: Vec<(String, String)> =
            self.cfg.hosts.iter().filter_map(|h| base_url(h)).map(|b| (b, String::new())).collect();
        if discover && self.cfg.discover {
            found.extend(gdm());
        }
        let mut first = None;
        for (b, name) in found {
            if let Err(e) = self.add(&b, &name) {
                if e.is_needs_setup() {
                    debug!("{b}: {e}");
                } else {
                    warn!("{b}: {e}");
                }
                // A server that wants a token matters more than one that's down.
                if first.as_ref().is_none_or(|(_, f): &(String, Error)| !f.is_needs_setup() && e.is_needs_setup()) {
                    first = Some((b.clone(), e));
                }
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
        let _ = CLIENT.set(client_id()?);
        let signed_in = storage::get("token")?.and_then(|b| String::from_utf8(b).ok()).unwrap_or_default();
        let status = Entity::register(
            EntityDescription::new("sensor", "connection").name("Plex connection").diagnostic(),
            "unknown",
            json!({}),
        )?;
        let token =
            [cfg.token.trim(), signed_in.as_str()].into_iter().find(|t| !t.is_empty()).unwrap_or("").to_string();
        let mut me = PlexPlugin {
            cfg,
            servers: BTreeMap::new(),
            ticks: 0,
            status,
            token,
            signed_in,
            wants: None,
            pin: None,
            lapsed: 0,
        };
        ServiceDef::new("plex", "scan_libraries")
            .description("Look for new files in a library (by name), or in every library.")
            .schema(json!({ "type": "object", "properties": { "library": { "type": "string" } } }))
            .register()?;
        ServiceDef::new("plex", "discover").description("Look for Plex servers on the network again.").register()?;
        ServiceDef::new("plex", "sign_in")
            .description("Show a new code for plex.tv/link, when a server wants a token.")
            .register()?;
        ServiceDef::new("plex", "test_connection").description("Check that each Plex server answers.").register()?;
        // A server that wants a token shows a sign-in code in setup; without plex.tv this says
        // the plugin needs a token in its settings, and it waits for them.
        let first = me.scan(true);
        me.settle(first)?;
        info!("{} Plex servers", me.servers.len());
        timers::every("poll", Duration::from_secs(me.cfg.poll_seconds.max(2)))?;
        timers::every("discover", RETRY)?;
        Ok(me)
    }

    fn on_timer(&mut self, timer: &str) -> Result<()> {
        if timer == pin::TIMER {
            return self.check_code();
        }
        if timer == "discover" {
            self.ticks = self.ticks.wrapping_add(1);
            let first = self.scan(self.ticks.is_multiple_of(10));
            if self.servers.is_empty() || self.wants.is_some() {
                // Not a failure of this timer: setup says what's wrong.
                if let Err(e) = self.settle(first) {
                    debug!("{e}");
                }
            }
            return Ok(());
        }
        let token = self.token().to_string();
        let mut refused = None;
        for s in self.servers.values_mut() {
            if let Err(e) = s.poll(&token) {
                if e.is_needs_setup() {
                    refused.get_or_insert(s.base.clone());
                } else {
                    return Err(e);
                }
            }
        }
        if let Some(base) = refused
            && self.wants.is_none()
        {
            warn!("Plex at {base} refused the token; asking to sign in again");
            if let Err(e) = self.wants_token(base) {
                debug!("{e}");
            }
        }
        Ok(())
    }

    fn on_service_call(&mut self, call: ServiceCall) -> Result<Option<Value>> {
        if call.is("plex", "sign_in") {
            if self.wants.is_none() {
                return Err(Error::invalid("No Plex server is asking for a sign-in: they all let Runewatt in."));
            }
            self.lapsed = 0;
            self.forget_code()?;
            self.show_code()?;
            return Ok(None);
        }
        if call.is("plex", "test_connection") {
            let first = self.scan(true);
            let token = self.token().to_string();
            let mut trouble = first;
            for s in self.servers.values() {
                if let Err(e) = s.get("/", &token) {
                    trouble = Some((s.base.clone(), e));
                    break;
                }
            }
            match trouble {
                Some((base, e)) if e.is_needs_setup() => {
                    self.wants_token(base)?;
                    return Err(Error::invalid(
                        "Plex wants you to sign in: enter the code shown here at plex.tv/link.",
                    ));
                }
                Some((_, e)) if !self.servers.is_empty() => {
                    self.status.set("unavailable", json!({ "error": e.to_string() }))?;
                    return Err(e);
                }
                other => self.settle(other)?,
            }
            if self.servers.is_empty() {
                return Err(Error::unavailable("No Plex server answered."));
            }
            return Ok(None);
        }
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
