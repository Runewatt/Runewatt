//! Unfolded Circle Remote Two and Remote 3 over the remote's Core REST API.
//!
//! `GET /api/pub/version` (no sign-in) names the remote: `model`, `device_name`, `hostname`,
//! `address` (its MAC) and versions. Everything else needs the web configurator PIN (HTTP basic
//! auth as `web-configurator`) or an API key (bearer): `GET /api/system/power/battery` is
//! `{capacity, status: CHARGING|DISCHARGING|NOT_CHARGING|FULL, power_supply}`,
//! `GET /api/activities` the activities, and `PUT /api/entities/{id}/command` with
//! `{"cmd_id": "activity.on"}` or `"activity.off"` starts and stops one.
//!
//! The remote's IR emitters and docks are blasters in the IR plugin, not here.

use runewatt_plugin_sdk::lan::Trust;
use runewatt_plugin_sdk::prelude::*;
use serde::Deserialize;

const TIMEOUT: Duration = Duration::from_secs(5);
/// Polls in a row the remote can miss before everything shows as unavailable. A remote asleep
/// off its dock doesn't answer, so this is generous.
const MISSES: u32 = 4;

#[derive(Deserialize)]
struct Cfg {
    host: String,
    key: String,
    #[serde(default = "default_poll")]
    poll_seconds: u64,
}
fn default_poll() -> u64 {
    30
}

/// `http://host/api` from what was typed: `192.168.1.70`, `remote3.local`, `http://x:8080/`.
pub fn base_url(host: &str) -> Option<String> {
    let h = host.trim().trim_end_matches('/');
    let h = h.strip_suffix("/api").unwrap_or(h);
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
    Some(format!("{scheme}://{authority}/api"))
}

/// The `Authorization` header for a PIN (digits only: basic auth as `web-configurator`) or an
/// API key (bearer).
pub fn authorization(key: &str) -> String {
    let k = key.trim();
    if !k.is_empty() && k.len() <= 8 && k.chars().all(|c| c.is_ascii_digit()) {
        format!("Basic {}", base64(format!("web-configurator:{k}").as_bytes()))
    } else {
        format!("Bearer {k}")
    }
}

