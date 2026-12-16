//! Tesla cars through Tesla's Fleet API: charge, climate, location, locks, doors and windows,
//! tire pressures and software updates, and the commands to lock, unlock, run the climate,
//! charge, honk, flash and open the charge port and trunks.
//!
//! The owner registers a developer app of their own with Tesla. Runewatt makes the app's key
//! pair, serves the public key from the owner's public Runewatt address
//! (`/.well-known/appspecific/com.tesla.3p.public-key.pem`, served by the server from this
//! plugin's storage) and signs commands with the private key, as the vehicle command protocol
//! asks. Cars that still take unsigned commands get the plain REST command instead.
//!
//! Tesla bills each read of a car, each command and each wake. Reads never wake a car: the
//! car list (free) says whether it's awake, the free cached data is read while it sleeps, and
//! the billed full read happens when it wakes, every few minutes while it drives, charges or
//! runs its climate, and every half hour otherwise. Only a command wakes a sleeping car.
use runewatt_plugin_sdk::prelude::*;
use runewatt_plugin_sdk::serde_json;
use runewatt_plugin_sdk::services::{ResponseSupport, ServiceDef};
use runewatt_plugin_sdk::util::{base64_encode, hex};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, VecDeque};

mod auth;
mod command;
mod jobs;
mod pb;
mod signer;
mod vehicle;

use auth::{Cfg, Pending, Tokens};
use command::{Command, clip};
use jobs::Job;
use signer::{Key, Session};
use vehicle::{Optimistic, Units};

const DOMAIN: &str = "tesla_fleet";
/// The app's public key (65-byte uncompressed point). The server's well-known route reads
/// this key from the plugin's storage, so its name is fixed.
const PUBLIC_POINT: &str = "fleet_public_point";
const PRIVATE_KEY: &str = "fleet_private_key";
const KEY_PATH: &str = "/.well-known/appspecific/com.tesla.3p.public-key.pem";
const POLL_MS: u64 = 60_000;
/// Free cached reads: this often while the car is awake, and while it sleeps.
const CACHED_AWAKE_MS: u64 = 120_000;
const CACHED_ASLEEP_MS: u64 = 900_000;
/// A billed full read of an awake car that isn't doing anything.
const IDLE_FULL_MS: u64 = 1_800_000;
/// How long a car's answer to "does it need signed commands, is the key on it" is kept.
const STATUS_MS: u64 = 3_600_000;
/// The same answer while the key isn't on the car yet, so the status clears soon after pairing.
const UNPAIRED_STATUS_MS: u64 = 300_000;
/// Requests a poll may make beyond the car list, so a timer call stays well inside its time.
const READS_PER_POLL: usize = 2;
const TIMEOUT: Duration = Duration::from_secs(9);
const LAST_COMMAND: [&str; 5] = ["queued", "waking", "sending", "done", "failed"];

fn now() -> u64 {
    timers::now_ms()
}

/// The PEM Tesla fetches: the SubjectPublicKeyInfo of a P-256 key.
fn pem(point: &[u8]) -> String {
    const SPKI: [u8; 26] = [
        0x30, 0x59, 0x30, 0x13, 0x06, 0x07, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02, 0x01, 0x06, 0x08, 0x2a, 0x86, 0x48,
        0xce, 0x3d, 0x03, 0x01, 0x07, 0x03, 0x42, 0x00,
    ];
    let mut der = SPKI.to_vec();
    der.extend_from_slice(point);
    let b64 = base64_encode(&der);
    let mut out = String::from("-----BEGIN PUBLIC KEY-----\n");
    for line in b64.as_bytes().chunks(64) {
        out.push_str(&String::from_utf8_lossy(line));
        out.push('\n');
    }
    out.push_str("-----END PUBLIC KEY-----\n");
    out
}

fn random<const N: usize>() -> Result<[u8; N]> {
    let mut b = [0u8; N];
    getrandom::fill(&mut b).map_err(|_| Error::msg("Could not get secure random bytes."))?;
    Ok(b)
}

/// The app's key pair, made once and kept in the plugin's storage.
fn load_key() -> Result<Key> {
    if let Some(b) = storage::get(PRIVATE_KEY)?
        && let Some(k) = Key::from_bytes(&b)
    {
        if storage::get(PUBLIC_POINT)?.as_deref() != Some(&k.public()[..]) {
            storage::set(PUBLIC_POINT, &k.public())?;
        }
        return Ok(k);
    }
    loop {
        let b = random::<32>()?;
        if let Some(k) = Key::from_bytes(&b) {
            storage::set(PRIVATE_KEY, &b)?;
            storage::set(PUBLIC_POINT, &k.public())?;
            return Ok(k);
        }
    }
}

/// Requests Tesla bills, counted per day (UTC) for the connection status.
#[derive(Serialize, Deserialize, Default, Clone, Copy)]
struct Billed {
    day: u64,
    data: u32,
    commands: u32,
    wakes: u32,
}

impl Billed {
    /// US dollars at Tesla's published prices: 500 reads, 1,000 commands or 50 wakes a dollar.
    fn dollars(&self) -> f64 {
        let d = f64::from(self.data) / 500.0 + f64::from(self.commands) / 1000.0 + f64::from(self.wakes) / 50.0;
        (d * 1000.0).round() / 1000.0
    }
}

#[derive(Clone, Copy)]
enum Bill {
    Data,
    Command,
    Wake,
}

/// A Fleet API answer that wasn't handled in general (401, 421, 429, 402, 5xx are).
struct Reply {
    status: u16,
    body: Value,
    text: String,
}

