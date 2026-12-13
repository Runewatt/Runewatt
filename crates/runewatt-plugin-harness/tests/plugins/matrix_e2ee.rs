//! Independent Matrix homeserver plus real Olm/Megolm recipient; no production crypto helpers.
use runewatt_harness::*;
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Arc, Mutex, MutexGuard},
    time::Duration,
};
use vodozemac::{
    Curve25519PublicKey, Ed25519PublicKey, Ed25519Signature,
    megolm::{InboundGroupSession, MegolmMessage, SessionKey},
    olm::{Account, OlmMessage, Session, SessionConfig},
};
const BOT: &str = "@runewatt:example.org";
const DEVICE: &str = "RUNEWATT_TEST";
const ROOM: &str = "!notify:example.org";
const USER: &str = "@owner:example.org";
const PEER: &str = "OWNER_PHONE";
fn canonical(value: &Value) -> Vec<u8> {
    fn encode(v: &Value) -> String {
        match v {
            Value::Object(o) => {
                let sorted: BTreeMap<_, _> = o.iter().collect();
                format!(
                    "{{{}}}",
                    sorted
                        .iter()
                        .map(|(k, v)| format!("{}:{}", serde_json::to_string(k).unwrap(), encode(v)))
                        .collect::<Vec<_>>()
                        .join(",")
                )
            }
            Value::Array(a) => format!("[{}]", a.iter().map(encode).collect::<Vec<_>>().join(",")),
            _ => v.to_string(),
        }
    }
    encode(value).into_bytes()
}
fn signed(account: &Account, user: &str, id: &str, mut value: Value) -> Value {
    value["signatures"] = json!({user:{format!("ed25519:{id}"):account.sign(canonical(&value)).to_base64()}});
    value
}
struct Peer {
    account: Account,
    id: String,
    session: Option<Session>,
    rooms: BTreeMap<String, InboundGroupSession>,
    claimed: BTreeSet<String>,
}
impl Peer {
    fn new(id: &str) -> Self {
        let mut account = Account::new();
        account.generate_one_time_keys(16);
        Self { account, id: id.into(), session: None, rooms: BTreeMap::new(), claimed: BTreeSet::new() }
    }
    fn keys(&self) -> Value {
        let mut value = signed(
            &self.account,
            USER,
            &self.id,
            json!({"user_id":USER,"device_id":self.id,"algorithms":["m.olm.v1.curve25519-aes-sha2","m.megolm.v1.aes-sha2"],"keys":{
            format!("ed25519:{}",self.id):self.account.ed25519_key().to_base64(),format!("curve25519:{}",self.id):self.account.curve25519_key().to_base64()}}),
        );
        value["unsigned"] = json!({"device_display_name":"Owner phone"});
        value
    }
    fn pin(&self) -> String {
        json!([USER, self.id, self.account.ed25519_key().to_base64(), self.account.curve25519_key().to_base64()])
            .to_string()
    }
    fn claim(&mut self) -> Value {
        let (id, key) =
            self.account.one_time_keys().into_iter().find(|(id, _)| !self.claimed.contains(&id.to_base64())).unwrap();
        self.claimed.insert(id.to_base64());
        json!({format!("signed_curve25519:{}",id.to_base64()):signed(&self.account,USER,&self.id,json!({"key":key.to_base64()}))})
    }
    fn room_key(&mut self, content: &Value, bot_keys: &Value, device: &str) {
        assert_eq!(content["algorithm"], "m.olm.v1.curve25519-aes-sha2");
        assert_eq!(content["sender_key"], bot_keys["keys"][format!("curve25519:{device}")]);
        let encrypted = &content["ciphertext"][self.account.curve25519_key().to_base64()];
        let bytes = vodozemac::base64_decode(encrypted["body"].as_str().unwrap()).unwrap();
        let message = OlmMessage::from_parts(encrypted["type"].as_u64().unwrap() as usize, &bytes).unwrap();
        let plaintext = if let Some(session) = self.session.as_mut() {
            session.decrypt(&message).unwrap()
        } else {
            let OlmMessage::PreKey(first) = &message else { panic!("first key share must be prekey") };
            let result = self
                .account
                .create_inbound_session(
                    SessionConfig::version_1(),
                    Curve25519PublicKey::from_base64(content["sender_key"].as_str().unwrap()).unwrap(),
                    first,
                )
                .unwrap();
            self.session = Some(result.session);
            result.plaintext
        };
        let payload: Value = serde_json::from_slice(&plaintext).unwrap();
        assert_eq!(payload["type"], "m.room_key");
        assert_eq!(payload["sender"], BOT);
        assert_eq!(payload["sender_device"], device);
        assert_eq!(payload["keys"]["ed25519"], bot_keys["keys"][format!("ed25519:{device}")]);
        assert_eq!(payload["recipient"], USER);
        assert_eq!(payload["recipient_keys"]["ed25519"], self.account.ed25519_key().to_base64());
        assert_eq!(payload["content"]["room_id"], ROOM);
        let key = SessionKey::from_base64(payload["content"]["session_key"].as_str().unwrap()).unwrap();
        let inbound = InboundGroupSession::new(&key, vodozemac::megolm::SessionConfig::version_1());
        assert_eq!(payload["content"]["session_id"], inbound.session_id());
        self.rooms.insert(inbound.session_id(), inbound);
    }
    fn decrypt(&mut self, content: &Value) -> (Value, u32) {
        let session = content["session_id"].as_str().unwrap();
        let event = self
            .rooms
            .get_mut(session)
            .unwrap()
            .decrypt(&MegolmMessage::from_base64(content["ciphertext"].as_str().unwrap()).unwrap())
            .unwrap();
        (serde_json::from_slice(&event.plaintext).unwrap(), event.message_index)
    }
}
struct State {
    peers: Vec<Peer>,
    keys: Option<Value>,
    device: String,
    token: String,
    requests: Vec<Req>,
    received: Vec<Value>,
    indices: Vec<u32>,
    encrypted: Vec<Value>,
    shares: BTreeMap<String, Value>,
    encrypted_room: bool,
    member_version: u32,
    rotation: Value,
    fail_share: bool,
    fail_send: bool,
    bad_signature: bool,
    bad_one_time: bool,
    keys_failure: bool,
    password_login: bool,
    login_fail: bool,
    rate_limit: bool,
}
#[derive(Clone)]
struct Server(Arc<Mutex<State>>);
impl Server {
    fn new() -> Self {
        Self(Arc::new(Mutex::new(State {
            peers: vec![Peer::new(PEER)],
            keys: None,
            device: DEVICE.into(),
            token: "secret_token".into(),
            requests: vec![],
            received: vec![],
            indices: vec![],
            encrypted: vec![],
            shares: BTreeMap::new(),
            encrypted_room: true,
            member_version: 1,
            rotation: json!({"algorithm":"m.megolm.v1.aes-sha2"}),
            fail_share: false,
            fail_send: false,
            bad_signature: false,
            bad_one_time: false,
            keys_failure: false,
            password_login: true,
            login_fail: false,
            rate_limit: false,
        })))
    }
    fn state(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap()
    }
    fn config(&self) -> Value {
        json!({"access_token":"secret_token","room_id":ROOM,"verified_devices":self.state().peers.iter().map(Peer::pin).collect::<Vec<_>>()})
    }
    fn harness(&self, cfg: Value) -> Harness {
        let s = self.clone();
        let mut h = Harness::new("matrix")
            .config(cfg)
            .net(FakeNet::new().http("matrix.org", move |r: &Req| s.reply(r)))
            .build()
            .unwrap();
        h.init().unwrap();
        h
    }
    fn reply(&self, r: &Req) -> Resp {
        let mut s = self.state();
        s.requests.push(r.clone());
        if s.rate_limit {
            return Resp::text(429, "private upstream body");
        }
        if r.path.ends_with("/login") {
            assert_eq!(r.header("authorization"), None);
            if r.method == "GET" {
                return Resp::json(
                    200,
                    &json!({"flows":[{"type":if s.password_login{"m.login.password"}else{"m.login.sso"}}]}),
                );
            }
            assert_eq!(r.json()["type"], "m.login.password");
            assert_eq!(r.json()["identifier"]["user"], BOT);
            assert_eq!(r.json()["password"], "private-password");
            if s.login_fail {
                return Resp::json(403, &json!({"errcode":"M_FORBIDDEN","error":"private-password"}));
            }
            s.device = r.json()["device_id"].as_str().unwrap().into();
            s.token = "private-stored-token".into();
            s.keys = None;
            return Resp::json(
                200,
                &json!({"user_id":BOT,"device_id":s.device,"access_token":s.token,"well_known":{"m.homeserver":{"base_url":"https://unapproved.example"}}}),
            );
        }
        assert_eq!(r.header("authorization"), Some(format!("Bearer {}", s.token).as_str()));
        if r.path.ends_with("/whoami") {
            return Resp::json(200, &json!({"user_id":BOT,"device_id":s.device}));
        }
        if r.path.contains("/state/m.room.member/") {
            return Resp::json(200, &json!({"membership":"join"}));
        }
        if r.path.ends_with("/state/m.room.encryption") {
            return if s.encrypted_room {
                Resp::json(200, &s.rotation)
            } else {
                Resp::json(404, &json!({"errcode":"M_NOT_FOUND"}))
            };
        }
        if r.path.ends_with("/members") {
            assert_eq!(r.q("membership"), Some("join"));
            return Resp::json(
                200,
                &json!({"chunk":[
                {"type":"m.room.member","state_key":BOT,"event_id":"$bot-join","content":{"membership":"join"}},
                {"type":"m.room.member","state_key":USER,"event_id":format!("$owner-join-{}",s.member_version),"content":{"membership":"join"}}]}),
            );
        }
        if r.path.ends_with("/keys/query") {
            let mut devices = json!({BOT:{},USER:{}});
            if let Some(keys) = &s.keys {
                devices[BOT][&s.device] = keys.clone();
            }
            for p in &s.peers {
                let mut keys = p.keys();
                if s.bad_signature {
                    keys["keys"][format!("curve25519:{}", p.id)] =
                        json!(Curve25519PublicKey::from(&vodozemac::Curve25519SecretKey::new()).to_base64());
                }
                devices[USER][&p.id] = keys;
            }
            return Resp::json(
                200,
                &json!({"device_keys":devices,"failures":if s.keys_failure{json!({"example.org":{}})}else{json!({})}}),
            );
        }
        if r.path.ends_with("/keys/upload") {
            let value = r.json()["device_keys"].clone();
            assert_eq!(value["user_id"], BOT);
            assert_eq!(value["device_id"], s.device);
            let mut raw = value.clone();
            raw.as_object_mut().unwrap().remove("signatures");
            Ed25519PublicKey::from_base64(value["keys"][format!("ed25519:{}", s.device)].as_str().unwrap())
                .unwrap()
                .verify(
                    &canonical(&raw),
                    &Ed25519Signature::from_base64(
                        value["signatures"][BOT][format!("ed25519:{}", s.device)].as_str().unwrap(),
                    )
                    .unwrap(),
                )
                .unwrap();
            if let Some(old) = &s.keys {
                assert_eq!(old, &value, "never overwrite an existing identity");
            }
            s.keys = Some(value);
            return Resp::json(200, &json!({"one_time_key_counts":{}}));
        }
        if r.path.ends_with("/keys/claim") {
            let mut keys = json!({USER:{}});
            let bad = s.bad_one_time;
            for peer in &mut s.peers {
                if r.json()["one_time_keys"][USER].get(&peer.id).is_some() {
                    let mut key = peer.claim();
                    if bad {
                        key.as_object_mut().unwrap().values_mut().next().unwrap()["key"] =
                            json!("AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA");
                    }
                    keys[USER][&peer.id] = key;
                }
            }
            return Resp::json(200, &json!({"one_time_keys":keys,"failures":{}}));
        }
        if r.path.contains("/sendToDevice/m.room.encrypted/") {
            let body = r.json();
            if let Some(old) = s.shares.get(&r.path) {
                assert_eq!(old, &body, "retried key-share transaction must preserve ciphertext");
            } else {
                let bot = s.keys.clone().unwrap();
                let device = s.device.clone();
                for peer in &mut s.peers {
                    peer.room_key(&body["messages"][USER][&peer.id], &bot, &device);
                }
                s.shares.insert(r.path.clone(), body);
            }
            if s.fail_share {
                s.fail_share = false;
                return Resp::text(500, "private response");
            }
            return Resp::json(200, &json!({}));
        }
        if r.path.contains("/send/m.room.encrypted/") {
            let content = r.json();
            s.encrypted.push(content.clone());
            for index in 0..s.peers.len() {
                let (event, number) = s.peers[index].decrypt(&content);
                assert_eq!(event["type"], "m.room.message");
                assert_eq!(event["room_id"], ROOM);
                if index == 0 {
                    s.received.push(event["content"].clone());
                    s.indices.push(number);
                }
            }
            if s.fail_send {
                s.fail_send = false;
                return Resp::text(500, "private response");
            }
            return Resp::json(200, &json!({"event_id":"$encrypted-notification"}));
        }
        panic!("unexpected Matrix request {} {}", r.method, r.path)
    }
}
fn prepare(server: &Server) -> Harness {
    let mut h = server.harness(server.config());
    h.call("matrix.prepare_encryption", &[], json!({})).unwrap();
    h
}
fn send(h: &mut Harness, message: &str) {
    h.call("matrix.send", &[], json!({"message":message})).unwrap();
}
#[test]
fn encrypted_delivery_survives_restart_and_recipient_decrypts_real_olm_and_megolm() {
    let server = Server::new();
    let mut h = prepare(&server);
    let public = server.state().keys.clone();
    send(&mut h, "Door opened");
    h.restart().unwrap();
    send(&mut h, "Door closed");
    let s = server.state();
    assert_eq!(s.keys, public);
    assert_eq!(s.indices, vec![0, 1]);
    assert_eq!(s.shares.len(), 1);
    assert_eq!(
        s.received,
        vec![json!({"msgtype":"m.text","body":"Door opened"}), json!({"msgtype":"m.text","body":"Door closed"})]
    );
    assert_eq!(s.encrypted[0]["session_id"], s.encrypted[1]["session_id"]);
    for r in &s.requests {
        assert!(!r.path.contains("/send/m.room.message/"));
        assert!(!r.json().to_string().contains("Door opened"));
    }
}
#[test]
fn recipients_require_explicit_fingerprint_approval_and_new_devices_do_not_inherit_trust() {
    let server = Server::new();
    let mut cfg = server.config();
    cfg["verified_devices"] = json!([]);
    let mut h = server.harness(cfg);
    h.call("matrix.prepare_encryption", &[], json!({})).unwrap();
    assert!(h.call("matrix.send", &[], json!({"message":"private"})).is_err());
    let state = h.state(&h.find("sensor", "connection"));
    assert_eq!(state.state, "needs_setup");
    assert!(
        state.attributes["config_choices"]["verified_devices"][0]["description"]
            .as_str()
            .unwrap()
            .contains("fingerprint")
    );
    assert!(server.state().shares.is_empty());
    h.reconfigure(server.config()).unwrap();
    send(&mut h, "approved");
    server.state().peers.push(Peer::new("NEW_TABLET"));
    assert!(h.call("matrix.send", &[], json!({"message":"blocked"})).is_err());
    assert_eq!(server.state().received.len(), 1);
    h.reconfigure(server.config()).unwrap();
    send(&mut h, "new approval");
    let state = server.state();
    assert_ne!(state.encrypted[0]["session_id"], state.encrypted[1]["session_id"]);
}
#[test]
fn forged_device_and_one_time_keys_never_receive_room_keys() {
    for one_time in [false, true] {
        let server = Server::new();
        let mut h = prepare(&server);
        if one_time {
            server.state().bad_one_time = true;
        } else {
            server.state().bad_signature = true;
        }
        assert!(h.call("matrix.send", &[], json!({"message":"private"})).is_err());
        assert!(server.state().shares.is_empty());
        assert!(server.state().received.is_empty());
    }
}
#[test]
fn membership_event_and_room_rotation_limits_rotate_sessions() {
    let server = Server::new();
    let mut h = prepare(&server);
    send(&mut h, "first");
    server.state().member_version = 2;
    send(&mut h, "rejoined");
    server.state().rotation["rotation_period_msgs"] = json!(1);
    send(&mut h, "count rotation");
    server.state().rotation["rotation_period_ms"] = json!(1000);
    h.advance(Duration::from_secs(2)).unwrap();
    send(&mut h, "age rotation");
    let s = server.state();
    assert_eq!(s.shares.len(), 4);
    assert_eq!(s.indices, vec![0, 0, 0, 0]);
}
#[test]
fn failed_key_share_reuses_saved_transaction_after_restart_and_never_sends_early() {
    let server = Server::new();
    let mut h = prepare(&server);
    server.state().fail_share = true;
    assert!(h.call("matrix.send", &[], json!({"message":"retry"})).is_err());
    assert!(server.state().received.is_empty());
    h.restart().unwrap();
    send(&mut h, "retry");
    let s = server.state();
    assert_eq!(s.shares.len(), 1);
    assert_eq!(s.received.len(), 1);
    let shares: Vec<_> = s.requests.iter().filter(|r| r.path.contains("/sendToDevice/")).collect();
    assert_eq!(shares.len(), 2);
    assert_eq!(shares[0].path, shares[1].path);
}
#[test]
fn failed_message_send_advances_persisted_ratchet_without_automatic_retry() {
    let server = Server::new();
    let mut h = prepare(&server);
    server.state().fail_send = true;
    assert!(h.call("matrix.send", &[], json!({"message":"uncertain"})).is_err());
    assert_eq!(server.state().received.len(), 1);
    h.restart().unwrap();
    send(&mut h, "next explicit action");
    assert_eq!(server.state().indices, vec![0, 1]);
}
#[test]
fn encrypted_room_never_falls_back_to_plaintext_after_state_disappears() {
    let server = Server::new();
    let mut h = prepare(&server);
    send(&mut h, "encrypted");
    server.state().encrypted_room = false;
    h.restart().unwrap();
    assert!(h.call("matrix.send", &[], json!({"message":"must stay private"})).is_err());
    assert_eq!(server.state().received.len(), 1);
}
#[test]
fn preparation_refuses_to_replace_another_clients_identity() {
    let server = Server::new();
    let other = Account::new();
    server.state().keys = Some(signed(
        &other,
        BOT,
        DEVICE,
        json!({"user_id":BOT,"device_id":DEVICE,"keys":{format!("ed25519:{DEVICE}"):other.ed25519_key().to_base64(),format!("curve25519:{DEVICE}"):other.curve25519_key().to_base64()}}),
    ));
    let mut h = server.harness(server.config());
    assert!(h.call("matrix.prepare_encryption", &[], json!({})).is_err());
    assert!(server.state().requests.iter().all(|r| !r.path.ends_with("/keys/upload")));
}
#[test]
fn password_signin_creates_a_dedicated_device_and_stores_token_without_following_discovery() {
    let server = Server::new();
    let mut cfg = server.config();
    cfg["sign_in_method"] = json!("password");
    cfg["username"] = json!(BOT);
    cfg["password"] = json!("private-password");
    cfg.as_object_mut().unwrap().remove("access_token");
    let mut h = server.harness(cfg.clone());
    assert!(server.state().requests.is_empty());
    h.call("matrix.sign_in", &[], json!({})).unwrap();
    assert!(server.state().device.starts_with("RUNEWATT_"));
    cfg["password"] = json!("");
    h.reconfigure(cfg).unwrap();
    h.call("matrix.prepare_encryption", &[], json!({})).unwrap();
    send(&mut h, "signed in");
    for record in h.host().entities.values() {
        let text = record.attributes.to_string();
        assert!(!text.contains("private-password") && !text.contains("private-stored-token"));
    }
    assert!(server.state().requests.iter().all(|r| !r.path.contains("unapproved")));
}
#[test]
fn passwordless_homeserver_is_explicit_and_never_gets_a_password_post() {
    let server = Server::new();
    server.state().password_login = false;
    let mut cfg = server.config();
    cfg["sign_in_method"] = json!("password");
    cfg["username"] = json!(BOT);
    cfg["password"] = json!("private-password");
    let mut h = server.harness(cfg);
    let e = h.call("matrix.sign_in", &[], json!({})).unwrap_err();
    assert!(e.contains("does not offer password"));
    assert_eq!(server.state().requests.len(), 1);
    assert_eq!(server.state().requests[0].method, "GET");
    assert!(!e.contains("private-password"));
}
#[test]
fn partial_key_query_and_non_json_throttle_fail_closed() {
    let server = Server::new();
    let mut h = prepare(&server);
    server.state().keys_failure = true;
    assert!(h.call("matrix.send", &[], json!({"message":"private"})).is_err());
    assert!(server.state().shares.is_empty());
    server.state().keys_failure = false;
    server.state().rate_limit = true;
    assert!(h.call("matrix.send", &[], json!({"message":"private"})).is_err());
    let before = server.state().requests.len();
    assert!(h.call("matrix.send", &[], json!({"message":"private"})).is_err());
    assert_eq!(server.state().requests.len(), before);
    server.state().rate_limit = false;
    h.advance(Duration::from_secs(61)).unwrap();
    send(&mut h, "recovered");
}

