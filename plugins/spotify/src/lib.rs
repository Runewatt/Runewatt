//! Spotify through the Web API: what plays on the account's Spotify Connect devices, as a
//! media player, with playback control (Premium), device choice and playlists.
//!
//! Sign-in is authorization code with PKCE for the owner's own Spotify app (no client
//! secret), handed over by pasting the address the browser was sent back to. Playback state
//! is polled: every few seconds while something plays (and right at the end of the item),
//! less often when paused or idle, and never while Spotify asks to wait.
use runewatt_plugin_sdk::prelude::*;
use runewatt_plugin_sdk::services::{ResponseSupport, ServiceDef};
use std::collections::BTreeMap;

mod auth;
mod player;
mod search;

use auth::{Cfg, Pending, Tokens};
use player::{Device, Shown};
use search::Playlist;

const API: &str = "https://api.spotify.com/v1";
/// Devices are listed again this often (and whenever playback moves to one not listed).
const DEVICES_MS: u64 = 300_000;
/// The account's playlists are kept this long for the search box.
const PLAYLISTS_MS: u64 = 300_000;
/// Volume up and down step, in percent.
const VOLUME_STEP: i64 = 5;
/// Playlist names kept for `media_playlist`.
const NAMES: usize = 64;

struct Spotify {
    cfg: Cfg,
    tokens: Option<Tokens>,
    setup: Entity,
    player: Entity,
    devices: Vec<Device>,
    devices_at: u64,
    /// The last playback state (`None`: nothing active).
    playback: Option<Value>,
    /// The account can't control playback (no Premium), learned from Spotify's answer.
    read_only: bool,
    /// Nothing is sent before this time (rate limit, quota or outage).
    retry_at: u64,
    failures: u32,
    /// Why the last request failed: Spotify's `reason` (`NO_ACTIVE_DEVICE`, ...).
    reason: String,
    /// Status shown while waiting on a quota.
    quota: bool,
    /// The last device something played on, for starting playback when none is active.
    last_device: Option<String>,
    playlists: Vec<Playlist>,
    playlists_at: u64,
    names: BTreeMap<String, Option<String>>,
    idle_since: Option<u64>,
}

fn now() -> u64 {
    timers::now_ms()
}

/// Spotify's error: its `reason` and `message`, for a body like
/// `{"error":{"status":403,"message":"...","reason":"PREMIUM_REQUIRED"}}`.
fn spotify_error(r: &Response) -> (String, String) {
    let v: Value = r.json().unwrap_or(Value::Null);
    let e = &v["error"];
    let reason = e["reason"].as_str().or_else(|| v["reason"].as_str()).unwrap_or("");
    let message = e["message"].as_str().or_else(|| e.as_str()).unwrap_or("");
    (player::clip(reason, 40), player::clip(message, 160))
}

impl Spotify {
    fn status(&mut self, state: &str, detail: &str) -> Result<()> {
        let mut attrs = json!({ "error": detail });
        let choices: Vec<Value> =
            self.devices.iter().map(|d| json!({ "value": d.name, "label": d.name, "description": d.kind })).collect();
        if !choices.is_empty() {
            attrs["config_choices"] = json!({ "default_device": choices });
        }
        self.setup.set(state, attrs)?;
        Ok(())
    }

    fn connected(&mut self) -> Result<()> {
        let names: Vec<&str> = self.devices.iter().map(|d| d.name.as_str()).collect();
        let mut text = if names.is_empty() {
            "Signed in. No Spotify Connect device is on right now: open Spotify on a phone, computer or speaker, and it appears here.".to_owned()
        } else {
            format!("Signed in. Spotify Connect devices: {}.", names.join(", "))
        };
        if self.read_only {
            text.push_str(
                " Spotify says this account needs Premium to control playback, so the player only shows what plays.",
            );
        }
        self.status("connected", &text)
    }

    fn auth_lost(&mut self, why: &str) -> Result<()> {
        self.tokens = None;
        storage::delete("tokens")?;
        self.playback = None;
        self.player.unavailable()?;
        timers::cancel("poll")?;
        self.status("needs_setup", why)
    }

    fn wait_left(&self) -> Option<u64> {
        let n = now();
        (n < self.retry_at).then(|| (self.retry_at - n).div_ceil(1000))
    }