impl Reply {
    fn ok(&self) -> bool {
        (200..300).contains(&self.status)
    }
    /// Tesla's error text, for messages.
    fn error(&self) -> String {
        let e = self.body["error"].as_str().unwrap_or("");
        let d = self.body["error_description"].as_str().unwrap_or("");
        let t = match (e.is_empty(), d.is_empty()) {
            (true, true) => self.text.trim().to_owned(),
            (false, true) => e.to_owned(),
            (true, false) => d.to_owned(),
            (false, false) => format!("{e}: {d}"),
        };
        clip(&t, 200)
    }
}

pub(crate) struct Car {
    vin: String,
    name: String,
    /// online, asleep, offline or unknown, from the car list.
    state: String,
    data: Value,
    units: Units,
    dev: DeviceInfo,
    entities: BTreeMap<&'static str, Entity>,
    full_at: u64,
    cached_at: u64,
    /// Tesla keeps no cached data for this car (412).
    no_cache: bool,
    /// A full read is wanted at this time (after a command, or asked for).
    refresh_at: Option<u64>,
    last: (String, Value),
    opt: Optimistic,
    /// Whether the car only takes signed commands, and whether Runewatt's key is on it.
    signing: Option<bool>,
    paired: Option<bool>,
    status_at: u64,
    sessions: BTreeMap<u8, Session>,
}

impl Car {
    fn new(vin: &str, name: &str) -> Result<Self> {
        let dev = vehicle::device(vin, name);
        let mut car = Car {
            vin: vin.to_owned(),
            name: name.to_owned(),
            state: "unknown".into(),
            data: Value::Null,
            units: Units::default(),
            dev,
            entities: BTreeMap::new(),
            full_at: 0,
            cached_at: 0,
            no_cache: false,
            refresh_at: None,
            last: ("unknown".into(), json!({ "options": LAST_COMMAND })),
            opt: Optimistic::default(),
            signing: None,
            paired: None,
            status_at: 0,
            sessions: BTreeMap::new(),
        };
        car.register(|_| true)?;
        Ok(car)
    }

    fn register(&mut self, which: impl Fn(&str) -> bool) -> Result<()> {
        let shown = vehicle::render(&self.data, self.units, &self.state, &self.opt, &self.last);
        for (key, platform) in vehicle::ENTITIES {
            if !which(key) {
                continue;
            }
            let desc = vehicle::describe(&self.vin, key, platform, self.units, &self.dev);
            let (state, attrs) = shown.get(key).cloned().unwrap_or_else(|| ("unknown".into(), json!({})));
            self.entities.insert(key, Entity::register(desc, &state, attrs)?);
        }
        Ok(())
    }

    /// Publish every entity from what's known.
    fn show(&mut self) -> Result<()> {
        let shown = vehicle::render(&self.data, self.units, &self.state, &self.opt, &self.last);
        let have_data = self.data.is_object();
        for (key, (state, attrs)) in shown {
            let Some(e) = self.entities.get_mut(key) else { continue };
            // Before the first read, only what's known without one.
            let keep = have_data || matches!(key, "vehicle_state" | "last_command") || vehicle::is_button(key);
            if keep {
                e.set(&state, attrs)?;
            } else {
                e.unavailable()?;
            }
        }
        Ok(())
    }

    fn unavailable(&mut self) -> Result<()> {
        for e in self.entities.values_mut() {
            e.unavailable()?;
        }
        Ok(())
    }

    /// Take a read: its sections over what was known, and the car's units.
    fn take(&mut self, read: &Value, full: bool) -> Result<()> {
        vehicle::merge(&mut self.data, read);
        let units = Units::from_data(&self.data, self.units);
        if units != self.units {
            self.units = units;
            self.register(vehicle::uses_units)?;
        }
        if full {
            if let Some(v) = read["vehicle_state"]["car_version"].as_str() {
                let v = v.split_whitespace().next().unwrap_or(v).to_owned();
                self.dev = self.dev.clone().sw_version(v);
            }
            self.full_at = now();
        }
        self.cached_at = now();
        self.show()
    }

    fn last_command(&mut self, state: &str, cmd: &str, detail: &str) -> Result<()> {
        self.last = (
            state.to_owned(),
            json!({ "options": LAST_COMMAND, "command": cmd, "detail": detail, "at": now() / 1000 }),
        );
        self.show()
    }
}

struct Tesla {
    cfg: Cfg,
    tokens: Option<Tokens>,
    key: Key,
    conn: Entity,
    cars: BTreeMap<String, Car>,
    queue: VecDeque<Job>,
    /// Nothing is sent before this time (Tesla's rate limit).
    retry_at: u64,
    failures: u32,
    /// Why the last poll failed.
    problem: Option<String>,
    billed: Billed,
    /// Domain registration, one region per step, and what each region said.
    register_step: Option<usize>,
    registered: BTreeMap<&'static str, String>,
}

impl Tesla {
    fn wait_left(&self) -> Option<u64> {
        let n = now();
        (n < self.retry_at).then(|| (self.retry_at - n).div_ceil(1000))
    }

    fn bill(&mut self, kind: Bill) -> Result<()> {
        let day = now() / 86_400_000;
        if self.billed.day != day {
            self.billed = Billed { day, ..Billed::default() };
        }
        match kind {
            Bill::Data => self.billed.data += 1,
            Bill::Command => self.billed.commands += 1,
            Bill::Wake => self.billed.wakes += 1,
        }
        storage::set_json("billed", &self.billed)
    }

