//! Protocol fixtures based on the official Network 10.6.102 OpenAPI schema.
//! These are not a live-controller certification.
use runewatt_harness::*;
use runewatt_lan::{FakeHttp, Req, Resp};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const IP: &str = "192.168.1.2";
const OS: &str = "/proxy/network/integration/v1";
const SERVER: &str = "/integration/v1";
const SITE: &str = "00000000-0000-4000-8000-000000000001";
const DEVICE: &str = "00000000-0000-4000-8000-000000000002";
const MAC: &str = "aa:bb:cc:dd:ee:01";

#[derive(Clone)]
struct Controller(Arc<Mutex<State>>);
struct State {
    base: String,
    key: String,
    sites: Vec<Value>,
    devices: Vec<Value>,
    clients: Vec<Value>,
    requests: Vec<Req>,
    failure: Option<(String, u16)>,
    bad_page: Option<Value>,
    bad_client_offset: Option<usize>,
    details: Option<Value>,
}
impl Controller {
    fn new(base: &str) -> Self {
        Self(Arc::new(Mutex::new(State {
            base: base.into(),
            key: "network-key".into(),
            sites: vec![json!({"id":SITE,"name":"Home"})],
            devices: vec![json!({"id":DEVICE,"name":"Hall AP","model":"U7 Pro","state":"ONLINE",
                "supported":true,"macAddress":"AA:BB:CC:DD:EE:02","ipAddress":"192.168.1.3","firmwareVersion":"8.0.1"})],
            clients: vec![json!({"id":"client-1","name":"Phone","type":"WIRELESS","macAddress":MAC,
                "ipAddress":"192.168.1.10","uplinkDeviceId":DEVICE,"access":{"type":"DEFAULT"}})],
            requests: vec![],
            failure: None,
            bad_page: None,
            bad_client_offset: None,
            details: None,
        })))
    }
    fn edit(&self, f: impl FnOnce(&mut State)) {
        f(&mut self.0.lock().unwrap());
    }
    fn requests(&self) -> Vec<Req> {
        self.0.lock().unwrap().requests.clone()
    }
}
impl FakeHttp for Controller {
    fn handle(&mut self, r: &Req) -> Resp {
        let mut s = self.0.lock().unwrap();
        s.requests.push(r.clone());
        assert_eq!(r.scheme, "https");
        if let Some((path, code)) = &s.failure
            && r.path.ends_with(path)
        {
            return Resp::text(*code, "network-key secret response body");
        }
        if r.header("X-API-Key") != Some(s.key.as_str()) {
            return Resp::text(401, "secret response body");
        }
        let Some(path) = r.path.strip_prefix(&s.base) else {
            return Resp::not_found();
        };
        if r.method == "POST" {
            if path.contains("/interfaces/ports/") {
                assert!(path.starts_with(&format!("/sites/{SITE}/devices/{DEVICE}/interfaces/ports/")));
                assert_eq!(r.json(), json!({"action":"POWER_CYCLE"}));
                return Resp::text(200, "");
            }
            assert_eq!(path, format!("/sites/{SITE}/devices/{DEVICE}/actions"));
            assert_eq!(r.json(), json!({"action":"RESTART"}));
            return Resp::text(200, "");
        }
        assert_eq!(r.method, "GET");
        if path == format!("/sites/{SITE}/devices/{DEVICE}") {
            let mut details = s.devices.iter().find(|d| d["id"] == DEVICE).cloned().unwrap_or(json!({}));
            details["interfaces"] = json!({"ports":[]});
            return Resp::json(200, s.details.as_ref().unwrap_or(&details));
        }
        let rows = if path == "/sites" {
            &s.sites
        } else if path == format!("/sites/{SITE}/devices") {
            &s.devices
        } else if path == format!("/sites/{SITE}/clients") {
            if let Some(page) = &s.bad_page
                && s.bad_client_offset.is_none_or(|offset| r.q("offset") == Some(offset.to_string().as_str()))
            {
                return Resp::json(200, page);
            }
            &s.clients
        } else {
            return Resp::not_found();
        };
        let offset: usize = r.q("offset").unwrap_or("0").parse().unwrap();
        let limit: usize = r.q("limit").unwrap_or("25").parse().unwrap();
        let data: Vec<_> = rows.iter().skip(offset).take(limit.min(2)).cloned().collect();
        Resp::json(
            200,
            &json!({"data":data,"count":data.len(),"offset":offset,"limit":limit.min(2),"totalCount":rows.len()}),
        )
    }
}

