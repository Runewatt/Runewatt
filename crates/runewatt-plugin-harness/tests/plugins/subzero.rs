//! Owner-app B2C and direct-method fixtures; no household credentials or hardware.
use runewatt_harness::*;
use runewatt_lan::{FakeHttp, Req, Resp};
use sha2::{Digest, Sha256};
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};
fn b64(v: &[u8]) -> String {
    const A: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut s = String::new();
    for c in v.chunks(3) {
        let n = ((c[0] as u32) << 16)
            | ((c.get(1).copied().unwrap_or(0) as u32) << 8)
            | c.get(2).copied().unwrap_or(0) as u32;
        for i in 0..c.len() + 1 {
            s.push(A[((n >> (18 - i * 6)) & 63) as usize] as char);
        }
    }
    s
}
#[derive(Clone)]
struct Cloud(Arc<Mutex<State>>);
struct State {
    mfa: bool,
    captcha: bool,
    wrong_state: bool,
    foreign_redirect: bool,
    state: String,
    nonce: String,
    challenge: String,
    client: String,
    verified: bool,
    sms: u32,
    checks: u32,
    refreshes: u32,
    generation: u32,
    bearer: String,
    expire: bool,
    reject_refresh: bool,
    reject_bearer: bool,
    user: String,
    fail: u16,
    bad_snapshot: bool,
    wrapped: bool,
    requests: u32,
    snapshots: Value,
    inventory: Value,
}
impl Cloud {
    fn new() -> Self {
        Self(Arc::new(Mutex::new(State {
            mfa: false,
            captcha: false,
            wrong_state: false,
            foreign_redirect: false,
            state: String::new(),
            nonce: String::new(),
            challenge: String::new(),
            client: String::new(),
            verified: false,
            sms: 0,
            checks: 0,
            refreshes: 0,
            generation: 0,
            bearer: String::new(),
            expire: false,
            reject_refresh: false,
            reject_bearer: false,
            user: "Owner-ID".into(),
            fail: 0,
            bad_snapshot: false,
            wrapped: false,
            requests: 0,
            inventory: json!({"devices":[{"id":"oven1","name":"Kitchen oven","temperatureUnitForAppliance":"C"},{"id":"cove1","name":"Dishwasher"},{"id":"fridge1","name":"Refrigerator"}]}),
            snapshots: json!({"oven1":{"status":0,"resp":{"appliance_model":"SO3050","appliance_type":"17.15.2.4","cav_unit_on":1,"cav_temp":350,"cav_set_temp":375,"cav_cook_mode":1,"cav_at_set_temp":0,"cav_cook_timer_complete":false,"cav_probe_on":true,"cav_probe_temp":1,"cav2_probe_on":false}},"cove1":{"status":0,"resp":{"appliance_model":"DW2450","appliance_type":"17.6.1.0","wash_status":2,"wash_cycle":3,"door_ajar":0}},"fridge1":{"status":0,"resp":{"appliance_model":"BI-42","appliance_type":"17.1.1.0","ref_display_temp":38,"ref_set_temp":37,"frz_display_temp":-2,"ref_door_ajar":false}}}),
        })))
    }
}
fn page(api: &str, captcha: bool) -> Resp {
    let settings = json!({"api":api,"hosts":{"tenant":"/SubZeroB2CPrd.onmicrosoft.com","policy":"B2C_1A_SIGNUP_SIGNIN"},"csrf":"csrf-private","transId":"tx-private","config":{"enableCaptchaChallenge":captcha}});
    let mut r = Resp::text(
        200,
        &format!(
            "<script>var SETTINGS = {settings}; var UV_PHONE = {{\"PhoneNumbers\":[{{\"Id\":1,\"MaskedNumber\":\"XXX-XXX-1234\"}}]}};</script>"
        ),
    );
    r.headers.push(("Set-Cookie".into(), "session=private-cookie==; Secure; HttpOnly".into()));
    r
}
fn redirect(to: String) -> Resp {
    let mut r = Resp::text(302, "");
    r.headers.push(("Location".into(), to));
    r
}
impl FakeHttp for Cloud {
    fn handle(&mut self, r: &Req) -> Resp {
        let mut s = self.0.lock().unwrap();
        if r.host == "login.subzero-wolf.com" {
            if r.path.ends_with("/authorize") {
                assert_eq!(r.q("code_challenge_method"), Some("S256"));
                s.state = r.q("state").unwrap().into();
                s.nonce = r.q("nonce").unwrap().into();
                s.challenge = r.q("code_challenge").unwrap().into();
                s.client = r.q("client_id").unwrap().into();
                s.verified = false;
                return page("CombinedSigninAndSignup", false);
            }
            if r.path.ends_with("/token") {
                assert!(r.header("cookie").is_none());
                if r.form("grant_type").as_deref() == Some("refresh_token") {
                    s.refreshes += 1;
                    assert_eq!(r.form("refresh_token"), Some(format!("refresh-{}", s.generation)));
                    if s.reject_refresh {
                        return Resp::text(400, "password-private refresh-private");
                    }
                } else {
                    assert_eq!(r.form("code").as_deref(), Some("auth-code"));
                    assert_eq!(b64(&Sha256::digest(r.form("code_verifier").unwrap().as_bytes())), s.challenge);
                    assert_eq!(r.form("client_id").as_deref(), Some(s.client.as_str()));
                }
                s.generation += 1;
                s.expire = false;
                let claims = json!({"aud":s.client,"nonce":s.nonce,"mergedId":s.user});
                s.bearer = format!("e30.{}.sig", b64(claims.to_string().as_bytes()));
                return Resp::json(
                    200,
                    &json!({"id_token":s.bearer,"refresh_token":format!("refresh-{}",s.generation),"id_token_expires_in":3600}),
                );
            }
            assert_eq!(r.header("cookie"), Some("session=private-cookie=="));
            if r.path.ends_with("/SelfAsserted") {
                assert_eq!(r.form("signInName").as_deref(), Some("owner@example.com"));
                assert_eq!(r.form("password").as_deref(), Some("password-private"));
                assert_eq!(r.header("x-csrf-token"), Some("csrf-private"));
                return Resp::json(200, &json!({"status":"200"}));
            }
            if r.path.ends_with("/Phonefactor/verify") {
                assert_eq!(r.method, "POST");
                match r.form("request_type").as_deref() {
                    Some("VERIFICATION_REQUEST") => {
                        s.sms += 1;
                        assert_eq!(r.form("auth_type").as_deref(), Some("onewaysms"));
                    }
                    Some("VALIDATION_REQUEST") => {
                        s.checks += 1;
                        if r.form("verification_code").as_deref() != Some("123456") {
                            return Resp::json(200, &json!({"status":"449","message":"password-private"}));
                        }
                        s.verified = true;
                    }
                    _ => panic!("unexpected MFA action"),
                };
                return Resp::json(200, &json!({"status":"200"}));
            }
            if r.path.ends_with("/confirmed") {
                if s.mfa && !s.verified {
                    return page("Phonefactor", s.captcha);
                }
                if s.foreign_redirect {
                    return redirect("https://attacker.invalid/steal".into());
                }
                let state = if s.wrong_state { "wrong" } else { &s.state };
                return redirect(format!(
                    "com.szg.szgdigitalproductexperience://oauth/redirect?code=auth-code&state={state}"
                ));
            }
            panic!("unexpected sign-in endpoint {}", r.path);
        }
        assert_eq!(r.host, "prod.iot.subzero.com");
        s.requests += 1;
        assert!(r.header("cookie").is_none());
        assert!(r.header("ocp-apim-subscription-key").is_some());
        assert_eq!(r.header("userid"), Some("Owner-ID"));
        if s.expire || s.reject_bearer || r.header("authorization") != Some(format!("Bearer {}", s.bearer).as_str()) {
            return Resp::json(401, &json!({}));
        }
        if r.path == "/consumerapp/user/devices" {
            assert_eq!(r.method, "GET");
            if s.fail != 0 {
                return Resp::text(s.fail, "password-private");
            }
            return Resp::json(200, &s.inventory);
        }
        assert_eq!(r.method, "POST");
        assert!(r.path.ends_with("/directmethod/executeAPICmd"));
        let body = r.json();
        assert_eq!(body["pload"], json!({"cmd":"get"}));
        assert_eq!(body.as_object().unwrap().len(), 2);
        assert_eq!(body["req_id"].as_str().unwrap().len(), 36);
        let id = r.path.split('/').nth(3).unwrap();
        if s.bad_snapshot {
            return Resp::json(200, &json!("OK"));
        }
        let v = &s.snapshots[id];
        if s.wrapped { Resp::json(200, &json!(v.to_string())) } else { Resp::json(200, v) }
    }
}
fn config() -> Value {
    json!({"email":"owner@example.com","password":"password-private"})
}
fn start(c: &Cloud) -> Harness {
    let mut h = Harness::new("subzero")
        .config(config())
        .net(FakeNet::new().http("login.subzero-wolf.com", c.clone()).http("prod.iot.subzero.com", c.clone()))
        .build()
        .unwrap();
    h.init().unwrap();
    h
}
fn login(c: &Cloud) -> Harness {
    let mut h = start(c);
    h.call("subzero.sign_in", &[], json!({})).unwrap();
    h
}
fn state(h: &Harness, key: &str) -> String {
    let e = h.host().entities.values().find(|e| e.unique_id == key).unwrap_or_else(|| panic!("missing {key}"));
    h.state(&e.entity_id).state.clone()
}
fn value(h: &Harness, key: &str) -> String {
    state(h, key)
}
#[test]
fn owner_login_pkce_and_reported_monitoring_are_read_only() {
    let c = Cloud::new();
    c.0.lock().unwrap().wrapped = true;
    let h = login(&c);
    assert_eq!(state(&h, "connection"), "connected");
    assert_eq!(value(&h, "oven1:cav_temp"), "350");
    assert_eq!(value(&h, "oven1:cav_cook_mode"), "bake");
    assert_eq!(value(&h, "cove1:wash_status"), "running");
    assert_eq!(value(&h, "fridge1:frz_display_temp"), "-2");
    assert!(!h.host().entities.values().any(|e| e.unique_id == "oven1:cav_probe_temp"));
    assert!(!h.host().storage.contains_key("pending"));
    let cache = String::from_utf8(h.host().storage["devices"].clone()).unwrap();
    assert!(!cache.contains("password-private"));
}
#[test]
fn sms_verification_survives_restart_and_allows_third_correct_attempt() {
    let c = Cloud::new();
    c.0.lock().unwrap().mfa = true;
    let mut h = login(&c);
    assert_eq!(state(&h, "connection"), "needs_pairing");
    assert_eq!(c.0.lock().unwrap().sms, 0);
    h.call("subzero.send_code", &[], json!({})).unwrap();
    assert!(h.call("subzero.send_code", &[], json!({})).is_err());
    h.restart().unwrap();
    let mut cfg = config();
    cfg["verification_code"] = json!("000000");
    h.reconfigure(cfg.clone()).unwrap();
    for _ in 0..2 {
        assert!(h.call("subzero.verify_code", &[], json!({})).is_err());
    }
    cfg["verification_code"] = json!("123456");
    h.reconfigure(cfg).unwrap();
    h.call("subzero.verify_code", &[], json!({})).unwrap();
    assert_eq!(state(&h, "connection"), "connected");
    assert_eq!(c.0.lock().unwrap().checks, 3);
    assert_eq!(c.0.lock().unwrap().sms, 1);
}
#[test]
fn expired_and_exhausted_sms_challenges_never_retry_automatically() {
    for expired in [false, true] {
        let c = Cloud::new();
        c.0.lock().unwrap().mfa = true;
        let mut h = login(&c);
        h.call("subzero.send_code", &[], json!({})).unwrap();
        let mut cfg = config();
        cfg["verification_code"] = json!("000000");
        h.reconfigure(cfg).unwrap();
        if expired {
            h.advance(Duration::from_secs(301)).unwrap();
        } else {
            for _ in 0..3 {
                assert!(h.call("subzero.verify_code", &[], json!({})).is_err());
            }
        }
        assert_eq!(state(&h, "connection"), "needs_setup");
        assert!(!h.host().storage.contains_key("pending"));
        assert!(h.call("subzero.verify_code", &[], json!({})).is_err());
        assert_eq!(c.0.lock().unwrap().sms, 1);
    }
}
#[test]
fn captcha_wrong_state_and_foreign_redirect_stop_without_tokens() {
    for kind in 0..3 {
        let c = Cloud::new();
        {
            let mut s = c.0.lock().unwrap();
            s.captcha = kind == 0;
            s.mfa = kind == 0;
            s.wrong_state = kind == 1;
            s.foreign_redirect = kind == 2;
        }
        let mut h = start(&c);
        assert!(h.call("subzero.sign_in", &[], json!({})).is_err());
        assert_eq!(state(&h, "connection"), "needs_setup");
        assert!(!h.host().storage.contains_key("tokens"));
        assert_eq!(c.0.lock().unwrap().sms, 0);
        assert_eq!(c.0.lock().unwrap().generation, 0);
    }
}
#[test]
fn refresh_rotation_rejection_and_reauthentication() {
    let c = Cloud::new();
    let mut h = login(&c);
    c.0.lock().unwrap().expire = true;
    h.fire_timer("poll").unwrap();
    assert_eq!(state(&h, "connection"), "connected");
    assert_eq!(c.0.lock().unwrap().refreshes, 1);
    h.restart().unwrap();
    {
        let mut s = c.0.lock().unwrap();
        s.expire = true;
        s.reject_refresh = true;
    }
    h.fire_timer("poll").unwrap();
    assert_eq!(state(&h, "connection"), "needs_setup");
    assert_eq!(value(&h, "cove1:wash_status"), "unavailable");
    assert!(!h.host().storage.contains_key("tokens"));
    let count = c.0.lock().unwrap().requests;
    h.advance(Duration::from_secs(1000)).unwrap();
    assert_eq!(c.0.lock().unwrap().requests, count);
    c.0.lock().unwrap().reject_refresh = false;
    h.call("subzero.sign_in", &[], json!({})).unwrap();
    assert_eq!(state(&h, "connection"), "connected");
}
#[test]
fn outage_and_acknowledgement_only_snapshots_clear_all_readings_and_recover() {
    for bad in [false, true] {
        let c = Cloud::new();
        let mut h = login(&c);
        {
            let mut s = c.0.lock().unwrap();
            s.bad_snapshot = bad;
            s.fail = if bad { 0 } else { 503 };
        }
        h.fire_timer("poll").unwrap();
        assert_eq!(state(&h, "connection"), "unavailable");
        for key in ["oven1:cav_temp", "cove1:wash_status", "fridge1:ref_display_temp"] {
            assert_eq!(value(&h, key), "unavailable");
        }
        let count = c.0.lock().unwrap().requests;
        h.fire_timer("poll").unwrap();
        assert_eq!(c.0.lock().unwrap().requests, count);
        {
            let mut s = c.0.lock().unwrap();
            s.bad_snapshot = false;
            s.fail = 0;
        }
        h.advance(Duration::from_secs(121)).unwrap();
        assert_eq!(state(&h, "connection"), "connected");
    }
}
#[test]
fn power_off_missing_fields_and_selection_never_keep_stale_temperatures() {
    let c = Cloud::new();
    let mut h = login(&c);
    {
        let mut s = c.0.lock().unwrap();
        s.snapshots["oven1"]["resp"]["cav_unit_on"] = json!(false);
        s.snapshots["cove1"]["resp"]["wash_status"] = json!(99);
    }
    h.fire_timer("poll").unwrap();
    assert_eq!(value(&h, "oven1:cav_temp"), "unknown");
    assert_eq!(value(&h, "cove1:wash_status"), "unknown");
    let mut cfg = config();
    cfg["device_ids"] = json!(["fridge1"]);
    h.reconfigure(cfg.clone()).unwrap();
    assert!(!h.host().entities.values().any(|e| e.unique_id.starts_with("oven1:")));
    cfg["email"] = json!("different@example.com");
    h.reconfigure(cfg).unwrap();
    assert_eq!(state(&h, "connection"), "needs_setup");
    assert_eq!(value(&h, "fridge1:ref_display_temp"), "unavailable");
}

