//! A simulated Tesla Wall Connector (Gen 3): `/api/1/version`, `/api/1/vitals` and
//! `/api/1/lifetime`, the last with the `nan` some firmware writes for a missing number.

use runewatt_lan::{FakeHttp, Req, Resp};
use serde_json::json;
use std::sync::{Arc, Mutex};

pub struct State {
    pub connected: bool,
    pub charging: bool,
    pub evse_state: u64,
    /// Amps on phase A at 240 V.
    pub amps: f64,
    pub session_wh: f64,
    pub lifetime_wh: f64,
    pub offline: bool,
    pub requests: Vec<String>,
}

#[derive(Clone)]
pub struct WallConnector(pub Arc<Mutex<State>>);

impl WallConnector {
    /// Idle, nothing plugged in.
    pub fn idle() -> Self {
        WallConnector(Arc::new(Mutex::new(State {
            connected: false,
            charging: false,
            evse_state: 1,
            amps: 0.0,
            session_wh: 0.0,
            lifetime_wh: 1_234_567.0,
            offline: false,
            requests: vec![],
        })))
    }

    pub fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.0.lock().unwrap()
    }

    /// A car plugged in and charging at 32 A.
    pub fn plug_in(&self) {
        let mut s = self.state();
        s.connected = true;
        s.charging = true;
        s.evse_state = 11;
        s.amps = 32.0;
    }
}

impl FakeHttp for WallConnector {
    fn handle(&mut self, r: &Req) -> Resp {
        let mut s = self.0.lock().unwrap();
        s.requests.push(r.path.clone());
        if s.offline {
            return Resp::text(503, "offline");
        }
        match r.path.as_str() {
            "/api/1/version" => Resp::json(
                200,
                &json!({ "firmware_version": "24.36.3+gb2b5a7a8f5c4cd", "part_number": "1529455-02-D", "serial_number": "PGT21234567890" }),
            ),
            "/api/1/vitals" => Resp::json(
                200,
                &json!({
                    "contactor_closed": s.charging, "vehicle_connected": s.connected, "session_s": if s.charging { 1800 } else { 0 },
                    "grid_v": 240.2, "grid_hz": 60.01, "vehicle_current_a": s.amps,
                    "currentA_a": s.amps, "currentB_a": 0.0, "currentC_a": 0.0, "currentN_a": 0.0,
                    "voltageA_v": if s.charging { 240.0 } else { 0.0 }, "voltageB_v": 0.0, "voltageC_v": 0.0,
                    "relay_coil_v": 11.9, "pcba_temp_c": 30.1, "handle_temp_c": 24.5, "mcu_temp_c": 35.2, "uptime_s": 86400,
                    "input_thermopile_uv": -150, "prox_v": 0.0, "pilot_high_v": 11.9, "pilot_low_v": 11.9,
                    "session_energy_wh": s.session_wh, "config_status": 5, "evse_state": s.evse_state, "current_alerts": []
                }),
            ),
            "/api/1/lifetime" => Resp::text(
                200,
                &format!(
                    "{{\"contactor_cycles\":120,\"contactor_cycles_loaded\":0,\"alert_count\":4,\"thermal_foldbacks\":0,\"avg_startup_temp\":nan,\"charge_starts\":120,\"energy_wh\":{},\"connector_cycles\":60,\"uptime_s\":9000000,\"charging_time_s\":1500000}}",
                    s.lifetime_wh
                ),
            ),
            _ => Resp::not_found(),
        }
    }
}
