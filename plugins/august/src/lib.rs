//! August and Yale Access smart locks through the August cloud. The API is unofficial: it is
//! the one the August and Yale Access apps use, as the open `yalexs` library documents it.
//!
//! Sign-in is an email address or phone number with the account password. The first time,
//! August sends a code by email or text to confirm this install (setup actions Send code and
//! Verify code). The install id and the access token are kept in storage, the token is
//! renewed a week before it runs out, and a refused token signs in again once with the saved
//! password (a trusted install needs no new code).
//!
//! Each poll (two minutes by default) reads every lock's details and each house's activity
//! feed. New lock operations become the lock's `changed_by`, a "Last activity" sensor (so
//! they show in the logbook with the person's name) and an `august_activity` event.
//! Commands go to the August cloud, which passes them through the lock's Wi-Fi bridge; they
//! are sent once, never repeated, and the lock is read again 5, 15 and 30 seconds later.
use lock_common::{Activity, Seen, UnlockCode, new_since};
use runewatt_plugin_sdk::entity;
use runewatt_plugin_sdk::prelude::*;
use runewatt_plugin_sdk::services::{ResponseSupport, ServiceDef};
use runewatt_plugin_sdk::setup::Prompt;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

mod api;

use api::{Detail, Lock, SignIn};

const BASE: &str = "https://api-production.august.com";
/// The apps' public API key (it identifies the app, not the account).
const API_KEY: &str = "d9984f29-07a6-816e-e1c9-44ec9d1be431";
const USER_AGENT: &str = "Runewatt-August/0.1";
const TIMEOUT: Duration = Duration::from_secs(20);
/// Commands wait longer: the cloud reaches the lock through its bridge.
const COMMAND_TIMEOUT: Duration = Duration::from_secs(30);
/// The token is renewed when less than this is left.
const RENEW_BEFORE_MS: u64 = 7 * 24 * 3600 * 1000;
/// The lock list is read again this often (new locks, renamed ones).
const LOCKS_EVERY_MS: u64 = 6 * 3600 * 1000;
/// After a command, the lock is read again after these many seconds.
const FOLLOW_UPS: [u64; 3] = [5, 15, 30];
/// A command's in-between state is kept at most this long.
const MOVING_MS: u64 = 45_000;
const MAX_BACKOFF_MS: u64 = 30 * 60 * 1000;
const UNAVAILABLE_AFTER: u32 = 2;
/// New activity entries announced per house per poll, at most.
const MAX_NEW: usize = 10;

fn d_brand() -> String {
    "august".into()
}
fn d_method() -> String {
    "email".into()
}
fn d_poll() -> u64 {
    120
}

#[derive(Deserialize, Default, Clone, PartialEq)]
struct Cfg {
    #[serde(default = "d_brand")]
    brand: String,
    #[serde(default = "d_method")]
    login_method: String,
    #[serde(default)]
    username: String,
    #[serde(default)]
    password: String,
    #[serde(default)]
    verification_code: String,
    #[serde(default)]
    unlock_code: String,
    #[serde(default = "d_poll")]
    poll_seconds: u64,
}

impl Cfg {
    fn method(&self) -> &'static str {
        if self.login_method == "phone" { "phone" } else { "email" }
    }
    fn username(&self) -> String {
        let u = self.username.trim();
        if self.method() == "phone" {
            u.chars().filter(|c| c.is_ascii_digit() || *c == '+').collect()
        } else {
            u.to_owned()
        }
    }
    /// Who signs in: a session from another account or brand isn't used.
    fn who(&self) -> String {
        format!("{}:{}:{}", self.branding(), self.method(), self.username().to_lowercase())
    }
    fn branding(&self) -> &'static str {
        if self.brand == "yale" { "yale" } else { "august" }
    }
    fn brand_name(&self) -> &'static str {
        if self.brand == "yale" { "Yale" } else { "August" }
    }
}

#[derive(Serialize, Deserialize, Clone)]
struct Session {
    who: String,
    token: String,
    /// The install is trusted (the code was confirmed, or wasn't needed).
    validated: bool,
    /// A code was sent for this session.
    #[serde(default)]
    code_sent: bool,
}

