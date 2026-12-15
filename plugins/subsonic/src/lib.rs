//! A home's own music library from a server that speaks the Subsonic API (Navidrome, Gonic,
//! Airsonic-Advanced, Ampache and others), searched and browsed from a page, and played on
//! speakers Runewatt already controls.
//!
//! The server is checked with `ping` (and `getOpenSubsonicExtensions`, to learn whether it
//! takes API keys and form posts); then what plays on it is read every minute and the
//! library's size every six hours. Failures are told apart: a wrong sign-in or an address
//! that isn't a Subsonic server needs the settings changed (and is only tried again every
//! half hour, so a wrong password doesn't lock the account), a server that is down is tried
//! again with a growing pause.
//!
//! Runewatt serves the music to the speaker itself (see `relay`), so the speaker never gets an
//! address with the account's sign-in in it.
use runewatt_plugin_sdk::prelude::*;
use runewatt_plugin_sdk::services::{ResponseSupport, ServiceDef};

mod api;
mod library;
mod play;
mod relay;

use api::{About, Cfg, Fail, LARGE, SMALL, Server};
use library::{Kind, Song};
use play::{Mode, Speaker};

/// Each request's time limit.
const TIMEOUT: Duration = Duration::from_secs(10);
/// The library's counts are read again this often.
const COUNTS_MS: u64 = 6 * 3600 * 1000;
/// A sign-in or address the server refused is tried again this often (until the settings
/// change or the connection is tested).
const SETUP_RETRY_MS: u64 = 1_800_000;
/// The most speakers offered under "Play on".
const MAX_SPEAKERS: usize = 16;
/// Playing an artist plays this many of their albums at most.
const ARTIST_ALBUMS: usize = 20;
/// ... and this many songs.
const ARTIST_SONGS: usize = 200;
/// The library counts: the unique id and translation key, and the icon.
const COUNTS: [(&str, &str); 4] = [
    ("artists", "mdi:account-music"),
    ("albums", "mdi:album"),
    ("songs", "mdi:music-note"),
    ("playlists", "mdi:playlist-music"),
];

struct Subsonic {
    cfg: Cfg,
    /// The server from the settings, or what is wrong with them.
    server: Result<Server, String>,
    about: About,
    connected: bool,
    failures: u32,
    counts_at: Option<u64>,
    device: DeviceInfo,
    status: Entity,
    now_playing: Entity,
    counts: Vec<Entity>,
    speaker: Entity,
    /// "Play on" choices: (label, entity id).
    speakers: Vec<(String, String)>,
    /// Settings entries that aren't media players.
    ignored: usize,
    /// The chosen speaker's entity id.
    chosen: Option<String>,
    /// The relay addresses each speaker was given, oldest first.
    served: std::collections::HashMap<String, Vec<String>>,
}

fn now() -> u64 {
    timers::now_ms()
}

impl Subsonic {
    // ---- connection ----

    /// Check the server: which extensions it has, then sign in with `ping`.
    fn connect(&mut self) -> Result<(), Fail> {
        let mut s = self.server.clone().map_err(Fail::Setup)?;
        let ext = match s.call("getOpenSubsonicExtensions", &[], true, SMALL, TIMEOUT) {
            Ok(r) => api::extensions(&r),
            Err(Fail::Down(m)) => return Err(Fail::Down(m)),
            // Servers without OpenSubsonic don't know the call.
            Err(_) => vec![],
        };
        let has = |name: &str| ext.iter().any(|e| e == name);
        s.form_post = has("formPost");
        s.use_key = match (s.has_key(), has("apiKeyAuthentication"), s.has_password()) {
            (true, true, _) => true,
            (true, false, false) => {
                return Err(Fail::Setup(
                    "This server doesn't take API keys (it doesn't offer OpenSubsonic API key sign-in). Enter the account's password instead.".into(),
                ));
            }
            _ => false,
        };
        let r = s.call("ping", &[], false, SMALL, TIMEOUT)?;
        self.about = About::of(&r);
        self.server = Ok(s);
        self.connected = true;
        Ok(())
    }

    /// The server, signed in: connects first when it isn't.
    fn ready(&mut self) -> Result<Server> {
        if let Err(why) = &self.server {
            return Err(Error::msg(why.clone()));
        }
        if !self.connected {
            if let Err(f) = self.connect() {
                let _ = self.failed(&f);
                return Err(f.into());
            }
            self.connected_status()?;
        }
        self.server.clone().map_err(Error::msg)
    }