#[test]
fn failed_later_page_never_publishes_partial_presence() {
    let c = Controller::new(OS);
    c.edit(|s| {
        for i in 2..=4 {
            s.clients.push(json!({"id":format!("client-{i}"),"name":format!("VPN {i}"),"type":"VPN"}));
        }
    });
    let mut h = start(&c, config());
    let last = id(&h, "device_tracker", "client", "client-4");
    c.edit(|s| {
        s.bad_client_offset = Some(2);
        s.bad_page = Some(json!({"data":[],"count":0,"offset":2,"totalCount":4}));
    });
    assert!(refresh(&mut h).is_err());
    assert_eq!(h.state(&last).state, "unavailable");
    c.edit(|s| s.bad_page = None);
    refresh(&mut h).unwrap();
    assert_eq!(h.state(&last).state, "home");
}

#[test]
fn client_history_does_not_leak_between_controllers() {
    let c = Controller::new(OS);
    let n = net(&c).http("192.168.1.4", c.clone());
    let mut h = Harness::new("unifi").config(config()).net(n).build().unwrap();
    h.init().unwrap();
    let phone = id(&h, "device_tracker", "client", MAC);
    c.edit(|s| s.clients.clear());
    let mut cfg = config();
    cfg["host"] = json!("192.168.1.4");
    h.reconfigure(cfg).unwrap();
    assert_eq!(status(&h), "connected");
    assert!(!h.entity_ids().contains(&phone));
    assert_eq!(h.entity_ids().len(), 3);
}

#[test]
fn controller_changes_preserve_unavailable_inventory_until_the_new_connection_works() {
    let c = Controller::new(OS);
    let mut h = Harness::new("unifi").config(config()).net(net(&c).http("192.168.1.4", c.clone())).build().unwrap();
    h.init().unwrap();
    let phone = id(&h, "device_tracker", "client", MAC);
    let button = id(&h, "button", "restart", DEVICE);
    c.edit(|s| {
        s.clients.clear();
        s.failure = Some(("/sites".into(), 503));
    });
    let mut cfg = config();
    cfg["host"] = json!("192.168.1.4");
    h.reconfigure(cfg).unwrap();
    assert_eq!(status(&h), "unavailable");
    assert_eq!(h.state(&phone).state, "unavailable");
    assert_eq!(h.state(&button).state, "unavailable");
    assert!(h.call("button.press", &[&button], json!({})).is_err());
    h.restart().unwrap();
    assert_eq!(h.state(&phone).state, "unavailable");
    c.edit(|s| s.failure = None);
    refresh(&mut h).unwrap();
    assert!(!h.entity_ids().contains(&phone));
    assert_eq!(h.entity_ids().len(), 3);
    assert!(c.requests().iter().all(|r| r.method == "GET"));
}

