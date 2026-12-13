//! Simulated Hue Bridge (CLIP v2 subset).

use runewatt_lan::{FakeHttp, FakeTcpSession, Req, Resp};
use serde_json::{Value, json};
use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, Mutex};

pub const BRIDGE_ID: &str = "001788fffe2a3b4c";

#[derive(Debug, Clone)]
pub struct State {
    pub link_button: bool,
    pub keys: Vec<String>,
    /// CLIP v2 light resources as JSON.
    pub lights: Vec<Value>,
    pub puts: Vec<(String, Value)>,
    pub resources: Vec<Value>,
    pub responses: BTreeMap<String, (u16, Value)>,
    pub requests: Vec<(String, String)>,
    pub stream: EventStream,
    pub motion_creates: Vec<Value>,
    pub motion_deletes: Vec<String>,
    /// A response after a successful create, to model a lost/partial acknowledgement.
    pub motion_post_reply: Option<(u16, Value)>,
}

#[derive(Debug, Clone, Default)]
pub struct EventStream {
    pub requests: Vec<String>,
    pub bytes: VecDeque<Vec<u8>>,
    pub disconnects: u64,
    pub response: Option<String>,
    pub fragment: usize,
}

#[derive(Clone)]
pub struct Bridge(pub Arc<Mutex<State>>);

impl Default for Bridge {
    fn default() -> Self {
        Self::new()
    }
}

impl Bridge {
    pub fn new() -> Self {
        let lights = vec![
            json!({
                "id": "a1b2c3d4-0000-4000-8000-000000000001", "type": "light",
                "owner": { "rid": "dev-0001", "rtype": "device" },
                "metadata": { "name": "Kitchen Pendant", "archetype": "pendant_round" },
                "on": { "on": true },
                "dimming": { "brightness": 50.0, "min_dim_level": 0.2 },
                "color_temperature": { "mirek": 370, "mirek_valid": true, "mirek_schema": { "mirek_minimum": 153, "mirek_maximum": 500 } },
                "color": { "xy": { "x": 0.4573, "y": 0.41 }, "gamut_type": "C" },
                "mode": "normal"
            }),
            json!({
                "id": "a1b2c3d4-0000-4000-8000-000000000002", "type": "light",
                "owner": { "rid": "dev-0002", "rtype": "device" },
                "metadata": { "name": "Hall Bulb", "archetype": "classic_bulb" },
                "on": { "on": false },
                "dimming": { "brightness": 100.0 },
                "mode": "normal"
            }),
        ];
        let resources = vec![
            json!({"id":"bridge-res","type":"bridge","bridge_id":BRIDGE_ID}),
            json!({"id":"dev-0001","type":"device","metadata":{"name":"Kitchen Pendant"},"product_data":{"manufacturer_name":"Signify","model_id":"LCT015","software_version":"1.0"}}),
            json!({"id":"dev-0002","type":"device","metadata":{"name":"Hall Bulb"},"product_data":{"manufacturer_name":"Signify","model_id":"LWB010"}}),
        ];
        Bridge(Arc::new(Mutex::new(State {
            link_button: false,
            keys: vec![],
            lights,
            puts: vec![],
            resources,
            responses: BTreeMap::new(),
            requests: vec![],
            stream: EventStream::default(),
            motion_creates: vec![],
            motion_deletes: vec![],
            motion_post_reply: None,
        })))
    }
    pub fn state(&self) -> State {
        self.0.lock().unwrap().clone()
    }
    pub fn press_link_button(&self) {
        self.0.lock().unwrap().link_button = true;
    }
    pub fn light(&self, id: &str) -> Value {
        self.state().lights.into_iter().find(|l| l["id"] == id).unwrap()
    }
    pub fn set_light(&self, id: &str, f: impl FnOnce(&mut Value)) {
        let mut s = self.0.lock().unwrap();
        f(s.lights.iter_mut().find(|l| l["id"] == id).unwrap());
    }
    pub fn set_resource(&self, id: &str, f: impl FnOnce(&mut Value)) {
        let mut s = self.0.lock().unwrap();
        f(s.resources.iter_mut().find(|r| r["id"] == id).unwrap());
    }
    pub fn stream_session(&self) -> Box<dyn FakeTcpSession> {
        Box::new(Events {
            bridge: self.clone(),
            generation: self.0.lock().unwrap().stream.disconnects,
            request: vec![],
            ready: false,
        })
    }
    pub fn push_event(&self, event: Value) {
        let data = format!("data: {event}\n\n");
        self.0.lock().unwrap().stream.bytes.push_back(format!("{:x}\r\n{data}\r\n", data.len()).into_bytes());
    }
}

