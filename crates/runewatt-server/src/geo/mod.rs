//! Places and street maps for the location picker, looked up on OpenStreetMap by the server so
//! the browser only ever talks to Runewatt (its CSP allows nothing else).
//!
//! - `runewatt/geo/search` `{query, limit?, language?}`: addresses and places, from Nominatim's
//!   search (<https://nominatim.org/release-docs/latest/api/Search/>).
//! - `runewatt/geo/reverse` `{lat, lon, language?}`: the address at a point.
//! - `GET /api/map/tiles/{z}/{x}/{y}.png`: the standard street map's tiles ([`tiles`]).
//!
//! All three are for admins, and all three refuse when Settings › Local network › Look up
//! places and maps online is off. Nominatim's usage policy
//! (<https://operations.osmfoundation.org/policies/nominatim/>) asks for at most one request a
//! second from the whole application and an identifying User-Agent, so lookups go one a second
//! server-wide (a caller that would wait too long is told to try again), answers are kept in
//! memory for a while, and the web app searches after a pause in typing, never per keystroke.
//! The User-Agent names Runewatt and its version, and nothing about the person or the home.

pub mod horizon;
pub mod limit;
pub mod tiles;

use limit::RateLimit;
use parking_lot::Mutex;
use runewatt_api::Authed;
use runewatt_api::ext::{WsCommandSpec, WsError, WsExtension, WsFuture, WsRequest};
use runewatt_api::routes::RouteSpec;
use runewatt_api::scope::Need;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;
use tiles::{Tile, TileCache, Tiles};
use tokio::time::Instant;

/// What Runewatt calls itself to OpenStreetMap's services.
pub const USER_AGENT: &str =
    concat!("Runewatt/", env!("CARGO_PKG_VERSION"), " (+https://github.com/Runewatt/Runewatt)");
/// Results asked for when the caller doesn't say, and the most taken.
const DEFAULT_LIMIT: u64 = 6;
const MAX_LIMIT: u64 = 10;
/// The shortest and longest search.
const MIN_QUERY: usize = 3;
const MAX_QUERY: usize = 200;
/// How long an answer is kept, and how many are.
const KEEP_FOR: Duration = Duration::from_secs(6 * 3600);
const KEEP: usize = 512;
/// The largest answer read from Nominatim.
const MAX_ANSWER: usize = 1 << 20;

/// Where the services are, and where tiles are kept.
#[derive(Debug, Clone)]
pub struct GeoOptions {
    /// Nominatim's base address (`/search` and `/reverse` are added).
    pub nominatim: String,
    /// The tile server, with `{z}`, `{x}` and `{y}` in it.
    pub tiles: String,
    /// The tile cache's folder (None: tiles aren't kept).
    pub tile_dir: Option<std::path::PathBuf>,
    pub tile_cache_bytes: u64,
    /// One Nominatim lookup per this, server-wide (its policy: one a second).
    pub lookup_every: Duration,
}

impl Default for GeoOptions {
    fn default() -> Self {
        Self {
            nominatim: "https://nominatim.openstreetmap.org".into(),
            tiles: "https://tile.openstreetmap.org/{z}/{x}/{y}.png".into(),
            tile_dir: None,
            tile_cache_bytes: tiles::CACHE_BYTES,
            lookup_every: Duration::from_secs(1),
        }
    }
}

/// Why a lookup didn't happen.
#[derive(Debug, Clone, PartialEq)]
pub enum GeoError {
    /// The setting is off.
    Off,
    /// Too many lookups waiting: try again in a moment.
    Busy,
    /// The service couldn't be reached, or answered with an error.
    Unreachable(String),
    Invalid(String),
}

impl From<GeoError> for WsError {
    fn from(e: GeoError) -> Self {
        let none = serde_json::Map::new();
        match e {
            GeoError::Off => {
                WsError::new("not_allowed", "Looking up places online is turned off in Settings › Local network")
                    .translated("lp.online_off", none)
            }
            GeoError::Busy => WsError::new("unknown_error", "Too many lookups at once; try again in a moment")
                .translated("lp.online_busy", none),
            GeoError::Unreachable(why) => {
                WsError::new("unknown_error", format!("OpenStreetMap couldn't be reached: {why}"))
                    .translated("lp.online_unreachable", none)
            }
            GeoError::Invalid(why) => WsError::invalid(why),
        }
    }
}