#[test]
fn cached_devices_deleted_during_downtime_are_removed_and_tracking_filters_reconcile() {
    let c = Controller::new(OS);
    let mut h = start(&c, config());
    let sensor = id(&h, "sensor", "device", DEVICE);
    let button = id(&h, "button", "restart", DEVICE);
    let phone = id(&h, "device_tracker", "client", MAC);
    c.edit(|s| s.devices.clear());
    h.restart().unwrap();
    assert!(!h.entity_ids().contains(&sensor));
    assert!(!h.entity_ids().contains(&button));
    assert_eq!(h.state(&phone).state, "home");
    let mut cfg = config();
    cfg["tracked_macs"] = json!(["aa:bb:cc:dd:ee:99"]);
    h.reconfigure(cfg).unwrap();
    assert!(!h.entity_ids().contains(&phone));
    assert_eq!(h.entity_ids().len(), 1);
    h.restart().unwrap();
    assert_eq!(h.entity_ids().len(), 1, "removed entities stay removed after another restart");
}
fn config() -> Value {
    json!({"host":IP,"api_key":"network-key"})
}
fn net(c: &Controller) -> FakeNet {
    let mut n = FakeNet::new().http(IP, c.clone());
    n.required_trust.insert(IP.into(), |t| matches!(t, Trust::TrustOnFirstUse));
    n
}
fn start(c: &Controller, cfg: Value) -> Harness {
    let mut h = Harness::new("unifi").config(cfg).net(net(c)).build().unwrap();
    h.init().unwrap();
    h
}
fn id(h: &Harness, domain: &str, kind: &str, key: &str) -> String {
    h.find(domain, &format!("https://{IP}:{SITE}:{kind}:{key}"))
}
fn status(h: &Harness) -> String {
    h.state(&h.find("sensor", "connection")).state.clone()
}
fn refresh(h: &mut Harness) -> Result<Option<Value>, String> {
    h.call("unifi_network.test_connection", &[], json!({}))
}

#[test]
fn local_inventory_and_supported_restart_are_real_api_calls() {
    let c = Controller::new(OS);
    let mut h = start(&c, config());
    assert_eq!(status(&h), "connected");
    let phone = id(&h, "device_tracker", "client", MAC);
    assert_eq!(h.state(&phone).state, "home");
    assert_eq!(h.attr(&phone, "source_type"), json!("router"));
    assert_eq!(h.attr(&phone, "ip"), json!("192.168.1.10"));
    let device = id(&h, "sensor", "device", DEVICE);
    assert_eq!(h.state(&device).state, "online");
    assert_eq!(h.attr(&device, "model"), json!("U7 Pro"));
    assert!(!c.requests().iter().any(|r| r.method == "POST"));
    let button = id(&h, "button", "restart", DEVICE);
    h.call("button.press", &[&button], json!({})).unwrap();
    assert_eq!(c.requests().iter().filter(|r| r.method == "POST").count(), 1);
    assert!(h.call("button.press", &[&device], json!({})).unwrap_err().contains("restart button"));
    assert!(h.call("button.press", &[], json!({})).is_err());
}

#[test]
fn server_route_and_explicit_controller_selection() {
    let c = Controller::new(SERVER);
    let h = start(&c, config());
    assert_eq!(status(&h), "connected");
    assert!(c.requests().iter().any(|r| r.path.starts_with(OS)));
    let mut cfg = config();
    cfg["controller_type"] = json!("network_server");
    cfg["host"] = json!(format!("{IP}:8443"));
    let n = net(&c);
    c.edit(|s| s.requests.clear());
    let mut h = Harness::new("unifi").config(cfg).net(n).build().unwrap();
    h.init().unwrap();
    assert_eq!(status(&h), "connected");
    assert!(c.requests().iter().all(|r| r.url.starts_with(&format!("https://{IP}:8443{SERVER}"))));
}

#[test]
fn multiple_sites_require_a_choice_and_can_be_listed() {
    let c = Controller::new(OS);
    c.edit(|s| s.sites.push(json!({"id":"other-site","name":"Office"})));
    let mut h = start(&c, config());
    assert_eq!(status(&h), "unavailable");
    assert_eq!(h.entity_ids().len(), 1);
    let sites = h.call("unifi_network.list_sites", &[], json!({})).unwrap().unwrap();
    assert_eq!(sites["sites"][1]["name"], json!("Office"));
    assert!(refresh(&mut h).unwrap_err().contains("Choose a UniFi site"));
    let mut cfg = config();
    cfg["site"] = json!("Home");
    h.reconfigure(cfg).unwrap();
    assert_eq!(status(&h), "connected");
}

