//! Official Miele response shapes, OAuth handoff and outage/recovery contracts.
use runewatt_harness::*;
use runewatt_lan::{FakeHttp, Req, Resp};
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

const REDIRECT: &str = "https://runewatt.example/miele";
/// Where Runewatt catches sign-in redirects for plugins.
const CAUGHT: &str = "https://home.example/api/runewatt/oauth/callback";
#[derive(Clone)]
struct Cloud(Arc<Mutex<State>>);
struct State {
    inventory: Value,
    generation: u32,
    refreshes: u32,
    requests: u32,
    expire: bool,
    reject_refresh: bool,
    fail: u16,
    retry_after: u64,
    invalid_json: bool,
    /// The redirect the code was issued for, and the PKCE challenge the sign-in link carried.
    redirect: String,
    challenge: Option<String>,
}
impl Cloud {
    fn new() -> Self {
        Self(Arc::new(Mutex::new(State {
            inventory: json!({"000123": {
                "ident":{"deviceName":"Kitchen dishwasher","type":{"value_raw":7,"value_localized":"Dishwasher"},"deviceIdentLabel":{"fabNumber":"000123","techType":"G 7000"}},
                "state":{"status":{"value_raw":5,"value_localized":"In use"},"ProgramID":{"value_raw":31,"value_localized":"ECO"},"programPhase":{"value_raw":1794,"value_localized":"Main wash"},"remainingTime":[1,12],"signalDoor":false,"signalFailure":false,"signalInfo":null}
            }, "000456": {
                "ident":{"deviceName":"Laundry","type":{"value_raw":1,"value_localized":"Washing machine"}},
                "state":{"status":{"value_raw":1,"value_localized":"Off"},"remainingTime":null,"signalDoor":null}
            }}),
            generation: 0,
            refreshes: 0,
            requests: 0,
            expire: false,
            reject_refresh: false,
            fail: 0,
            retry_after: 300,
            invalid_json: false,
            redirect: REDIRECT.into(),
            challenge: None,
        })))
    }
}
impl FakeHttp for Cloud {
    fn handle(&mut self, r: &Req) -> Resp {
        let mut s = self.0.lock().unwrap();
        assert_eq!(r.header("user-agent"), Some("Runewatt-Miele/0.1"));
        if r.method == "POST" && r.path.ends_with("/token") {
            assert_eq!(r.form("client_id").as_deref(), Some("miele-client"));
            assert_eq!(r.form("client_secret").as_deref(), Some("secret-never-log"));
            assert_eq!(r.form("redirect_uri"), Some(s.redirect.clone()));
            if r.form("grant_type").as_deref() == Some("refresh_token") {
                if s.reject_refresh {
                    return Resp::json(400, &json!({"error":"invalid_grant","private":"secret-never-log"}));
                }
                assert_eq!(r.form("refresh_token"), Some(format!("refresh-{}", s.generation)));
                s.refreshes += 1;
            } else {
                assert_eq!(r.form("grant_type").as_deref(), Some("authorization_code"));
                let verifier = r.form("code_verifier");
                assert_eq!(
                    verifier.is_some(),
                    r.path.contains("openid-connect"),
                    "PKCE only where the provider is OIDC"
                );
                assert_eq!(verifier.map(|v| challenge(&v)), s.challenge, "the verifier must match the sign-in link");
                if r.form("code").as_deref() != Some("test-code") {
                    return Resp::json(400, &json!({"error":"invalid_grant"}));
                }
            }
            s.generation += 1;
            s.expire = false;
            return Resp::json(
                200,
                &json!({"access_token":format!("access-{}",s.generation),"refresh_token":format!("refresh-{}",s.generation),"expires_in":3600}),
            );
        }
        assert!(r.is("GET", "/v1/devices"), "monitoring must never send appliance commands");
        s.requests += 1;
        assert_eq!(r.q("language"), Some("en"));
        if s.expire || r.header("authorization") != Some(format!("Bearer access-{}", s.generation).as_str()) {
            return Resp::json(401, &json!({}));
        }
        if s.fail != 0 {
            let mut resp = Resp::json(s.fail, &json!({"private":"secret-never-log"}));
            resp.headers.push(("Retry-After".into(), s.retry_after.to_string()));
            return resp;
        }
        if s.invalid_json {
            return Resp::text(200, "secret-never-log {malformed");
        }
        Resp::json(200, &s.inventory)
    }
}
fn cfg(provider: &str) -> Value {
    json!({"client_id":"miele-client", "client_secret":"secret-never-log", "redirect_uri":REDIRECT, "provider":provider})
}
fn start(c: &Cloud, config: Value) -> Harness {
    let mut h = Harness::new("miele")
        .config(config)
        .net(FakeNet::new().http("api.mcs3.miele.com", c.clone()).http("auth.domestic.miele-iot.com", c.clone()))
        .build()
        .unwrap();
    h.init().unwrap();
    h
}
/// RFC 7636 S256: unpadded base64url of the verifier's SHA-256.
fn challenge(verifier: &str) -> String {
    use sha2::Digest;
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let bits: Vec<bool> = sha2::Sha256::digest(verifier.as_bytes())
        .iter()
        .flat_map(|b| (0..8).rev().map(move |i| b >> i & 1 == 1))
        .collect();
    bits.chunks(6).map(|c| A[c.iter().fold(0, |n, &b| n << 1 | usize::from(b)) << (6 - c.len())] as char).collect()
}
fn param<'a>(url: &'a str, key: &str) -> Option<&'a str> {
    url.split_once('?')?.1.split('&').find_map(|p| p.strip_prefix(key)?.strip_prefix('='))
}
/// Starts sign-in, checks the link, and returns the address Miele would send the browser back to.
fn sign_in(c: &Cloud, h: &mut Harness, provider: &str, args: Value) -> String {
    let value = h.call("miele.authorize", &[], args).unwrap().unwrap();
    let url = value["url"].as_str().unwrap();
    assert!(!url.contains("secret-never-log"));
    assert_eq!(url.contains("mcs_thirdparty_read"), provider != "legacy");
    assert!(!url.contains("mcs_thirdparty_write"));
    let pending: Value = serde_json::from_slice(&h.host().storage["pending"]).unwrap();
    let state = pending["state"].as_str().unwrap();
    assert_eq!(param(url, "state"), Some(state));
    let mut s = c.0.lock().unwrap();
    s.challenge = param(url, "code_challenge").map(str::to_owned);
    assert_eq!(s.challenge.is_some(), provider != "legacy");
    if s.challenge.is_some() {
        assert_eq!(param(url, "code_challenge_method"), Some("S256"));
    }
    s.redirect = pending["redirect_uri"].as_str().unwrap().to_owned();
    format!("{}?code=test-code&state={state}", s.redirect)
}
fn callback(c: &Cloud, h: &mut Harness, provider: &str) -> String {
    let cb = sign_in(c, h, provider, json!({}));
    let pending: Value = serde_json::from_slice(&h.host().storage["pending"]).unwrap();
    assert_eq!(pending["state"].as_str().unwrap().len(), 64);
    assert!(cb.starts_with(REDIRECT));
    cb
}
/// Signs in by hand: saving the pasted Callback URL finishes the sign-in.
fn authorized(c: &Cloud, provider: &str, ids: &[&str]) -> Harness {
    let mut config = cfg(provider);
    config["device_ids"] = json!(ids);
    let mut h = start(c, config.clone());
    config["callback_url"] = json!(callback(c, &mut h, provider));
    h.reconfigure(config).unwrap();
    h
}
fn value(h: &Harness, key: &str) -> String {
    let domain = if key.contains("signal") { "binary_sensor" } else { "sensor" };
    h.state(&h.find(domain, key)).state.clone()
}

