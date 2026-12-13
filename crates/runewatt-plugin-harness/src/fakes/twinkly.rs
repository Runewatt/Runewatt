//! A simulated Twinkly light (`/xled/v1/...` on port 80), shaped after a real 600-LED string
//! on firmware 2.9.1: `gestalt` and `fw/version` without a token; `login` with a challenge, then
//! `verify` with the token, which every other call needs (`401` without it); the LED mode,
//! brightness, one color for every LED, the saved movies and the built-in effects; and the
//! answer to Twinkly's UDP discovery on port 5555.

use runewatt_lan::{FakeHttp, Req, Resp};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

pub struct State {
    pub name: String,
    pub mac: String,
    pub leds: u32,
    /// `RGB` or `RGBW`.
    pub profile: String,
    /// Firmware with `led/color` (2.7 and later).
    pub has_color: bool,
    pub mode: String,
    pub brightness: u32,
    pub brightness_enabled: bool,
    pub color: [u8; 4],
    /// Saved movies, (id, name).
    pub movies: Vec<(u64, String)>,
    pub movie: u64,
    pub effects: u64,
    pub effect: u64,
    pub rssi: i64,
    /// The token in use, once verified, and one handed out by `login` and not yet verified.
    pub token: Option<String>,
    pub pending: Option<String>,
    pub logins: usize,
    /// Calls made without a good token.
    pub refused: usize,
    /// What was posted, by path (after `/xled/v1/`).
    pub posts: Vec<(String, Value)>,
    pub offline: bool,
}

#[derive(Clone)]
pub struct Twinkly(pub Arc<Mutex<State>>);

const CHALLENGE_RESPONSE: &str = "0b5c1f0d8e7a6c5b4a39281706f5e4d3c2b1a090";

impl Twinkly {
    /// A string of 600 RGB lights, showing its first built-in effect.
    pub fn new(name: &str, mac: &str) -> Self {
        Twinkly(Arc::new(Mutex::new(State {
            name: name.into(),
            mac: mac.into(),
            leds: 600,
            profile: "RGB".into(),
            has_color: true,
            mode: "effect".into(),
            brightness: 100,
            brightness_enabled: false,
            color: [0, 17, 200, 0],
            movies: vec![(0, "Rainbow".into())],
            movie: 0,
            effects: 5,
            effect: 0,
            rssi: -41,
            token: None,
            pending: None,
            logins: 0,
            refused: 0,
            posts: vec![],
            offline: false,
        })))
    }

    pub fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.0.lock().unwrap()
    }

    /// Another app signs in, or the light restarts: the token Runewatt has is no good now.
    pub fn forget_token(&self) {
        self.state().token = None;
    }

    /// Answers `\x01discover` on UDP 5555, as a light at `ip` does: its address with the bytes
    /// reversed, `OK`, its name and a NUL.
    pub fn discovery(&self, ip: &str) -> impl FnMut(&[u8]) -> Vec<Vec<u8>> + Send + 'static {
        let me = self.clone();
        let mut addr: Vec<u8> = ip.split('.').map(|o| o.parse::<u8>().unwrap()).collect();
        addr.reverse();
        move |d: &[u8]| {
            let s = me.state();
            if s.offline || d != b"\x01discover" {
                return vec![];
            }
            let mut a = addr.clone();
            a.extend_from_slice(b"OK");
            a.extend_from_slice(s.name.as_bytes());
            a.push(0);
            vec![a]
        }
    }
}

fn ok(mut v: Value) -> Resp {
    v["code"] = json!(1000);
    Resp::json(200, &v)
}

