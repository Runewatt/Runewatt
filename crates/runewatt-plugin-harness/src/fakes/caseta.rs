//! Simulated Lutron Caséta Smart Bridge: pairing on 8083 (real CSR signing
//! with its own CA) and LEAP on 8081 (only for certificates it issued).

use runewatt_lan::{ConnInfo, FakeTcpSession};
use serde_json::{Value, json};
use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, Mutex};

pub const PAIR_PORT: u16 = 8083;
pub const LEAP_PORT: u16 = 8081;

type Queue = Arc<Mutex<VecDeque<Value>>>;

pub struct State {
    pub button_pressed: bool,
    pub issued: Vec<String>,
    pub ca_pem: String,
    issuer: rcgen::Issuer<'static, rcgen::KeyPair>,
    pub devices: Vec<Value>,
    pub buttons: Vec<Value>,
    /// zone id -> (level, fan speed)
    pub zones: BTreeMap<String, (i64, Option<String>)>,
    pub occupancy: BTreeMap<String, String>,
    pub commands: Vec<Value>,
    /// (button id, subscription tag, session queue)
    subs: Vec<(String, String, Queue)>,
    occ_subs: Vec<(String, Queue)>,
    sessions: Vec<Queue>,
    pub leap_connections: u32,
    pub rejected_connections: u32,
}

#[derive(Clone)]
pub struct Bridge(pub Arc<Mutex<State>>);

impl Default for Bridge {
    fn default() -> Self {
        Self::new()
    }
}

fn dev(id: u32, ty: &str, fqn: [&str; 2], serial: u64, zone: Option<u32>, area: u32) -> Value {
    let mut d = json!({
        "href": format!("/device/{id}"), "Name": fqn[1], "FullyQualifiedName": fqn, "DeviceType": ty,
        "ModelNumber": format!("{ty}-MODEL"), "SerialNumber": serial, "AssociatedArea": { "href": format!("/area/{area}") }
    });
    if let Some(z) = zone {
        d["LocalZones"] = json!([{ "href": format!("/zone/{z}") }]);
    }
    d
}

impl Bridge {
    pub fn new() -> Self {
        let ca_key = rcgen::KeyPair::generate().unwrap();
        let mut params = rcgen::CertificateParams::new(Vec::<String>::new()).unwrap();
        params.is_ca = rcgen::IsCa::Ca(rcgen::BasicConstraints::Unconstrained);
        params.distinguished_name.push(rcgen::DnType::CommonName, "caseta-bridge-ca");
        let ca_pem = params.clone().self_signed(&ca_key).unwrap().pem();
        let issuer = rcgen::Issuer::new(params, ca_key);
        let mut pico = dev(6, "Pico3ButtonRaiseLower", ["Kitchen", "Pico"], 6006, None, 3);
        pico["ButtonGroups"] = json!([{ "href": "/buttongroup/2" }]);
        let devices = vec![
            dev(1, "SmartBridge", ["Smart Bridge", "Smart Bridge"], 1001, None, 1),
            dev(2, "WallDimmer", ["Kitchen", "Main Lights"], 2002, Some(1), 3),
            dev(3, "WallSwitch", ["Porch", "Light"], 3003, Some(2), 4),
            dev(4, "CasetaFanSpeedController", ["Bedroom", "Fan"], 4004, Some(3), 5),
            dev(5, "SerenaRollerShade", ["Office", "Shade"], 5005, Some(4), 6),
            pico,
        ];
        let buttons = [(101, 2), (102, 3), (103, 4), (104, 5), (105, 6)]
            .iter()
            .map(|(id, n)| json!({ "href": format!("/button/{id}"), "ButtonNumber": n, "Parent": { "href": "/buttongroup/2" } }))
            .collect();
        let zones = [("1", 40, None), ("2", 0, None), ("3", 0, Some("Off".to_string())), ("4", 100, None)]
            .into_iter()
            .map(|(z, l, f)| (z.to_string(), (l, f)))
            .collect();
        Bridge(Arc::new(Mutex::new(State {
            button_pressed: false,
            issued: vec![],
            ca_pem,
            issuer,
            devices,
            buttons,
            zones,
            occupancy: [("7".to_string(), "Unoccupied".to_string())].into(),
            commands: vec![],
            subs: vec![],
            occ_subs: vec![],
            sessions: vec![],
            leap_connections: 0,
            rejected_connections: 0,
        })))
    }