#[test]
fn initial_inventory_outage_recovers_without_another_signin() {
    let c = Cloud::new();
    c.0.lock().unwrap().fail = 503;
    let mut h = login(&c);
    assert_eq!(state(&h, "connection"), "unavailable");
    assert_eq!(h.host().entities.len(), 1);
    assert!(h.host().storage.contains_key("tokens"));
    c.0.lock().unwrap().fail = 0;
    h.advance(Duration::from_secs(121)).unwrap();
    assert_eq!(state(&h, "connection"), "connected");
    assert_eq!(value(&h, "cove1:wash_status"), "running");
    assert_eq!(c.0.lock().unwrap().generation, 1);
}
#[test]
fn rejected_snapshot_status_rate_limit_and_account_change_are_fail_closed() {
    for kind in 0..3 {
        let c = Cloud::new();
        let mut h = login(&c);
        {
            let mut s = c.0.lock().unwrap();
            match kind {
                0 => s.snapshots["cove1"]["status"] = json!(true),
                1 => s.fail = 429,
                _ => {
                    s.expire = true;
                    s.user = "Different-Owner".into();
                }
            }
        }
        h.fire_timer("poll").unwrap();
        assert_eq!(value(&h, "cove1:wash_status"), "unavailable");
        assert_eq!(value(&h, "oven1:cav_temp"), "unavailable");
        assert_eq!(state(&h, "connection"), if kind == 2 { "needs_setup" } else { "unavailable" });
        let count = c.0.lock().unwrap().requests;
        h.fire_timer("poll").unwrap();
        assert_eq!(c.0.lock().unwrap().requests, count);
        for e in h.host().entities.values() {
            assert!(!e.attributes.to_string().contains("password-private"));
        }
        if kind == 2 {
            assert!(!h.host().storage.contains_key("tokens"));
        }
    }
}

#[test]
fn fresh_bearer_rejected_by_owner_api_requires_new_signin_without_refresh_loop() {
    let c = Cloud::new();
    let mut h = login(&c);
    c.0.lock().unwrap().reject_bearer = true;
    h.fire_timer("poll").unwrap();
    assert_eq!(state(&h, "connection"), "needs_setup");
    assert_eq!(value(&h, "cove1:wash_status"), "unavailable");
    assert!(!h.host().storage.contains_key("tokens"));
    assert_eq!(c.0.lock().unwrap().refreshes, 1);
    let requests = c.0.lock().unwrap().requests;
    h.advance(Duration::from_secs(1000)).unwrap();
    assert_eq!(c.0.lock().unwrap().requests, requests);
    assert_eq!(c.0.lock().unwrap().refreshes, 1);
}