    fn public_key_url(&self) -> Option<String> {
        self.cfg.domain().ok().map(|d| format!("https://{d}{KEY_PATH}"))
    }

    fn pairing_url(&self) -> Option<String> {
        self.cfg.domain().ok().map(|d| auth::pairing_link(&d))
    }

    /// The connection status, from what's known now.
    fn status(&mut self) -> Result<()> {
        let today = if self.billed.day == now() / 86_400_000 { self.billed } else { Billed::default() };
        let mut attrs = json!({
            "public_key_url": self.public_key_url(),
            "pairing_url": self.pairing_url(),
            "billed_today": {
                "data": today.data, "commands": today.commands, "wakes": today.wakes, "usd": today.dollars(),
            },
        });
        let choices: Vec<Value> = self
            .cars
            .values()
            .map(|c| json!({ "value": c.vin, "label": c.name, "description": vehicle::model(&c.vin) }))
            .collect();
        if !choices.is_empty() {
            attrs["config_choices"] = json!({ "vehicles": choices });
        }
        if !self.registered.is_empty() {
            attrs["registration"] = json!(self.registered);
        }
        let pending = storage::get_json::<Pending>("pending")?.filter(|p| p.live(&self.cfg, now()));
        let (state, text) = if let Some(p) = pending {
            attrs["authorization_url"] = json!(auth::sign_in_url(&self.cfg, &p).as_str());
            ("needs_pairing", "Open the Tesla sign-in link and allow access. Copy the full address the browser then shows (the page itself may not load), paste it into Callback URL in Settings, save, and choose Finish sign-in within 10 minutes.".to_owned())
        } else if self.tokens.is_none() {
            let why = match self.cfg.validate().and_then(|_| self.cfg.domain().map(|_| ())) {
                Err(e) => e.to_string(),
                // Why the last sign-in ended, if it did.
                Ok(()) => self.problem.clone().unwrap_or_else(|| {
                    "Choose Register with Tesla once, then Start sign-in to connect your Tesla account.".into()
                }),
            };
            ("needs_setup", why)
        } else if let Some(car) = self.cars.values().find(|c| c.signing == Some(true) && c.paired == Some(false)) {
            if let Some(url) = self.pairing_url() {
                attrs["authorization_url"] = json!(url);
            }
            (
                "needs_pairing",
                format!(
                    "{} only takes commands signed with a key it knows. Open the pairing link on the phone with the Tesla app, approve Runewatt's key, then tap the key card on the car's center console. Reading the car works meanwhile.",
                    car.name
                ),
            )
        } else if let Some(p) = &self.problem {
            ("unavailable", p.clone())
        } else if self.cars.is_empty() {
            ("connected", "Signed in. No car is on this Tesla account (or none matches Vehicles in Settings).".into())
        } else {
            let list: Vec<String> = self.cars.values().map(|c| format!("{} ({})", c.name, c.state)).collect();
            ("connected", format!("Signed in. {}.", list.join(", ")))
        };
        attrs["error"] = json!(text);
        self.conn.set(state, attrs)?;
        Ok(())
    }

    fn auth_lost(&mut self, why: &str) -> Result<()> {
        self.tokens = None;
        storage::delete("tokens")?;
        self.queue.clear();
        for car in self.cars.values_mut() {
            car.sessions.clear();
            car.unavailable()?;
        }
        self.problem = Some(why.to_owned());
        self.status()
    }

    fn rate_limited(&mut self, r: &Response) {
        let after = r.header("Retry-After").and_then(|s| s.trim().parse::<u64>().ok()).unwrap_or(30);
        self.retry_at = self.retry_at.max(now().saturating_add(after.clamp(1, 3600) * 1000));
    }

    /// The token endpoint: a code exchange, a refresh or a partner token.
    fn token_request(&mut self, form: &[(&str, &str)]) -> Result<Value> {
        if let Some(s) = self.wait_left() {
            bail!("Tesla asked Runewatt to wait. Try again in {s} seconds.");
        }
        let r = Request::post(auth::TOKEN)
            .header("Accept", "application/json")
            .timeout(TIMEOUT)
            .form(form)
            .send()
            .map_err(|_| Error::msg("Could not reach Tesla's sign-in service. Runewatt retries by itself."))?;
        if r.status == 429 {
            self.rate_limited(&r);
            bail!("Tesla's sign-in service asked Runewatt to wait. It retries by itself.");
        }
        let v: Value = r.json().unwrap_or(Value::Null);
        if !r.ok() {
            let refreshing = form.iter().any(|(k, v)| *k == "grant_type" && *v == "refresh_token");
            if refreshing && matches!(r.status, 400 | 401) {
                self.auth_lost("Tesla no longer accepts this sign-in (it was revoked, or a refresh was lost). Start sign-in again.")?;
                bail!("Tesla no longer accepts this sign-in. Start sign-in again.");
            }
            if r.status >= 500 {
                bail!("Tesla's sign-in service failed (HTTP {}). Runewatt retries by itself.", r.status);
            }
            let why = v["error_description"].as_str().or_else(|| v["error"].as_str()).unwrap_or("");
            bail!(
                "Tesla refused (HTTP {}): {}. Check the Client ID, Client Secret and redirect URI of your Tesla app.",
                r.status,
                clip(why, 160)
            );
        }
        Ok(v)
    }