/// Read at most `max` bytes of an answer.
pub(crate) async fn read_capped(mut resp: reqwest::Response, max: usize) -> Result<Vec<u8>, GeoError> {
    if resp.content_length().is_some_and(|n| n > max as u64) {
        return Err(GeoError::Unreachable("the answer was too large".into()));
    }
    let mut out = Vec::new();
    while let Some(chunk) = resp.chunk().await.map_err(|e| GeoError::Unreachable(e.to_string()))? {
        if out.len() + chunk.len() > max {
            return Err(GeoError::Unreachable("the answer was too large".into()));
        }
        out.extend_from_slice(&chunk);
    }
    Ok(out)
}

/// A language tag fit for `accept-language`, such as `en` or `pt-BR`.
fn language(raw: Option<&str>) -> Option<String> {
    let s = raw?.trim();
    let ok = s.len() <= 35
        && s.split('-').enumerate().all(|(i, part)| {
            let n = part.len();
            if i == 0 {
                (2..=3).contains(&n) && part.bytes().all(|b| b.is_ascii_alphabetic())
            } else {
                (1..=8).contains(&n) && part.bytes().all(|b| b.is_ascii_alphanumeric())
            }
        });
    ok.then(|| s.to_owned())
}

/// One place found: what to call it, its full address, where it is and what it is.
pub fn place(v: &Value) -> Option<Value> {
    let num = |k: &str| match v.get(k) {
        Some(Value::String(s)) => s.parse::<f64>().ok(),
        Some(n) => n.as_f64(),
        None => None,
    };
    let (lat, lon) = (num("lat")?, num("lon")?);
    if !(-90.0..=90.0).contains(&lat) || !(-180.0..=180.0).contains(&lon) {
        return None;
    }
    let detail = v.get("display_name").and_then(Value::as_str).unwrap_or_default().trim();
    let name = v
        .get("name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|n| !n.is_empty())
        .or_else(|| detail.split(',').next().map(str::trim))
        .unwrap_or_default();
    if name.is_empty() && detail.is_empty() {
        return None;
    }
    let kind = ["addresstype", "type", "category"]
        .iter()
        .find_map(|k| v.get(*k).and_then(Value::as_str).filter(|s| !s.is_empty()))
        .unwrap_or("place");
    Some(json!({"name": name, "detail": detail, "lat": lat, "lon": lon, "kind": kind}))
}

/// The client for every map service: no redirects, 15-second requests, Runewatt's User-Agent.
pub fn client() -> reqwest::Client {
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(15))
        .user_agent(USER_AGENT)
        .build()
        .unwrap_or_default()
}

pub type Enabled = Arc<dyn Fn() -> bool + Send + Sync>;

pub struct Geo {
    opts: GeoOptions,
    enabled: Enabled,
    client: reqwest::Client,
    /// Nominatim: one a second, server-wide.
    lookups: RateLimit,
    /// Answers by what was asked, and when they came.
    answers: Mutex<HashMap<String, (Instant, Value)>>,
    tiles: Tiles,
}

impl Geo {
    /// `enabled` is read at each request: the setting applies at once.
    pub fn new(opts: GeoOptions, enabled: Enabled) -> Arc<Self> {
        // The server installs it as it starts; this is for tests.
        let _ = rustls::crypto::ring::default_provider().install_default();
        let client = client();
        let tiles = Tiles::new(opts.tiles.clone(), TileCache::open(opts.tile_dir.clone(), opts.tile_cache_bytes));
        let lookups = RateLimit::new(1, opts.lookup_every, opts.lookup_every * 3);
        Arc::new(Self {
            opts,
            enabled,
            client,
            // A caller waits behind at most three others, then is told to try again.
            lookups,
            answers: Mutex::default(),
            tiles,
        })
    }

    fn check_on(&self) -> Result<(), GeoError> {
        if (self.enabled)() { Ok(()) } else { Err(GeoError::Off) }
    }

    fn remembered(&self, key: &str) -> Option<Value> {
        let mut answers = self.answers.lock();
        match answers.get(key) {
            Some((at, v)) if at.elapsed() < KEEP_FOR => Some(v.clone()),
            Some(_) => {
                answers.remove(key);
                None
            }
            None => None,
        }
    }