#[derive(Clone, Default)]
struct Live(Arc<Mutex<Vec<http_stream::Body>>>);
impl Live {
    fn install(&self, h: &mut Harness, cloud: &Cloud) {
        let live = self.clone();
        let cloud = cloud.clone();
        h.host_mut().http_streams = http_stream::FakeStreams::new(move |url, headers| {
            assert_eq!(url, "https://api.mcs3.miele.com/v1/devices/all/events?language=en");
            let s = cloud.0.lock().unwrap();
            assert!(
                headers.iter().any(|(k, v)| k == "Authorization" && v == &format!("Bearer access-{}", s.generation))
            );
            assert!(headers.iter().any(|(k, v)| k == "Accept" && v == "text/event-stream"));
            let body = http_stream::Body::default();
            body.push(format!("event: devices\r\ndata: {}\r\n\r\n", s.inventory).into_bytes());
            live.0.lock().unwrap().push(body.clone());
            Ok(http_stream::Reply {
                status: 200,
                headers: vec![("Content-Type".into(), "text/event-stream; charset=utf-8".into())],
                body,
            })
        });
    }
    fn current(&self) -> http_stream::Body {
        self.0.lock().unwrap().last().unwrap().clone()
    }
    fn report(&self, c: &Cloud, id: &str) {
        let device = c.0.lock().unwrap().inventory[id].clone();
        self.current().push(format!("event: devices\ndata: {}\n\n", json!({id:device})).into_bytes());
    }
}
fn live_authorized(c: &Cloud) -> (Harness, Live) {
    let mut h = start(c, cfg("modern"));
    let live = Live::default();
    live.install(&mut h, c);
    let cb = callback(c, &mut h, "modern");
    h.call("miele.finish", &[], json!({"callback_url": cb})).unwrap();
    (h, live)
}
fn completed(h: &Harness) -> usize {
    h.host().fired.iter().filter(|(name, _)| name == "miele_cycle_completed").count()
}
fn report_status(c: &Cloud, raw: i64, label: &str) {
    c.0.lock().unwrap().inventory["000123"]["state"]["status"] = json!({"value_raw":raw,"value_localized":label});
}

