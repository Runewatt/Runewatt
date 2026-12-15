//! A simulated Redfish BMC shaped like a Supermicro one (Redfish 1.21): an open service root,
//! session login with `X-Auth-Token` (and HTTP Basic), `$expand`, one server with its
//! reset action described by an ActionInfo, a chassis with `Thermal`, `Power`,
//! `ThermalSubsystem` and `EnvironmentMetrics`, the BMC manager, host NICs and an event log.
//! Unauthenticated requests get Supermicro's 401 with `WWW-Authenticate: xBasic`.

use runewatt_lan::{FakeHttp, Req, Resp};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

pub const UUID: &str = "00000000-0000-0000-0000-7CC25561D850";
/// The unique-ID prefix of the server: the service UUID and the system's ID.
pub const KEY: &str = "00000000_0000_0000_0000_7cc25561d850_1";

const SESSIONS: &str = "/redfish/v1/SessionService/Sessions";
const FANS: &str = "/redfish/v1/Chassis/1/ThermalSubsystem/Fans/";
const ENTRIES: &str = "/redfish/v1/Systems/1/LogServices/Log1/Entries/";

pub struct State {
    pub user: String,
    pub password: String,
    /// POST to Sessions answers 405 (Basic only) when false.
    pub sessions_supported: bool,
    /// Live sessions: token to session ID.
    pub sessions: BTreeMap<String, u32>,
    next_session: u32,
    /// The older `Thermal` and `Power` resources; without them only `ThermalSubsystem`
    /// and `EnvironmentMetrics` remain.
    pub legacy_thermal: bool,
    /// Reset types inline in the action rather than in an ActionInfo resource.
    pub inline_allowable: bool,
    pub allowed: Vec<String>,
    pub expand: bool,
    /// Answers `$expand` requests with a 301 to the collection's path with a trailing slash
    /// and no query, as some BMCs' web servers do.
    pub expand_redirect: bool,
    pub power_state: String,
    pub health: String,
    /// (name, physical context, reading, present)
    pub temps: Vec<(String, String, f64, bool)>,
    /// (name, rpm, present)
    pub fans: Vec<(String, f64, bool)>,
    pub watts: f64,
    /// (id, created, message, severity), oldest first.
    pub log: Vec<(String, String, String, String)>,
    /// Answers 500 to everything but the service root.
    pub broken: bool,
    /// Every request, as `METHOD path[?query]`.
    pub requests: Vec<String>,
    pub logins: u32,
    pub failed_logins: u32,
    /// Reset types posted and accepted.
    pub resets: Vec<String>,
}

#[derive(Clone)]
pub struct Bmc(pub Arc<Mutex<State>>);

impl Default for Bmc {
    fn default() -> Self {
        Self::supermicro()
    }
}

fn s(v: &str) -> String {
    v.to_string()
}

impl Bmc {
    /// A powered-on server, user `ADMIN` with password `secret`.
    pub fn supermicro() -> Self {
        let temps = [
            ("CPU1 Temp", "CPU", 52.0, true),
            ("CPU2 Temp", "CPU", 0.0, false),
            ("PCH Temp", "SystemBoard", 48.0, true),
            ("System Temp", "SystemBoard", 31.0, true),
            ("Peripheral Temp", "SystemBoard", 38.0, true),
            ("Inlet Temp", "Intake", 24.0, true),
            ("DIMMA1 Temp", "Memory", 35.0, true),
        ];
        Bmc(Arc::new(Mutex::new(State {
            user: s("ADMIN"),
            password: s("secret"),
            sessions_supported: true,
            sessions: BTreeMap::new(),
            next_session: 1,
            legacy_thermal: true,
            inline_allowable: false,
            allowed: ["On", "ForceOff", "GracefulShutdown", "GracefulRestart", "ForceRestart", "Nmi", "ForceOn"]
                .map(s)
                .to_vec(),
            expand: true,
            expand_redirect: false,
            power_state: s("On"),
            health: s("OK"),
            temps: temps.iter().map(|(n, c, v, p)| (s(n), s(c), *v, *p)).collect(),
            fans: vec![(s("FAN1"), 4200.0, true), (s("FAN2"), 4400.0, true), (s("FAN3"), 0.0, false)],
            watts: 142.0,
            log: vec![
                (s("1"), s("2026-12-01T08:00:00+00:00"), s("System power on"), s("OK")),
                (s("2"), s("2026-12-10T09:30:00+00:00"), s("Fan FAN3 absent"), s("Warning")),
                (s("3"), s("2026-12-13T10:15:00+00:00"), s("CPU1 Temp upper non-critical going high"), s("Warning")),
            ],
            broken: false,
            requests: vec![],
            logins: 0,
            failed_logins: 0,
            resets: vec![],
        })))
    }