    /// Keep the tokens from a code exchange or a refresh. Tesla's refresh tokens are single
    /// use: the new one is stored before anything else happens.
    fn take_tokens(&mut self, v: &Value) -> Result<()> {
        let access = v["access_token"].as_str().filter(|s| !s.is_empty()).ok_or("Tesla returned no access token.")?;
        let refresh = v["refresh_token"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .or_else(|| self.tokens.as_ref().map(|t| t.refresh.clone()))
            .ok_or("Tesla returned no refresh token. Start sign-in again.")?;
        let ttl = v["expires_in"].as_u64().filter(|t| *t > 0).unwrap_or(28_800);
        let base = self
            .tokens
            .as_ref()
            .map(|t| t.base.clone())
            .filter(|b| !b.is_empty())
            .or_else(|| auth::token_region(access).map(str::to_owned))
            .unwrap_or_default();
        let tokens = Tokens {
            access: access.to_owned(),
            refresh,
            expires: now().saturating_add(ttl * 1000),
            binding: self.cfg.binding(),
            base,
        };
        storage::set_json("tokens", &tokens)?;
        self.tokens = Some(tokens);
        Ok(())
    }

    fn refresh(&mut self) -> Result<()> {
        let refresh = self.tokens.as_ref().ok_or("Start sign-in to connect your Tesla account.")?.refresh.clone();
        let client = self.cfg.client().to_owned();
        let v = self.token_request(&[
            ("grant_type", "refresh_token"),
            ("client_id", &client),
            ("refresh_token", &refresh),
        ])?;
        self.take_tokens(&v)
    }

    fn set_base(&mut self, base: &str) -> Result<()> {
        if let Some(t) = self.tokens.as_mut() {
            t.base = base.to_owned();
            storage::set_json("tokens", t)?;
        }
        Ok(())
    }

    /// One Fleet API request. Refreshes the sign-in, follows a region change, and turns rate
    /// limits, billing and server failures into errors; anything else is the caller's.
    fn api(&mut self, method: &str, path: &str, query: &[(&str, &str)], body: Option<&Value>) -> Result<Reply> {
        if let Some(s) = self.wait_left() {
            bail!("Tesla asked Runewatt to slow down. Try again in {s} seconds.");
        }
        if self.tokens.as_ref().is_some_and(|t| now().saturating_add(60_000) >= t.expires) {
            self.refresh()?;
        }
        let (mut refreshed, mut moved) = (false, false);
        loop {
            let t = self.tokens.as_ref().ok_or("Start sign-in to connect your Tesla account.")?;
            let base = if t.base.is_empty() { auth::NA } else { t.base.as_str() };
            let mut req = Request::new(method, format!("{base}{path}"))
                .bearer(&t.access)
                .header("Accept", "application/json")
                .timeout(TIMEOUT);
            for (k, v) in query {
                req = req.query(k, v);
            }
            req = match body {
                Some(b) => req.json(b)?,
                None if method != "GET" => req.body(Vec::new()),
                None => req,
            };
            let r =
                req.send().map_err(|_| Error::msg("Could not reach Tesla's Fleet API. Runewatt retries by itself."))?;
            let text = clip(&String::from_utf8_lossy(&r.body), 600);
            match r.status {
                401 if !refreshed => {
                    refreshed = true;
                    self.refresh()?;
                    continue;
                }
                401 => {
                    self.auth_lost("Tesla no longer accepts this sign-in. Start sign-in again.")?;
                    bail!("Tesla no longer accepts this sign-in. Start sign-in again.");
                }
                421 => match auth::known_base(&text) {
                    Some(b) if !moved => {
                        moved = true;
                        self.set_base(b)?;
                        continue;
                    }
                    _ => bail!(
                        "Tesla serves this account from a region Runewatt doesn't support (Fleet API China is separate)."
                    ),
                },
                429 => {
                    self.rate_limited(&r);
                    bail!("Tesla's rate limit was reached. Runewatt waits as long as Tesla asks.");
                }
                402 => bail!(
                    "Tesla wants a payment method on your developer account (developer.tesla.com, Billing) before it answers."
                ),
                s if s >= 500 => bail!("Tesla's Fleet API failed (HTTP {s}). Runewatt retries by itself."),
                _ => {}
            }
            let body = serde_json::from_slice(&r.body).unwrap_or(Value::Null);
            return Ok(Reply { status: r.status, body, text });
        }
    }

    /// The account's region, when the sign-in didn't say.
    fn find_region(&mut self) -> Result<()> {
        if self.tokens.as_ref().is_none_or(|t| !t.base.is_empty()) {
            return Ok(());
        }
        let r = self.api("GET", "/api/1/users/region", &[], None)?;
        let base = r.body["response"]["fleet_api_base_url"].as_str().and_then(auth::known_base).unwrap_or(auth::NA);
        // A 421 on the way may already have set it.
        if self.tokens.as_ref().is_some_and(|t| t.base.is_empty()) {
            self.set_base(base)?;
        }
        Ok(())
    }

    // ---- reading the cars ----

    /// The car list: free, and doesn't wake anything.
    fn list(&mut self) -> Result<()> {
        let r = self.api("GET", "/api/1/vehicles", &[], None)?;
        if !r.ok() {
            bail!("Tesla didn't list the cars (HTTP {}): {}", r.status, r.error());
        }
        let wanted = self.cfg.wanted();
        let mut seen = vec![];
        for v in r.body["response"].as_array().into_iter().flatten() {
            let Some(vin) = v["vin"].as_str().map(str::to_ascii_uppercase) else { continue };
            if !wanted.is_empty() && !wanted.contains(&vin) {
                continue;
            }
            let state = v["state"].as_str().unwrap_or("unknown").to_owned();
            if !self.cars.contains_key(&vin) {
                let name = v["display_name"]
                    .as_str()
                    .map(str::trim)
                    .filter(|n| !n.is_empty())
                    .map_or_else(|| format!("Tesla {}", vehicle::model(&vin)), |n| clip(n, 60));
                self.cars.insert(vin.clone(), Car::new(&vin, &name)?);
            }
            let car = self.cars.get_mut(&vin).expect("inserted above");
            if car.state != state {
                if state == "online" {
                    // Just woke (by its owner, or for a command): one full read.
                    car.refresh_at = Some(now());
                } else {
                    // The car's sessions end when it sleeps.
                    car.sessions.clear();
                }
                car.state = state;
                car.show()?;
            }
            seen.push(vin);
        }
        let gone: Vec<String> = self.cars.keys().filter(|v| !seen.contains(v)).cloned().collect();
        for vin in gone {
            if let Some(mut car) = self.cars.remove(&vin) {
                car.unavailable()?;
            }
        }
        Ok(())
    }

    /// A billed full read. `false` when the car turned out to be asleep (408).
    fn full_read(&mut self, vin: &str) -> Result<bool> {
        let path = format!("/api/1/vehicles/{vin}/vehicle_data");
        let endpoints =
            "charge_state;climate_state;drive_state;location_data;vehicle_state;gui_settings;vehicle_config";
        let r = self.api("GET", &path, &[("endpoints", endpoints)], None)?;
        let Some(car) = self.cars.get_mut(vin) else { return Ok(false) };
        match r.status {
            200..300 => {
                self.bill(Bill::Data)?;
                let car = self.cars.get_mut(vin).expect("checked above");
                car.refresh_at = None;
                car.take(&r.body["response"], true)?;
                Ok(true)
            }
            408 => {
                car.state = "asleep".into();
                car.sessions.clear();
                car.show()?;
                Ok(false)
            }
            s => bail!("Tesla didn't read {} (HTTP {s}): {}", car.name, r.error()),
        }
    }

    /// The free cached read: what the car last told Tesla. Never wakes it.
    fn cached_read(&mut self, vin: &str) -> Result<()> {
        let r = self.api("GET", &format!("/api/1/vehicles/{vin}/vehicle_data_cached"), &[], None)?;
        let Some(car) = self.cars.get_mut(vin) else { return Ok(()) };
        match r.status {
            200..300 => car.take(&r.body["response"], false),
            404 => {
                car.cached_at = now();
                Ok(())
            }
            412 => {
                car.no_cache = true;
                Ok(())
            }
            s => bail!("Tesla didn't read {} (HTTP {s}): {}", car.name, r.error()),
        }
    }

    /// Whether the car needs signed commands and has Runewatt's key: free to ask.
    fn fleet_status(&mut self, vins: &[String]) -> Result<()> {
        if vins.is_empty() {
            return Ok(());
        }
        let r = self.api("POST", "/api/1/vehicles/fleet_status", &[], Some(&json!({ "vins": vins })))?;
        if !r.ok() {
            bail!("Tesla didn't say whether the car needs signed commands (HTTP {}): {}", r.status, r.error());
        }
        let resp = &r.body["response"];
        let listed = |field: &str, vin: &str| {
            resp[field]
                .as_array()
                .is_some_and(|a| a.iter().any(|v| v.as_str().is_some_and(|s| s.eq_ignore_ascii_case(vin))))
        };
        for vin in vins {
            let Some(car) = self.cars.get_mut(vin) else { continue };
            let info = &resp["vehicle_info"][vin.as_str()];
            car.signing = info["vehicle_command_protocol_required"].as_bool().or(car.signing).or(Some(true));
            car.paired = if listed("key_paired_vins", vin) {
                Some(true)
            } else if listed("unpaired_vins", vin) {
                Some(false)
            } else {
                car.paired
            };
            car.status_at = now();
        }
        Ok(())
    }

    /// What one car needs read now, if anything: `Some(true)` for a billed full read.
    fn due(&self, car: &Car, at: u64) -> Option<bool> {
        if car.state == "online" {
            let busy = vehicle::is_active(&car.data);
            let every = if busy { self.cfg.active_interval_ms() } else { IDLE_FULL_MS };
            if car.full_at == 0 || car.refresh_at.is_some_and(|r| at >= r) || at.saturating_sub(car.full_at) >= every {
                return Some(true);
            }
            if !car.no_cache && at.saturating_sub(car.cached_at) >= CACHED_AWAKE_MS {
                return Some(false);
            }
            return None;
        }
        (!car.no_cache && at.saturating_sub(car.cached_at) >= CACHED_ASLEEP_MS).then_some(false)
    }

    fn poll(&mut self) -> Result<()> {
        if self.tokens.is_none() || self.wait_left().is_some() {
            return Ok(());
        }
        let result = (|| -> Result<()> {
            self.find_region()?;
            self.list()?;
            let mut budget = READS_PER_POLL;
            let at = now();
            let unknown: Vec<String> = self
                .cars
                .values()
                .filter(|c| {
                    let keep = if c.paired == Some(false) { UNPAIRED_STATUS_MS } else { STATUS_MS };
                    c.signing.is_none() || at.saturating_sub(c.status_at) >= keep
                })
                .map(|c| c.vin.clone())
                .collect();
            if !unknown.is_empty() {
                self.fleet_status(&unknown)?;
                budget -= 1;
            }
            let vins: Vec<String> = self.cars.keys().cloned().collect();
            for vin in vins {
                if budget == 0 {
                    break;
                }
                let Some(full) = self.cars.get(&vin).and_then(|c| self.due(c, at)) else { continue };
                budget -= 1;
                if full {
                    if !self.full_read(&vin)? {
                        // Fell asleep between the list and the read: the cached data instead.
                        if let Some(c) = self.cars.get_mut(&vin) {
                            c.cached_at = 0;
                        }
                    }
                } else {
                    self.cached_read(&vin)?;
                }
            }
            Ok(())
        })();
        match result {
            Ok(()) => {
                self.problem = None;
                self.failures = 0;
            }
            Err(e) => {
                if self.tokens.is_none() {
                    return Ok(());
                }
                self.failures = self.failures.saturating_add(1);
                if self.failures >= 3 {
                    self.problem = Some(e.to_string());
                }
                warn!("Tesla poll: {e}");
            }
        }
        self.status()
    }

    /// Read again soon (after a command, or when asked).
    fn soon(&mut self, vin: &str, ms: u64) -> Result<()> {
        if let Some(c) = self.cars.get_mut(vin) {
            c.refresh_at = Some(now().saturating_add(ms));
        }
        timers::schedule("poll", Duration::from_millis(ms.max(1000)), Some(Duration::from_millis(POLL_MS)))
    }

    // ---- sign-in and registration ----

    fn authorize(&mut self) -> Result<Value> {
        self.cfg.validate()?;
        let pending = Pending::new(&self.cfg, &random::<80>()?, now());
        let url = auth::sign_in_url(&self.cfg, &pending);
        storage::set_json("pending", &pending)?;
        self.status()?;
        Ok(json!({ "url": url.as_str() }))
    }

    fn finish(&mut self) -> Result<Value> {
        self.cfg.validate()?;
        let pending: Pending = storage::get_json("pending")?.ok_or("Choose Start sign-in first.")?;
        let code = auth::callback_code(&self.cfg, &pending, &self.cfg.callback_url, now())?;
        // Single use, even when the exchange fails: a code is never tried twice.
        storage::delete("pending")?;
        let (client, secret, redirect) =
            (self.cfg.client().to_owned(), self.cfg.secret().to_owned(), self.cfg.redirect().to_owned());
        self.tokens = None;
        let v = self.token_request(&[
            ("grant_type", "authorization_code"),
            ("client_id", &client),
            ("client_secret", &secret),
            ("code", &code),
            ("code_verifier", &pending.verifier),
            ("audience", auth::NA),
            ("redirect_uri", &redirect),
        ]);
        let v = match v {
            Ok(v) => v,
            Err(e) => {
                self.problem = Some(e.to_string());
                self.status()?;
                return Err(e);
            }
        };
        self.take_tokens(&v)?;
        self.problem = None;
        self.retry_at = 0;
        self.failures = 0;
        timers::schedule("poll", Duration::from_secs(1), Some(Duration::from_millis(POLL_MS)))?;
        self.status()?;
        Ok(json!({ "result": "Signed in. The cars appear within a minute." }))
    }

    fn register(&mut self) -> Result<Value> {
        self.cfg.validate()?;
        let domain = self.cfg.domain()?;
        self.registered.clear();
        self.register_step = Some(0);
        timers::after("register", Duration::from_secs(1))?;
        Ok(json!({
            "result": format!("Registering {domain} with Tesla in each region. The connection status shows how it went within a minute."),
            "public_key_url": self.public_key_url(),
        }))
    }

    /// One region of the domain registration: a partner token, the registration, and a
    /// check that Tesla has the same public key Runewatt serves.
    fn register_region(&mut self, base: &'static str) -> Result<String> {
        let domain = self.cfg.domain()?;
        let (client, secret) = (self.cfg.client().to_owned(), self.cfg.secret().to_owned());
        let v = self.token_request(&[
            ("grant_type", "client_credentials"),
            ("client_id", &client),
            ("client_secret", &secret),
            ("scope", auth::PARTNER_SCOPES),
            ("audience", base),
        ])?;
        let partner = v["access_token"].as_str().ok_or("Tesla returned no partner token.")?.to_owned();
        let send = |req: Request| {
            req.bearer(&partner)
                .header("Accept", "application/json")
                .timeout(TIMEOUT)
                .send()
                .map_err(|_| Error::msg("Could not reach Tesla's Fleet API."))
        };
        let r = send(Request::post(format!("{base}/api/1/partner_accounts")).json(&json!({ "domain": domain }))?)?;
        if !r.ok() {
            let v: Value = r.json().unwrap_or(Value::Null);
            let why = v["error"].as_str().or_else(|| v["error_description"].as_str()).unwrap_or("");
            bail!(
                "Tesla refused the registration (HTTP {}): {}. Check that {domain} is the Allowed Origin of your Tesla app and that the public key loads from it.",
                r.status,
                clip(why, 160)
            );
        }
        let r = send(Request::get(format!("{base}/api/1/partner_accounts/public_key")).query("domain", &domain))?;
        let v: Value = r.json().unwrap_or(Value::Null);
        let theirs = v["response"]["public_key"].as_str().unwrap_or("").to_ascii_lowercase();
        if theirs != hex(&self.key.public()) {
            bail!("Tesla registered the domain but holds another public key for it. Register again.");
        }
        Ok("registered".into())
    }

    fn register_next(&mut self) -> Result<()> {
        let Some(i) = self.register_step else { return Ok(()) };
        let Some(base) = auth::REGIONS.get(i).copied() else {
            self.register_step = None;
            return self.status();
        };
        let region = if base == auth::NA { "na" } else { "eu" };
        let outcome = self.register_region(base).unwrap_or_else(|e| e.to_string());
        self.registered.insert(region, outcome);
        self.register_step = Some(i + 1);
        timers::after("register", Duration::from_secs(1))?;
        self.status()
    }

    fn present_pending(&mut self) -> Result<()> {
        if let Some(p) = storage::get_json::<Pending>("pending")?
            && !p.live(&self.cfg, now())
        {
            storage::delete("pending")?;
        }
        self.status()
    }

    fn test_connection(&mut self) -> Result<Value> {
        self.cfg.validate()?;
        if self.tokens.is_none() {
            bail!("Choose Start sign-in and finish it before testing the connection.");
        }
        self.find_region()?;
        self.list()?;
        let vins: Vec<String> = self.cars.keys().cloned().collect();
        self.fleet_status(&vins)?;
        self.problem = None;
        self.status()?;
        let cars: Vec<Value> = self
            .cars
            .values()
            .map(|c| {
                json!({ "vin": c.vin, "name": c.name, "state": c.state,
                        "signed_commands": c.signing, "key_on_car": c.paired })
            })
            .collect();
        Ok(json!({ "region": self.tokens.as_ref().map(|t| t.base.clone()), "cars": cars }))
    }

    // ---- entity services ----

    fn target(&self, entity_id: &str) -> Option<(String, &'static str)> {
        self.cars
            .values()
            .find_map(|c| c.entities.iter().find(|(_, e)| e.id == entity_id).map(|(k, _)| (c.vin.clone(), *k)))
    }

    /// The commands an entity service call asks of one car. `None`: wake it only.
    fn commands_for(&self, call: &ServiceCall, car: &Car, key: &str) -> Result<Vec<Option<Command>>> {
        let cs = &car.data["charge_state"];
        let cl = &car.data["climate_state"];
        let value = || {
            call.f64("value")
                .filter(|v| v.is_finite())
                .map(f64::round)
                .ok_or_else(|| Error::invalid("value is required"))
        };
        let cmd = match (call.domain.as_str(), call.service.as_str(), key) {
            ("lock", "lock", "lock") => Command::Lock,
            ("lock", "unlock", "lock") => Command::Unlock,
            ("climate", "turn_on", "climate") => Command::ClimateOn,
            ("climate", "turn_off", "climate") => Command::ClimateOff,
            ("climate", "toggle", "climate") => {
                if cl["is_climate_on"] == true {
                    Command::ClimateOff
                } else {
                    Command::ClimateOn
                }
            }
            ("climate", "set_hvac_mode", "climate") => match call.str("hvac_mode") {
                Some("off") => Command::ClimateOff,
                Some("heat_cool" | "auto" | "heat" | "cool") => Command::ClimateOn,
                _ => invalid!("hvac_mode must be off or heat_cool"),
            },
            ("climate", "set_temperature", "climate") => {
                let t = call
                    .f64("temperature")
                    .filter(|t| t.is_finite())
                    .ok_or_else(|| Error::invalid("temperature is required"))?;
                let (lo, hi) =
                    (cl["min_avail_temp"].as_f64().unwrap_or(15.0), cl["max_avail_temp"].as_f64().unwrap_or(28.0));
                if !(lo..=hi).contains(&t) {
                    invalid!("The car takes {lo} to {hi} °C.");
                }
                let set = Some(Command::SetTemp(((t * 2.0).round() / 2.0) as f32));
                return Ok(match call.str("hvac_mode") {
                    Some("off") => vec![set, Some(Command::ClimateOff)],
                    Some(_) => vec![set, Some(Command::ClimateOn)],
                    None => vec![set],
                });
            }
            ("switch", "turn_on", "charging") => Command::ChargeStart,
            ("switch", "turn_off", "charging") => Command::ChargeStop,
            ("switch", "toggle", "charging") => {
                if matches!(cs["charging_state"].as_str(), Some("Charging" | "Starting")) {
                    Command::ChargeStop
                } else {
                    Command::ChargeStart
                }
            }
            ("switch", "turn_on", "sentry_mode") => Command::Sentry(true),
            ("switch", "turn_off", "sentry_mode") => Command::Sentry(false),
            ("switch", "toggle", "sentry_mode") => Command::Sentry(car.data["vehicle_state"]["sentry_mode"] != true),
            ("number", "set_value", "charge_limit") => {
                let v = value()?;
                let (lo, hi) = (
                    cs["charge_limit_soc_min"].as_f64().unwrap_or(50.0),
                    cs["charge_limit_soc_max"].as_f64().unwrap_or(100.0),
                );
                if !(lo..=hi).contains(&v) {
                    invalid!("The charge limit must be {lo} to {hi} %.");
                }
                Command::ChargeLimit(v as i32)
            }
            ("number", "set_value", "charging_amps") => {
                let v = value()?;
                let hi = cs["charge_current_request_max"].as_f64().unwrap_or(48.0);
                if !(0.0..=hi).contains(&v) {
                    invalid!("The charging current must be 0 to {hi} A.");
                }
                Command::ChargingAmps(v as i32)
            }
            ("button", "press", "honk") => Command::Honk,
            ("button", "press", "flash_lights") => Command::Flash,
            ("button", "press", "open_charge_port") => Command::ChargePortOpen,
            ("button", "press", "open_trunk") => Command::Trunk,
            ("button", "press", "open_frunk") => Command::Frunk,
            ("button", "press", "wake_up") => return Ok(vec![None]),
            _ => return Err(call.unsupported()),
        };
        Ok(vec![Some(cmd)])
    }

    fn entity_call(&mut self, call: &ServiceCall) -> Result<Option<Value>> {
        let mut done = vec![];
        for eid in &call.entity_ids {
            let Some((vin, key)) = self.target(eid) else { continue };
            if self.tokens.is_none() {
                bail!("Sign in to Tesla first (Plugins, Tesla, Setup).");
            }
            if call.is("button", "press") && key == "refresh" {
                if self.cars[&vin].state != "online" {
                    bail!(
                        "The car is asleep. Runewatt reads it when it wakes; press Wake up to wake it (Tesla bills each wake)."
                    );
                }
                self.soon(&vin, 0)?;
                done.push(json!({ "vin": vin, "result": "reading" }));
                continue;
            }
            for cmd in self.commands_for(call, &self.cars[&vin], key)? {
                self.enqueue(&vin, cmd)?;
            }
            done.push(json!({ "vin": vin, "result": "queued" }));
        }
        if done.is_empty() {
            bail!("That entity isn't one of this plugin's cars.");
        }
        Ok(Some(json!({ "commands": done })))
    }
}

impl Plugin for Tesla {
    fn init(config: Config) -> Result<Self> {
        let cfg: Cfg = config.de()?;
        let tokens = storage::get_json::<Tokens>("tokens")?.filter(|t| t.binding == cfg.binding());
        if tokens.is_none() {
            storage::delete("tokens")?;
        }
        let key = load_key()?;
        for (service, description) in [
            ("authorize", "Start signing in to your Tesla account in the browser."),
            ("finish", "Finish signing in with the Callback URL saved in Settings."),
            (
                "register",
                "Register your public domain and Runewatt's key with Tesla (once, after creating the Tesla app).",
            ),
            ("show_public_key", "The public key Runewatt serves for Tesla, and where."),
            ("pairing_link", "The link that adds Runewatt's key to a car in the Tesla app."),
            (
                "test_connection",
                "List the account's cars and ask Tesla whether each needs signed commands and has the key.",
            ),
        ] {
            ServiceDef::new(DOMAIN, service).description(description).response(ResponseSupport::Optional).register()?;
        }
        let account = DeviceInfo::new("tesla:account", "Tesla account").manufacturer("Tesla");
        let conn = Entity::register(
            EntityDescription::new("sensor", "connection").translation_key("connection").diagnostic().device(&account),
            "needs_setup",
            json!({}),
        )?;
        let billed = storage::get_json::<Billed>("billed")?.unwrap_or_default();
        let mut me = Tesla {
            cfg,
            tokens,
            key,
            conn,
            cars: BTreeMap::new(),
            queue: VecDeque::new(),
            retry_at: 0,
            failures: 0,
            problem: None,
            billed,
            register_step: None,
            registered: BTreeMap::new(),
        };
        timers::every("pending", Duration::from_secs(30))?;
        timers::schedule("poll", Duration::from_secs(2), Some(Duration::from_millis(POLL_MS)))?;
        me.present_pending()?;
        Ok(me)
    }