    fn connected_status(&mut self) -> Result<()> {
        let Ok(s) = &self.server else { return Ok(()) };
        let how = if s.use_key { "with an API key" } else { "by token (the password is never sent)" };
        let who = if s.user().is_empty() { String::new() } else { format!(" as {}", s.user()) };
        let mut text = format!("Connected to {} at {}{who}, signed in {how}.", self.about.name(), s.host);
        if self.speakers.is_empty() {
            text.push_str(" Add the speakers to play on under Speakers in Settings.");
        }
        if self.ignored > 0 {
            text.push_str(" Some entries under Speakers aren't media players and are left out.");
        }
        let attrs = json!({
            "error": text,
            "server_type": self.about.kind,
            "server_version": self.about.version,
            "api_version": self.about.api,
            "open_subsonic": self.about.open,
            "auth": if s.use_key { "api_key" } else { "token" },
            "network": if s.local { "local" } else { "internet" },
        });
        self.status.set("connected", attrs)?;
        Ok(())
    }

    /// Show why the server can't be used, and when it is tried again.
    fn failed(&mut self, f: &Fail) -> Result<u64> {
        self.connected = false;
        self.now_playing.unavailable()?;
        let (state, delay) = match f {
            Fail::Down(_) => {
                self.failures = self.failures.saturating_add(1);
                ("unavailable", (5_000u64 << self.failures.min(6)).min(300_000))
            }
            _ => ("needs_setup", SETUP_RETRY_MS),
        };
        self.status.set(state, json!({ "error": f.text() }))?;
        Ok(delay)
    }

    /// Read what plays on the server and, when due, the library's counts.
    fn update(&mut self) -> Result<(), Fail> {
        let s = self.server.clone().map_err(Fail::Setup)?;
        match s.call("getNowPlaying", &[], false, 1 << 20, TIMEOUT) {
            Ok(r) => {
                let (n, entries) = library::now_playing(&r);
                self.now_playing.set(&n.to_string(), json!({ "entries": entries })).map_err(|_| busy())?;
            }
            Err(f @ (Fail::Down(_) | Fail::Setup(_) | Fail::Unsupported(_))) => return Err(f),
            Err(_) => {
                self.now_playing.unavailable().map_err(|_| busy())?;
            }
        }
        if !self.counts.is_empty() && self.counts_at.is_none_or(|at| now().saturating_sub(at) >= COUNTS_MS) {
            self.read_counts(&s)?;
        }
        Ok(())
    }

    fn read_counts(&mut self, s: &Server) -> Result<(), Fail> {
        let keep = |r: Result<Value, Fail>| match r {
            Ok(v) => Ok(Some(v)),
            Err(f @ (Fail::Down(_) | Fail::Setup(_))) => Err(f),
            Err(_) => Ok(None),
        };
        let index = keep(s.call("getArtists", &[], false, LARGE, TIMEOUT))?;
        let scan = keep(s.call("getScanStatus", &[], false, SMALL, TIMEOUT))?;
        let lists = keep(s.call("getPlaylists", &[], false, LARGE, TIMEOUT))?;
        let (artists, albums) = index.as_ref().map(library::counts).unzip();
        let values = [
            artists,
            albums,
            scan.and_then(|v| v["scanStatus"]["count"].as_u64()),
            lists.map(|v| library::list(&v["playlists"]["playlist"]).len() as u64),
        ];
        for (e, v) in self.counts.iter_mut().zip(values) {
            match v {
                Some(n) => e.set(&n.to_string(), json!({})),
                None => e.unavailable(),
            }
            .map_err(|_| busy())?;
        }
        self.counts_at = Some(now());
        Ok(())
    }

    /// Check the server and read it; set the next time to.
    fn poll(&mut self) -> Result<()> {
        if self.server.is_err() {
            return self.not_set_up();
        }
        let result = if self.connected { Ok(()) } else { self.connect() }.and_then(|_| self.update());
        let next = match result {
            Ok(()) => {
                self.failures = 0;
                self.connected_status()?;
                self.cfg.interval() * 1000
            }
            Err(f) => self.failed(&f)?,
        };
        timers::schedule("poll", Duration::from_millis(next), Some(Duration::from_secs(3600)))
    }

    fn not_set_up(&mut self) -> Result<()> {
        let why = self.server.as_ref().err().cloned().unwrap_or_default();
        self.connected = false;
        timers::cancel("poll")?;
        self.now_playing.unavailable()?;
        self.status.set("needs_setup", json!({ "error": why }))?;
        Ok(())
    }

    // ---- speakers ----