    pub fn press_button(&self) {
        self.0.lock().unwrap().button_pressed = true;
    }

    pub fn level(&self, zone: &str) -> i64 {
        self.0.lock().unwrap().zones[zone].0
    }
    pub fn fan(&self, zone: &str) -> Option<String> {
        self.0.lock().unwrap().zones[zone].1.clone()
    }

    /// Someone used the wall dimmer: bridge pushes the new level unsolicited.
    pub fn set_level_locally(&self, zone: &str, level: i64) {
        let mut s = self.0.lock().unwrap();
        s.zones.get_mut(zone).unwrap().0 = level;
        let msg = zone_status_msg(zone, level, None, None);
        for q in &s.sessions {
            q.lock().unwrap().push_back(msg.clone());
        }
    }

    /// A Pico button press + release, delivered to subscribers of that button.
    pub fn press_pico(&self, button: &str) {
        let s = self.0.lock().unwrap();
        for ev in ["Press", "Release"] {
            for (b, tag, q) in &s.subs {
                if b == button {
                    q.lock().unwrap().push_back(json!({
                        "CommuniqueType": "ReadResponse",
                        "Header": { "ClientTag": tag, "MessageBodyType": "OneButtonStatusEvent", "StatusCode": "200 OK", "Url": format!("/button/{button}/status/event") },
                        "Body": { "ButtonStatus": { "Button": { "href": format!("/button/{button}") }, "ButtonEvent": { "EventType": ev } } }
                    }));
                }
            }
        }
    }

    pub fn set_occupancy(&self, group: &str, status: &str) {
        let mut s = self.0.lock().unwrap();
        s.occupancy.insert(group.into(), status.into());
        for (tag, q) in &s.occ_subs {
            q.lock().unwrap().push_back(json!({
                "CommuniqueType": "ReadResponse",
                "Header": { "ClientTag": tag, "MessageBodyType": "MultipleOccupancyGroupStatus", "StatusCode": "200 OK", "Url": "/occupancygroup/status" },
                "Body": { "OccupancyGroupStatuses": [{ "href": format!("/occupancygroup/{group}/status"), "OccupancyGroup": { "href": format!("/occupancygroup/{group}") }, "OccupancyStatus": status }] }
            }));
        }
    }

    /// Kill all LEAP sessions (bridge rebooted / network blip).
    pub fn drop_sessions(&self) {
        let mut s = self.0.lock().unwrap();
        for q in &s.sessions {
            q.lock().unwrap().push_back(json!({ "__close": true }));
        }
        s.sessions.clear();
        s.subs.clear();
        s.occ_subs.clear();
    }

    /// Factory for port 8083. Requires *some* client certificate (the LAP credential).
    pub fn pairing(&self) -> impl FnMut(&ConnInfo) -> Option<Box<dyn FakeTcpSession>> + Send + 'static {
        let b = self.clone();
        move |info| {
            if !info.tls || info.client_cert.is_none() {
                return None;
            }
            Some(Box::new(PairSession { b: b.clone(), announced: false, buf: vec![] }))
        }
    }

    /// Factory for port 8081. Only certificates this bridge issued get in.
    pub fn leap(&self) -> impl FnMut(&ConnInfo) -> Option<Box<dyn FakeTcpSession>> + Send + 'static {
        let b = self.clone();
        move |info| {
            let mut s = b.0.lock().unwrap();
            let ok =
                info.tls && info.client_cert.as_ref().is_some_and(|c| s.issued.iter().any(|i| i.trim() == c.trim()));
            if !ok {
                s.rejected_connections += 1;
                return None;
            }
            s.leap_connections += 1;
            let q = Arc::new(Mutex::new(VecDeque::new()));
            s.sessions.push(q.clone());
            Some(Box::new(LeapSession { b: b.clone(), queue: q, buf: vec![], closed: false }))
        }
    }
}

fn line(v: &Value) -> Vec<u8> {
    let mut l = v.to_string().into_bytes();
    l.extend_from_slice(b"\r\n");
    l
}