#[test]
fn live_partial_updates_fragmentation_and_reported_cycle_events() {
    let c = Cloud::new();
    let (mut h, live) = live_authorized(&c);
    assert_eq!(h.host().http_streams.opened, 1);
    assert_eq!(completed(&h), 0);
    let polls = c.0.lock().unwrap().requests;
    c.0.lock().unwrap().inventory["000123"]["state"]["remainingTime"] = json!([0, 0]);
    live.report(&c, "000123");
    h.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(value(&h, "000123_remainingTime"), "0");
    assert_eq!(value(&h, "000456_status"), "Off");
    assert_eq!(completed(&h), 0);
    report_status(&c, 7, "Program finished");
    let body = live.current();
    let frame = format!(
        "\u{feff}: ignored\r\nevent: devices\r\ndata: {}\r\n\r\n",
        json!({"000123":c.0.lock().unwrap().inventory["000123"]})
    );
    // Split inside JSON and CRLF; parsing must retain a partial UTF-8 line.
    for part in frame.as_bytes().chunks(37) {
        body.push(part.to_vec());
    }
    h.advance(Duration::from_secs(5)).unwrap();
    assert_eq!(value(&h, "000123_status"), "Program finished");
    assert_eq!(completed(&h), 1);
    live.report(&c, "000123");
    live.current().push(b"event: ping\ndata: {}\n\nevent: actions\ndata: {}\n\n".to_vec());
    h.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(completed(&h), 1);
    assert_eq!(c.0.lock().unwrap().requests, polls);
}

