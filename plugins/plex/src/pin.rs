//! Signing in to Plex with a PIN: plex.tv makes a four-character code, the person enters it at
//! plex.tv/link while signed in to their Plex account, and the plugin asks plex.tv every few
//! seconds until the PIN carries a token (`POST /api/v2/pins`, `GET /api/v2/pins/{id}`, both
//! with this install's own `X-Plex-Client-Identifier`, which the token belongs to).

use runewatt_plugin_sdk::prelude::*;
use runewatt_plugin_sdk::setup::SignIn;
use serde::{Deserialize, Serialize};

const PINS: &str = "https://plex.tv/api/v2/pins";
/// Where the person enters the code.
pub const LINK: &str = "https://plex.tv/link";
/// The timer that asks plex.tv whether the code was entered.
pub const TIMER: &str = "sign_in";
/// How often it asks (Plex suggests about once a second).
pub const EVERY: Duration = Duration::from_secs(2);
/// Codes that may run out unused in a row before it waits for "Get a new code".
pub const MAX_LAPSED: u32 = 4;
const KEY: &str = "pin";

/// A code waiting to be entered, kept in storage so a restart shows the same one.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Pin {
    pub id: u64,
    pub code: String,
    /// Unix milliseconds.
    pub expires_at: u64,
}

pub enum Check {
    Waiting,
    Token(String),
    /// Ran out or plex.tv forgot it: make a new one.
    Gone,
}

fn request(r: Request, client: &str) -> Request {
    r.timeout(Duration::from_secs(10))
        .header("Accept", "application/json")
        .header("X-Plex-Product", "Runewatt")
        .header("X-Plex-Version", env!("CARGO_PKG_VERSION"))
        .header("X-Plex-Client-Identifier", client)
}

impl Pin {
    /// Ask plex.tv for a new code (the short kind, for plex.tv/link).
    pub fn create(client: &str) -> Result<Pin> {
        let r = request(Request::post(PINS), client).send()?;
        if !r.ok() {
            return Err(Error::unavailable(format!("plex.tv didn't make a sign-in code (HTTP {})", r.status)));
        }
        let v: Value = r.json()?;
        let (Some(id), Some(code)) = (v["id"].as_u64(), v["code"].as_str().map(str::trim).filter(|c| !c.is_empty()))
        else {
            return Err(Error::unavailable("plex.tv sent no sign-in code"));
        };
        let expires_in = v["expiresIn"].as_u64().unwrap_or(900).clamp(60, 3600);
        let pin = Pin { id, code: code.to_string(), expires_at: timers::now_ms().saturating_add(expires_in * 1000) };
        storage::set_json(KEY, &pin)?;
        Ok(pin)
    }

    /// The kept code, if it is still good.
    pub fn load() -> Option<Pin> {
        storage::get_json::<Pin>(KEY).ok().flatten().filter(|p| timers::now_ms() < p.expires_at)
    }

    pub fn forget() -> Result<()> {
        storage::delete(KEY)
    }

    /// Whether the code was entered.
    pub fn check(&self, client: &str) -> Result<Check> {
        if timers::now_ms() >= self.expires_at {
            return Ok(Check::Gone);
        }
        let r = request(Request::get(format!("{PINS}/{}", self.id)), client).send()?;
        if matches!(r.status, 404 | 410) {
            return Ok(Check::Gone);
        }
        if !r.ok() {
            return Err(Error::unavailable(format!("plex.tv didn't answer about the sign-in (HTTP {})", r.status)));
        }
        let v: Value = r.json()?;
        Ok(match v["authToken"].as_str().map(str::trim).filter(|t| !t.is_empty()) {
            Some(t) => Check::Token(t.to_string()),
            None => Check::Waiting,
        })
    }

    /// What the setup panel shows: the code, plex.tv/link and how long the code lasts.
    pub fn sign_in(&self) -> SignIn {
        SignIn { url: LINK.into(), code: self.code.clone(), url_complete: None, expires_at: Some(self.expires_at) }
    }
}