fn zone_status_msg(zone: &str, level: i64, fan: Option<&str>, tag: Option<&str>) -> Value {
    let mut zs = json!({ "href": format!("/zone/{zone}/status"), "Level": level, "Zone": { "href": format!("/zone/{zone}") }, "StatusAccuracy": "Good" });
    if let Some(f) = fan {
        zs["FanSpeed"] = json!(f);
    }
    let mut header =
        json!({ "MessageBodyType": "OneZoneStatus", "StatusCode": "200 OK", "Url": format!("/zone/{zone}/status") });
    if let Some(t) = tag {
        header["ClientTag"] = json!(t);
    }
    json!({ "CommuniqueType": "ReadResponse", "Header": header, "Body": { "ZoneStatus": zs } })
}

struct PairSession {
    b: Bridge,
    announced: bool,
    buf: Vec<u8>,
}

impl FakeTcpSession for PairSession {
    fn poll(&mut self) -> Vec<u8> {
        if !self.announced && self.b.0.lock().unwrap().button_pressed {
            self.announced = true;
            return line(&json!({
                "Header": { "StatusCode": "200 OK", "ContentType": "status;plurality=single" },
                "Body": { "Status": { "Permissions": ["Public", "PhysicalAccess"] } }
            }));
        }
        vec![]
    }
    fn on_data(&mut self, data: &[u8]) -> Option<Vec<u8>> {
        self.buf.extend_from_slice(data);
        let mut out = vec![];
        while let Some(pos) = self.buf.iter().position(|&c| c == b'\n') {
            let l: Vec<u8> = self.buf.drain(..=pos).collect();
            let Ok(m) = serde_json::from_slice::<Value>(&l) else { continue };
            let mut s = self.b.0.lock().unwrap();
            if m.pointer("/Header/Url") != Some(&json!("/pair")) || !s.button_pressed {
                out.extend(line(&json!({ "Header": { "StatusCode": "401 Unauthorized" } })));
                continue;
            }
            let csr_pem = m.pointer("/Body/Parameters/CSR").and_then(Value::as_str).unwrap_or("");
            let Ok(csr) = rcgen::CertificateSigningRequestParams::from_pem(csr_pem) else {
                out.extend(line(&json!({ "Header": { "StatusCode": "400 Bad Request", "ClientTag": "get-cert" } })));
                continue;
            };
            let cert = csr.signed_by(&s.issuer).unwrap().pem();
            s.issued.push(cert.clone());
            s.button_pressed = false;
            out.extend(line(&json!({
                "Header": { "StatusCode": "200 OK", "ClientTag": "get-cert", "ContentType": "signing-result;plurality=single" },
                "Body": { "SigningResult": { "Certificate": cert, "RootCertificate": s.ca_pem } }
            })));
        }
        Some(out)
    }
}

struct LeapSession {
    b: Bridge,
    queue: Arc<Mutex<VecDeque<Value>>>,
    buf: Vec<u8>,
    closed: bool,
}

impl FakeTcpSession for LeapSession {
    fn poll(&mut self) -> Vec<u8> {
        let mut out = vec![];
        while let Some(m) = self.queue.lock().unwrap().pop_front() {
            if m.get("__close").is_some() {
                self.closed = true;
                break;
            }
            out.extend(line(&m));
        }
        out
    }

    fn is_closed(&self) -> bool {
        self.closed
    }

    fn on_data(&mut self, data: &[u8]) -> Option<Vec<u8>> {
        if self.closed {
            return None;
        }
        self.buf.extend_from_slice(data);
        let mut out = vec![];
        while let Some(pos) = self.buf.iter().position(|&c| c == b'\n') {
            let l: Vec<u8> = self.buf.drain(..=pos).collect();
            let Ok(m) = serde_json::from_slice::<Value>(&l) else { continue };
            out.extend(self.handle(&m));
        }
        Some(out)
    }
}