impl FakeHttp for Twinkly {
    fn handle(&mut self, r: &Req) -> Resp {
        let mut s = self.0.lock().unwrap();
        if s.offline {
            return Resp::text(503, "offline");
        }
        let Some(path) = r.path.strip_prefix("/xled/v1/") else { return Resp::not_found() };
        let body = r.json();
        // Without a token.
        match (r.method.as_str(), path) {
            ("GET", "gestalt") => {
                return ok(json!({
                    "product_name": "Twinkly", "hardware_version": "100", "bytes_per_led": 3, "hw_id": "eb52b0",
                    "flash_size": 64, "led_type": 19, "product_code": "TWS600STP", "fw_family": "M",
                    "device_name": s.name, "mac": s.mac, "max_supported_led": s.leds, "number_of_led": s.leds,
                    "led_profile": s.profile, "frame_rate": 8.75, "movie_capacity": 2245, "max_movies": 55,
                    "wire_type": 2, "copyright": "LEDWORKS 2021",
                }));
            }
            ("GET", "fw/version") => return ok(json!({ "version": "2.9.1" })),
            ("POST", "login") => {
                if body["challenge"].as_str().is_none_or(str::is_empty) {
                    return Resp::json(400, &json!({ "code": 1101 }));
                }
                s.logins += 1;
                let token = format!("token-{}", s.logins);
                s.pending = Some(token.clone());
                return ok(json!({
                    "authentication_token": token, "authentication_token_expires_in": 14400,
                    "challenge-response": CHALLENGE_RESPONSE,
                }));
            }
            ("POST", "verify") => {
                if r.header("X-Auth-Token").is_none() || r.header("X-Auth-Token") != s.pending.as_deref() {
                    return Resp::text(401, "Invalid Token");
                }
                if body["challenge-response"] != CHALLENGE_RESPONSE {
                    return Resp::json(400, &json!({ "code": 1105 }));
                }
                s.token = s.pending.take();
                return ok(json!({}));
            }
            _ => {}
        }
        if s.token.is_none() || r.header("X-Auth-Token") != s.token.as_deref() {
            s.refused += 1;
            return Resp::text(401, "Invalid Token");
        }
        if r.method == "POST" {
            s.posts.push((path.to_string(), body.clone()));
        }
        match (r.method.as_str(), path) {
            ("GET", "led/mode") => ok(json!({ "mode": s.mode, "detect_mode": 0, "shop_mode": 0 })),
            ("POST", "led/mode") => match body["mode"].as_str() {
                Some(m @ ("off" | "color" | "movie" | "effect" | "playlist" | "demo" | "rt")) => {
                    s.mode = m.to_string();
                    ok(json!({}))
                }
                _ => Resp::json(400, &json!({ "code": 1104 })),
            },
            ("GET", "led/out/brightness") => ok(json!({
                "value": s.brightness, "mode": if s.brightness_enabled { "enabled" } else { "disabled" },
            })),
            ("POST", "led/out/brightness") => {
                s.brightness = body["value"].as_u64().unwrap_or(100).min(100) as u32;
                s.brightness_enabled = body["mode"] != "disabled";
                ok(json!({}))
            }
            ("GET", "led/color") if s.has_color => {
                let [red, green, blue, white] = s.color;
                let mut c =
                    json!({ "hue": 235, "saturation": 255, "value": 200, "red": red, "green": green, "blue": blue });
                if s.profile == "RGBW" {
                    c["white"] = json!(white);
                }
                ok(c)
            }
            ("POST", "led/color") if s.has_color => {
                let c = |k: &str| body[k].as_u64().unwrap_or(0).min(255) as u8;
                s.color = [c("red"), c("green"), c("blue"), c("white")];
                ok(json!({}))
            }
            ("GET", "movies") => {
                let movies: Vec<Value> = s
                    .movies
                    .iter()
                    .map(|(id, name)| json!({ "id": id, "name": name, "descriptor_type": "rgb_raw", "leds_per_frame": s.leds, "frames_number": 75, "fps": 15 }))
                    .collect();
                ok(json!({ "movies": movies, "available_frames": 2165, "max_capacity": 2245, "max": 55 }))
            }
            ("GET", "movies/current") => {
                let name = s.movies.iter().find(|(id, _)| *id == s.movie).map(|(_, n)| n.clone());
                ok(json!({ "id": s.movie, "name": name }))
            }
            ("POST", "movies/current") => match body["id"].as_u64() {
                Some(id) if s.movies.iter().any(|(m, _)| *m == id) => {
                    s.movie = id;
                    ok(json!({}))
                }
                _ => Resp::json(400, &json!({ "code": 1104 })),
            },
            ("GET", "led/effects") => {
                let ids: Vec<String> = (1..=s.effects).map(|i| format!("00000000-0000-0000-0000-{i:012}")).collect();
                ok(json!({ "effects_number": s.effects, "unique_ids": ids }))
            }
            ("GET", "led/effects/current") => ok(json!({
                "preset_id": s.effect, "unique_id": format!("00000000-0000-0000-0000-{:012}", s.effect + 1),
            })),
            ("POST", "led/effects/current") => match body["effect_id"].as_u64() {
                Some(e) if e < s.effects => {
                    s.effect = e;
                    ok(json!({}))
                }
                _ => Resp::json(400, &json!({ "code": 1104 })),
            },
            ("GET", "network/status") => {
                ok(json!({ "mode": 1, "station": { "ssid": "Home", "status": 5, "rssi": s.rssi } }))
            }
            _ => Resp::not_found(),
        }
    }
}