#[test]
fn corrupt_or_unsavable_state_never_regenerates_keys_or_sends_ciphertext() {
    for corrupt in [true, false] {
        let server = Server::new();
        let mut h = prepare(&server);
        let uploads = server.state().requests.iter().filter(|r| r.path.ends_with("/keys/upload")).count();
        if corrupt {
            let key = h.host().storage.keys().find(|k| k.starts_with("matrix_crypto:")).unwrap().clone();
            h.host_mut().storage.insert(key, b"{broken".to_vec());
            h.restart().unwrap();
        } else {
            h.host_mut().grants.storage_bytes = 0;
        }
        assert!(h.call("matrix.send", &[], json!({"message":"private"})).is_err());
        assert!(server.state().shares.is_empty());
        assert!(server.state().received.is_empty());
        assert_eq!(server.state().requests.iter().filter(|r| r.path.ends_with("/keys/upload")).count(), uploads);
    }
}
#[test]
fn explicit_session_renewal_recovers_a_recipient_that_lost_olm_state_without_changing_identity() {
    let server = Server::new();
    let mut h = prepare(&server);
    send(&mut h, "before recovery");
    let keys = server.state().keys.clone();
    server.state().peers[0].session = None;
    h.call("matrix.renew_sessions", &[], json!({})).unwrap();
    send(&mut h, "after recovery");
    let s = server.state();
    assert_eq!(s.keys, keys);
    assert_eq!(s.received.len(), 2);
    assert_ne!(s.encrypted[0]["session_id"], s.encrypted[1]["session_id"]);
}
#[test]
fn account_configuration_change_does_not_reuse_the_previous_password_session() {
    let server = Server::new();
    let mut cfg = server.config();
    cfg["sign_in_method"] = json!("password");
    cfg["username"] = json!(BOT);
    cfg["password"] = json!("private-password");
    let mut h = server.harness(cfg.clone());
    h.call("matrix.sign_in", &[], json!({})).unwrap();
    let requests = server.state().requests.len();
    cfg["username"] = json!("@someoneelse:example.org");
    h.reconfigure(cfg).unwrap();
    assert!(h.call("matrix.test_connection", &[], json!({})).is_err());
    assert_eq!(server.state().requests.len(), requests);
}