    /// Spotify answered 429: wait as long as it says. A used-up quota isn't retried before
    /// its time either, and says so.
    fn rate_limited(&mut self, r: &Response) -> Result<()> {
        let (reason, _) = spotify_error(r);
        let after = r.header("Retry-After").and_then(|s| s.trim().parse::<u64>().ok()).unwrap_or(5);
        let quota = reason == "QUOTA_EXCEEDED";
        let wait = if quota { after.clamp(60, 86_400) } else { after.clamp(1, 3600) };
        self.retry_at = self.retry_at.max(now().saturating_add(wait * 1000));
        self.reason = reason;
        if quota {
            self.quota = true;
            self.status(
                "unavailable",
                &format!(
                    "Spotify says this app's request quota is used up. Runewatt waits {} minutes before asking again.",
                    wait.div_ceil(60)
                ),
            )?;
        }
        Ok(())
    }

    fn token(&mut self, form: &[(&str, &str)]) -> Result<()> {
        if let Some(s) = self.wait_left() {
            bail!("Spotify asked Runewatt to wait. Try again in {s} seconds.");
        }
        let refreshing = form.iter().any(|(k, v)| *k == "grant_type" && *v == "refresh_token");
        let r = Request::post(auth::TOKEN)
            .header("Accept", "application/json")
            .timeout(Duration::from_secs(15))
            .form(form)
            .send()
            .map_err(|_| Error::msg("Could not reach Spotify's sign-in service. Runewatt retries by itself."))?;
        if r.status == 429 {
            self.rate_limited(&r)?;
            bail!("Spotify's sign-in service asked Runewatt to wait. It retries by itself.");
        }
        if !r.ok() {
            if refreshing && matches!(r.status, 400 | 401) {
                self.auth_lost(
                    "Spotify no longer accepts this sign-in (it was revoked or expired). Start sign-in again.",
                )?;
                bail!("Spotify no longer accepts this sign-in. Start sign-in again.");
            }
            if r.status >= 500 {
                bail!("Spotify's sign-in service failed (HTTP {}). Runewatt retries by itself.", r.status);
            }
            bail!(
                "Spotify refused the sign-in (HTTP {}). Check the Client ID and that the redirect URI is registered exactly, then start sign-in again.",
                r.status
            );
        }
        let v: Value = r.json().map_err(|_| Error::msg("Spotify returned an invalid sign-in answer."))?;
        let access = v["access_token"].as_str().filter(|s| !s.is_empty()).ok_or("Spotify returned no access token.")?;
        // A refresh may hand out a new refresh token; keep the old one when it doesn't.
        let refresh = v["refresh_token"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .or_else(|| refreshing.then(|| self.tokens.as_ref().map(|t| t.refresh.clone())).flatten())
            .ok_or("Spotify returned no refresh token. Start sign-in again.")?;
        let ttl = v["expires_in"].as_u64().filter(|t| *t > 0).unwrap_or(3600);
        let tokens = Tokens {
            access: access.to_owned(),
            refresh,
            expires: now().saturating_add(ttl * 1000),
            binding: self.cfg.binding(),
        };
        storage::set_json("tokens", &tokens)?;
        self.tokens = Some(tokens);
        Ok(())
    }

    fn refresh(&mut self) -> Result<()> {
        let refresh = self.tokens.as_ref().ok_or("Start sign-in to connect your Spotify account.")?.refresh.clone();
        let client = self.cfg.client().to_owned();
        self.token(&[("grant_type", "refresh_token"), ("refresh_token", &refresh), ("client_id", &client)])
    }

    /// One Web API request. `Ok(Null)` for an answer without a body (204).
    fn api(&mut self, method: &str, path: &str, query: &[(&str, String)], body: Option<&Value>) -> Result<Value> {
        self.reason.clear();
        if let Some(s) = self.wait_left() {
            bail!("Spotify asked Runewatt to wait. Try again in {s} seconds.");
        }
        if self.tokens.as_ref().is_some_and(|t| now().saturating_add(60_000) >= t.expires) {
            self.refresh()?;
        }
        for attempt in 0..2 {
            let access = self.tokens.as_ref().ok_or("Start sign-in to connect your Spotify account.")?.access.clone();
            let mut req = Request::new(method, format!("{API}{path}"))
                .bearer(&access)
                .header("Accept", "application/json")
                .timeout(Duration::from_secs(15));
            for (k, v) in query {
                req = req.query(k, v);
            }
            req = match body {
                Some(b) => req.json(b)?,
                None if method != "GET" => req.body(Vec::new()),
                None => req,
            };
            let r = req.send().map_err(|_| Error::msg("Could not reach Spotify. Runewatt retries by itself."))?;
            if r.status == 401 && attempt == 0 {
                self.refresh()?;
                continue;
            }
            if r.ok() {
                return Ok(if r.body.iter().all(u8::is_ascii_whitespace) { Value::Null } else { r.json()? });
            }
            if r.status == 429 {
                self.rate_limited(&r)?;
                bail!("Spotify asked Runewatt to slow down. Try again in a moment.");
            }
            let (reason, message) = spotify_error(&r);
            self.reason = reason;
            if r.status == 401 {
                self.auth_lost("Spotify no longer accepts this sign-in. Start sign-in again.")?;
                bail!("Spotify no longer accepts this sign-in. Start sign-in again.");
            }
            match (r.status, self.reason.as_str()) {
                (403, "PREMIUM_REQUIRED") => {
                    if !self.read_only {
                        self.read_only = true;
                        storage::set_json("read_only", &self.cfg.binding())?;
                        self.show(now())?;
                        self.connected()?;
                    }
                    bail!("Spotify Premium is needed to control playback. The player keeps showing what plays.");
                }
                (404, "NO_ACTIVE_DEVICE") => {
                    bail!("No Spotify device is active. Choose one under Source, or set a default device in Settings.")
                }
                (403, _) if method == "GET" => bail!(
                    "Spotify refused access (HTTP 403). An account other than the app's owner must be added under User Management in your Spotify app."
                ),
                (s, _) if s >= 500 => bail!("Spotify failed (HTTP {s}). Try again in a moment."),
                (s, _) if message.is_empty() => bail!("Spotify refused that (HTTP {s})."),
                (s, _) => bail!("Spotify refused that (HTTP {s}): {message}"),
            }
        }
        bail!("Spotify no longer accepts this sign-in. Start sign-in again.")
    }

    fn load_devices(&mut self) -> Result<()> {
        let v = self.api("GET", "/me/player/devices", &[], None)?;
        self.devices = player::devices(&v);
        self.devices_at = now();
        Ok(())
    }

    /// `media_playlist`: the playing playlist's name, from the account's own playlists or
    /// asked for once.
    fn playlist_name(&mut self, uri: &str) -> Option<String> {
        if let Some(p) = self.playlists.iter().find(|p| p.uri == uri) {
            return Some(p.name.clone());
        }
        if let Some(n) = self.names.get(uri) {
            return n.clone();
        }
        let id = uri.rsplit(':').next()?.to_owned();
        let name = self
            .api("GET", &format!("/playlists/{id}"), &[("fields", "name".into())], None)
            .ok()
            .and_then(|v| v["name"].as_str().map(|s| player::clip(s, 160)));
        if self.names.len() >= NAMES {
            self.names.clear();
        }
        self.names.insert(uri.to_owned(), name.clone());
        name
    }

    /// Publish the player from the last playback state.
    fn show(&mut self, at: u64) -> Result<Shown> {
        let mut s = player::shown(self.playback.as_ref(), &self.devices, self.read_only, at);
        if let Some(uri) = s.playlist.clone()
            && self.tokens.is_some()
            && self.wait_left().is_none()
            && let Some(name) = self.playlist_name(&uri)
        {
            s.attrs["media_playlist"] = json!(name);
        }
        self.player.set(s.state, s.attrs.clone())?;
        Ok(s)
    }

    /// Ask Spotify what plays, publish it, and set the next time to ask.
    fn poll(&mut self) -> Result<()> {
        if self.tokens.is_none() {
            return Ok(());
        }
        if let Some(s) = self.wait_left() {
            return self.schedule(s * 1000);
        }
        let fetched = (|| -> Result<Option<Value>> {
            if self.devices.is_empty() || now().saturating_sub(self.devices_at) >= DEVICES_MS {
                self.load_devices()?;
            }
            let v = self.api("GET", "/me/player", &[("additional_types", "track,episode".into())], None)?;
            Ok(v.is_object().then_some(v))
        })();
        match fetched {
            Ok(playback) => {
                let device = playback.as_ref().and_then(|p| player::device(&p["device"]));
                if let Some(id) = device.as_ref().and_then(|d| d.id.clone()) {
                    if self.last_device.as_deref() != Some(&id) {
                        storage::set_string("last_device", &id)?;
                    }
                    if !self.devices.iter().any(|d| d.id.as_deref() == Some(&id)) && self.load_devices().is_err() {
                        self.devices_at = 0;
                    }
                    self.last_device = Some(id);
                }
                self.playback = playback;
                self.failures = 0;
                self.quota = false;
                let at = now();
                let shown = self.show(at)?;
                self.connected()?;
                self.idle_since = match (shown.state, self.idle_since) {
                    ("idle", None) => Some(at),
                    ("idle", since) => since,
                    _ => None,
                };
                let next = match (shown.state, shown.remaining_ms) {
                    ("playing", left) => {
                        let every = self.cfg.interval() * 1000;
                        left.map_or(every, |l| every.min(l + 1500)).max(2000)
                    }
                    ("paused", _) => 30_000,
                    _ if self.idle_since.is_some_and(|s| at - s >= 600_000) => 120_000,
                    _ => 60_000,
                };
                self.schedule(next)
            }
            Err(e) => {
                if self.tokens.is_none() {
                    return Ok(()); // Sign-in lost; the status already says so.
                }
                if let Some(s) = self.wait_left() {
                    if !self.quota {
                        self.status("connected", "Spotify asked Runewatt to slow down for a moment.")?;
                    }
                    return self.schedule(s * 1000);
                }
                self.failures = self.failures.saturating_add(1);
                let delay = (5_000u64 << self.failures.min(6)).min(300_000);
                self.retry_at = now().saturating_add(delay);
                self.player.unavailable()?;
                self.status("unavailable", &e.to_string())?;
                self.schedule(delay)
            }
        }
    }

    fn schedule(&self, ms: u64) -> Result<()> {
        // The repeat is only a safety net: every poll sets the next time itself.
        timers::schedule("poll", Duration::from_millis(ms.max(1000)), Some(Duration::from_secs(300)))
    }

    /// After a command, ask again shortly: Spotify carries commands out asynchronously.
    fn soon(&mut self) -> Result<()> {
        self.devices_at = self.devices_at.min(now().saturating_sub(DEVICES_MS - 10_000));
        self.schedule(1500)
    }

    fn present_pending(&mut self) -> Result<()> {
        if let Some(pending) = storage::get_json::<Pending>("pending")? {
            if !pending.live(&self.cfg, now()) {
                storage::delete("pending")?;
                if self.tokens.is_none() {
                    self.status("needs_setup", "Sign-in expired or the settings changed. Start sign-in again.")?;
                }
            } else {
                let url = auth::sign_in_url(&self.cfg, &pending);
                self.setup.set(
                    "needs_pairing",
                    json!({"authorization_url": url.as_str(), "error": "Open the Spotify sign-in link and choose Agree. Copy the full address the browser then shows (the page itself may not load), paste it into Callback URL in Settings, save, and choose Finish sign-in within 10 minutes."}),
                )?;
            }
        } else if self.tokens.is_none() {
            let why = match self.cfg.validate() {
                Err(e) => e.to_string(),
                Ok(()) => "Choose Start sign-in to connect your Spotify account.".into(),
            };
            self.status("needs_setup", &why)?;
        }
        Ok(())
    }

    fn authorize(&mut self) -> Result<Value> {
        self.cfg.validate()?;
        let mut random = [0u8; 80];
        getrandom::fill(&mut random).map_err(|_| Error::msg("Could not make a secure sign-in state."))?;
        let pending = Pending::new(&self.cfg, &random, now());
        let url = auth::sign_in_url(&self.cfg, &pending);
        storage::set_json("pending", &pending)?;
        self.present_pending()?;
        Ok(json!({ "url": url.as_str() }))
    }

    fn finish(&mut self) -> Result<()> {
        self.cfg.validate()?;
        let pending: Pending = storage::get_json("pending")?.ok_or("Choose Start sign-in first.")?;
        let code = auth::callback_code(&self.cfg, &pending, &self.cfg.callback_url, now())?;
        // Single use, even when the exchange fails: a code is never tried twice.
        storage::delete("pending")?;
        let (client, redirect) = (self.cfg.client().to_owned(), self.cfg.redirect().to_owned());
        if let Err(e) = self.token(&[
            ("grant_type", "authorization_code"),
            ("code", &code),
            ("redirect_uri", &redirect),
            ("client_id", &client),
            ("code_verifier", &pending.verifier),
        ]) {
            self.status("needs_setup", &e.to_string())?;
            return Err(e);
        }
        self.read_only = false;
        storage::delete("read_only")?;
        self.retry_at = 0;
        self.failures = 0;
        self.devices_at = 0;
        self.playlists.clear();
        self.names.clear();
        self.poll()
    }

    // ---- playback commands ----

    /// The device to start playback on when none is active: the default one from
    /// Settings, else the last one used.
    fn fallback_device(&mut self) -> Option<String> {
        if !self.cfg.default_device.trim().is_empty() {
            if player::find(&self.devices, &self.cfg.default_device).is_none() {
                let _ = self.load_devices();
            }
            if let Some(id) = player::find(&self.devices, &self.cfg.default_device).and_then(|d| d.id.clone()) {
                return Some(id);
            }
        }
        self.last_device.clone()
    }

    /// A command that needs an active device: sent as is, and if Spotify says none is
    /// active, once more for the fallback device.
    fn command(&mut self, method: &str, path: &str, query: &[(&str, String)], body: Option<&Value>) -> Result<()> {
        if self.read_only {
            bail!("Spotify Premium is needed to control playback. Sign in again after upgrading.");
        }
        let idle = self.playback.is_none();
        let mut q = query.to_vec();
        let mut targeted = false;
        if idle && let Some(id) = self.fallback_device() {
            q.push(("device_id", id));
            targeted = true;
        }
        let first = self.api(method, path, &q, body);
        let result = match first {
            Err(_) if self.reason == "NO_ACTIVE_DEVICE" && !targeted => match self.fallback_device() {
                Some(id) => {
                    q.push(("device_id", id));
                    self.api(method, path, &q, body).map(|_| ())
                }
                None => first.map(|_| ()),
            },
            other => other.map(|_| ()),
        };
        self.soon()?;
        result
    }

    fn play_uri(&mut self, input: &str, enqueue: bool) -> Result<()> {
        let (kind, uri) = player::spotify_uri(input).ok_or_else(|| {
            Error::invalid("Give a Spotify URI (spotify:track:…) or an open.spotify.com link to a track, episode, album, playlist, artist or show.")
        })?;
        if enqueue {
            if !matches!(kind, "track" | "episode") {
                invalid!("Only a track or an episode can be added to the queue.");
            }
            return self.command("POST", "/me/player/queue", &[("uri", uri)], None);
        }
        self.command("PUT", "/me/player/play", &[], Some(&player::play_body(kind, &uri)))
    }

    fn select_source(&mut self, wanted: &str) -> Result<()> {
        if self.read_only {
            bail!("Spotify Premium is needed to move playback to another device.");
        }
        if player::find(&self.devices, wanted).is_none() {
            self.load_devices()?;
        }
        let d = player::find(&self.devices, wanted)
            .ok_or_else(|| Error::invalid(format!("No Spotify Connect device is called {wanted:?} right now.")))?;
        let id = d.id.clone().ok_or("Spotify doesn't let that device be chosen from here.")?;
        let playing = self.playback.as_ref().is_some_and(|p| p["is_playing"] == true);
        self.api("PUT", "/me/player", &[], Some(&json!({ "device_ids": [id], "play": playing })))?;
        self.last_device = Some(id.clone());
        storage::set_string("last_device", &id)?;
        self.devices_at = 0;
        self.schedule(1500)
    }

    fn volume(&mut self, percent: i64) -> Result<()> {
        self.command("PUT", "/me/player/volume", &[("volume_percent", percent.clamp(0, 100).to_string())], None)
    }

    fn media(&mut self, call: &ServiceCall) -> Result<Option<Value>> {
        let current_volume = || -> Result<i64> {
            self.playback
                .as_ref()
                .and_then(|p| p["device"]["volume_percent"].as_i64())
                .ok_or_else(|| Error::msg("This device doesn't report its volume."))
        };
        match call.service.as_str() {
            "media_play" => self.command("PUT", "/me/player/play", &[], None),
            "media_pause" => self.command("PUT", "/me/player/pause", &[], None),
            "media_play_pause" => {
                if self.playback.as_ref().is_some_and(|p| p["is_playing"] == true) {
                    self.command("PUT", "/me/player/pause", &[], None)
                } else {
                    self.command("PUT", "/me/player/play", &[], None)
                }
            }
            "media_next_track" => self.command("POST", "/me/player/next", &[], None),
            "media_previous_track" => self.command("POST", "/me/player/previous", &[], None),
            "media_seek" => {
                let s = call
                    .f64("seek_position")
                    .filter(|s| s.is_finite() && *s >= 0.0)
                    .ok_or_else(|| Error::invalid("seek_position (seconds) is required"))?;
                self.command("PUT", "/me/player/seek", &[("position_ms", ((s * 1000.0) as u64).to_string())], None)
            }
            "volume_set" => {
                let v = call
                    .f64("volume_level")
                    .filter(|v| (0.0..=1.0).contains(v))
                    .ok_or_else(|| Error::invalid("volume_level from 0 to 1 is required"))?;
                self.volume((v * 100.0).round() as i64)
            }
            "volume_up" => {
                let v = current_volume()?;
                self.volume(v + VOLUME_STEP)
            }
            "volume_down" => {
                let v = current_volume()?;
                self.volume(v - VOLUME_STEP)
            }
            "shuffle_set" => {
                let on = call.bool("shuffle").ok_or_else(|| Error::invalid("shuffle (true or false) is required"))?;
                self.command("PUT", "/me/player/shuffle", &[("state", on.to_string())], None)
            }
            "repeat_set" => {
                let mode = call
                    .str("repeat")
                    .and_then(player::repeat_sent)
                    .ok_or_else(|| Error::invalid("repeat must be off, all or one"))?;
                self.command("PUT", "/me/player/repeat", &[("state", mode.into())], None)
            }
            "select_source" => {
                let source = call.str("source").ok_or_else(|| Error::invalid("source is required"))?.to_owned();
                self.select_source(&source)
            }
            "play_media" => {
                let id = call.str("media_content_id").ok_or_else(|| Error::invalid("media_content_id is required"))?;
                let enqueue = matches!(call.str("enqueue"), Some("add" | "next"));
                self.play_uri(id, enqueue)
            }
            _ => return Err(call.unsupported()),
        }?;
        Ok(None)
    }

    // ---- the search page ----

    fn own_playlists(&mut self) -> Result<()> {
        if !self.playlists.is_empty() && now().saturating_sub(self.playlists_at) < PLAYLISTS_MS {
            return Ok(());
        }
        let mut all = vec![];
        for page in 0..4 {
            let v =
                self.api("GET", "/me/playlists", &[("limit", "50".into()), ("offset", (page * 50).to_string())], None)?;
            let got = search::playlists(&v);
            let more = v["next"].is_string() && v["items"].as_array().is_some_and(|a| a.len() == 50);
            all.extend(got);
            if !more {
                break;
            }
        }
        self.playlists = all;
        self.playlists_at = now();
        Ok(())
    }

    fn search(&mut self, query: &str) -> Result<Value> {
        if self.tokens.is_none() {
            bail!("Sign in to Spotify first (Plugins → Spotify → Setup).");
        }
        let query = player::clip(query.trim(), 100);
        self.own_playlists()?;
        let own = search::own(&self.playlists, &query);
        if query.is_empty() {
            return Ok(json!({ "items": own }));
        }
        let found = self.api(
            "GET",
            "/search",
            &[("q", query.clone()), ("type", "track,album,artist,playlist".into()), ("limit", "10".into())],
            None,
        )?;
        Ok(json!({ "items": search::results(own, &found) }))
    }
}

impl Plugin for Spotify {
    fn init(config: Config) -> Result<Self> {
        let cfg: Cfg = config.de()?;
        let tokens = storage::get_json::<Tokens>("tokens")?.filter(|t| t.binding == cfg.binding());
        if tokens.is_none() {
            storage::delete("tokens")?;
        }
        let read_only = storage::get_json::<String>("read_only")?.is_some_and(|b| b == cfg.binding());
        for (service, description) in [
            ("authorize", "Start signing in to Spotify in the browser."),
            ("finish", "Finish signing in with the Callback URL saved in Settings."),
            ("test_connection", "List the Spotify Connect devices and read what plays."),
        ] {
            ServiceDef::new("spotify", service)
                .description(description)
                .response(ResponseSupport::Optional)
                .register()?;
        }
        ServiceDef::new("spotify", "search")
            .description("The account's playlists, or Spotify's search for songs, albums, artists and playlists.")
            .schema(json!({"type":"object","properties":{"query":{"type":"string","maxLength":200}}}))
            .response(ResponseSupport::Only)
            .register()?;
        ServiceDef::new("spotify", "play")
            .description("Play a Spotify URI or open.spotify.com link on the active device (or the default one).")
            .schema(json!({"type":"object","required":["id"],"properties":{"id":{"type":"string","maxLength":256}}}))
            .response(ResponseSupport::Optional)
            .register()?;
        let device = DeviceInfo::new("spotify:account", "Spotify").manufacturer("Spotify");
        let player = Entity::register(
            EntityDescription::new("media_player", "player").name("Spotify").device_class("speaker").device(&device),
            "unavailable",
            json!({}),
        )?;
        let setup = Entity::register(
            EntityDescription::new("sensor", "connection").translation_key("connection").diagnostic().device(&device),
            "needs_setup",
            json!({"error": "Enter the Client ID of your Spotify app, then choose Start sign-in."}),
        )?;
        let mut me = Self {
            cfg,
            tokens,
            setup,
            player,
            devices: vec![],
            devices_at: 0,
            playback: None,
            read_only,
            retry_at: 0,
            failures: 0,
            reason: String::new(),
            quota: false,
            last_device: storage::get_string("last_device")?,
            playlists: vec![],
            playlists_at: 0,
            names: BTreeMap::new(),
            idle_since: None,
        };
        timers::every("pending", Duration::from_secs(30))?;
        me.present_pending()?;
        me.poll()?;
        Ok(me)
    }