/// Why a request failed.
#[derive(Debug, Clone)]
enum Fail {
    /// The token (or the password) was refused.
    Auth,
    /// Too many requests.
    Limited,
    /// The cloud couldn't be reached or didn't answer in time.
    Down(String),
    /// An error status, with August's message when it gave one.
    Status(u16, String),
}

impl Fail {
    fn text(&self, brand: &str) -> String {
        match self {
            Self::Auth => format!("{brand} refused the sign-in."),
            Self::Limited => format!("{brand} is limiting requests; trying again later."),
            Self::Down(m) => m.clone(),
            Self::Status(s, m) if m.is_empty() => format!("The {brand} cloud answered with error {s}."),
            Self::Status(s, m) => format!("The {brand} cloud answered with error {s}: {m}"),
        }
    }
}

/// Settings or the person must act before the plugin tries again.
#[derive(Debug, Clone)]
enum Stop {
    /// Wrong sign-in details.
    Setup(String),
    /// A code is needed: waiting for Send code / Verify code.
    Code,
}

struct Dev {
    house: Option<String>,
    name: String,
    device: DeviceInfo,
    lock: Entity,
    door: Option<Entity>,
    battery: Option<Entity>,
    activity: Entity,
    detail: Option<Detail>,
    changed_by: Option<String>,
    moving: Option<(&'static str, &'static str, u64)>,
}

struct August {
    cfg: Cfg,
    install_id: String,
    session: Option<Session>,
    status: Entity,
    code: UnlockCode,
    devs: BTreeMap<String, Dev>,
    seen: BTreeMap<String, Option<Seen>>,
    locks_read_at: Option<u64>,
    stop: Option<Stop>,
    failures: u32,
    due_ms: u64,
    error: Option<Fail>,
    /// The lock the last command went to, read again by the follow-ups.
    followed: Option<String>,
}

fn now() -> u64 {
    timers::now_ms()
}