    /// Read the speakers from the settings (their names may have changed) and show the choice.
    fn load_speakers(&mut self) -> Result<()> {
        let mut seen = std::collections::BTreeSet::new();
        let mut found = vec![];
        let mut ignored = 0;
        for id in &self.cfg.speakers {
            let id = id.trim();
            let valid = id.strip_prefix("media_player.").is_some_and(|o| {
                !o.is_empty() && o.len() <= 200 && o.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
            });
            if !valid {
                ignored += 1;
                continue;
            }
            if found.len() >= MAX_SPEAKERS || !seen.insert(id.to_owned()) {
                continue;
            }
            let name = runewatt_plugin_sdk::entity::get_state(id)
                .ok()
                .flatten()
                .and_then(|s| runewatt_plugin_sdk::serde_json::from_str::<Value>(&s.attributes).ok())
                .and_then(|a| a["friendly_name"].as_str().map(|n| api::clip(n, 80)))
                .filter(|n| !n.is_empty())
                .unwrap_or_else(|| id.to_owned());
            found.push((id.to_owned(), name));
        }
        self.ignored = ignored;
        self.speakers = play::options(&found);
        if self.chosen.as_ref().is_some_and(|c| !self.speakers.iter().any(|(_, id)| id == c)) {
            self.chosen = None;
        }
        self.show_speaker()
    }

    fn chosen_id(&self) -> Option<&str> {
        self.chosen.as_deref().or_else(|| self.speakers.first().map(|(_, id)| id.as_str()))
    }

    fn show_speaker(&mut self) -> Result<()> {
        let labels: Vec<&str> = self.speakers.iter().map(|(l, _)| l.as_str()).collect();
        let current = self.chosen_id().and_then(|c| self.speakers.iter().find(|(_, id)| id == c));
        match current {
            Some((label, _)) => {
                let label = label.clone();
                self.speaker.set(&label, json!({ "options": labels }))?;
            }
            None => {
                self.speaker.unavailable()?;
            }
        }
        Ok(())
    }

    fn select(&mut self, option: &str) -> Result<()> {
        self.load_speakers()?;
        let id = self
            .speakers
            .iter()
            .find(|(label, id)| label == option || id == option)
            .map(|(_, id)| id.clone())
            .ok_or_else(|| Error::invalid(format!("{option:?} isn't one of the speakers in Settings.")))?;
        storage::set_string("speaker", &id)?;
        self.chosen = Some(id);
        self.show_speaker()
    }

    /// The speaker to play on, checked.
    fn target(&mut self) -> Result<Speaker> {
        self.load_speakers()?;
        let id = self.chosen_id().map(str::to_owned).ok_or_else(|| {
            Error::invalid("Add the speakers to play on under Speakers in Settings, then choose one under Play on.")
        })?;
        let state = runewatt_plugin_sdk::entity::get_state(&id)?;
        let attrs = state
            .as_ref()
            .and_then(|s| runewatt_plugin_sdk::serde_json::from_str::<Value>(&s.attributes).ok())
            .unwrap_or(Value::Null);
        play::speaker(&id, state.as_ref().map(|s| (s.state.as_str(), &attrs)))
    }

    // ---- the page ----

    fn playlists(s: &Server) -> Result<Value> {
        // Not every account may list playlists; the rest of a search still works.
        match s.call("getPlaylists", &[], false, LARGE, TIMEOUT) {
            Ok(v) => Ok(v),
            Err(f @ (Fail::Down(_) | Fail::Setup(_) | Fail::Unsupported(_))) => Err(f.into()),
            Err(_) => Ok(Value::Null),
        }
    }

    fn search(&mut self, query: &str) -> Result<Value> {
        let s = self.ready()?;
        let q = api::clip(query.trim(), 100);
        let lists = Self::playlists(&s)?;
        let items = if q.is_empty() {
            let page = |kind: &str| -> Result<Value> {
                Ok(s.call("getAlbumList2", &[("type", kind.into()), ("size", "20".into())], false, LARGE, TIMEOUT)?)
            };
            library::browse(&lists, &page("newest")?, &page("random")?)
        } else {
            let params = [
                ("query", q.clone()),
                ("artistCount", "10".into()),
                ("albumCount", "20".into()),
                ("songCount", "30".into()),
            ];
            let r = s.call("search3", &params, false, LARGE, TIMEOUT)?;
            library::found(&lists, &q, &r)
        };
        Ok(json!({ "items": items }))
    }

    fn artists(&mut self, query: &str) -> Result<Value> {
        let s = self.ready()?;
        let index = s.call("getArtists", &[], false, LARGE, TIMEOUT)?;
        Ok(json!({ "items": library::artists(&index, &api::clip(query.trim(), 100)) }))
    }