struct Events {
    bridge: Bridge,
    generation: u64,
    request: Vec<u8>,
    ready: bool,
}
impl FakeTcpSession for Events {
    fn on_data(&mut self, data: &[u8]) -> Option<Vec<u8>> {
        self.request.extend_from_slice(data);
        if !self.request.ends_with(b"\r\n\r\n") {
            return Some(vec![]);
        }
        let request = String::from_utf8(self.request.clone()).ok()?;
        let mut state = self.bridge.0.lock().unwrap();
        state.stream.requests.push(request.clone());
        self.ready = true;
        if !request.starts_with("GET /eventstream/clip/v2 HTTP/1.1\r\n")
            || !state.keys.iter().any(|key| request.contains(&format!("hue-application-key: {key}\r\n")))
        {
            return Some(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\n\r\n".to_vec());
        }
        let response = state.stream.response.clone().unwrap_or_else(|| {
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\n\r\n".into()
        });
        Some(response.into_bytes())
    }
    fn poll(&mut self) -> Vec<u8> {
        let mut state = self.bridge.0.lock().unwrap();
        if !self.ready || state.stream.disconnects != self.generation {
            return vec![];
        }
        let Some(mut bytes) = state.stream.bytes.pop_front() else { return vec![] };
        let fragment = state.stream.fragment;
        if fragment > 0 && bytes.len() > fragment {
            let rest = bytes.split_off(fragment);
            state.stream.bytes.push_front(rest);
        }
        bytes
    }
    fn is_closed(&self) -> bool {
        self.bridge.0.lock().unwrap().stream.disconnects != self.generation
    }
}

fn merge(dst: &mut Value, src: &Value) {
    match (dst, src) {
        (Value::Object(d), Value::Object(s)) => {
            for (k, v) in s {
                merge(d.entry(k.clone()).or_insert(Value::Null), v);
            }
        }
        (d, s) => *d = s.clone(),
    }
}

impl FakeHttp for Bridge {
    fn handle(&mut self, r: &Req) -> Resp {
        let mut s = self.0.lock().unwrap();
        s.requests.push((r.method.clone(), r.path.clone()));
        if let Some((status, body)) = s.responses.get(&format!("{} {}", r.method, r.path)) {
            return Resp::json(*status, body);
        }
        if r.scheme != "https" {
            return Resp::text(400, "HTTPS required");
        }
        if r.is("POST", "/api") {
            if !s.link_button {
                return Resp::json(
                    200,
                    &json!([{ "error": { "type": 101, "address": "", "description": "link button not pressed" } }]),
                );
            }
            let key = format!("runewatt-key-{}", s.keys.len() + 1);
            s.keys.push(key.clone());
            s.link_button = false;
            return Resp::json(
                200,
                &json!([{ "success": { "username": key, "clientkey": "0123456789ABCDEF0123456789ABCDEF" } }]),
            );
        }
        let authed = r.header("hue-application-key").is_some_and(|k| s.keys.iter().any(|x| x == k));
        if !authed {
            return Resp::json(403, &json!({ "errors": [{ "description": "unauthorized user" }], "data": [] }));
        }
        match (r.method.as_str(), r.path.as_str()) {
            ("POST", "/clip/v2/resource/motion_area_configuration") => {
                let body = r.json();
                assert_eq!(body.as_object().unwrap().len(), 4);
                assert!(body["name"].is_string());
                assert!(matches!(body["group"]["rtype"].as_str(), Some("room" | "zone")));
                assert!(body["participants"].as_array().is_some_and(|p| (3..=4).contains(&p.len())
                    && p.iter().all(
                        |p| p.as_object().unwrap().len() == 1 && p["resource"]["rtype"] == "motion_area_candidate"
                    )));
                s.motion_creates.push(body.clone());
                let id = format!("area-created-{}", s.motion_creates.len());
                let convenience = format!("{id}-convenience");
                let security = format!("{id}-security");
                let mut area = body;
                area["id"] = json!(id);
                area["type"] = json!("motion_area_configuration");
                area["health"] = json!("recovering");
                area["services"] = json!([{"rid":convenience,"rtype":"convenience_area_motion"},{"rid":security,"rtype":"security_area_motion"}]);
                s.resources.push(area);
                for (id, kind) in [(convenience, "convenience_area_motion"), (security, "security_area_motion")] {
                    let owner = format!("area-created-{}", s.motion_creates.len());
                    s.resources.push(json!({"id":id,"type":kind,"owner":{"rid":owner,"rtype":"motion_area_configuration"},"enabled":false,"motion":{"motion_valid":false}}));
                }
                if let Some((status, body)) = &s.motion_post_reply {
                    return Resp::json(*status, body);
                }
                Resp::json(201, &json!({"errors":[],"data":[{"rid":id,"rtype":"motion_area_configuration"}]}))
            }
            ("DELETE", p) if p.starts_with("/clip/v2/resource/motion_area_configuration/") => {
                let id = p.rsplit('/').next().unwrap();
                let Some(area) =
                    s.resources.iter().find(|v| v["id"] == id && v["type"] == "motion_area_configuration").cloned()
                else {
                    return Resp::json(404, &json!({"errors":[],"data":[]}));
                };
                s.motion_deletes.push(id.into());
                s.resources.retain(|r| {
                    r["id"] != id
                        && !area["services"].as_array().is_some_and(|services| {
                            services.iter().any(|service| service["rid"] == r["id"] && service["rtype"] == r["type"])
                        })
                });
                Resp::json(200, &json!({"errors":[],"data":[{"rid":id,"rtype":"motion_area_configuration"}]}))
            }
            ("GET", "/clip/v2/resource") => {
                let data: Vec<_> = s.resources.iter().chain(s.lights.iter()).cloned().collect();
                Resp::json(200, &json!({"errors":[],"data":data}))
            }
            ("GET", "/clip/v2/resource/light") => Resp::json(200, &json!({ "errors": [], "data": s.lights })),
            ("GET", "/clip/v2/resource/bridge") => Resp::json(
                200,
                &json!({ "errors": [], "data": [{ "id": "bridge-res", "bridge_id": BRIDGE_ID, "type": "bridge" }] }),
            ),
            ("PUT", p) if p.starts_with("/clip/v2/resource/light/") => {
                let id = &p["/clip/v2/resource/light/".len()..];
                let body = r.json();
                s.puts.push((id.to_string(), body.clone()));
                let Some(l) = s.lights.iter_mut().find(|l| l["id"] == id) else {
                    return Resp::json(404, &json!({ "errors": [{ "description": "not found" }], "data": [] }));
                };
                let mut patch = body.clone();
                if let Some(o) = patch.as_object_mut() {
                    o.remove("dynamics");
                }
                // Setting xy leaves CT mode; setting mirek enters it.
                if patch.get("color").is_some() && l.get("color_temperature").is_some() {
                    l["color_temperature"]["mirek"] = Value::Null;
                    l["color_temperature"]["mirek_valid"] = json!(false);
                }
                if patch.get("color_temperature").is_some() {
                    patch["color_temperature"]["mirek_valid"] = json!(true);
                }
                merge(l, &patch);
                Resp::json(200, &json!({ "errors": [], "data": [{ "rid": id, "rtype": "light" }] }))
            }
            ("PUT", p) if p.starts_with("/clip/v2/resource/") => {
                let id = p.rsplit('/').next().unwrap();
                let body = r.json();
                s.puts.push((id.to_owned(), body.clone()));
                let Some(resource) = s.resources.iter_mut().find(|v| v["id"] == id) else {
                    return Resp::json(404, &json!({"errors":[],"data":[]}));
                };
                if resource["type"] == "scene" {
                    resource["status"] = json!({"active":"static","last_recall":"2026-12-11T18:00:00Z"});
                } else {
                    merge(resource, &body);
                }
                Resp::json(200, &json!({"errors":[],"data":[{"rid":id,"rtype":resource["type"]}]}))
            }
            _ => Resp::json(404, &json!({ "errors": [{ "description": "resource not found" }], "data": [] })),
        }
    }
}