fn base64(bytes: &[u8]) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for c in bytes.chunks(3) {
        let n =
            (u32::from(c[0]) << 16) | (u32::from(*c.get(1).unwrap_or(&0)) << 8) | u32::from(*c.get(2).unwrap_or(&0));
        for i in 0..4 {
            if i <= c.len() {
                out.push(A[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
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
    out.trim_end_matches('_').chars().take(64).collect()
}

/// A name the remote gives in several languages, like `{"en": "Watch TV", "de": "Fernsehen"}`.
pub fn text(v: &Value) -> Option<String> {
    let s = match v {
        Value::String(s) => Some(s.as_str()),
        Value::Object(m) => m.get("en").or_else(|| m.values().next()).and_then(Value::as_str),
        _ => None,
    };
    s.map(str::trim).filter(|s| !s.is_empty()).map(str::to_string)
}

/// The battery: percent, charging, and whether it's on its charger.
#[derive(Debug, Clone, PartialEq)]
pub struct Battery {
    pub level: Option<u64>,
    pub charging: Option<bool>,
    pub on_charger: Option<bool>,
}

pub fn read_battery(v: &Value) -> Battery {
    Battery {
        level: v["capacity"].as_u64().map(|c| c.min(100)),
        charging: v["status"].as_str().map(|s| s == "CHARGING"),
        on_charger: v["power_supply"].as_bool(),
    }
}

/// One activity from `GET /api/activities`, and whether it's running when the list says.
#[derive(Debug, Clone, PartialEq)]
pub struct ActivityInfo {
    pub entity_id: String,
    pub name: String,
    pub on: Option<bool>,
}

/// An activity's state: `ON` or `RUNNING` is on; `OFF`, `COMPLETED`, `STOPPED` and the rest off.
pub fn activity_on(state: &Value) -> Option<bool> {
    state.as_str().map(|s| matches!(s, "ON" | "RUNNING"))
}

pub fn read_activities(v: &Value) -> Vec<ActivityInfo> {
    let list = v.as_array().or_else(|| v["items"].as_array());
    list.into_iter()
        .flatten()
        .filter(|a| a["enabled"].as_bool() != Some(false))
        .filter_map(|a| {
            let id = a["entity_id"].as_str()?.to_string();
            Some(ActivityInfo {
                name: text(&a["name"]).unwrap_or_else(|| id.clone()),
                on: activity_on(&a["attributes"]["state"]),
                entity_id: id,
            })
        })
        .collect()
}

struct Activity {
    remote_id: String,
    entity: Entity,
    on: Option<bool>,
    seen: bool,
}

struct Remote {
    base: String,
    key: String,
    id: String,
    info: DeviceInfo,
    battery: Entity,
    charging: Entity,
    on_charger: Entity,
    activities: Vec<Activity>,
    misses: u32,
}

fn on_off(b: Option<bool>) -> &'static str {
    match b {
        Some(true) => "on",
        Some(false) => "off",
        None => "unknown",
    }
}

impl Remote {
    fn send(&self, r: Request) -> Result<Value> {
        let r =
            r.header("Authorization", authorization(&self.key)).timeout(TIMEOUT).send_lan(Trust::TrustOnFirstUse)?;
        if matches!(r.status, 401 | 403) {
            return Err(Error::needs_setup(
                "the remote turned the PIN or API key down: use the web configurator PIN the remote shows, or a new API key",
            ));
        }
        let r = r.error_for_status()?;
        if r.body.is_empty() {
            return Ok(Value::Null);
        }
        r.json()
    }

    fn get(&self, path: &str) -> Result<Value> {
        self.send(Request::get(format!("{}/{path}", self.base)))
    }

    fn read_activity_states(&self, list: &mut [ActivityInfo]) {
        for a in list.iter_mut().filter(|a| a.on.is_none()) {
            if let Ok(v) = self.get(&format!("activities/{}", a.entity_id)) {
                a.on = activity_on(&v["attributes"]["state"]);
            }
        }
    }

    fn refresh(&mut self) -> Result<()> {
        let b = read_battery(&self.get("system/power/battery")?);
        match b.level {
            Some(l) => self.battery.set(
                &l.to_string(),
                json!({ "unit_of_measurement": "%", "device_class": "battery", "state_class": "measurement" }),
            )?,
            None => self.battery.set("unknown", json!({}))?,
        };
        self.charging.set(on_off(b.charging), json!({ "device_class": "battery_charging" }))?;
        self.on_charger.set(on_off(b.on_charger), json!({ "device_class": "plug" }))?;

        let mut list = read_activities(&self.get("activities?limit=100")?);
        self.read_activity_states(&mut list);
        for a in &mut self.activities {
            a.seen = false;
        }
        for a in list {
            let i = match self.activities.iter().position(|x| x.remote_id == a.entity_id) {
                Some(i) => i,
                None => {
                    let e = Entity::register(
                        EntityDescription::new("switch", format!("{}_{}", self.id, slug(&a.entity_id)))
                            .name(&a.name)
                            .device(&self.info)
                            .icon("mdi:play-box-multiple-outline"),
                        "unknown",
                        json!({}),
                    )?;
                    self.activities.push(Activity { remote_id: a.entity_id.clone(), entity: e, on: None, seen: false });
                    self.activities.len() - 1
                }
            };
            let act = &mut self.activities[i];
            act.seen = true;
            act.on = a.on;
            act.entity.set(on_off(a.on), json!({ "activity": a.entity_id }))?;
        }
        for a in self.activities.iter_mut().filter(|a| !a.seen) {
            // Deleted or turned off on the remote.
            a.entity.unavailable()?;
        }
        Ok(())
    }

    fn all_unavailable(&mut self) -> Result<()> {
        self.battery.unavailable()?;
        self.charging.unavailable()?;
        self.on_charger.unavailable()?;
        for a in &mut self.activities {
            a.entity.unavailable()?;
        }
        Ok(())
    }

    fn poll(&mut self) -> Result<()> {
        match self.refresh() {
            Ok(()) => {
                if self.misses >= MISSES {
                    info!("the remote at {} answers again", self.base);
                }
                self.misses = 0;
            }
            Err(e) => {
                self.misses += 1;
                if self.misses == MISSES {
                    warn!("the remote at {} isn't answering: {e}", self.base);
                    self.all_unavailable()?;
                }
            }
        }
        Ok(())
    }
}

impl Plugin for Remote {
    fn init(config: Config) -> Result<Self> {
        let cfg: Cfg = config.de()?;
        let base = base_url(&cfg.host)
            .ok_or_else(|| Error::invalid(format!("{:?} isn't a remote's address (like 192.168.1.70)", cfg.host)))?;
        if cfg.key.trim().is_empty() {
            return Err(Error::needs_setup("add the remote's web configurator PIN, or an API key made on it"));
        }
        let version: Value = Request::get(format!("{base}/pub/version"))
            .timeout(TIMEOUT)
            .send_lan(Trust::TrustOnFirstUse)
            .and_then(Response::error_for_status)
            .and_then(|r| r.json())
            .map_err(|e| Error::msg(format!("{base} didn't answer like an Unfolded Circle remote: {e}")))?;
        let model = match version["model"].as_str() {
            Some("UCR3") => "Remote 3",
            Some("UCR2") => "Remote Two",
            Some(_) | None => "Remote",
        };
        let name = text(&version["device_name"]).unwrap_or_else(|| model.to_string());
        let mac = version["address"].as_str().map(str::trim).filter(|m| !m.is_empty());
        let id = slug(mac.or(version["hostname"].as_str()).unwrap_or(&base));
        let mut info =
            DeviceInfo::new(format!("unfolded_circle:{id}"), &name).manufacturer("Unfolded Circle").model(model);
        if let Some(v) = version["os"].as_str() {
            info = info.sw_version(v);
        }
        if let Some(m) = mac {
            info = info.mac(m);
        }
        let reg = |domain: &str, what: &str, label: &str, class: &str| {
            Entity::register(
                EntityDescription::new(domain, format!("{id}_{what}")).name(label).device(&info).device_class(class),
                "unknown",
                json!({}),
            )
        };
        let battery = reg("sensor", "battery", "Battery", "battery")?;
        let charging = reg("binary_sensor", "charging", "Charging", "battery_charging")?;
        let on_charger = reg("binary_sensor", "on_charger", "On the charger", "plug")?;
        let mut me =
            Remote { base, key: cfg.key, id, info, battery, charging, on_charger, activities: vec![], misses: 0 };
        me.refresh()?;
        info!("{name} ({model}) at {}: {} activities", me.base, me.activities.len());
        timers::every("poll", Duration::from_secs(cfg.poll_seconds.max(10)))?;
        Ok(me)
    }

    fn on_timer(&mut self, _timer: &str) -> Result<()> {
        self.poll()
    }

    fn on_service_call(&mut self, call: ServiceCall) -> Result<Option<Value>> {
        for eid in &call.entity_ids {
            let Some(a) = self.activities.iter().find(|a| a.entity.id == *eid) else { continue };
            let on = match call.service.as_str() {
                "turn_on" => true,
                "turn_off" => false,
                "toggle" => a.on != Some(true),
                _ => return Err(call.unsupported()),
            };
            let path = format!("{}/entities/{}/command", self.base, a.remote_id);
            let body = json!({ "cmd_id": if on { "activity.on" } else { "activity.off" } });
            self.send(Request::put(path).json(&body)?)?;
        }
        // Show the change now rather than at the next poll.
        let _ = self.refresh();
        Ok(None)
    }
}

export_plugin!(Remote);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_and_keys() {
        assert_eq!(base_url("192.168.1.70").as_deref(), Some("http://192.168.1.70/api"));
        assert_eq!(base_url("http://remote3.local:8080/api/").as_deref(), Some("http://remote3.local:8080/api"));
        assert_eq!(authorization("1234"), "Basic d2ViLWNvbmZpZ3VyYXRvcjoxMjM0");
        assert_eq!(authorization("4321"), "Basic d2ViLWNvbmZpZ3VyYXRvcjo0MzIx");
        assert_eq!(authorization(" abc.def "), "Bearer abc.def");
        assert_eq!(base64(b"ab"), "YWI=");
        assert_eq!(base64(b"a"), "YQ==");
    }

    #[test]
    fn battery() {
        let b = read_battery(&json!({ "capacity": 76, "status": "CHARGING", "power_supply": true }));
        assert_eq!(b, Battery { level: Some(76), charging: Some(true), on_charger: Some(true) });
        assert_eq!(read_battery(&json!({ "capacity": 100, "status": "FULL" })).charging, Some(false));
    }

    #[test]
    fn activities() {
        let v = json!([
            { "entity_id": "uc.main.a", "name": { "de": "Fernsehen", "en": "Watch TV" }, "attributes": { "state": "RUNNING" } },
            { "entity_id": "uc.main.b", "name": { "fr": "Jeux" } },
            { "entity_id": "uc.main.c", "name": "Off", "enabled": false }
        ]);
        let a = read_activities(&v);
        assert_eq!(a.len(), 2);
        assert_eq!((a[0].name.as_str(), a[0].on), ("Watch TV", Some(true)));
        assert_eq!((a[1].name.as_str(), a[1].on), ("Jeux", None));
        assert_eq!(activity_on(&json!("COMPLETED")), Some(false));
    }
}