#[test]
fn pagination_presence_stable_mac_identity_and_restart_history() {
    let c = Controller::new(OS);
    c.edit(|s| {
        for i in 2..=5 {
            s.clients.push(json!({"id":format!("client-{i}"),"name":format!("VPN {i}"),"type":"VPN"}));
        }
    });
    let mut h = start(&c, config());
    assert_eq!(h.attr(&h.find("sensor", "connection"), "connected_clients"), json!(5));
    assert!(c.requests().iter().any(|r| r.path.ends_with("/clients") && r.q("offset") == Some("4")));
    let phone = id(&h, "device_tracker", "client", MAC);
    c.edit(|s| {
        s.clients[0]["id"] = json!("new-session");
        s.clients[0]["ipAddress"] = json!("192.168.1.11");
    });
    h.advance(Duration::from_secs(30)).unwrap();
    assert_eq!(id(&h, "device_tracker", "client", MAC), phone);
    assert_eq!(h.attr(&phone, "ip"), json!("192.168.1.11"));
    c.edit(|s| s.clients.clear());
    refresh(&mut h).unwrap();
    assert_eq!(h.state(&phone).state, "not_home");
    h.restart().unwrap();
    assert_eq!(h.state(&phone).state, "not_home");
    assert_eq!(h.attr(&h.find("sensor", "connection"), "connected_clients"), json!(0));
}

#[test]
fn outages_rejected_keys_and_recovery_never_imply_away() {
    let c = Controller::new(OS);
    let mut h = start(&c, config());
    let phone = id(&h, "device_tracker", "client", MAC);
    let button = id(&h, "button", "restart", DEVICE);
    for code in [401, 403, 429, 503, 302] {
        c.edit(|s| s.failure = Some(("/clients".into(), code)));
        let err = refresh(&mut h).unwrap_err();
        assert!(!err.contains("network-key") && !err.contains("secret response"));
        // A refused key is for the owner to fix: setup asks for it.
        assert_eq!(status(&h), if matches!(code, 401 | 403) { "needs_setup" } else { "unavailable" });
        assert_eq!(h.state(&phone).state, "unavailable");
        assert!(h.call("button.press", &[&button], json!({})).unwrap_err().contains("unavailable"));
        c.edit(|s| s.failure = None);
        refresh(&mut h).unwrap();
        assert_eq!(h.state(&phone).state, "home");
    }
    c.edit(|s| s.key = "rotated-key".into());
    assert!(refresh(&mut h).unwrap_err().contains("rejected access"));
    let mut cfg = config();
    cfg["api_key"] = json!("rotated-key");
    h.reconfigure(cfg).unwrap();
    assert_eq!(status(&h), "connected");
    assert!(!h.host().storage.values().any(|v| String::from_utf8_lossy(v).contains("rotated-key")));
}

#[test]
fn invalid_authentication_does_not_probe_other_routes() {
    let c = Controller::new(OS);
    let mut cfg = config();
    cfg["api_key"] = json!("wrong");
    let mut h = start(&c, cfg);
    assert_eq!(status(&h), "needs_setup");
    assert_eq!(c.requests().len(), 1);
    assert!(refresh(&mut h).unwrap_err().contains("rejected access"));
    h.reconfigure(config()).unwrap();
    assert_eq!(status(&h), "connected");
}

#[test]
fn malformed_and_duplicate_pages_do_not_remove_or_mark_clients_away() {
    let c = Controller::new(OS);
    let mut h = start(&c, config());
    let phone = id(&h, "device_tracker", "client", MAC);
    let row = c.0.lock().unwrap().clients[0].clone();
    for page in [
        json!({"data":[],"count":0,"offset":0,"totalCount":1}),
        json!({"data":[],"count":0,"offset":1,"totalCount":0}),
        json!({"data":[],"count":1,"offset":0,"totalCount":1}),
        json!({"data":[],"count":0,"offset":0,"totalCount":1001}),
        json!({"data":[row,row],"count":2,"offset":0,"totalCount":2}),
        json!({"data":[{"id":"../../escape"}],"count":1,"offset":0,"totalCount":1}),
        json!({"data":[{"id":"valid-id"}],"count":1,"offset":0,"totalCount":1}),
    ] {
        c.edit(|s| s.bad_page = Some(page));
        assert!(refresh(&mut h).is_err());
        assert_eq!(h.state(&phone).state, "unavailable");
        assert_eq!(h.entity_ids().len(), 4);
        c.edit(|s| s.bad_page = None);
        refresh(&mut h).unwrap();
        assert_eq!(h.state(&phone).state, "home");
    }
}

