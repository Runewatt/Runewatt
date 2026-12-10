//! A simulated Moonraker in front of Klipper: `/server/info`, `/printer/info`,
//! `/printer/objects/query`, and the `POST`s that pause, resume, cancel and run G-code. With
//! `api_key` set, every request needs it as `X-Api-Key`; without, it trusts everyone, like a
//! default install does on the local network.

use runewatt_lan::{FakeHttp, Req, Resp};
use serde_json::json;
use std::sync::{Arc, Mutex};

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Job {
    Standby,
    Printing,
    Paused,
    Complete,
    Cancelled,
}

pub struct State {
    pub api_key: Option<String>,
    /// Klipper itself is connected and ready (`false` looks like a printer powered off).
    pub klippy: bool,
    /// Klipper shut down after a fault.
    pub shutdown: bool,
    pub job: Job,
    pub progress: f64,
    pub print_duration: f64,
    pub nozzle: f64,
    pub bed: f64,
    pub offline: bool,
    pub gcode: Vec<String>,
}

#[derive(Clone)]
pub struct Moonraker(pub Arc<Mutex<State>>);

fn err(code: u16, msg: &str) -> Resp {
    Resp::json(code, &json!({ "error": { "code": code, "message": msg } }))
}

impl Moonraker {
    /// Klipper ready, nothing printing, no API key needed.
    pub fn ready() -> Self {
        Moonraker(Arc::new(Mutex::new(State {
            api_key: None,
            klippy: true,
            shutdown: false,
            job: Job::Standby,
            progress: 0.0,
            print_duration: 0.0,
            nozzle: 22.4,
            bed: 22.1,
            offline: false,
            gcode: vec![],
        })))
    }

    pub fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.0.lock().unwrap()
    }

    /// Partway through a print (`progress` 0 to 1), heaters at temperature.
    pub fn printing(&self, progress: f64, seconds: f64) {
        let mut s = self.state();
        s.job = Job::Printing;
        s.progress = progress;
        s.print_duration = seconds;
        s.nozzle = 239.6;
        s.bed = 100.2;
    }
}

impl FakeHttp for Moonraker {
    fn handle(&mut self, r: &Req) -> Resp {
        let mut s = self.0.lock().unwrap();
        if s.offline {
            return Resp::text(502, "Bad Gateway");
        }
        if let Some(want) = &s.api_key {
            let key = r.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case("x-api-key")).map(|(_, v)| v.as_str());
            if key != Some(want.as_str()) {
                return err(401, "Unauthorized");
            }
        }
        let busy = matches!(s.job, Job::Printing | Job::Paused);
        let klippy_state = if !s.klippy {
            "disconnected"
        } else if s.shutdown {
            "shutdown"
        } else {
            "ready"
        };
        match (r.method.as_str(), r.path.as_str()) {
            ("GET", "/server/info") => Resp::json(
                200,
                &json!({ "result": { "klippy_connected": s.klippy, "klippy_state": klippy_state,
                    "moonraker_version": "v0.9.3-12", "api_version": [1, 5, 0] } }),
            ),
            ("GET", "/printer/info") if !s.klippy => err(503, "Klippy Disconnected"),
            ("GET", "/printer/info") => Resp::json(
                200,
                &json!({ "result": { "state": klippy_state, "hostname": "voron24", "software_version": "v0.12.0-301" } }),
            ),
            ("GET", "/printer/objects/query") if !s.klippy => err(503, "Klippy Disconnected"),
            ("GET", "/printer/objects/query") => {
                let state = match s.job {
                    Job::Standby => "standby",
                    Job::Printing => "printing",
                    Job::Paused => "paused",
                    Job::Complete => "complete",
                    Job::Cancelled => "cancelled",
                };
                let file = if s.job == Job::Standby { "" } else { "voron/cube_abs.gcode" };
                Resp::json(
                    200,
                    &json!({ "result": { "eventtime": 1234.5, "status": {
                        "webhooks": { "state": klippy_state, "state_message": "Printer is ready" },
                        "print_stats": { "state": state, "filename": file, "print_duration": s.print_duration },
                        "virtual_sdcard": { "progress": s.progress, "is_active": s.job == Job::Printing },
                        "extruder": { "temperature": s.nozzle, "target": if busy { 240.0 } else { 0.0 } },
                        "heater_bed": { "temperature": s.bed, "target": if busy { 100.0 } else { 0.0 } } } } }),
                )
            }
            ("POST", "/printer/print/pause") if s.job == Job::Printing => {
                s.job = Job::Paused;
                Resp::json(200, &json!({ "result": "ok" }))
            }
            ("POST", "/printer/print/resume") if s.job == Job::Paused => {
                s.job = Job::Printing;
                Resp::json(200, &json!({ "result": "ok" }))
            }
            ("POST", "/printer/print/cancel") if busy => {
                s.job = Job::Cancelled;
                Resp::json(200, &json!({ "result": "ok" }))
            }
            ("POST", p) if p.starts_with("/printer/print/") => err(400, "Print not in progress"),
            ("POST", "/printer/gcode/script") => {
                let script = r.query.iter().find(|(k, _)| k == "script").map(|(_, v)| v.clone()).unwrap_or_default();
                s.gcode.extend(script.lines().map(str::to_string));
                Resp::json(200, &json!({ "result": "ok" }))
            }
            _ => Resp::not_found(),
        }
    }
}