fn random_hex<const N: usize>() -> String {
    let mut b = [0u8; N];
    let _ = getrandom::fill(&mut b);
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// A random install id in the shape the apps use (a UUID).
fn new_install_id() -> String {
    let h = random_hex::<16>();
    format!("{}-{}-4{}-a{}-{}", &h[0..8], &h[8..12], &h[13..16], &h[17..20], &h[20..32])
}

fn unreachable(e: &Error) -> String {
    if matches!(e, Error::Host(HostError::Timeout(_))) || e.to_string().contains("timed out") {
        "The August cloud didn't answer in time.".into()
    } else if e.is_denied() {
        "Runewatt isn't allowed to reach the August cloud. Allow the plugin's internet permission.".into()
    } else {
        "The August cloud can't be reached. Check this server's internet connection.".into()
    }
}

impl August {
    // ---- requests ----

    fn request(&self, method: &str, path: &str, version: &str) -> Request {
        let mut r = Request::new(method, format!("{BASE}{path}"))
            .header("x-august-api-key", API_KEY)
            .header("x-kease-api-key", API_KEY)
            .header("x-august-branding", self.cfg.branding())
            .header("x-august-country", "US")
            .header("Accept-Version", version)
            .header("User-Agent", USER_AGENT)
            .timeout(TIMEOUT);
        if let Some(s) = &self.session {
            r = r.header("x-august-access-token", s.token.clone());
        }
        r
    }

    fn send(&self, r: Request) -> Result<Response, Fail> {
        let r = r.send().map_err(|e| Fail::Down(unreachable(&e)))?;
        match r.status {
            401 | 403 => Err(Fail::Auth),
            429 => Err(Fail::Limited),
            s if !(200..300).contains(&s) => {
                let m = r.json::<Value>().ok().and_then(|v| v["message"].as_str().map(|m| lock_common::clip(m, 160)));
                Err(Fail::Status(s, m.unwrap_or_default()))
            }
            _ => Ok(r),
        }
    }

    fn get_json(&self, path: &str, version: &str) -> Result<Value, Fail> {
        let r = self.send(self.request("GET", path, version))?;
        r.json::<Value>().map_err(|_| Fail::Down("The August cloud answered with something unexpected.".into()))
    }

    fn save_session(&mut self, s: Option<Session>) -> Result<()> {
        match &s {
            Some(s) => storage::set_json("session", s)?,
            None => storage::delete("session")?,
        }
        self.session = s;
        Ok(())
    }

    // ---- signing in ----

    /// `POST /session` with the saved email or phone number and password.
    fn sign_in(&mut self) -> Result<()> {
        let brand = self.cfg.brand_name();
        if self.cfg.username().is_empty() || self.cfg.password.is_empty() {
            self.stop = Some(Stop::Setup(format!(
                "Enter the email address or phone number and the password of your {brand} account."
            )));
            return Ok(());
        }
        self.save_session(None)?;
        let body = json!({
            "installId": self.install_id,
            "identifier": format!("{}:{}", self.cfg.method(), self.cfg.username()),
            "password": self.cfg.password,
        });
        let r = self.request("POST", "/session", "0.0.1").json(&body)?;
        let r = match self.send(r) {
            Ok(r) => r,
            Err(Fail::Auth) => {
                self.stop = Some(Stop::Setup(format!(
                    "{brand} didn't accept that {} and password.",
                    if self.cfg.method() == "phone" { "phone number" } else { "email address" }
                )));
                return Ok(());
            }
            Err(f) => {
                self.failed(f)?;
                return Ok(());
            }
        };
        let token = r.header("x-august-access-token").map(str::to_owned);
        let outcome = r.json::<Value>().map(|v| api::sign_in(&v)).unwrap_or(SignIn::NeedsCode);
        let Some(token) = token.filter(|t| !t.is_empty() && t.len() <= 4096) else {
            self.failed(Fail::Down(format!("{brand} signed in but sent no access token.")))?;
            return Ok(());
        };
        match outcome {
            SignIn::BadPassword => {
                self.stop = Some(Stop::Setup(format!("{brand} didn't accept that password.")));
            }
            SignIn::NeedsCode => {
                self.save_session(Some(Session { who: self.cfg.who(), token, validated: false, code_sent: false }))?;
                self.stop = Some(Stop::Code);
            }
            SignIn::Ready => {
                info!("Signed in to {brand}");
                self.save_session(Some(Session { who: self.cfg.who(), token, validated: true, code_sent: false }))?;
                self.stop = None;
                self.error = None;
            }
        }
        Ok(())
    }

    /// Ask August to send a code to the account's email or phone.
    fn send_code(&mut self) -> Result<String> {
        if self.session.as_ref().is_none_or(|s| s.validated) {
            self.sign_in()?;
        }
        let Some(session) = self.session.clone() else {
            return Err(Error::needs_setup(self.status_text()));
        };
        if session.validated {
            return Ok("Already signed in: no code needed.".into());
        }
        let method = self.cfg.method();
        let mut body = json!({ "value": self.cfg.username() });
        if method == "phone" {
            body["smsHashString"] = json!("anY0ZsRmXw+");
        }
        let r = self.request("POST", &format!("/validation/{method}"), "0.0.1").json(&body)?;
        match self.send(r) {
            Ok(_) => {
                self.save_session(Some(Session { code_sent: true, ..session }))?;
                self.stop = Some(Stop::Code);
                self.show_status()?;
                Ok(format!(
                    "Code sent by {}. Enter it under Verification code, save, then choose Verify code.",
                    if method == "phone" { "text message" } else { "email" }
                ))
            }
            Err(f) => Err(Error::unavailable(f.text(self.cfg.brand_name()))),
        }
    }

    /// Confirm the code saved in the settings, then sign in again as a trusted install.
    fn verify_code(&mut self) -> Result<String> {
        let code: String = self.cfg.verification_code.chars().filter(char::is_ascii_digit).collect();
        if code.is_empty() {
            invalid!("Enter the code {} sent under Verification code and save first.", self.cfg.brand_name());
        }
        let Some(session) = self.session.clone().filter(|s| s.code_sent && !s.validated) else {
            if self.session.as_ref().is_some_and(|s| s.validated) {
                return Ok("Already signed in: no code needed.".into());
            }
            invalid!("Choose Send code first, then enter the code it sends.");
        };
        let method = self.cfg.method();
        let mut body = json!({ "code": code });
        body[method] = json!(self.cfg.username());
        let r = self.request("POST", &format!("/validate/{method}"), "0.0.1").json(&body)?;
        match self.send(r) {
            Ok(_) => {}
            Err(Fail::Status(s, _)) if (400..500).contains(&s) => {
                invalid!(
                    "{} didn't accept that code. Check it, or choose Send code for a new one.",
                    self.cfg.brand_name()
                );
            }
            Err(Fail::Auth) => {
                self.save_session(Some(Session { code_sent: false, ..session }))?;
                invalid!("That sign-in ran out. Choose Send code for a new code.");
            }
            Err(f) => return Err(Error::unavailable(f.text(self.cfg.brand_name()))),
        }
        self.sign_in()?;
        if self.session.as_ref().is_some_and(|s| s.validated) {
            self.locks_read_at = None;
            self.poll(true)?;
            Ok(format!("Signed in to {}.", self.cfg.brand_name()))
        } else {
            self.show_status()?;
            Err(Error::needs_setup(self.status_text()))
        }
    }

    /// Renew the token a week before it runs out: `GET /users/houses/mine` hands back a new one.
    fn renew(&mut self) -> Result<(), Fail> {
        let Some(s) = self.session.clone() else { return Ok(()) };
        let Some(expiry) = api::token_expiry(&s.token) else { return Ok(()) };
        if expiry > now() + RENEW_BEFORE_MS {
            return Ok(());
        }
        let r = self.send(self.request("GET", "/users/houses/mine", "0.0.1"))?;
        if let Some(t) = r.header("x-august-access-token").filter(|t| !t.is_empty() && t.len() <= 4096) {
            let _ = self.save_session(Some(Session { token: t.to_owned(), ..s }));
        }
        Ok(())
    }

    // ---- reading ----

    fn read(&mut self) -> Result<(), Fail> {
        self.renew()?;
        if self.locks_read_at.is_none_or(|at| now().saturating_sub(at) >= LOCKS_EVERY_MS) {
            let v = self.get_json("/users/locks/mine", "0.0.1")?;
            self.locks_read_at = Some(now());
            for l in api::locks(&v) {
                self.found(l).map_err(|_| Fail::Down("Runewatt is busy.".into()))?;
            }
        }
        let ids: Vec<String> = self.devs.keys().cloned().collect();
        for id in &ids {
            let v = self.get_json(&format!("/locks/{id}"), "0.0.1")?;
            self.show(id, api::detail(&v)).map_err(|_| Fail::Down("Runewatt is busy.".into()))?;
        }
        let mut houses: Vec<String> = self.devs.values().filter_map(|d| d.house.clone()).collect();
        houses.sort();
        houses.dedup();
        for house in houses {
            let v = self.get_json(&format!("/houses/{house}/activities?limit=20"), "4.0.0")?;
            self.activity(&api::activities(&v)).map_err(|_| Fail::Down("Runewatt is busy.".into()))?;
        }
        Ok(())
    }

    fn found(&mut self, l: Lock) -> Result<()> {
        if let Some(d) = self.devs.get_mut(&l.id) {
            d.house = l.house;
            return Ok(());
        }
        let device = DeviceInfo::new(format!("august:{}", l.id), l.name.clone()).manufacturer(self.cfg.brand_name());
        let lock = Entity::register(
            EntityDescription::new("lock", l.id.clone()).name(l.name.clone()).device(&device),
            "unknown",
            self.lock_attrs(None, None),
        )?;
        let activity = Entity::register(
            EntityDescription::new("sensor", format!("{}-activity", l.id)).translation_key("activity").device(&device),
            "unknown",
            json!({}),
        )?;
        self.seen.entry(l.id.clone()).or_default();
        self.devs.insert(
            l.id.clone(),
            Dev {
                house: l.house,
                name: l.name,
                device,
                lock,
                door: None,
                battery: None,
                activity,
                detail: None,
                changed_by: None,
                moving: None,
            },
        );
        Ok(())
    }

    fn lock_attrs(&self, d: Option<&Detail>, changed_by: Option<&str>) -> Value {
        json!({
            "code_format": self.code.code_format(),
            "changed_by": changed_by,
            "august_status": d.map(|d| d.status.clone()),
            "bridge_online": d.and_then(|d| d.bridge_online),
        })
    }

    fn show(&mut self, id: &str, detail: Detail) -> Result<()> {
        let changed_by = self.devs.get(id).and_then(|d| d.changed_by.clone());
        let attrs = self.lock_attrs(Some(&detail), changed_by.as_deref());
        let Some(d) = self.devs.get_mut(id) else { return Ok(()) };
        let reported = api::lock_state(&detail.status);
        let shown = match d.moving {
            Some((moving, before, until)) if now() < until && reported == before => moving,
            _ => {
                d.moving = None;
                reported
            }
        };
        d.lock.set(shown, attrs)?;
        let device = d.device.clone();
        match api::door(detail.door.as_deref()) {
            Some(open) => {
                if d.door.is_none() {
                    let desc = EntityDescription::new("binary_sensor", format!("{id}-door"))
                        .translation_key("door")
                        .device_class("door")
                        .device(&device);
                    d.door = Some(Entity::register(desc, "unknown", json!({}))?);
                }
                if let Some(e) = d.door.as_mut() {
                    e.set(open.map_or("unknown", |o| if o { "on" } else { "off" }), json!({}))?;
                }
            }
            None => {
                if let Some(e) = d.door.as_mut() {
                    e.unavailable()?;
                }
            }
        }
        if let Some(p) = detail.battery {
            if d.battery.is_none() {
                let desc = EntityDescription::new("sensor", format!("{id}-battery"))
                    .translation_key("battery")
                    .device_class("battery")
                    .unit("%")
                    .state_class("measurement")
                    .diagnostic()
                    .device(&device);
                d.battery = Some(Entity::register(desc, "unknown", json!({}))?);
            }
            if let Some(e) = d.battery.as_mut() {
                e.set(&p.to_string(), json!({}))?;
            }
        }
        d.detail = Some(detail);
        Ok(())
    }

    /// A house's activity feed: the newest entry per lock on its sensor and `changed_by`, and
    /// an event for each entry not seen before.
    fn activity(&mut self, list: &[(String, Activity)]) -> Result<()> {
        let mut changed = false;
        let ids: Vec<String> = self.devs.keys().cloned().collect();
        for id in ids {
            let mine: Vec<Activity> = list.iter().filter(|(d, _)| *d == id).map(|(_, a)| a.clone()).collect();
            let Some(latest) = lock_common::latest(&mine).cloned() else { continue };
            let seen = self.seen.entry(id.clone()).or_default();
            let before = seen.clone();
            let fresh = new_since(seen, &mine, MAX_NEW);
            changed |= *seen != before;
            let d = self.devs.get_mut(&id).expect("listed");
            d.activity.set(&latest.text(), latest.data())?;
            let person = latest.person.clone();
            if d.changed_by != person {
                d.changed_by = person;
                let (detail, by) = (d.detail.clone(), d.changed_by.clone());
                let attrs = self.lock_attrs(detail.as_ref(), by.as_deref());
                let d = self.devs.get_mut(&id).expect("listed");
                let state = d.lock.state().unwrap_or("unknown").to_owned();
                d.lock.set(&state, attrs)?;
            }
            let entity_id = self.devs[&id].lock.id.clone();
            for a in fresh {
                let mut data = a.data();
                data["entity_id"] = json!(entity_id);
                data["text"] = json!(a.text());
                events::fire("august_activity", &data)?;
            }
        }
        if changed {
            storage::set_json("seen", &self.seen)?;
        }
        Ok(())
    }

    /// Read everything if due (or now, when forced).
    fn poll(&mut self, force: bool) -> Result<()> {
        if self.stop.is_some() {
            return self.show_status();
        }
        if !force && self.due_ms > now() {
            return Ok(());
        }
        if self.session.as_ref().is_none_or(|s| !s.validated) {
            // Signing in failed for a passing reason (the cloud was down): try again.
            self.sign_in()?;
            if self.stop.is_some() || self.session.as_ref().is_none_or(|s| !s.validated) {
                return self.show_status();
            }
        }
        match self.read() {
            Ok(()) => {
                self.failures = 0;
                self.error = None;
                self.due_ms = 0;
            }
            Err(Fail::Auth) => {
                // The token was refused: sign in again once with the saved password. A trusted
                // install gets a new token without a code.
                warn!("The access token was refused; signing in again");
                self.sign_in()?;
                if self.stop.is_none() && self.session.as_ref().is_some_and(|s| s.validated) {
                    if let Err(f) = self.read() {
                        if matches!(f, Fail::Auth) {
                            self.stop = Some(Stop::Setup(format!(
                                "{} keeps refusing the sign-in. Check the account in the {} app.",
                                self.cfg.brand_name(),
                                self.cfg.brand_name()
                            )));
                        } else {
                            self.failed(f)?;
                        }
                    }
                } else {
                    self.unavailable_all()?;
                }
            }
            Err(f) => self.failed(f)?,
        }
        self.show_status()
    }

    fn failed(&mut self, f: Fail) -> Result<()> {
        self.failures = self.failures.saturating_add(1);
        let poll_ms = self.cfg.poll_seconds.clamp(60, 3600) * 1000;
        let wait = match f {
            Fail::Limited => (poll_ms << self.failures.min(4)).max(10 * 60 * 1000),
            _ => poll_ms << self.failures.min(4).saturating_sub(1),
        };
        self.due_ms = now() + wait.min(MAX_BACKOFF_MS);
        self.error = Some(f);
        if self.failures >= UNAVAILABLE_AFTER {
            self.unavailable_all()?;
        }
        Ok(())
    }

    fn unavailable_all(&mut self) -> Result<()> {
        for d in self.devs.values_mut() {
            d.lock.unavailable()?;
            d.activity.unavailable()?;
            if let Some(e) = d.door.as_mut() {
                e.unavailable()?;
            }
            if let Some(e) = d.battery.as_mut() {
                e.unavailable()?;
            }
        }
        Ok(())
    }

    fn status_text(&self) -> String {
        let brand = self.cfg.brand_name();
        match &self.stop {
            Some(Stop::Setup(m)) => m.clone(),
            Some(Stop::Code) => {
                let to = if self.cfg.method() == "phone" { "by text message" } else { "by email" };
                if self.session.as_ref().is_some_and(|s| s.code_sent) {
                    format!(
                        "{brand} sent a code {to}. Enter it under Verification code, save, then choose Verify code."
                    )
                } else {
                    format!("{brand} wants to confirm this sign-in with a code. Choose Send code to get one {to}.")
                }
            }
            None => match &self.error {
                Some(f) => f.text(brand),
                None => format!(
                    "Connected to {brand} with {} lock{}. Read every {} seconds through the {brand} cloud.",
                    self.devs.len(),
                    if self.devs.len() == 1 { "" } else { "s" },
                    self.cfg.poll_seconds.clamp(60, 3600)
                ),
            },
        }
    }

    fn show_status(&mut self) -> Result<()> {
        let text = self.status_text();
        let (state, attrs) = match &self.stop {
            Some(Stop::Setup(_)) => ("needs_setup", json!({ "error": text })),
            Some(Stop::Code) => ("needs_pairing", Prompt::new(text).attributes()),
            None if self.session.as_ref().is_none_or(|s| !s.validated) => {
                ("unavailable", json!({ "error": if self.error.is_some() { text } else { "Signing in.".into() } }))
            }
            None if self.error.is_some() && (self.failures >= UNAVAILABLE_AFTER || self.devs.is_empty()) => {
                ("unavailable", json!({ "error": text }))
            }
            None => ("connected", json!({ "error": text, "locks": self.devs.len() })),
        };
        self.status.set(state, attrs)?;
        Ok(())
    }

    // ---- commands ----

    fn command(&mut self, entity_id: &str, service: &str, data: &Value) -> Result<()> {
        let id = self
            .devs
            .iter()
            .find(|(_, d)| d.lock.id == entity_id)
            .map(|(k, _)| k.clone())
            .ok_or_else(|| Error::not_found(format!("{entity_id} isn't an {} lock", self.cfg.brand_name())))?;
        let (op, moving) = match service {
            "lock" => ("lock", "locking"),
            "unlock" => ("unlock", "unlocking"),
            _ => {
                return Err(Error::unsupported(format!(
                    "{} locks here can lock and unlock only",
                    self.cfg.brand_name()
                )));
            }
        };
        self.code.check(service, data, now())?;
        if self.session.as_ref().is_none_or(|s| !s.validated) || self.stop.is_some() {
            return Err(Error::needs_setup(self.status_text()));
        }
        let name = self.devs[&id].name.clone();
        let r = self
            .request("PUT", &format!("/remoteoperate/{id}/{op}"), "0.0.1")
            .query("v", "2.3.1")
            .query("type", "async")
            .timeout(COMMAND_TIMEOUT);
        let result = self.send(r);
        self.followed = Some(id.clone());
        for (i, s) in FOLLOW_UPS.iter().enumerate() {
            timers::after(&format!("follow-{i}"), Duration::from_secs(*s))?;
        }
        let brand = self.cfg.brand_name();
        match result {
            Ok(_) => {
                info!("{service} sent to {name}");
                let d = self.devs.get_mut(&id).expect("found above");
                let before = d.lock.state().unwrap_or("unknown");
                let before = ["locked", "unlocked", "open", "jammed", "unknown"].into_iter().find(|s| *s == before);
                d.moving = before.map(|b| (moving, b, now() + MOVING_MS));
                let (detail, by) = (d.detail.clone(), d.changed_by.clone());
                let attrs = self.lock_attrs(detail.as_ref(), by.as_deref());
                self.devs.get_mut(&id).expect("found above").lock.set(moving, attrs)?;
                Ok(())
            }
            Err(Fail::Status(422, _)) => Err(Error::unavailable(format!(
                "{name}'s Wi-Fi bridge is offline, so the {brand} cloud can't reach it."
            ))),
            Err(Fail::Status(423, _)) => {
                Err(Error::unavailable(format!("{name}'s bridge is busy with another command. Try again in a moment.")))
            }
            Err(Fail::Status(408, _)) | Err(Fail::Status(504, _)) => Err(Error::unavailable(format!(
                "{name} didn't answer through its bridge in time. It may still have moved: check its state before trying again."
            ))),
            Err(Fail::Auth) => {
                // Sign in again on the next poll; the command isn't repeated.
                self.due_ms = 0;
                Err(Error::unavailable(format!(
                    "{brand} refused the sign-in. Runewatt signs in again; check the lock before trying again."
                )))
            }
            Err(Fail::Down(m)) => {
                warn!("{service} for {name}: no answer from the cloud");
                Err(Error::unavailable(format!(
                    "{m} {name} may still have moved: check its state before trying again."
                )))
            }
            Err(f) => Err(Error::unavailable(f.text(brand))),
        }
    }

    // ---- settings ----

    /// Take new settings. `first` is the start: the saved session is used if it is for the
    /// same account.
    fn apply(&mut self, cfg: Cfg, first: bool) -> Result<()> {
        let old = std::mem::replace(&mut self.cfg, cfg);
        self.code.set(Some(self.cfg.unlock_code.as_str()));
        timers::every("poll", Duration::from_secs(self.cfg.poll_seconds.clamp(60, 3600)))?;
        let who = self.cfg.who();
        let same_account = self.session.as_ref().is_some_and(|s| s.who == who);
        if !first && old.who() != who {
            // Another account: its locks are other locks.
            for (_, d) in std::mem::take(&mut self.devs) {
                remove(&d)?;
            }
            self.seen.clear();
            storage::delete("seen")?;
        }
        let new_password = !first && old.password != self.cfg.password;
        if !same_account || new_password || matches!(self.stop, Some(Stop::Setup(_))) {
            self.stop = None;
            self.error = None;
            self.failures = 0;
            self.locks_read_at = None;
            self.sign_in()?;
        }
        let keys: Vec<String> = self.devs.keys().cloned().collect();
        for k in keys {
            let d = &self.devs[&k];
            if let Some(state) = d.lock.state().map(str::to_owned) {
                let attrs = self.lock_attrs(d.detail.as_ref(), d.changed_by.as_deref());
                self.devs.get_mut(&k).expect("listed").lock.set(&state, attrs)?;
            }
        }
        Ok(())
    }
}

/// Take a lock's entities away.
fn remove(d: &Dev) -> Result<()> {
    entity::remove(&d.lock.id)?;
    entity::remove(&d.activity.id)?;
    for e in [&d.door, &d.battery].into_iter().flatten() {
        entity::remove(&e.id)?;
    }
    Ok(())
}

impl Plugin for August {
    fn init(config: Config) -> Result<Self> {
        let cfg: Cfg = config.de()?;
        for (service, text) in [
            ("test_connection", "Sign in if needed and read every lock now."),
            ("send_code", "Ask August to send a code to the account's email or phone."),
            ("verify_code", "Confirm the code saved under Verification code."),
        ] {
            ServiceDef::new("august", service).description(text).response(ResponseSupport::Optional).register()?;
        }
        let status = Entity::register(
            EntityDescription::new("sensor", "connection")
                .translation_key("connection")
                .diagnostic()
                .device(&DeviceInfo::new("august:account", "August account").manufacturer(cfg.brand_name())),
            "unavailable",
            json!({"error": "Signing in."}),
        )?;
        let install_id = match storage::get_string("install_id")? {
            Some(s) if s.len() == 36 => s,
            _ => {
                let s = new_install_id();
                storage::set_string("install_id", &s)?;
                s
            }
        };
        let session: Option<Session> = storage::get_json("session")?;
        let seen = storage::get_json("seen")?.unwrap_or_default();
        let mut me = Self {
            cfg: Cfg::default(),
            install_id,
            session: None,
            status,
            code: UnlockCode::default(),
            devs: BTreeMap::new(),
            seen,
            locks_read_at: None,
            stop: None,
            failures: 0,
            due_ms: 0,
            error: None,
            followed: None,
        };
        // A saved session for the same account is used as is; it is never shown or logged.
        if let Some(s) = session.filter(|s| s.who == cfg.who()) {
            if !s.validated {
                me.stop = Some(Stop::Code);
            }
            me.session = Some(s);
        }
        me.apply(cfg, true)?;
        me.poll(true)?;
        Ok(me)
    }

    fn on_timer(&mut self, timer: &str) -> Result<()> {
        if timer == "poll" {
            return self.poll(false);
        }
        if !timer.starts_with("follow-") || self.error.is_some() || self.stop.is_some() {
            return Ok(());
        }
        if timer == "follow-2" {
            // The last follow-up reads the activity feed too, for who it was.
            return self.poll(true);
        }
        let Some(id) = self.followed.clone().filter(|id| self.devs.contains_key(id)) else { return Ok(()) };
        match self.get_json(&format!("/locks/{id}"), "0.0.1") {
            Ok(v) => self.show(&id, api::detail(&v)),
            Err(_) => Ok(()),
        }
    }

    fn on_config_changed(&mut self, config: Config) -> Result<()> {
        let cfg: Cfg = config.de()?;
        self.apply(cfg, false)?;
        self.poll(true)
    }

    fn on_service_call(&mut self, call: ServiceCall) -> Result<Option<Value>> {
        let data = call.data.clone();
        match (call.domain.as_str(), call.service.as_str()) {
            ("lock", service @ ("lock" | "unlock" | "open")) => {
                if call.entity_ids.is_empty() {
                    bail!("Name the lock to {service}.");
                }
                for id in &call.entity_ids {
                    self.command(id, service, &data)?;
                }
                Ok(None)
            }
            ("august", "test_connection") => {
                if matches!(self.stop, Some(Stop::Setup(_))) || self.session.is_none() {
                    self.stop = None;
                    self.sign_in()?;
                }
                self.locks_read_at = None;
                self.poll(true)?;
                match self.status.state() {
                    Some("connected") => Ok(Some(json!({ "result": self.status_text() }))),
                    _ => Err(Error::unavailable(self.status_text())),
                }
            }
            ("august", "send_code") => {
                let result = self.send_code()?;
                Ok(Some(json!({ "result": result })))
            }
            ("august", "verify_code") => {
                let result = self.verify_code();
                self.show_status()?;
                Ok(Some(json!({ "result": result? })))
            }
            _ => Err(call.unsupported()),
        }
    }
}

export_plugin!(August);
