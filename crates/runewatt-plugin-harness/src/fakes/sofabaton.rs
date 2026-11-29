//! A simulated SofaBaton X2 hub on the fake MQTT broker: it answers the activity, key, macro
//! and favorite requests under `activity/<mac>/...` and reports activity changes on
//! `activity_control_up`.

use super::mqtt::Broker;
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

pub struct State {
    pub mac: String,
    /// (id, name, on).
    pub activities: Vec<(i64, String, bool)>,
    /// (activity id, key id, name).
    pub macros: Vec<(i64, i64, String)>,
    /// (activity id, key id, name, device id).
    pub favorites: Vec<(i64, i64, String, i64)>,
    /// Every `*_control` message: (topic end, data).
    pub sent: Vec<(String, Value)>,
    /// The Home Assistant link is off: it answers nothing.
    pub silent: bool,
}

#[derive(Clone)]
pub struct Hub(pub Arc<Mutex<State>>);

impl Hub {
    pub fn new(mac: &str) -> Self {
        Hub(Arc::new(Mutex::new(State {
            mac: mac.into(),
            activities: vec![
                (101, "Watch TV".into(), false),
                (102, "Play Switch".into(), false),
                (103, "Listen to Music".into(), false),
            ],
            macros: vec![(101, 1, "Input HDMI 2".into())],
            favorites: vec![(101, 3, "ESPN".into(), 2), (101, 4, "Food Network".into(), 2)],
            sent: vec![],
            silent: false,
        })))
    }

    pub fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.0.lock().unwrap()
    }

    pub fn on(&self) -> Vec<i64> {
        self.state().activities.iter().filter(|a| a.2).map(|a| a.0).collect()
    }

    /// Put it on `broker`.
    pub fn attach(&self, broker: &Broker) {
        let me = self.clone();
        broker.respond(move |topic, payload| me.handle(topic, payload));
    }

    /// Someone used the remote: start (or with 255, stop everything).
    pub fn use_remote(&self, broker: &Broker, id: i64, on: bool) {
        let mac = self.state().mac.clone();
        self.apply(id, on);
        broker.publish(
            &format!("activity/{mac}/activity_control_up"),
            &json!({ "activity_id": id, "state": if on { "on" } else { "off" } }).to_string(),
            false,
        );
    }

    fn apply(&self, id: i64, on: bool) {
        for a in &mut self.state().activities {
            if id == 255 || a.0 == id {
                a.2 = on && id != 255;
            } else if on {
                a.2 = false;
            }
        }
    }

    fn handle(&self, topic: &str, payload: &str) -> Vec<(String, String)> {
        let mac = self.state().mac.clone();
        let Some(end) = topic.strip_prefix(&format!("activity/{mac}/")) else { return vec![] };
        if self.state().silent {
            return vec![];
        }
        let v: Value = serde_json::from_str(payload).unwrap_or(Value::Null);
        let aid = v["data"]["activity_id"].as_i64().unwrap_or(0);
        let out = |t: &str, body: Value| vec![(format!("activity/{mac}/{t}"), body.to_string())];
        match end {
            "list_request" => {
                let s = self.state();
                let list: Vec<Value> = s
                    .activities
                    .iter()
                    .map(|(id, n, on)| json!({ "activity_id": id, "activity_name": n, "state": if *on { "on" } else { "off" } }))
                    .collect();
                out("list", json!({ "data": list }))
            }
            "keys_request" => out(
                "keys_list",
                json!({ "activity_id": aid, "data": [{ "key_id": 174 }, { "key_id": 182 }, { "key_id": 184 }] }),
            ),
            // Its macro answers leave the activity id out; the client knows what it asked.
            "macro_keys_request" => {
                let s = self.state();
                let list: Vec<Value> = s
                    .macros
                    .iter()
                    .filter(|m| m.0 == aid)
                    .map(|(_, k, n)| json!({ "key_id": k, "key_name": n }))
                    .collect();
                out("macro_keys_list", json!({ "data": list }))
            }
            "favorites_keys_request" => {
                let s = self.state();
                let list: Vec<Value> = s
                    .favorites
                    .iter()
                    .filter(|f| f.0 == aid)
                    .map(|(_, k, n, d)| json!({ "key_id": k, "key_name": n, "device_id": d }))
                    .collect();
                out("favorites_keys_list", json!({ "activity_id": aid, "data": list }))
            }
            "activity_control_down" => {
                let on = v["data"]["state"] == "on";
                self.state().sent.push((end.into(), v["data"].clone()));
                self.apply(aid, on);
                out("activity_control_up", json!({ "activity_id": aid, "state": if on { "on" } else { "off" } }))
            }
            "keys_control" | "macro_keys_control" | "favorites_keys_control" => {
                self.state().sent.push((end.into(), v["data"].clone()));
                vec![]
            }
            _ => vec![],
        }
    }
}