    pub fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.0.lock().unwrap()
    }
}

fn base64(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for c in data.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..4 {
            out.push(if i <= c.len() { T[(n >> (18 - 6 * i) & 63) as usize] as char } else { '=' });
        }
    }
    out
}

fn error(status: u16, id: &str, message: &str) -> Resp {
    Resp::json(
        status,
        &json!({ "error": { "code": format!("Base.1.10.{id}"), "message": message,
            "@Message.ExtendedInfo": [{ "MessageId": format!("Base.1.10.{id}"), "Message": message, "Severity": "Critical" }] } }),
    )
}

fn unauthorized(path: &str) -> Resp {
    let mut r = error(
        401,
        "ResourceAtUriUnauthorized",
        &format!("While accessing the resource at {path}, the service received an authorization error."),
    );
    r.headers.push(("WWW-Authenticate".into(), "xBasic realm=\"RedfishService\"".into()));
    r
}

fn ids(paths: &[String]) -> Value {
    json!(paths.iter().map(|p| json!({ "@odata.id": p })).collect::<Vec<_>>())
}

impl State {
    fn authorized(&self, r: &Req) -> bool {
        if r.header("X-Auth-Token").is_some_and(|t| self.sessions.contains_key(t)) {
            return true;
        }
        let basic = format!("Basic {}", base64(format!("{}:{}", self.user, self.password).as_bytes()));
        r.header("Authorization") == Some(basic.as_str())
    }

    fn system(&self) -> Value {
        let reset = if self.inline_allowable {
            json!({ "target": "/redfish/v1/Systems/1/Actions/ComputerSystem.Reset", "ResetType@Redfish.AllowableValues": self.allowed })
        } else {
            json!({ "target": "/redfish/v1/Systems/1/Actions/ComputerSystem.Reset", "@Redfish.ActionInfo": "/redfish/v1/Systems/1/ResetActionInfo" })
        };
        json!({
            "@odata.type": "#ComputerSystem.v1_20_0.ComputerSystem", "@odata.id": "/redfish/v1/Systems/1",
            "Id": "1", "Name": "System", "SystemType": "Physical",
            "Manufacturer": "Supermicro", "Model": "SYS-510T-MR", "SerialNumber": "S421234X1234567",
            "SKU": "To be filled by O.E.M.", "HostName": "", "BiosVersion": "2.1",
            "UUID": "4C4C4544-0000-0000-0000-3CECEF123456",
            "PowerState": self.power_state,
            "Status": { "State": "Enabled", "Health": self.health, "HealthRollup": self.health },
            "EthernetInterfaces": { "@odata.id": "/redfish/v1/Systems/1/EthernetInterfaces" },
            "LogServices": { "@odata.id": "/redfish/v1/Systems/1/LogServices" },
            "Links": { "Chassis": [{ "@odata.id": "/redfish/v1/Chassis/1" }], "ManagedBy": [{ "@odata.id": "/redfish/v1/Managers/1" }] },
            "Actions": { "#ComputerSystem.Reset": reset }
        })
    }

    fn chassis(&self) -> Value {
        let mut c = json!({
            "@odata.id": "/redfish/v1/Chassis/1", "Id": "1", "Name": "Computer System Chassis",
            "ChassisType": "RackMount", "Manufacturer": "Supermicro", "Model": "CSE-510T-203B",
            "SerialNumber": "C5100LK12AB3456", "PowerState": self.power_state,
            "ThermalSubsystem": { "@odata.id": "/redfish/v1/Chassis/1/ThermalSubsystem" },
            "PowerSubsystem": { "@odata.id": "/redfish/v1/Chassis/1/PowerSubsystem" },
            "EnvironmentMetrics": { "@odata.id": "/redfish/v1/Chassis/1/EnvironmentMetrics" },
            "Links": { "ComputerSystems": [{ "@odata.id": "/redfish/v1/Systems/1" }] }
        });
        if self.legacy_thermal {
            c["Thermal"] = json!({ "@odata.id": "/redfish/v1/Chassis/1/Thermal" });
            c["Power"] = json!({ "@odata.id": "/redfish/v1/Chassis/1/Power" });
        }
        c
    }