#[test]
fn live_disconnect_stale_heartbeat_and_restart_do_not_replay_completion() {
    let c = Cloud::new();
    let (mut h, live) = live_authorized(&c);
    let old = live.current();
    c.0.lock().unwrap().fail = 500;
    old.close();
    h.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(value(&h, "000123_status"), "unavailable");
    report_status(&c, 7, "Program finished");
    c.0.lock().unwrap().fail = 0;
    h.advance(Duration::from_secs(60)).unwrap();
    assert_eq!(value(&h, "000123_status"), "unavailable", "polling outage cooldown still applies to stream reconnect");
    h.advance(Duration::from_secs(60)).unwrap();
    assert_eq!(value(&h, "000123_status"), "Program finished");
    assert_eq!(completed(&h), 0);
    let opened = h.host().http_streams.opened;
    let closed = h.host().http_streams.closed.clone();
    h.restart().unwrap();
    assert!(h.host().http_streams.opened > opened, "restart preserves provider but opens a fresh response");
    assert!(closed.load(std::sync::atomic::Ordering::Relaxed) >= opened);
    old.push(b"event: devices\ndata: invalid stale handle\n\n".to_vec());
    h.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(value(&h, "000123_status"), "Program finished");
    assert_eq!(completed(&h), 0);
    c.0.lock().unwrap().fail = 500;
    h.advance(Duration::from_secs(91)).unwrap();
    assert_eq!(value(&h, "000123_status"), "unavailable", "idle stream expires without a valid heartbeat");
    assert_eq!(completed(&h), 0);
}

#[test]
fn live_malformed_frames_fall_back_and_reconfiguration_drops_old_account_stream() {
    let c = Cloud::new();
    let (mut h, live) = live_authorized(&c);
    let old = live.current();
    old.push(b"event: devices\ndata: {\n\n".to_vec());
    h.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(value(&h, "000123_status"), "In use", "fresh polling recovers invalid push");
    assert_eq!(completed(&h), 0);
    h.advance(Duration::from_secs(5)).unwrap();
    let mut config = cfg("modern");
    config["client_secret"] = json!("new-account-secret");
    h.reconfigure(config).unwrap();
    assert_eq!(value(&h, "connection"), "needs_setup");
    assert_eq!(h.host().http_streams.opened, h.host().http_streams.closed.load(std::sync::atomic::Ordering::Relaxed));
    old.push(b"event: ping\ndata: {}\n\n".to_vec());
    h.advance(Duration::from_secs(60)).unwrap();
    assert_eq!(value(&h, "000123_status"), "unavailable");
    assert_eq!(completed(&h), 0);
}

#[test]
fn live_authorization_rejection_refreshes_once_then_stops_and_rate_limits_honor_cooldown() {
    for status in [401, 403, 429, 503] {
        let c = Cloud::new();
        let mut h = start(&c, cfg("modern"));
        let opens = Arc::new(Mutex::new(0));
        let count = opens.clone();
        h.host_mut().http_streams = http_stream::FakeStreams::new(move |_, _| {
            *count.lock().unwrap() += 1;
            let body = http_stream::Body::default();
            body.push(b"secret-never-log non-JSON provider error".to_vec());
            Ok(http_stream::Reply { status, headers: vec![("Retry-After".into(), "120".into())], body })
        });
        let cb = callback(&c, &mut h, "modern");
        h.call("miele.finish", &[], json!({"callback_url": cb})).unwrap();
        h.advance(Duration::from_secs(10)).unwrap();
        if matches!(status, 401 | 403) {
            assert_eq!(value(&h, "connection"), "needs_setup");
            assert_eq!(c.0.lock().unwrap().refreshes, u32::from(status == 401));
            assert!(!h.host().storage.contains_key("tokens"));
        } else {
            assert_eq!(value(&h, "000123_status"), "unavailable");
            let requests = c.0.lock().unwrap().requests;
            h.advance(Duration::from_secs(100)).unwrap();
            assert_eq!(c.0.lock().unwrap().requests, requests);
        }
        assert_eq!(*opens.lock().unwrap(), if status == 401 { 2 } else { 1 });
        assert!(!format!("{:?}", h.host().logs).contains("secret-never-log"));
    }
}