#[test]
fn removed_and_unsupported_devices_do_not_keep_restart_controls() {
    let c = Controller::new(OS);
    let mut h = start(&c, config());
    let button = id(&h, "button", "restart", DEVICE);
    c.edit(|s| s.devices[0]["state"] = json!("OFFLINE"));
    refresh(&mut h).unwrap();
    assert_eq!(h.state(&button).state, "unavailable");
    assert!(h.call("button.press", &[&button], json!({})).is_err());
    c.edit(|s| s.devices[0]["supported"] = json!(false));
    refresh(&mut h).unwrap();
    assert!(!h.entity_ids().contains(&button));
    let device = id(&h, "sensor", "device", DEVICE);
    c.edit(|s| s.devices.clear());
    refresh(&mut h).unwrap();
    assert!(!h.entity_ids().contains(&device));
}

#[test]
fn restart_failures_are_not_retried_or_reported_as_success() {
    let c = Controller::new(OS);
    let mut h = start(&c, config());
    let button = id(&h, "button", "restart", DEVICE);
    c.edit(|s| s.failure = Some(("/actions".into(), 403)));
    assert!(h.call("button.press", &[&button], json!({})).unwrap_err().contains("rejected access"));
    h.advance(Duration::from_secs(30)).unwrap();
    assert_eq!(c.requests().iter().filter(|r| r.method == "POST").count(), 1);
}

#[test]
fn tracked_mac_filter_is_normalized_and_does_not_include_vpn_sessions() {
    let c = Controller::new(OS);
    c.edit(|s| s.clients.push(json!({"id":"vpn-1","name":"VPN","type":"VPN"})));
    let mut cfg = config();
    cfg["tracked_macs"] = json!(["AA-BB-CC-DD-EE-01"]);
    let h = start(&c, cfg);
    assert_eq!(status(&h), "connected");
    assert_eq!(h.attr(&h.find("sensor", "connection"), "connected_clients"), json!(1));
    assert_eq!(h.entity_ids().len(), 4);
}

#[test]
fn rejects_url_and_header_injection_and_invalid_settings() {
    for (key, value) in [
        ("host", json!("https://192.168.1.2")),
        ("host", json!("user@192.168.1.2")),
        ("host", json!("192.168.1.2/path")),
        ("api_key", json!("key\r\nInjected: yes")),
        ("controller_type", json!("legacy")),
        ("poll_seconds", json!(1)),
        ("tracked_macs", json!(["invalid"])),
    ] {
        let c = Controller::new(OS);
        let mut cfg = config();
        cfg[key] = value;
        match Harness::new("unifi").config(cfg).net(net(&c)).build() {
            Ok(mut h) => assert!(h.init().is_err(), "{key}"),
            Err(e) => assert!(e.to_string().contains("config rejected"), "{e}"),
        }
        assert!(c.requests().is_empty());
    }
}

#[test]
fn public_address_and_denied_lan_access_never_receive_api_keys() {
    let c = Controller::new(OS);
    let mut cfg = config();
    cfg["host"] = json!("8.8.8.8");
    let mut h = Harness::new("unifi").config(cfg).net(FakeNet::new().http("8.8.8.8", c.clone())).build().unwrap();
    h.init().unwrap();
    assert_eq!(status(&h), "unavailable");
    assert!(c.requests().is_empty());
    let mut h = Harness::new("unifi").config(config()).net(net(&c)).revoke("lan:http:{config.host}").build().unwrap();
    h.init().unwrap();
    assert_eq!(status(&h), "unavailable");
    assert!(c.requests().is_empty());
}

