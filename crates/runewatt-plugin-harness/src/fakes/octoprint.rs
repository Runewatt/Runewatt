//! A simulated OctoPrint: `/api/version`, `/api/settings`, `/api/printer` (409 while no
//! printer is connected), `/api/job`, and the `POST`s that pause, resume, cancel and send
//! G-code. Every request needs the right `X-Api-Key`.

use runewatt_lan::{FakeHttp, Req, Resp};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

pub const API_KEY: &str = "F00DCAFE0123456789ABCDEF01234567";

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Job {
    Idle,
    Printing,
    Paused,
}

pub struct State {
    pub connected: bool,
    pub job: Job,
    pub completion: f64,
    pub nozzle: f64,
    pub bed: f64,
    pub offline: bool,
    /// G-code lines received.
    pub gcode: Vec<String>,
    pub requests: Vec<String>,
}

#[derive(Clone)]
pub struct OctoPrint(pub Arc<Mutex<State>>);

impl OctoPrint {
    /// Connected to a printer, nothing printing.
    pub fn ready() -> Self {
        OctoPrint(Arc::new(Mutex::new(State {
            connected: true,
            job: Job::Idle,
            completion: 0.0,
            nozzle: 24.0,
            bed: 23.5,
            offline: false,
            gcode: vec![],
            requests: vec![],
        })))
    }

    pub fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.0.lock().unwrap()
    }

    /// Partway through a print, heaters at temperature.
    pub fn printing(&self, completion: f64) {
        let mut s = self.state();
        s.job = Job::Printing;
        s.completion = completion;
        s.nozzle = 214.8;
        s.bed = 60.1;
    }
}

fn conflict(why: &str) -> Resp {
    Resp::text(409, why)
}

impl FakeHttp for OctoPrint {
    fn handle(&mut self, r: &Req) -> Resp {
        let mut s = self.0.lock().unwrap();
        s.requests.push(format!("{} {}", r.method, r.path));
        if s.offline {
            return Resp::text(502, "Bad Gateway");
        }
        let key = r.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case("x-api-key")).map(|(_, v)| v.as_str());
        if key != Some(API_KEY) {
            return Resp::text(403, "Forbidden");
        }
        let body: Value = serde_json::from_slice(&r.body).unwrap_or(Value::Null);
        let busy = s.job != Job::Idle;
        match (r.method.as_str(), r.path.as_str()) {
            ("GET", "/api/version") => {
                Resp::json(200, &json!({ "api": "0.1", "server": "1.10.3", "text": "OctoPrint 1.10.3" }))
            }
            ("GET", "/api/settings") => {
                Resp::json(200, &json!({ "appearance": { "name": "Prusa MK4", "color": "default" } }))
            }
            ("GET", "/api/printer") if !s.connected => conflict("Printer is not operational"),
            ("GET", "/api/printer") => {
                let printing = s.job == Job::Printing;
                let paused = s.job == Job::Paused;
                Resp::json(
                    200,
                    &json!({
                        "state": { "text": if printing { "Printing" } else if paused { "Paused" } else { "Operational" }, "flags": {
                            "operational": true, "printing": printing, "paused": paused, "pausing": false, "cancelling": false,
                            "error": false, "ready": !busy, "closedOrError": false, "sdReady": false } },
                        "temperature": {
                            "tool0": { "actual": s.nozzle, "target": if busy { 215.0 } else { 0.0 }, "offset": 0 },
                            "bed": { "actual": s.bed, "target": if busy { 60.0 } else { 0.0 }, "offset": 0 } }
                    }),
                )
            }
            ("GET", "/api/job") => Resp::json(
                200,
                &json!({
                    "job": { "file": if busy { json!({ "name": "benchy_0.2mm_PLA.gcode", "display": "Benchy 0.2mm PLA.gcode", "origin": "local" }) }
                        else { json!({ "name": null }) }, "estimatedPrintTime": 4200.0 },
                    "progress": if busy { json!({ "completion": s.completion, "printTime": 1200, "printTimeLeft": 2950 }) }
                        else { json!({ "completion": null, "printTime": null, "printTimeLeft": null }) },
                    "state": "Operational"
                }),
            ),
            ("POST", "/api/job") => match (body["command"].as_str(), body["action"].as_str()) {
                (Some("pause"), Some("pause")) if s.job == Job::Printing => {
                    s.job = Job::Paused;
                    Resp::text(204, "")
                }
                (Some("pause"), Some("resume")) if s.job == Job::Paused => {
                    s.job = Job::Printing;
                    Resp::text(204, "")
                }
                (Some("cancel"), _) if busy => {
                    s.job = Job::Idle;
                    Resp::text(204, "")
                }
                _ => conflict("Printer is not printing or paused"),
            },
            ("POST", "/api/printer/command") => {
                let lines: Vec<String> = body["commands"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|l| l.as_str().map(str::to_string))
                    .collect();
                s.gcode.extend(lines);
                Resp::text(204, "")
            }
            _ => Resp::not_found(),
        }
    }
}