#[test]
fn live_body_limit_reconnects_and_inventory_reconciliation_discards_queued_history() {
    let c = Cloud::new();
    let (mut h, live) = live_authorized(&c);
    // A full inventory test creates a new baseline before accepting more push.
    let old = live.current();
    report_status(&c, 7, "Program finished");
    live.report(&c, "000123");
    h.call("miele.test_connection", &[], json!({})).unwrap();
    assert_eq!(value(&h, "000123_status"), "Program finished");
    h.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(completed(&h), 0);
    old.push(b"event: devices\ndata: invalid old queue\n\n".to_vec());
    // New open uses a small host response cap; reaching it forces a new
    // subscription with a fresh baseline, rather than unbounded buffering.
    h.host_mut().policy.http_max_response_body = 2048;
    h.call("miele.test_connection", &[], json!({})).unwrap();
    h.advance(Duration::from_secs(1)).unwrap();
    let opened = h.host().http_streams.opened;
    live.current().push(format!(": {}\n\n", "x".repeat(3000)).into_bytes());
    h.advance(Duration::from_secs(1)).unwrap();
    h.advance(Duration::from_secs(5)).unwrap();
    assert!(h.host().http_streams.opened > opened);
    assert_eq!(completed(&h), 0);
    assert_eq!(value(&h, "000123_status"), "Program finished");
}

#[test]
fn official_oauth_setup_and_reported_only_grouped_monitoring() {
    for provider in ["modern", "legacy"] {
        let c = Cloud::new();
        let h = authorized(&c, provider, &["000123"]);
        assert_eq!(value(&h, "connection"), "connected");
        assert_eq!(value(&h, "000123_status"), "In use");
        assert_eq!(value(&h, "000123_ProgramID"), "ECO");
        assert_eq!(value(&h, "000123_programPhase"), "Main wash");
        assert_eq!(value(&h, "000123_remainingTime"), "72");
        assert_eq!(value(&h, "000123_signalDoor"), "off");
        assert_eq!(h.host().entities.values().filter(|e| e.device.is_some()).count(), 6);
        for e in h.host().entities.values().filter(|e| e.device.is_some()) {
            assert_eq!(e.device_identifiers, vec!["miele:000123"]);
        }
        assert!(
            !h.host()
                .entities
                .values()
                .any(|e| e.unique_id.contains("signalInfo") || e.unique_id.starts_with("000456"))
        );
        assert!(!h.host().storage.contains_key("pending"));
    }
}

#[test]
fn oauth_rejects_wrong_state_redirect_duplicate_code_expiry_and_replay() {
    let c = Cloud::new();
    let mut h = start(&c, cfg("modern"));
    let cb = callback(&c, &mut h, "modern");
    for bad in [
        cb.replace("state=", "state=wrong"),
        cb.replace("runewatt.example", "attacker.example"),
        format!("{cb}&code=other"),
    ] {
        let mut config = cfg("modern");
        config["callback_url"] = json!(bad);
        h.reconfigure(config).unwrap();
        assert!(h.call("miele.finish", &[], json!({})).is_err());
        assert!(h.call("miele.finish", &[], json!({"callback_url": bad})).is_err());
        assert_eq!(c.0.lock().unwrap().generation, 0);
        assert!(h.host().storage.contains_key("pending"), "a wrong callback must not use up the sign-in");
    }
    h.advance(Duration::from_secs(601)).unwrap();
    let mut config = cfg("modern");
    config["callback_url"] = json!(cb);
    h.reconfigure(config).unwrap();
    assert!(h.call("miele.finish", &[], json!({})).is_err());
    assert_eq!(value(&h, "connection"), "needs_setup");
    assert!(!h.host().storage.contains_key("pending"));
    config = cfg("modern");
    config["callback_url"] = json!(callback(&c, &mut h, "modern"));
    h.reconfigure(config).unwrap();
    assert_eq!(value(&h, "connection"), "connected");
    assert!(h.call("miele.finish", &[], json!({})).is_err());
    assert_eq!(c.0.lock().unwrap().generation, 1);
}