impl LeapSession {
    fn handle(&mut self, m: &Value) -> Vec<u8> {
        let kind = m["CommuniqueType"].as_str().unwrap_or("");
        let url = m.pointer("/Header/Url").and_then(Value::as_str).unwrap_or("").to_string();
        let tag = m.pointer("/Header/ClientTag").and_then(Value::as_str).unwrap_or("").to_string();
        let ok = |body: Value, resp_kind: &str| {
            line(
                &json!({ "CommuniqueType": resp_kind, "Header": { "ClientTag": tag, "StatusCode": "200 OK", "Url": url }, "Body": body }),
            )
        };
        let mut s = self.b.0.lock().unwrap();
        match (kind, url.as_str()) {
            ("ReadRequest", "/server/1/status/ping") => {
                ok(json!({ "PingResponse": { "LEAPVersion": 1.115 } }), "ReadResponse")
            }
            ("ReadRequest", "/area") => ok(
                json!({ "Areas": [
                { "href": "/area/1", "Name": "Home" }, { "href": "/area/3", "Name": "Kitchen" }, { "href": "/area/4", "Name": "Porch" },
                { "href": "/area/5", "Name": "Bedroom" }, { "href": "/area/6", "Name": "Office" } ] }),
                "ReadResponse",
            ),
            ("ReadRequest", "/device") => ok(json!({ "Devices": s.devices }), "ReadResponse"),
            ("ReadRequest", "/button") => ok(json!({ "Buttons": s.buttons }), "ReadResponse"),
            ("ReadRequest", "/occupancygroup") => ok(
                json!({ "OccupancyGroups": [{ "href": "/occupancygroup/7", "AssociatedAreas": [{ "Area": { "href": "/area/3" } }] }] }),
                "ReadResponse",
            ),
            ("ReadRequest", u) if u.starts_with("/zone/") && u.ends_with("/status") => {
                let z = u.trim_start_matches("/zone/").trim_end_matches("/status");
                match s.zones.get(z) {
                    Some((l, f)) => line(&zone_status_msg(z, *l, f.as_deref(), Some(&tag))),
                    None => line(&json!({ "Header": { "ClientTag": tag, "StatusCode": "404 Not Found" } })),
                }
            }
            ("SubscribeRequest", u) if u.starts_with("/button/") => {
                let b = u.trim_start_matches("/button/").trim_end_matches("/status/event").to_string();
                s.subs.push((b, tag.clone(), self.queue.clone()));
                ok(
                    json!({ "ButtonStatus": { "Button": { "href": format!("/button/{}", u.split('/').nth(2).unwrap_or("")) }, "ButtonEvent": { "EventType": "Release" } } }),
                    "SubscribeResponse",
                )
            }
            ("SubscribeRequest", "/occupancygroup/status") => {
                s.occ_subs.push((tag.clone(), self.queue.clone()));
                let st: Vec<Value> = s
                    .occupancy
                    .iter()
                    .map(|(g, st)| json!({ "OccupancyGroup": { "href": format!("/occupancygroup/{g}") }, "OccupancyStatus": st }))
                    .collect();
                ok(json!({ "OccupancyGroupStatuses": st }), "SubscribeResponse")
            }
            ("CreateRequest", u) if u.starts_with("/zone/") && u.ends_with("/commandprocessor") => {
                let z = u.trim_start_matches("/zone/").trim_end_matches("/commandprocessor").to_string();
                let cmd = m.pointer("/Body/Command").cloned().unwrap_or(Value::Null);
                s.commands.push(json!({ "zone": z, "command": cmd }));
                let Some(entry) = s.zones.get_mut(&z) else {
                    return line(&json!({ "Header": { "ClientTag": tag, "StatusCode": "404 Not Found" } }));
                };
                match cmd["CommandType"].as_str() {
                    Some("GoToLevel") => {
                        entry.0 = cmd.pointer("/Parameter/0/Value").and_then(Value::as_i64).unwrap_or(entry.0);
                    }
                    Some("GoToDimmedLevel") => {
                        entry.0 =
                            cmd.pointer("/DimmedLevelParameters/Level").and_then(Value::as_i64).unwrap_or(entry.0);
                    }
                    Some("GoToFanSpeed") => {
                        entry.1 = cmd.pointer("/FanSpeedParameters/FanSpeed").and_then(Value::as_str).map(String::from);
                    }
                    Some("Stop" | "Raise" | "Lower") => {}
                    _ => return line(&json!({ "Header": { "ClientTag": tag, "StatusCode": "400 Bad Request" } })),
                }
                let (l, f) = entry.clone();
                // Response, then the unsolicited status change every client sees.
                let status = zone_status_msg(&z, l, f.as_deref(), None);
                for q in &s.sessions {
                    q.lock().unwrap().push_back(status.clone());
                }
                line(
                    &json!({ "CommuniqueType": "CreateResponse", "Header": { "ClientTag": tag, "StatusCode": "201 Created", "Url": url }, "Body": {} }),
                )
            }
            _ => line(&json!({ "Header": { "ClientTag": tag, "StatusCode": "404 Not Found", "Url": url } })),
        }
    }
}