    fn on(&self) -> bool {
        self.power_state == "On"
    }

    fn thermal(&self) -> Value {
        let temps: Vec<Value> = self
            .temps
            .iter()
            .enumerate()
            .map(|(i, (name, ctx, v, present))| {
                json!({ "MemberId": i.to_string(), "Name": name, "PhysicalContext": ctx,
                    "ReadingCelsius": if *present && self.on() { json!(v) } else { Value::Null },
                    "UpperThresholdCritical": 95,
                    "Status": { "State": if *present { "Enabled" } else { "Absent" }, "Health": "OK" } })
            })
            .collect();
        let fans: Vec<Value> = self
            .fans
            .iter()
            .enumerate()
            .map(|(i, (name, rpm, present))| {
                json!({ "MemberId": i.to_string(), "Name": name, "ReadingUnits": "RPM",
                    "Reading": if *present { json!(if self.on() { *rpm } else { 0.0 }) } else { Value::Null },
                    "Status": { "State": if *present { "Enabled" } else { "Absent" }, "Health": "OK" } })
            })
            .collect();
        json!({ "@odata.id": "/redfish/v1/Chassis/1/Thermal", "Id": "Thermal", "Temperatures": temps, "Fans": fans })
    }

    fn fan_paths(&self) -> Vec<String> {
        self.fans.iter().map(|(n, _, _)| format!("/redfish/v1/Chassis/1/ThermalSubsystem/Fans/{n}")).collect()
    }

    fn fan(&self, name: &str) -> Option<Value> {
        let (n, rpm, present) = self.fans.iter().find(|f| f.0 == name)?;
        let rpm = if self.on() { *rpm } else { 0.0 };
        Some(json!({
            "@odata.id": format!("/redfish/v1/Chassis/1/ThermalSubsystem/Fans/{n}"), "Id": n, "Name": n,
            "SpeedPercent": if *present { json!({ "Reading": (rpm / 100.0).round(), "SpeedRPM": rpm }) } else { Value::Null },
            "Status": { "State": if *present { "Enabled" } else { "Absent" }, "Health": "OK" }
        }))
    }

    fn entry_paths(&self) -> Vec<String> {
        self.log.iter().map(|(id, ..)| format!("/redfish/v1/Systems/1/LogServices/Log1/Entries/{id}")).collect()
    }

