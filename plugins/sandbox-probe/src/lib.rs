//! Adversarial fixture: every service tries something runewatt:lan must stop.
//! Services return what happened instead of failing, so tests can assert on it.

use runewatt_plugin_sdk::lan::{
    KeyAlgorithm, Server, TcpConn, TlsExt, Trust, advertise_mdns, browse_mdns, keystore, tls, wake_on_lan,
};
use runewatt_plugin_sdk::prelude::*;

struct Probe {
    held: Vec<TcpConn>,
    servers: Vec<Server>,
}

fn outcome(r: Result<()>) -> Value {
    match r {
        Ok(()) => json!({ "ok": true }),
        Err(e) => json!({ "ok": false, "error": e.to_string() }),
    }
}

impl Plugin for Probe {
    fn init(_config: Config) -> Result<Self> {
        for s in [
            "tcp",
            "scan",
            "hold",
            "discover",
            "wol",
            "keygen",
            "set_cert",
            "listen",
            "accept_all",
            "advertise",
            "inventory_register",
            "inventory_reconcile",
        ] {
            services::ServiceDef::new("sandbox_probe", s).response(services::ResponseSupport::Optional).register()?;
        }
        Ok(Probe { held: vec![], servers: vec![] })
    }

    fn on_service_call(&mut self, c: ServiceCall) -> Result<Option<Value>> {
        let host = c.str("host").unwrap_or("").to_string();
        let port = c.f64("port").unwrap_or(80.0) as u16;
        Ok(Some(match c.service.as_str() {
            "inventory_register" => {
                let entity = Entity::register(EntityDescription::new("sensor", "probe"), "ok", json!({}))?;
                json!({"entity_id":entity.id})
            }
            "inventory_reconcile" => {
                let keep: Vec<String> = runewatt_plugin_sdk::serde_json::from_value(c.data["keep"].clone())?;
                outcome(runewatt_plugin_sdk::inventory::reconcile(&keep))
            }
            "tcp" => outcome((|| {
                let conn = match c.str("tls") {
                    Some("tofu") => TcpConn::connect_tls(
                        &host,
                        port,
                        tls(Trust::TrustOnFirstUse).no_hostname(),
                        Duration::from_secs(2),
                    )?,
                    _ => TcpConn::connect(&host, port, Duration::from_secs(2))?,
                };
                conn.write(b"ping\n")?;
                Ok(())
            })()),
            "scan" => {
                let (mut ok, mut denied, mut limited, mut down) = (0, 0, 0, 0);
                for i in 1..=254 {
                    match TcpConn::connect(&format!("192.168.1.{i}"), 80, Duration::from_millis(200)) {
                        Ok(_) => ok += 1,
                        Err(e) if e.is_denied() => denied += 1,
                        Err(e) if e.is_limited() => limited += 1,
                        Err(_) => down += 1,
                    }
                }
                json!({ "ok": ok, "denied": denied, "limited": limited, "unreachable": down })
            }
            "hold" => {
                let mut err = None;
                for _ in 0..c.f64("count").unwrap_or(12.0) as usize {
                    match TcpConn::connect(&host, port, Duration::from_secs(1)) {
                        Ok(conn) => self.held.push(conn),
                        Err(e) => {
                            err = Some(e.to_string());
                            break;
                        }
                    }
                }
                json!({ "held": self.held.len(), "error": err })
            }
            "discover" => {
                let found = browse_mdns("_hue._tcp.local.", Duration::from_secs(1))?;
                json!(found.iter().flat_map(|s| s.addresses.clone()).collect::<Vec<_>>())
            }
            "wol" => outcome(wake_on_lan(c.str("mac").unwrap_or(""))),
            "keygen" => {
                let public = keystore::generate("probe", KeyAlgorithm::EcdsaP256)?;
                let csr = keystore::certificate_request("probe", "probe")?;
                json!({ "public": public, "csr": csr })
            }
            "set_cert" => outcome(keystore::set_certificate("probe", c.str("cert").unwrap_or(""))),
            "listen" => match Server::open(c.str("name").unwrap_or("probe")) {
                Ok(srv) => {
                    let port = srv.port();
                    self.servers.push(srv);
                    json!({ "ok": true, "port": port })
                }
                Err(e) => json!({ "ok": false, "error": e.to_string() }),
            },
            "accept_all" => {
                let mut peers = vec![];
                if let Some(srv) = self.servers.first() {
                    while let Some((conn, peer)) = srv.accept(Duration::from_millis(0))? {
                        let _ = conn.write(b"hello\n");
                        peers.push(peer);
                        self.held.push(conn);
                    }
                }
                json!(peers)
            }
            "advertise" => {
                let txt: Vec<(String, String)> = c
                    .data
                    .get("txt")
                    .and_then(Value::as_object)
                    .map(|m| m.iter().map(|(k, v)| (k.clone(), v.as_str().unwrap_or("").to_string())).collect())
                    .unwrap_or_default();
                let txt: Vec<(&str, String)> = txt.iter().map(|(k, v)| (k.as_str(), v.clone())).collect();
                outcome(advertise_mdns(
                    c.str("type").unwrap_or("_probe._tcp.local."),
                    c.str("instance").unwrap_or("Probe"),
                    port,
                    &txt,
                ))
            }
            _ => return Err(c.unsupported()),
        }))
    }
}

export_plugin!(Probe);