    fn on_timer(&mut self, timer: &str) -> Result<()> {
        match timer {
            "poll" => self.poll(),
            "pending" => self.present_pending(),
            _ => Ok(()),
        }
    }

    fn on_config_changed(&mut self, config: Config) -> Result<()> {
        let cfg: Cfg = config.de()?;
        let changed = cfg.binding() != self.cfg.binding();
        self.cfg = cfg;
        if changed {
            // Another app or redirect: the old sign-in and any started one are void.
            storage::delete("pending")?;
            storage::delete("read_only")?;
            self.read_only = false;
            self.auth_lost("The Spotify app settings changed. Start sign-in again.")?;
        }
        self.present_pending()?;
        if self.tokens.is_some() {
            self.poll()?;
        }
        Ok(())
    }

    fn on_service_call(&mut self, call: ServiceCall) -> Result<Option<Value>> {
        if call.domain == "media_player" {
            return self.media(&call);
        }
        match (call.domain.as_str(), call.service.as_str()) {
            ("spotify", "authorize") => self.authorize().map(Some),
            ("spotify", "finish") => self.finish().map(|_| None),
            ("spotify", "test_connection") => {
                self.cfg.validate()?;
                if self.tokens.is_none() {
                    bail!("Choose Start sign-in and finish it before testing the connection.");
                }
                if let Some(s) = self.wait_left() {
                    bail!("Spotify asked Runewatt to wait. Try again in {s} seconds.");
                }
                // Lets an account that got Premium since control playback again.
                self.read_only = false;
                storage::delete("read_only")?;
                self.devices_at = 0;
                self.failures = 0;
                self.poll()?;
                if self.setup.state() != Some("connected") {
                    bail!("Spotify didn't answer as expected. The connection status says why.");
                }
                Ok(None)
            }
            ("spotify", "search") => self.search(call.str("query").unwrap_or("")).map(Some),
            ("spotify", "play") => {
                let id = call.str("id").ok_or_else(|| Error::invalid("id is required"))?.to_owned();
                self.play_uri(&id, false)?;
                Ok(Some(json!({ "result": "Playing" })))
            }
            _ => Err(call.unsupported()),
        }
    }
}

export_plugin!(Spotify);