    /// The resource at `path`, as a GET would read it.
    fn resource(&self, path: &str) -> Option<Value> {
        let collection = |id: &str, members: Vec<String>| json!({ "@odata.id": id, "Name": "Collection", "Members@odata.count": members.len(), "Members": ids(&members) });
        Some(match path {
            "/redfish/v1/Systems" => collection(path, vec![s("/redfish/v1/Systems/1")]),
            "/redfish/v1/Systems/1" => self.system(),
            "/redfish/v1/Systems/1/ResetActionInfo" => json!({
                "@odata.id": path, "Id": "ResetActionInfo",
                "Parameters": [{ "Name": "ResetType", "Required": true, "DataType": "String", "AllowableValues": self.allowed }]
            }),
            "/redfish/v1/Systems/1/EthernetInterfaces" => collection(
                path,
                vec![s("/redfish/v1/Systems/1/EthernetInterfaces/1"), s("/redfish/v1/Systems/1/EthernetInterfaces/2")],
            ),
            "/redfish/v1/Systems/1/EthernetInterfaces/1" => {
                json!({ "@odata.id": path, "Id": "1", "MACAddress": "3C:EC:EF:12:34:56" })
            }
            "/redfish/v1/Systems/1/EthernetInterfaces/2" => {
                json!({ "@odata.id": path, "Id": "2", "MACAddress": "3c:ec:ef:12:34:57" })
            }
            "/redfish/v1/Systems/1/LogServices" => collection(path, vec![s("/redfish/v1/Systems/1/LogServices/Log1")]),
            "/redfish/v1/Systems/1/LogServices/Log1" => json!({
                "@odata.id": path, "Id": "Log1", "Name": "Log Service", "LogEntryType": "SEL",
                "Entries": { "@odata.id": "/redfish/v1/Systems/1/LogServices/Log1/Entries" }
            }),
            "/redfish/v1/Systems/1/LogServices/Log1/Entries" => collection(path, self.entry_paths()),
            "/redfish/v1/Chassis" => collection(path, vec![s("/redfish/v1/Chassis/1")]),
            "/redfish/v1/Chassis/1" => self.chassis(),
            "/redfish/v1/Chassis/1/Thermal" if self.legacy_thermal => self.thermal(),
            "/redfish/v1/Chassis/1/Power" if self.legacy_thermal => json!({
                "@odata.id": path, "Id": "Power",
                "PowerControl": [{ "MemberId": "0", "Name": "System Power Control",
                    "PowerConsumedWatts": if self.on() { self.watts } else { 0.0 } }]
            }),
            "/redfish/v1/Chassis/1/ThermalSubsystem" => json!({
                "@odata.id": path, "Id": "ThermalSubsystem",
                "ThermalMetrics": { "@odata.id": "/redfish/v1/Chassis/1/ThermalSubsystem/ThermalMetrics" },
                "Fans": { "@odata.id": "/redfish/v1/Chassis/1/ThermalSubsystem/Fans" }
            }),
            "/redfish/v1/Chassis/1/ThermalSubsystem/ThermalMetrics" => {
                let readings: Vec<Value> = self
                    .temps
                    .iter()
                    .filter(|t| t.3 && self.on())
                    .map(|(n, c, v, _)| {
                        json!({ "DataSourceUri": format!("/redfish/v1/Chassis/1/Sensors/{}", n.replace(' ', "")),
                            "DeviceName": n, "PhysicalContext": c, "Reading": v })
                    })
                    .collect();
                json!({ "@odata.id": path, "Id": "ThermalMetrics", "TemperatureReadingsCelsius": readings })
            }
            "/redfish/v1/Chassis/1/ThermalSubsystem/Fans" => collection(path, self.fan_paths()),
            "/redfish/v1/Chassis/1/EnvironmentMetrics" => json!({
                "@odata.id": path, "Id": "EnvironmentMetrics",
                "PowerWatts": { "DataSourceUri": "/redfish/v1/Chassis/1/Sensors/TotalPower", "Reading": if self.on() { self.watts } else { 0.0 } }
            }),
            "/redfish/v1/Managers" => collection(path, vec![s("/redfish/v1/Managers/1")]),
            "/redfish/v1/Managers/1" => json!({
                "@odata.id": path, "Id": "1", "Name": "Manager", "ManagerType": "BMC",
                "Model": "ASPEED", "FirmwareVersion": "01.04.08", "Status": { "State": "Enabled", "Health": "OK" }
            }),
            p if p.starts_with(FANS) => self.fan(&p[FANS.len()..])?,
            p if p.starts_with(ENTRIES) => {
                let id = &p[ENTRIES.len()..];
                let (id, created, message, severity) = self.log.iter().find(|e| e.0 == id)?;
                json!({ "@odata.id": p, "Id": id, "Name": "Log Entry", "EntryType": "SEL", "Created": created,
                    "Message": message, "Severity": severity, "MessageId": "Event.1.0.SensorThresholdWarning", "SensorType": "Temperature" })
            }
            _ => return None,
        })
    }

    fn get(&self, r: &Req) -> Resp {
        // `/redfish/v1/Systems/` is `/redfish/v1/Systems`.
        let path = if r.path.len() > 1 { r.path.trim_end_matches('/') } else { r.path.as_str() };
        let Some(mut v) = self.resource(path) else {
            return error(404, "ResourceMissingAtURI", &format!("The resource at the URI {} was not found.", r.path));
        };
        if self.expand && r.q("$expand").is_some() && v.get("Members").is_some() {
            let full: Vec<Value> = members(&v).iter().filter_map(|p| self.resource(p)).collect();
            v["Members"] = json!(full);
        }
        Resp::json(200, &v)
    }

    fn login(&mut self, r: &Req) -> Resp {
        if !self.sessions_supported {
            return error(405, "OperationNotAllowed", "The HTTP method is not allowed on this resource.");
        }
        let body = r.json();
        if body["UserName"] != json!(self.user) || body["Password"] != json!(self.password) {
            self.failed_logins += 1;
            return error(401, "NoValidSession", "There is no valid session established with the implementation.");
        }
        self.logins += 1;
        let id = self.next_session;
        self.next_session += 1;
        let token = format!("tok{id:04}abcdef");
        self.sessions.insert(token.clone(), id);
        let location = format!("{SESSIONS}/{id}");
        let mut resp = Resp::json(201, &json!({ "@odata.id": location, "Id": id.to_string(), "UserName": self.user }));
        resp.headers.push(("X-Auth-Token".into(), token));
        resp.headers.push(("Location".into(), location));
        resp
    }