// Pre-0.1.1 storage had no device records, while the core registry still had them.
#[test]
fn legacy_inventory_survives_failure_and_cleans_up_after_controller_change() {
    let c = Controller::new(OS);
    let mut h = Harness::new("unifi").config(config()).net(net(&c).http("192.168.1.4", c.clone())).build().unwrap();
    h.init().unwrap();
    let sensor = id(&h, "sensor", "device", DEVICE);
    let button = id(&h, "button", "restart", DEVICE);
    let bytes = h.host_mut().storage.get_mut("known-clients").unwrap();
    let mut saved: Value = serde_json::from_slice(bytes).unwrap();
    saved.as_object_mut().unwrap().remove("devices");
    *bytes = serde_json::to_vec(&saved).unwrap();
    c.edit(|s| {
        s.failure = Some(("/clients".into(), 503));
    });
    let mut cfg = config();
    cfg["host"] = json!("192.168.1.4");
    h.reconfigure(cfg).unwrap();
    assert_eq!(status(&h), "unavailable");
    assert_eq!(h.state(&sensor).state, "unavailable");
    assert_eq!(h.state(&button).state, "unavailable");
    h.restart().unwrap();
    assert!(h.entity_ids().contains(&sensor));
    c.edit(|s| {
        s.failure = None;
    });
    refresh(&mut h).unwrap();
    assert_eq!(status(&h), "connected");
    assert!(!h.entity_ids().contains(&sensor));
    assert!(!h.entity_ids().contains(&button));
    assert_eq!(h.entity_ids().len(), 4);
    h.restart().unwrap();
    assert_eq!(h.entity_ids().len(), 4);
}

#[test]
fn legacy_devices_removed_while_offline_are_pruned_on_the_same_controller() {
    let c = Controller::new(OS);
    let mut h = start(&c, config());
    let sensor = id(&h, "sensor", "device", DEVICE);
    let button = id(&h, "button", "restart", DEVICE);
    let bytes = h.host_mut().storage.get_mut("known-clients").unwrap();
    let mut saved: Value = serde_json::from_slice(bytes).unwrap();
    saved.as_object_mut().unwrap().remove("devices");
    *bytes = serde_json::to_vec(&saved).unwrap();
    c.edit(|s| {
        s.devices.clear();
        s.clients.clear();
    });
    h.restart().unwrap();
    assert_eq!(status(&h), "connected");
    assert!(!h.entity_ids().contains(&sensor));
    assert!(!h.entity_ids().contains(&button));
    assert_eq!(h.state(&id(&h, "device_tracker", "client", MAC)).state, "not_home");
    assert_eq!(h.entity_ids().len(), 2);
}

fn poe_details(c: &Controller, ports: Value) {
    c.edit(|s| {
        let mut details = s.devices[0].clone();
        details["interfaces"] = json!({"ports":ports});
        s.details = Some(details);
    });
}

fn poe_port(idx: u32, enabled: bool, state: &str) -> Value {
    json!({"idx":idx,"state":"UP","connector":"RJ45","maxSpeedMbps":1000,
        "poe":{"enabled":enabled,"state":state,"type":2,"standard":"802.3at"}})
}

fn poe_id(h: &Harness, port: u32) -> String {
    id(h, "button", "poe", &format!("{DEVICE}:{port}"))
}