    fn remember(&self, key: String, v: &Value) {
        let mut answers = self.answers.lock();
        if answers.len() >= KEEP {
            answers.retain(|_, (at, _)| at.elapsed() < KEEP_FOR);
            // Still full: the oldest go.
            while answers.len() >= KEEP {
                let Some(oldest) = answers.iter().min_by_key(|(_, (at, _))| *at).map(|(k, _)| k.clone()) else { break };
                answers.remove(&oldest);
            }
        }
        answers.insert(key, (Instant::now(), v.clone()));
    }

    async fn ask(&self, path: &str, params: &[(&str, String)]) -> Result<Value, GeoError> {
        let mut url = url::Url::parse(&self.opts.nominatim)
            .and_then(|u| u.join(path))
            .map_err(|e| GeoError::Unreachable(e.to_string()))?;
        url.query_pairs_mut().extend_pairs(params);
        if !self.lookups.wait().await {
            return Err(GeoError::Busy);
        }
        let resp = self.client.get(url).send().await.map_err(|e| GeoError::Unreachable(e.to_string()))?;
        if !resp.status().is_success() {
            return Err(GeoError::Unreachable(format!("Nominatim answered {}", resp.status())));
        }
        let body = read_capped(resp, MAX_ANSWER).await?;
        serde_json::from_slice(&body).map_err(|e| GeoError::Unreachable(e.to_string()))
    }

    /// Places matching `query`: `[{name, detail, lat, lon, kind}]`.
    pub async fn search(&self, query: &str, limit: Option<u64>, lang: Option<&str>) -> Result<Value, GeoError> {
        self.check_on()?;
        let query = query.split_whitespace().collect::<Vec<_>>().join(" ");
        let n = query.chars().count();
        if !(MIN_QUERY..=MAX_QUERY).contains(&n) || query.chars().any(char::is_control) {
            return Err(GeoError::Invalid(format!("a search is {MIN_QUERY} to {MAX_QUERY} characters")));
        }
        let limit = limit.unwrap_or(DEFAULT_LIMIT).clamp(1, MAX_LIMIT);
        let lang = language(lang);
        let key = format!("s|{}|{limit}|{}", lang.as_deref().unwrap_or_default(), query.to_lowercase());
        if let Some(v) = self.remembered(&key) {
            return Ok(v);
        }
        let mut params = vec![
            ("format", "jsonv2".to_owned()),
            ("q", query),
            ("limit", limit.to_string()),
            ("addressdetails", "1".to_owned()),
        ];
        if let Some(l) = lang {
            params.push(("accept-language", l));
        }
        let answer = self.ask("search", &params).await?;
        let found = Value::Array(answer.as_array().into_iter().flatten().filter_map(place).collect());
        self.remember(key, &found);
        Ok(found)
    }

    /// The address at a point, or null when there's none (out at sea).
    pub async fn reverse(&self, lat: f64, lon: f64, lang: Option<&str>) -> Result<Value, GeoError> {
        self.check_on()?;
        if !(-90.0..=90.0).contains(&lat) || !(-180.0..=180.0).contains(&lon) {
            return Err(GeoError::Invalid("lat must be from -90 to 90 and lon from -180 to 180".into()));
        }
        let lang = language(lang);
        // About a meter: a pin that hasn't moved isn't asked about again.
        let (lat, lon) = ((lat * 1e5).round() / 1e5, (lon * 1e5).round() / 1e5);
        let key = format!("r|{}|{lat}|{lon}", lang.as_deref().unwrap_or_default());
        if let Some(v) = self.remembered(&key) {
            return Ok(v);
        }
        let mut params = vec![
            ("format", "jsonv2".to_owned()),
            ("lat", lat.to_string()),
            ("lon", lon.to_string()),
            ("zoom", "18".to_owned()),
            ("addressdetails", "1".to_owned()),
        ];
        if let Some(l) = lang {
            params.push(("accept-language", l));
        }
        let answer = self.ask("reverse", &params).await?;
        // "Unable to geocode" is an answer too: nothing there.
        let found = if answer.get("error").is_some() { Value::Null } else { place(&answer).unwrap_or(Value::Null) };
        self.remember(key, &found);
        Ok(found)
    }

    /// A map tile's PNG, and how long a browser may keep it.
    pub async fn tile(&self, t: Tile) -> Result<tiles::Kept, GeoError> {
        self.check_on()?;
        self.tiles.get(&self.client, t).await
    }
}

pub struct GeoExt(pub Arc<Geo>);