    /// The songs an item stands for.
    fn songs(s: &Server, kind: Kind, id: &str) -> Result<Vec<Song>> {
        let get = |method: &str, id: &str| s.call(method, &[("id", id.to_owned())], false, LARGE, TIMEOUT);
        Ok(match kind {
            Kind::Song => library::song(&get("getSong", id)?["song"]).into_iter().collect(),
            Kind::Album => library::songs(&get("getAlbum", id)?["album"]["song"], library::MAX_SONGS),
            Kind::Playlist => library::songs(&get("getPlaylist", id)?["playlist"]["entry"], library::MAX_SONGS),
            Kind::Artist => {
                let mut out = vec![];
                for album in library::album_ids(&get("getArtist", id)?["artist"], ARTIST_ALBUMS) {
                    if out.len() >= ARTIST_SONGS {
                        break;
                    }
                    let left = ARTIST_SONGS - out.len();
                    out.extend(library::songs(&get("getAlbum", &album)?["album"]["song"], left));
                }
                out
            }
        })
    }

    fn play(&mut self, item: &str, mode: Mode) -> Result<Value> {
        let (kind, id) = library::parse(item)
            .ok_or_else(|| Error::invalid("Choose an album, playlist, artist or song from the search results."))?;
        let speaker = self.target()?;
        // A speaker without a queue is refused before anything is read.
        play::plan(1, mode, speaker.queues)?;
        relay::available()?;
        let s = self.ready()?;
        let mut songs = Self::songs(&s, kind, id)?;
        songs.truncate(relay::MAX_ADDRESSES);
        let mp3 = self.cfg.stream_format == "mp3";
        let steps = play::plan(songs.len(), mode, speaker.queues)?;
        // When each song should start: after the ones before it (and, added at the end of a
        // queue, after what is queued already).
        let mut starts = Vec::with_capacity(songs.len());
        let mut t = if mode == Mode::Add { relay::QUEUED_AHEAD_S } else { 0 };
        for song in &songs {
            starts.push(t);
            t = t.saturating_add(song.secs.unwrap_or(relay::UNKNOWN_S));
        }
        // Replacing the queue: the addresses this speaker had are no longer played.
        let replaced = if mode == Mode::Play { self.served.remove(&speaker.id).unwrap_or_default() } else { vec![] };
        for (i, enqueue) in &steps {
            let song = &songs[*i];
            let url = s.stream_url(&song.id, mp3)?;
            let source = relay::Source {
                url: &url,
                local: s.local,
                ext: play::ext(song, mp3),
                starts_in: starts[*i],
                secs: song.secs,
            };
            let served = relay::publish(&source)?;
            let mine = self.served.entry(speaker.id.clone()).or_default();
            mine.push(served.clone());
            if mine.len() > relay::MAX_ADDRESSES {
                mine.remove(0);
            }
            let data = play::media(song, &served, *enqueue, mp3);
            services::call("media_player", "play_media", &[&speaker.id], &data, false)?;
        }
        relay::revoke(&replaced);
        let what = if steps.len() == 1 { songs[0].title.clone() } else { format!("{} songs", steps.len()) };
        let result = match mode {
            Mode::Play if steps.len() < songs.len() => {
                format!("Playing {what} on {} (it has no queue, so only the first song)", speaker.name)
            }
            Mode::Play => format!("Playing {what} on {}", speaker.name),
            Mode::Next => format!("{what} play next on {}", speaker.name),
            Mode::Add => format!("Added {what} to the queue on {}", speaker.name),
        };
        Ok(json!({ "result": result }))
    }

    // ---- settings ----

    fn apply(&mut self, cfg: Cfg) -> Result<()> {
        self.server = Server::new(&cfg);
        self.cfg = cfg;
        // Runewatt stops serving them when the settings change.
        self.served.clear();
        self.connected = false;
        self.failures = 0;
        self.counts_at = None;
        if self.cfg.library_sensors && self.counts.is_empty() {
            for (uid, icon) in COUNTS {
                let d = EntityDescription::new("sensor", uid)
                    .translation_key(uid)
                    .icon(icon)
                    .state_class("measurement")
                    .device(&self.device);
                self.counts.push(Entity::register(d, "unknown", json!({}))?);
            }
        } else if !self.cfg.library_sensors {
            for e in self.counts.drain(..) {
                runewatt_plugin_sdk::entity::remove(&e.id)?;
            }
        }
        self.load_speakers()
    }
}