#[test]
fn changed_identity_on_the_same_recipient_device_requires_a_new_approval() {
    let server = Server::new();
    let mut h = prepare(&server);
    send(&mut h, "before change");
    server.state().peers[0] = Peer::new(PEER);
    assert!(h.call("matrix.send", &[], json!({"message":"blocked"})).is_err());
    assert_eq!(server.state().received.len(), 1);
    h.reconfigure(server.config()).unwrap();
    send(&mut h, "after approval");
    let s = server.state();
    assert_eq!(s.received.len(), 2);
    assert_ne!(s.encrypted[0]["session_id"], s.encrypted[1]["session_id"]);
}
#[test]
fn encrypted_local_server_uses_only_its_lan_grant_and_preserves_base_path() {
    let server = Server::new();
    let mut cfg = server.config();
    cfg["homeserver"] = json!("http://matrix.local:8008/client");
    cfg["local"] = json!(true);
    let fake = server.clone();
    let mut h = Harness::new("matrix")
        .config(cfg.clone())
        .revoke("network:http")
        .net(FakeNet::new().http("matrix.local", move |r: &Req| fake.reply(r)))
        .build()
        .unwrap();
    h.init().unwrap();
    h.call("matrix.prepare_encryption", &[], json!({})).unwrap();
    send(&mut h, "local encrypted message");
    assert!(server.state().requests.iter().all(|r| r.path.starts_with("/client/_matrix/client/v3/")));
    let mut denied = Harness::new("matrix").config(cfg).revoke("lan:http:{config.homeserver}").build().unwrap();
    denied.init().unwrap();
    assert!(denied.call("matrix.prepare_encryption", &[], json!({})).unwrap_err().contains("plugin permissions"));
}
#[test]
fn failed_password_reauthorization_preserves_the_previous_working_private_session() {
    let server = Server::new();
    let mut cfg = server.config();
    cfg["sign_in_method"] = json!("password");
    cfg["username"] = json!(BOT);
    cfg["password"] = json!("private-password");
    let mut h = server.harness(cfg);
    h.call("matrix.sign_in", &[], json!({})).unwrap();
    h.call("matrix.prepare_encryption", &[], json!({})).unwrap();
    send(&mut h, "before");
    let device = server.state().device.clone();
    server.state().login_fail = true;
    let error = h.call("matrix.sign_in", &[], json!({})).unwrap_err();
    assert!(!error.contains("private-password"));
    h.restart().unwrap();
    send(&mut h, "after failed reauthorization");
    assert_eq!(server.state().device, device);
}