impl WsExtension for GeoExt {
    fn commands(&self) -> Vec<WsCommandSpec> {
        let place = json!({"type": "object", "properties": {
            "name": {"type": "string"}, "detail": {"type": "string", "description": "The full address"},
            "lat": {"type": "number"}, "lon": {"type": "number"}, "kind": {"type": "string"}}});
        let lang = json!({"type": "string", "description": "The language to answer in, such as en or pt-BR"});
        vec![
            WsCommandSpec::new(
                "runewatt/geo/search",
                Need::Admin,
                "Find addresses and places on OpenStreetMap (Nominatim), through the server",
            )
            .params(json!({"type": "object", "required": ["query"], "properties": {
                "query": {"type": "string", "minLength": MIN_QUERY, "maxLength": MAX_QUERY},
                "limit": {"type": "integer", "minimum": 1, "maximum": MAX_LIMIT},
                "language": lang}}))
            .result(json!({"type": "array", "items": place})),
            WsCommandSpec::new(
                "runewatt/geo/reverse",
                Need::Admin,
                "The address at a point, from OpenStreetMap (Nominatim)",
            )
            .params(json!({"type": "object", "required": ["lat", "lon"], "properties": {
                    "lat": {"type": "number"}, "lon": {"type": "number"}, "language": lang}}))
            .result(json!({"oneOf": [place, {"type": "null"}]})),
        ]
    }

    fn command(&self, ty: &str, req: WsRequest) -> Option<WsFuture> {
        let geo = self.0.clone();
        let lang = req.str("language").map(str::to_owned);
        Some(match ty {
            "runewatt/geo/search" => Box::pin(async move {
                let query = req.str("query").ok_or_else(|| WsError::invalid("query is required"))?.to_owned();
                let limit = req.msg.get("limit").and_then(Value::as_u64);
                Ok(geo.search(&query, limit, lang.as_deref()).await?)
            }),
            "runewatt/geo/reverse" => Box::pin(async move {
                let num = |k: &str| {
                    req.msg.get(k).and_then(Value::as_f64).ok_or_else(|| WsError::invalid(format!("{k} is required")))
                };
                let (lat, lon) = (num("lat")?, num("lon")?);
                Ok(geo.reverse(lat, lon, lang.as_deref()).await?)
            }),
            _ => return None,
        })
    }
}

/// `GET /api/map/tiles/{z}/{x}/{y}.png`, for admins, as other `/api` pictures are fetched (with
/// the bearer token; the web app shows them from `blob:` addresses).
pub fn routes(geo: Arc<Geo>) -> Vec<RouteSpec> {
    use axum::extract::Path;
    use axum::http::{StatusCode, header};
    use axum::response::IntoResponse;
    vec![
        RouteSpec::get(
            "/api/map/tiles/{z}/{x}/{file}",
            "map_tile",
            "maps",
            Need::Admin,
            "A street map tile (PNG) from OpenStreetMap, through the server and its cache",
            move || {
                let geo = geo.clone();
                axum::routing::get(move |Authed(_): Authed, Path((z, x, file)): Path<(String, String, String)>| {
                    let geo = geo.clone();
                    async move {
                        let Some(t) = Tile::parse(&z, &x, &file) else {
                            return (StatusCode::NOT_FOUND, "no such tile").into_response();
                        };
                        match geo.tile(t).await {
                            Ok(k) => (
                                [
                                    (header::CONTENT_TYPE, "image/png".to_owned()),
                                    (header::CACHE_CONTROL, format!("private, max-age={}", k.max_age())),
                                ],
                                k.png,
                            )
                                .into_response(),
                            Err(GeoError::Off) => {
                                (StatusCode::FORBIDDEN, "online maps are turned off in Settings › Local network")
                                    .into_response()
                            }
                            Err(GeoError::Busy) => {
                                (StatusCode::TOO_MANY_REQUESTS, [(header::RETRY_AFTER, "2")], "too many tiles at once")
                                    .into_response()
                            }
                            Err(GeoError::Invalid(e) | GeoError::Unreachable(e)) => {
                                (StatusCode::BAD_GATEWAY, e).into_response()
                            }
                        }
                    }
                })
            },
        )
        .path_param("z", "Zoom, 0 to 19")
        .path_param("x", "Column, below 2^z")
        .path_param("file", "Row, below 2^z, then .png")
        .response(json!({"type": "string", "format": "binary"}))
        .not_for_agents(),
    ]
}

#[cfg(test)]
mod tests;