#[test]
fn runewatt_caught_redirect_signs_in_without_pasting() {
    for provider in ["modern", "legacy"] {
        let c = Cloud::new();
        let mut h = start(&c, cfg(provider));
        let state = "ab".repeat(32);
        let cb = sign_in(&c, &mut h, provider, json!({"redirect_uri": CAUGHT, "state": state}));
        assert_eq!(cb, format!("{CAUGHT}?code=test-code&state={state}"));
        // The configured redirect is not where this sign-in comes back to.
        assert!(
            h.call("miele.finish", &[], json!({"callback_url": format!("{REDIRECT}?code=test-code&state={state}")}))
                .is_err()
        );
        h.call("miele.finish", &[], json!({"callback_url": cb})).unwrap();
        assert_eq!(value(&h, "connection"), "connected");
        assert!(!h.host().storage.contains_key("pending"));
        let tokens: Value = serde_json::from_slice(&h.host().storage["tokens"]).unwrap();
        assert_eq!(tokens["redirect_uri"], CAUGHT);
        // Refreshing keeps sending the redirect the tokens were issued for.
        c.0.lock().unwrap().expire = true;
        h.advance(Duration::from_secs(60)).unwrap();
        assert_eq!(c.0.lock().unwrap().refreshes, 1);
        assert!(h.call("miele.finish", &[], json!({"callback_url": cb})).is_err(), "the code is single use");
    }
}

#[test]
fn empty_redirect_uses_the_localhost_default() {
    let c = Cloud::new();
    let mut config = cfg("legacy");
    config["redirect_uri"] = json!("");
    let mut h = start(&c, config.clone());
    c.0.lock().unwrap().redirect = "http://localhost/miele".into();
    let value = h.call("miele.authorize", &[], json!({})).unwrap().unwrap();
    let url = value["url"].as_str().unwrap();
    assert!(url.starts_with("https://api.mcs3.miele.com/thirdparty/login?"));
    assert!(url.contains("redirect_uri=http%3A%2F%2Flocalhost%2Fmiele&"), "{url}");
    let pending: Value = serde_json::from_slice(&h.host().storage["pending"]).unwrap();
    let state = pending["state"].as_str().unwrap();
    config["callback_url"] = json!(format!("https://runewatt.example/miele?code=test-code&state={state}"));
    h.reconfigure(config.clone()).unwrap();
    assert!(h.call("miele.finish", &[], json!({})).is_err(), "the callback must come back to the default redirect");
}

#[test]
fn refresh_rotates_persists_and_invalid_grant_requires_reauthentication() {
    let c = Cloud::new();
    let mut h = authorized(&c, "modern", &[]);
    c.0.lock().unwrap().expire = true;
    h.advance(Duration::from_secs(60)).unwrap();
    assert_eq!(c.0.lock().unwrap().refreshes, 1);
    let tokens: Value = serde_json::from_slice(&h.host().storage["tokens"]).unwrap();
    assert_eq!(tokens["refresh"], "refresh-2");
    h.restart().unwrap();
    assert_eq!(value(&h, "000123_status"), "In use");
    h.advance(Duration::from_secs(3600)).unwrap();
    assert!(c.0.lock().unwrap().refreshes >= 2);
    {
        let mut s = c.0.lock().unwrap();
        s.expire = true;
        s.reject_refresh = true;
    }
    h.advance(Duration::from_secs(60)).unwrap();
    assert_eq!(value(&h, "connection"), "needs_setup");
    assert_eq!(value(&h, "000123_status"), "unavailable");
    assert!(!h.host().storage.contains_key("tokens"));
    let requests = c.0.lock().unwrap().requests;
    h.advance(Duration::from_secs(600)).unwrap();
    assert_eq!(requests, c.0.lock().unwrap().requests);
    assert!(!format!("{:?}", h.host().logs).contains("secret-never-log"));
}