#[test]
fn poe_controls_follow_capabilities_and_recheck_before_each_mutation() {
    let c = Controller::new(OS);
    poe_details(
        &c,
        json!([poe_port(1, true, "UP"),poe_port(2, false, "DOWN"),
        poe_port(3, true, "UNKNOWN"),{"idx":4,"state":"UP","connector":"SFP","maxSpeedMbps":10000}]),
    );
    let mut h = start(&c, config());
    h.advance(Duration::from_secs(1)).unwrap();
    let button = poe_id(&h, 1);
    assert_eq!(h.state(&button).state, "unknown");
    assert_eq!(h.state(&poe_id(&h, 2)).state, "unavailable");
    assert_eq!(h.state(&poe_id(&h, 3)).state, "unavailable");
    assert_eq!(h.entity_ids().len(), 7, "only reported PoE ports get controls");
    h.call("button.press", &[&button], json!({})).unwrap();
    let calls = c.requests();
    let last = calls.last().unwrap();
    assert_eq!(last.path, format!("{OS}/sites/{SITE}/devices/{DEVICE}/interfaces/ports/1/actions"));
    assert_eq!(last.json(), json!({"action":"POWER_CYCLE"}));
    assert_eq!(calls[calls.len() - 2].method, "GET", "fresh details precede the mutation");
    poe_details(&c, json!([poe_port(1, false, "DOWN")]));
    assert!(h.call("button.press", &[&button], json!({})).is_err());
    assert_eq!(c.requests().iter().filter(|r| r.method == "POST").count(), 1);
    assert_eq!(h.state(&button).state, "unavailable");
}

#[test]
fn poe_recovery_preserves_identity_without_replaying_commands() {
    let c = Controller::new(OS);
    poe_details(&c, json!([poe_port(7, true, "UP")]));
    let mut h = start(&c, config());
    h.advance(Duration::from_secs(1)).unwrap();
    let button = poe_id(&h, 7);
    h.call("button.press", &[&button], json!({})).unwrap();
    h.restart().unwrap();
    assert_eq!(h.state(&button).state, "unavailable", "cached capability is not fresh evidence");
    h.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(h.state(&button).state, "unknown");
    assert_eq!(c.requests().iter().filter(|r| r.method == "POST").count(), 1);
    poe_details(&c, json!([]));
    refresh(&mut h).unwrap();
    h.advance(Duration::from_secs(1)).unwrap();
    assert!(!h.entity_ids().contains(&button));
    h.restart().unwrap();
    assert!(!h.entity_ids().contains(&button));
}

#[test]
fn poe_bad_identity_or_inventory_cannot_trigger_power_or_hide_presence() {
    let c = Controller::new(OS);
    poe_details(&c, json!([poe_port(1, true, "UP")]));
    let mut h = start(&c, config());
    h.advance(Duration::from_secs(1)).unwrap();
    let button = poe_id(&h, 1);
    for (key, value) in [
        ("id", json!("foreign")),
        ("macAddress", json!("11:22:33:44:55:66")),
        ("state", json!("OFFLINE")),
        ("supported", json!(false)),
        ("interfaces", json!({"ports":[poe_port(1,true,"UP"),poe_port(1,true,"UP")]})),
        ("interfaces", json!({"ports":[poe_port(1,true,"NEW_UNSUPPORTED_STATE")]})),
    ] {
        poe_details(&c, json!([poe_port(1, true, "UP")]));
        c.edit(|s| s.details.as_mut().unwrap()[key] = value);
        assert!(h.call("button.press", &[&button], json!({})).is_err(), "{key}");
        assert_eq!(h.state(&button).state, "unavailable");
        assert_eq!(status(&h), "connected");
        assert_eq!(h.state(&id(&h, "device_tracker", "client", MAC)).state, "home");
    }
    assert!(c.requests().iter().all(|r| r.method == "GET"));
}

#[test]
fn poe_command_failures_are_not_retried_and_errors_hide_credentials() {
    let c = Controller::new(OS);
    poe_details(&c, json!([poe_port(1, true, "UP")]));
    let mut h = start(&c, config());
    h.advance(Duration::from_secs(1)).unwrap();
    let button = poe_id(&h, 1);
    for code in [401, 403, 429, 503, 302] {
        c.edit(|s| s.failure = Some(("/interfaces/ports/1/actions".into(), code)));
        let error = h.call("button.press", &[&button], json!({})).unwrap_err();
        assert!(!error.contains("network-key") && !error.contains("secret"));
        assert_eq!(h.state(&button).state, "unavailable");
        assert!(!h.state(&button).attributes.to_string().contains("secret"));
    }
    let sent = c.requests().iter().filter(|r| r.method == "POST").count();
    c.edit(|s| s.failure = None);
    h.restart().unwrap();
    h.advance(Duration::from_secs(30)).unwrap();
    assert_eq!(c.requests().iter().filter(|r| r.method == "POST").count(), sent);
}