    fn on_timer(&mut self, timer: &str) -> Result<()> {
        match timer {
            "poll" => self.poll(),
            "cmd" => self.run_queue(),
            "register" => self.register_next(),
            "pending" => self.present_pending(),
            _ => Ok(()),
        }
    }

    fn on_config_changed(&mut self, config: Config) -> Result<()> {
        let cfg: Cfg = config.de()?;
        let signed_out = cfg.binding() != self.cfg.binding();
        let cars_changed = cfg.wanted() != self.cfg.wanted();
        self.cfg = cfg;
        if signed_out {
            // Another app or redirect: the old sign-in and any started one are void.
            storage::delete("pending")?;
            self.auth_lost("The Tesla app settings changed. Start sign-in again.")?;
        }
        if cars_changed && self.tokens.is_some() {
            timers::schedule("poll", Duration::from_secs(1), Some(Duration::from_millis(POLL_MS)))?;
        }
        self.present_pending()
    }

    fn on_service_call(&mut self, call: ServiceCall) -> Result<Option<Value>> {
        if call.domain != DOMAIN {
            return self.entity_call(&call);
        }
        match call.service.as_str() {
            "authorize" => self.authorize().map(Some),
            "finish" => self.finish().map(Some),
            "register" => self.register().map(Some),
            "show_public_key" => Ok(Some(json!({
                "pem": pem(&self.key.public()),
                "url": self.public_key_url(),
                "note": "Runewatt serves this key at the url while the plugin runs. Tesla reads it when you register and when a car adds the key.",
            }))),
            "pairing_link" => {
                let url =
                    self.pairing_url().ok_or_else(|| Error::invalid("Enter the public domain in Settings first."))?;
                Ok(Some(json!({
                    "url": url,
                    "note": "Open the link on the phone with the Tesla app, approve the key, then tap the key card on the car's center console.",
                })))
            }
            "test_connection" => self.test_connection().map(Some),
            _ => Err(call.unsupported()),
        }
    }
}

export_plugin!(Tesla);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pem_is_the_p256_key_info() {
        let mut point = vec![4u8];
        point.extend([7u8; 64]);
        let p = pem(&point);
        assert!(p.starts_with("-----BEGIN PUBLIC KEY-----\nMFkwEwYHKoZIzj0CAQYIKoZIzj0DAQcDQgAEBwcH"));
        assert!(p.ends_with("\n-----END PUBLIC KEY-----\n"));
        assert!(p.lines().all(|l| l.len() <= 64));
    }

    #[test]
    fn billed_requests_cost_at_tesla_prices() {
        let b = Billed { day: 0, data: 250, commands: 100, wakes: 5 };
        assert_eq!(b.dollars(), 0.7);
    }
}