#[test]
fn rate_limit_stale_offline_removed_devices_and_recovery() {
    for code in [429, 503] {
        let c = Cloud::new();
        let mut h = authorized(&c, "modern", &[]);
        c.0.lock().unwrap().fail = code;
        h.advance(Duration::from_secs(60)).unwrap();
        assert_eq!(value(&h, "000123_status"), "unavailable");
        let requests = c.0.lock().unwrap().requests;
        h.advance(Duration::from_secs(240)).unwrap();
        assert_eq!(requests, c.0.lock().unwrap().requests);
        assert!(h.call("miele.test_connection", &[], json!({})).is_err());
        c.0.lock().unwrap().fail = 0;
        h.advance(Duration::from_secs(60)).unwrap();
        assert_eq!(value(&h, "000123_status"), "In use");
        c.0.lock().unwrap().inventory["000123"]["state"] =
            json!({"status":{"value_raw":255,"value_localized":"Not connected"}});
        h.advance(Duration::from_secs(60)).unwrap();
        assert_eq!(value(&h, "000123_status"), "unavailable");
        assert_eq!(value(&h, "000123_signalDoor"), "unavailable");
        c.0.lock().unwrap().inventory.as_object_mut().unwrap().remove("000123");
        h.advance(Duration::from_secs(60)).unwrap();
        assert_eq!(value(&h, "000123_status"), "unavailable");
    }
}

#[test]
fn unavailable_values_are_never_fabricated_and_cycle_completion_is_a_reported_transition() {
    let c = Cloud::new();
    let mut h = authorized(&c, "modern", &[]);
    let before = h.state(&h.find("sensor", "000123_status")).last_changed_ms;
    {
        let mut s = c.0.lock().unwrap();
        let state = &mut s.inventory["000123"]["state"];
        state["ProgramID"] = json!({"value_raw":-32768,"value_localized":"Bogus"});
        state["remainingTime"] = json!([-32768, 0]);
        state["signalDoor"] = Value::Null;
        state["signalFailure"] = json!(true);
        state["status"] = json!({"value_raw":7,"value_localized":"Program finished"});
    }
    h.advance(Duration::from_secs(60)).unwrap();
    assert_eq!(value(&h, "000123_ProgramID"), "unknown");
    assert_eq!(value(&h, "000123_remainingTime"), "unknown");
    assert_eq!(value(&h, "000123_signalDoor"), "unknown");
    assert_eq!(value(&h, "000123_signalFailure"), "on");
    assert_eq!(value(&h, "000123_status"), "Program finished");
    let completed = h.state(&h.find("sensor", "000123_status")).last_changed_ms;
    assert!(completed > before);
    h.advance(Duration::from_secs(60)).unwrap();
    assert_eq!(h.state(&h.find("sensor", "000123_status")).last_changed_ms, completed);
    c.0.lock().unwrap().invalid_json = true;
    h.advance(Duration::from_secs(60)).unwrap();
    assert_eq!(value(&h, "000123_status"), "unavailable");
    assert!(!format!("{:?}", h.host().logs).contains("secret-never-log"));
    c.0.lock().unwrap().invalid_json = false;
    h.advance(Duration::from_secs(120)).unwrap();
    assert_eq!(value(&h, "000123_status"), "Program finished");
}