    fn reset(&mut self, r: &Req) -> Resp {
        let t = r.json()["ResetType"].as_str().unwrap_or_default().to_string();
        if !self.allowed.contains(&t) {
            return error(
                400,
                "ActionParameterNotSupported",
                &format!("The parameter {t} for the action Reset is not supported on the target resource."),
            );
        }
        self.power_state = s(match t.as_str() {
            "ForceOff" | "GracefulShutdown" => "Off",
            _ => "On",
        });
        self.resets.push(t);
        Resp::json(
            200,
            &json!({ "Success": { "code": "Base.1.10.Success", "message": "Successfully Completed Request" } }),
        )
    }
}

/// Paths of a collection's members.
pub fn members(v: &Value) -> Vec<String> {
    v["Members"]
        .as_array()
        .map(|a| a.iter().filter_map(|m| m["@odata.id"].as_str().map(String::from)).collect())
        .unwrap_or_default()
}

impl FakeHttp for Bmc {
    fn handle(&mut self, r: &Req) -> Resp {
        let mut st = self.0.lock().unwrap();
        let line = if r.query.is_empty() {
            format!("{} {}", r.method, r.path)
        } else {
            let q: Vec<String> = r.query.iter().map(|(k, v)| format!("{k}={v}")).collect();
            format!("{} {}?{}", r.method, r.path, q.join("&"))
        };
        st.requests.push(line);
        if r.scheme != "https" {
            return Resp {
                status: 301,
                headers: vec![("Location".into(), format!("https://{}{}", r.host, r.path))],
                body: vec![],
            };
        }
        match (r.method.as_str(), r.path.as_str()) {
            ("GET", "/redfish") => return Resp::json(200, &json!({ "v1": "/redfish/v1/" })),
            ("GET", "/redfish/v1/" | "/redfish/v1") => {
                return Resp::json(
                    200,
                    &json!({
                        "@odata.type": "#ServiceRoot.v1_17_0.ServiceRoot", "@odata.id": "/redfish/v1",
                        "Id": "ServiceRoot", "Name": "Root Service", "RedfishVersion": "1.21.0", "UUID": UUID,
                        "Vendor": "Supermicro", "Product": null,
                        "Systems": { "@odata.id": "/redfish/v1/Systems" }, "Chassis": { "@odata.id": "/redfish/v1/Chassis" },
                        "Managers": { "@odata.id": "/redfish/v1/Managers" },
                        "SessionService": { "@odata.id": "/redfish/v1/SessionService" },
                        "Links": { "Sessions": { "@odata.id": SESSIONS } },
                        "ProtocolFeaturesSupported": { "FilterQuery": true, "SelectQuery": true,
                            "ExpandQuery": { "Links": true, "NoLinks": st.expand, "ExpandAll": true, "Levels": st.expand, "MaxLevels": 2 } }
                    }),
                );
            }
            ("POST", SESSIONS) => return st.login(r),
            _ => {}
        }
        if !st.authorized(r) {
            return unauthorized(&r.path);
        }
        if st.broken {
            return error(500, "InternalError", "The request failed due to an internal service error.");
        }
        if st.expand_redirect && r.method == "GET" && r.q("$expand").is_some() {
            return Resp {
                status: 301,
                headers: vec![("Location".into(), format!("https://{}{}/", r.host, r.path.trim_end_matches('/')))],
                body: vec![],
            };
        }
        match (r.method.as_str(), r.path.as_str()) {
            ("GET", _) => st.get(r),
            ("DELETE", p) if p.starts_with(SESSIONS) => {
                let id: u32 = p.rsplit('/').next().and_then(|x| x.parse().ok()).unwrap_or(0);
                st.sessions.retain(|_, v| *v != id);
                Resp { status: 204, headers: vec![], body: vec![] }
            }
            ("POST", "/redfish/v1/Systems/1/Actions/ComputerSystem.Reset") => st.reset(r),
            _ => error(405, "OperationNotAllowed", "The HTTP method is not allowed on this resource."),
        }
    }
}
