//! A simulated Fronius inverter's Solar API v1: `GetAPIVersion.cgi`, `GetPowerFlowRealtimeData.fcgi`,
//! `GetMeterRealtimeData.cgi?Scope=System` and `GetInverterRealtimeData.cgi` (CommonInverterData),
//! either as a Datamanager (totals in the power flow, older meter field names) or as a Gen24
//! (no totals in the power flow, `SMARTMETER_…` field names, a battery).

use runewatt_lan::{FakeHttp, Req, Resp};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

pub struct State {
    pub gen24: bool,
    /// Watts, Fronius signs: grid positive when drawing, battery positive when discharging.
    pub pv: f64,
    pub grid: f64,
    pub battery: Option<f64>,
    pub soc: Option<f64>,
    /// Wh.
    pub day: f64,
    pub total: f64,
    pub imported: f64,
    pub exported: f64,
    /// No Smart Meter.
    pub no_meter: bool,
    pub offline: bool,
    pub solar_api_off: bool,
    pub requests: Vec<String>,
}

#[derive(Clone)]
pub struct Fronius(pub Arc<Mutex<State>>);

impl Fronius {
    pub fn datamanager() -> Self {
        Fronius(Arc::new(Mutex::new(State {
            gen24: false,
            pv: 2733.0,
            grid: -1520.0,
            battery: None,
            soc: None,
            day: 18234.0,
            total: 31_500_000.0,
            imported: 4_200_000.0,
            exported: 9_100_000.0,
            no_meter: false,
            offline: false,
            solar_api_off: false,
            requests: vec![],
        })))
    }

    pub fn gen24() -> Self {
        let f = Self::datamanager();
        {
            let mut s = f.state();
            s.gen24 = true;
            s.battery = Some(-400.0);
            s.soc = Some(63.5);
        }
        f
    }

    pub fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.0.lock().unwrap()
    }
}

fn ok(data: Value) -> Resp {
    Resp::json(
        200,
        &json!({ "Head": { "RequestArguments": {}, "Status": { "Code": 0, "Reason": "", "UserMessage": "" }, "Timestamp": "2026-12-10T12:00:00+01:00" }, "Body": { "Data": data } }),
    )
}

impl FakeHttp for Fronius {
    fn handle(&mut self, r: &Req) -> Resp {
        let mut s = self.0.lock().unwrap();
        s.requests.push(r.path.clone());
        if s.offline {
            return Resp::text(503, "offline");
        }
        if s.solar_api_off {
            return Resp::not_found();
        }
        let home = s.pv + s.grid + s.battery.unwrap_or(0.0);
        match r.path.as_str() {
            "/solar_api/GetAPIVersion.cgi" => {
                Resp::json(200, &json!({ "APIVersion": 1, "BaseURL": "/solar_api/v1/", "CompatibilityRange": "1.8-1" }))
            }
            "/solar_api/v1/GetPowerFlowRealtimeData.fcgi" => {
                let (day, total) = if s.gen24 { (Value::Null, Value::Null) } else { (json!(s.day), json!(s.total)) };
                let mut inverter = json!({ "DT": 1, "P": s.pv, "E_Day": day, "E_Total": total });
                if let Some(soc) = s.soc {
                    inverter["SOC"] = json!(soc);
                }
                ok(json!({
                    "Site": { "Mode": if s.battery.is_some() { "bidirectional" } else { "meter" }, "P_Grid": s.grid, "P_Load": -home,
                        "P_Akku": s.battery, "P_PV": if s.pv == 0.0 { Value::Null } else { json!(s.pv) },
                        "rel_SelfConsumption": 44.4, "rel_Autonomy": 100.0, "E_Day": day, "E_Year": Value::Null, "E_Total": total },
                    "Inverters": { "1": inverter },
                    "Version": "12"
                }))
            }
            "/solar_api/v1/GetMeterRealtimeData.cgi" if r.q("Scope") == Some("System") => {
                if s.no_meter {
                    return ok(json!({}));
                }
                if s.gen24 {
                    ok(
                        json!({ "0": { "SMARTMETER_VALUE_LOCATION_U16": 0, "SMARTMETER_POWERACTIVE_MEAN_SUM_F64": s.grid,
                        "SMARTMETER_ENERGYACTIVE_CONSUMED_SUM_F64": s.imported, "SMARTMETER_ENERGYACTIVE_PRODUCED_SUM_F64": s.exported } }),
                    )
                } else {
                    ok(json!({ "0": { "Meter_Location_Current": 0, "PowerReal_P_Sum": s.grid,
                        "EnergyReal_WAC_Sum_Consumed": s.imported, "EnergyReal_WAC_Sum_Produced": s.exported,
                        "Details": { "Manufacturer": "Fronius", "Model": "Smart Meter 63A" } } }))
                }
            }
            "/solar_api/v1/GetInverterRealtimeData.cgi" if r.q("DataCollection") == Some("CommonInverterData") => {
                ok(json!({
                    "PAC": { "Unit": "W", "Value": s.pv },
                    "TOTAL_ENERGY": { "Unit": "Wh", "Value": s.total },
                    "DeviceStatus": { "StatusCode": 7 }
                }))
            }
            _ => Resp::not_found(),
        }
    }
}