#[test]
fn poe_offline_and_removed_devices_disable_old_controls() {
    let c = Controller::new(OS);
    poe_details(&c, json!([poe_port(1, true, "UP")]));
    let mut h = start(&c, config());
    h.advance(Duration::from_secs(1)).unwrap();
    let button = poe_id(&h, 1);
    c.edit(|s| s.devices[0]["state"] = json!("OFFLINE"));
    refresh(&mut h).unwrap();
    assert_eq!(h.state(&button).state, "unavailable");
    let before = c.requests().len();
    assert!(h.call("button.press", &[&button], json!({})).is_err());
    assert_eq!(c.requests().len(), before, "offline controls cannot send commands");
    c.edit(|s| s.devices.clear());
    refresh(&mut h).unwrap();
    assert!(!h.entity_ids().contains(&button));
    h.restart().unwrap();
    assert!(!h.entity_ids().contains(&button));
}

#[test]
fn poe_controls_cannot_follow_old_controller() {
    let c = Controller::new(OS);
    poe_details(&c, json!([poe_port(1, true, "UP")]));
    let mut h = Harness::new("unifi").config(config()).net(net(&c).http("192.168.1.4", c.clone())).build().unwrap();
    h.init().unwrap();
    h.advance(Duration::from_secs(1)).unwrap();
    let old = poe_id(&h, 1);
    let mut cfg = config();
    cfg["host"] = json!("192.168.1.4");
    h.reconfigure(cfg).unwrap();
    assert!(!h.entity_ids().contains(&old));
    assert!(h.call("button.press", &[&old], json!({})).is_err());
    h.advance(Duration::from_secs(1)).unwrap();
    let new = h.find("button", &format!("https://192.168.1.4:{SITE}:poe:{DEVICE}:1"));
    assert_eq!(h.state(&new).state, "unknown");
    assert!(c.requests().iter().all(|r| r.method == "GET"));
    // The readable entity ID may be reused after removal. Its unique identity
    // and every request must now belong to the newly configured controller.
    h.call("button.press", &[&new], json!({})).unwrap();
    let requests = c.requests();
    assert_eq!(requests.last().unwrap().host, "192.168.1.4");
    assert_eq!(requests.last().unwrap().json(), json!({"action":"POWER_CYCLE"}));
}

#[test]
fn poe_missing_or_invalid_detail_api_does_not_break_presence() {
    let c = Controller::new(OS);
    poe_details(&c, json!([poe_port(1, true, "UP")]));
    let mut h = start(&c, config());
    h.advance(Duration::from_secs(1)).unwrap();
    let button = poe_id(&h, 1);
    c.edit(|s| s.failure = Some((format!("/devices/{DEVICE}"), 404)));
    refresh(&mut h).unwrap();
    h.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(h.state(&button).state, "unavailable");
    assert_eq!(status(&h), "connected");
    assert_eq!(h.state(&id(&h, "device_tracker", "client", MAC)).state, "home");
    c.edit(|s| s.failure = None);
    for ports in [
        json!("invalid"),
        json!([poe_port(0, true, "UP")]),
        json!((1..=129).map(|i| poe_port(i, true, "UP")).collect::<Vec<_>>()),
    ] {
        poe_details(&c, ports);
        assert!(h.call("button.press", &[&button], json!({})).is_err());
    }
    assert!(c.requests().iter().all(|r| r.method == "GET"));
    poe_details(&c, json!([poe_port(1, true, "UP")]));
    refresh(&mut h).unwrap();
    h.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(h.state(&button).state, "unknown");
}