#[test]
fn credentials_change_invalidates_tokens_and_device_selection_is_live() {
    let c = Cloud::new();
    let mut h = authorized(&c, "modern", &[]);
    let mut config = cfg("modern");
    config["device_ids"] = json!(["000456"]);
    h.reconfigure(config.clone()).unwrap();
    assert_eq!(value(&h, "000123_status"), "unavailable");
    assert_eq!(value(&h, "000456_status"), "Off");
    config["client_secret"] = json!("changed-secret");
    h.reconfigure(config).unwrap();
    assert!(!h.host().storage.contains_key("tokens"));
    assert_eq!(value(&h, "connection"), "needs_setup");
    let requests = c.0.lock().unwrap().requests;
    h.restart().unwrap();
    assert_eq!(requests, c.0.lock().unwrap().requests);
}

#[test]
fn cycle_completion_automation_uses_reported_transition_and_ignores_recovery_snapshots() {
    use runewatt_core::{Context, Runewatt, ServiceDescription};
    let c = Cloud::new();
    let (mut h, live) = live_authorized(&c);
    let mut steps = vec![(std::mem::take(&mut h.host_mut().fired), false)];
    c.0.lock().unwrap().inventory["000123"]["state"]["remainingTime"] = json!([0, 0]);
    live.report(&c, "000123");
    h.advance(Duration::from_secs(1)).unwrap();
    steps.push((std::mem::take(&mut h.host_mut().fired), false));
    report_status(&c, 6, "Pause");
    live.report(&c, "000123");
    h.advance(Duration::from_secs(1)).unwrap();
    steps.push((std::mem::take(&mut h.host_mut().fired), false));
    c.0.lock().unwrap().inventory["000123"]["state"]["status"] =
        json!({"value_raw":7,"value_localized":"Program finished"});
    live.report(&c, "000123");
    h.advance(Duration::from_secs(1)).unwrap();
    steps.push((std::mem::take(&mut h.host_mut().fired), true));
    live.report(&c, "000123");
    h.advance(Duration::from_secs(1)).unwrap();
    steps.push((std::mem::take(&mut h.host_mut().fired), false));
    c.0.lock().unwrap().fail = 500;
    live.current().close();
    h.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(value(&h, "000123_status"), "unavailable");
    steps.push((std::mem::take(&mut h.host_mut().fired), false));
    c.0.lock().unwrap().fail = 0;
    h.advance(Duration::from_secs(120)).unwrap();
    steps.push((std::mem::take(&mut h.host_mut().fired), false));
    for interrupted in [8, 9, 255, -32768] {
        for raw in [5, interrupted, 6, 7] {
            report_status(&c, raw, "Reported state");
            live.report(&c, "000123");
            h.advance(Duration::from_secs(1)).unwrap();
            steps.push((std::mem::take(&mut h.host_mut().fired), false));
        }
    }
    let home = Runewatt::new_in_memory();
    let bus = home.bus.clone();
    home.services
        .register_fn("notify", "miele_fixture", ServiceDescription::default(), move |_| {
            let bus = bus.clone();
            async move {
                bus.fire("dishwasher_notice", json!({}), Context::new());
                Ok(None)
            }
        })
        .unwrap();
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    runtime.block_on(async {
        let engine = runewatt_automation::Engine::new(home.clone(), Arc::new(runewatt_automation::AllowAll));
        engine.start_manual_clock(chrono::Utc::now());
        let (automation, problems) = runewatt_automation::parse(&json!({
            "id":"dishwasher_done", "triggers":[{"trigger":"event","event_type":"miele_cycle_completed","event_data":{"device_id":"000123"}}],
            "actions":[{"action":"notify.miele_fixture"}]
        }));
        assert!(problems.iter().all(|p| p.severity != runewatt_automation::Severity::Error), "{problems:?}");
        engine.set(automation.unwrap(), true);
        let mut notices = home.bus.subscribe(Some("dishwasher_notice"));
        for (events, expected) in steps {
            for (name,data) in events { home.bus.fire(name,data,Context::new()); }
            if expected { tokio::time::timeout(Duration::from_secs(5), notices.recv()).await.unwrap().unwrap(); }
            assert!(tokio::time::timeout(Duration::from_millis(30), notices.recv()).await.is_err());
        }
    });
}