/// The host refused to publish a state (it is shutting the plugin down): try again later.
fn busy() -> Fail {
    Fail::Down("Runewatt is busy; reading the server again shortly.".into())
}

impl Plugin for Subsonic {
    fn init(config: Config) -> Result<Self> {
        let cfg: Cfg = config.de()?;
        ServiceDef::new("subsonic", "test_connection")
            .description("Sign in to the music server and read what plays on it.")
            .response(ResponseSupport::Optional)
            .register()?;
        let query = json!({"type":"object","properties":{"query":{"type":"string","maxLength":200}}});
        for (service, description) in [
            ("search", "Your playlists and newest albums, or the albums, artists, songs and playlists that match."),
            ("artists", "The library's artists, or those whose name holds the words."),
        ] {
            ServiceDef::new("subsonic", service)
                .description(description)
                .schema(query.clone())
                .response(ResponseSupport::Only)
                .register()?;
        }
        let id = json!({"type":"object","required":["id"],"properties":{"id":{"type":"string","maxLength":256}}});
        for (service, description) in [
            ("play", "Play an album, playlist, artist or song on the speaker chosen under Play on."),
            ("play_next", "Queue an album, playlist, artist or song to play next on the chosen speaker."),
            ("add", "Add an album, playlist, artist or song to the end of the chosen speaker's queue."),
        ] {
            ServiceDef::new("subsonic", service)
                .description(description)
                .schema(id.clone())
                .response(ResponseSupport::Optional)
                .register()?;
        }
        let device = DeviceInfo::new("subsonic:server", "Music server");
        let status = Entity::register(
            EntityDescription::new("sensor", "connection").translation_key("connection").diagnostic().device(&device),
            "needs_setup",
            json!({"error": "Enter your music server's address, user name and API key or password."}),
        )?;
        let now_playing = Entity::register(
            EntityDescription::new("sensor", "now_playing")
                .translation_key("now_playing")
                .icon("mdi:play-circle")
                .state_class("measurement")
                .device(&device),
            "unknown",
            json!({}),
        )?;
        let speaker = Entity::register(
            EntityDescription::new("select", "speaker").translation_key("speaker").icon("mdi:speaker").device(&device),
            "unknown",
            json!({ "options": [] }),
        )?;
        let mut me = Self {
            server: Err(String::new()),
            cfg: Cfg::default(),
            about: About::default(),
            connected: false,
            failures: 0,
            counts_at: None,
            device,
            status,
            now_playing,
            counts: vec![],
            speaker,
            speakers: vec![],
            ignored: 0,
            chosen: storage::get_string("speaker")?,
            served: Default::default(),
        };
        me.apply(cfg)?;
        me.poll()?;
        Ok(me)
    }

    fn on_timer(&mut self, timer: &str) -> Result<()> {
        match timer {
            "poll" => {
                self.load_speakers()?;
                self.poll()
            }
            _ => Ok(()),
        }
    }

    fn on_config_changed(&mut self, config: Config) -> Result<()> {
        self.apply(config.de()?)?;
        self.poll()
    }

    fn on_service_call(&mut self, call: ServiceCall) -> Result<Option<Value>> {
        let id = || call.str("id").map(str::to_owned).ok_or_else(|| Error::invalid("id is required"));
        match (call.domain.as_str(), call.service.as_str()) {
            ("select", "select_option") => {
                let option = call.str("option").ok_or_else(|| Error::invalid("option is required"))?.to_owned();
                self.select(&option)?;
                Ok(None)
            }
            ("subsonic", "test_connection") => {
                if let Err(why) = &self.server {
                    return Err(Error::invalid(why.clone()));
                }
                self.connected = false;
                self.failures = 0;
                self.counts_at = None;
                self.load_speakers()?;
                self.poll()?;
                if self.status.state() != Some("connected") {
                    bail!("The music server didn't answer as expected. The connection status says why.");
                }
                Ok(Some(json!({ "result": format!("Connected to {}", self.about.name()) })))
            }
            ("subsonic", "search") => self.search(call.str("query").unwrap_or("")).map(Some),
            ("subsonic", "artists") => self.artists(call.str("query").unwrap_or("")).map(Some),
            ("subsonic", "play") => self.play(&id()?, Mode::Play).map(Some),
            ("subsonic", "play_next") => self.play(&id()?, Mode::Next).map(Some),
            ("subsonic", "add") => self.play(&id()?, Mode::Add).map(Some),
            _ => Err(call.unsupported()),
        }
    }
}

export_plugin!(Subsonic);
