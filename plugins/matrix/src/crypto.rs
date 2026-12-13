use crate::{
    api::{Api, enc, txn},
    keys::{self, Device, MEGOLM, OLM},
};
use runewatt_plugin_sdk::prelude::*;
use runewatt_plugin_sdk::serde_json;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, time::Instant};
use vodozemac::{
    Curve25519PublicKey,
    megolm::GroupSession,
    olm::{Account, Session},
};

#[derive(Serialize, Deserialize)]
pub struct Store {
    version: u8,
    server: String,
    pub user: String,
    pub device: String,
    account: Value,
    published: bool,
    sessions: BTreeMap<String, Value>,
    rooms: BTreeMap<String, Room>,
}
#[derive(Serialize, Deserialize)]
struct Room {
    pickle: Value,
    recipients: Vec<String>,
    membership: String,
    created: u64,
    shared: bool,
    pending: Option<Share>,
}
#[derive(Serialize, Deserialize)]
struct Share {
    transaction: String,
    body: Value,
}
pub struct RoomContext<'a> {
    pub id: &'a str,
    pub settings: &'a Value,
    pub membership: &'a str,
}
fn hash(value: &str) -> String {
    Sha256::digest(value.as_bytes()).iter().map(|b| format!("{b:02x}")).collect()
}
fn key(server: &str, user: &str, device: &str) -> String {
    format!("matrix_crypto:{}", hash(&json!([server, user, device]).to_string()))
}
fn decode<T: serde::de::DeserializeOwned>(value: Value) -> Result<T> {
    serde_json::from_value(value).map_err(|_|Error::invalid("Stored Matrix encryption keys could not be read. Restore the plugin backup or use a new dedicated Matrix device; no message was sent"))
}
impl Store {
    pub fn load(server: &str, user: &str, device: &str) -> Result<Option<Self>> {
        let result: Option<Self> = storage::get_json(&key(server, user, device))
            .map_err(|_| Error::invalid("Stored Matrix encryption keys are unreadable; no message was sent"))?;
        if result.as_ref().is_some_and(|s| {
            s.version != 1
                || s.server != server
                || s.user != user
                || s.device != device
                || s.sessions.len() > 64
                || s.rooms.len() > 8
        }) {
            return Err(Error::invalid("Stored Matrix encryption identity is inconsistent; no message was sent"));
        }
        Ok(result)
    }
    pub fn any_prepared(server: &str) -> Result<bool> {
        for k in storage::list_keys("matrix_crypto:")? {
            let s: Self = storage::get_json(&k)
                .map_err(|_| Error::invalid("Stored Matrix encryption keys are unreadable; no message was sent"))?
                .ok_or("Missing Matrix encryption state")?;
            if s.server == server && s.published {
                return Ok(true);
            }
        }
        Ok(false)
    }
    fn account(&self) -> Result<Account> {
        Ok(Account::from_pickle(decode(self.account.clone())?))
    }
    fn save(&self) -> Result<()> {
        let bytes = serde_json::to_vec(self)?;
        if bytes.len() > 384 * 1024 {
            return Err(Error::invalid("Matrix encryption storage limit reached; no message was sent"));
        }
        storage::set(&key(&self.server, &self.user, &self.device), &bytes)
            .map_err(|_| Error::unavailable("Could not save Matrix encryption state; no further message was sent"))
    }
    pub fn fingerprint(&self) -> Result<String> {
        Ok(self.account()?.ed25519_key().to_base64())
    }
    fn check_own(&self, query: &Value, allow_absent: bool) -> Result<()> {
        let Some(own) = query["device_keys"][&self.user].get(&self.device) else {
            return if allow_absent {
                Ok(())
            } else {
                Err(Error::invalid(
                    "Matrix no longer reports this encryption device. Use Prepare encryption to restore its public keys; no message was sent",
                ))
            };
        };
        let account = self.account()?;
        if own["user_id"] != self.user
            || own["device_id"] != self.device
            || own["keys"][format!("ed25519:{}", self.device)] != account.ed25519_key().to_base64()
            || own["keys"][format!("curve25519:{}", self.device)] != account.curve25519_key().to_base64()
        {
            return Err(Error::invalid(
                "This Matrix device already belongs to a different encryption identity. Use a new dedicated device token; existing client keys will not be overwritten",
            ));
        }
        keys::verify(own, &self.user, &self.device, &account.ed25519_key().to_base64())
    }
    pub fn prepare(api: &Api, user: &str, device: &str, query: &Value, deadline: Instant) -> Result<Self> {
        let mut store = if let Some(s) = Self::load(&api.base, user, device)? {
            s
        } else {
            if query["device_keys"][user].get(device).is_some() {
                return Err(Error::invalid(
                    "This token belongs to an existing encryption device. Create a dedicated Matrix device token; its keys will not be replaced",
                ));
            }
            if storage::list_keys("matrix_crypto:")?.len() >= 4 {
                return Err(Error::invalid(
                    "This plugin already holds four Matrix device identities; use another plugin instance",
                ));
            }
            let account = Account::new();
            Self {
                version: 1,
                server: api.base.clone(),
                user: user.into(),
                device: device.into(),
                account: serde_json::to_value(account.pickle())?,
                published: false,
                sessions: BTreeMap::new(),
                rooms: BTreeMap::new(),
            }
        };
        store.check_own(query, true)?;
        let account = store.account()?;
        let public = keys::signed(
            json!({"user_id":user,"device_id":device,"algorithms":[OLM,MEGOLM],"keys":{
            format!("ed25519:{device}"):account.ed25519_key().to_base64(),format!("curve25519:{device}"):account.curve25519_key().to_base64()}}),
            &account,
            user,
            device,
        )?;
        // Persist identity before publishing it. A lost HTTP acknowledgement must reuse these keys.
        store.save()?;
        api.json("POST", "/keys/upload", Some(&json!({"device_keys":public})), deadline)?;
        store.published = true;
        store.save()?;
        Ok(store)
    }
    pub fn ready(&self, query: &Value) -> Result<()> {
        if !self.published {
            return Err(Error::invalid("Choose Prepare encryption before sending to this room; no message was sent"));
        }
        self.check_own(query, false)
    }
    pub fn rotate(&mut self) -> Result<()> {
        self.sessions.clear();
        self.rooms.clear();
        self.save()
    }
    pub fn encrypt(
        &mut self,
        api: &Api,
        context: RoomContext<'_>,
        devices: &[Device],
        text: &str,
        deadline: Instant,
    ) -> Result<Value> {
        let RoomContext { id: room, settings, membership } = context;
        let now = timers::now_ms();
        let recipients: Vec<_> = devices.iter().map(Device::pin).collect();
        let age = settings["rotation_period_ms"]
            .as_u64()
            .unwrap_or(7 * 24 * 60 * 60 * 1000)
            .clamp(1, 7 * 24 * 60 * 60 * 1000);
        let messages = settings["rotation_period_msgs"].as_u64().unwrap_or(100).clamp(1, 100);
        let rotate = match self.rooms.get(room) {
            Some(old) => {
                let group = GroupSession::from_pickle(decode(old.pickle.clone())?);
                old.recipients != recipients
                    || old.membership != membership
                    || now < old.created
                    || now.saturating_sub(old.created) >= age
                    || u64::from(group.message_index()) >= messages
            }
            None => true,
        };
        if rotate {
            if !self.rooms.contains_key(room) && self.rooms.len() >= 8 {
                return Err(Error::invalid("Encrypted notifications support at most eight rooms per device"));
            }
            let group = GroupSession::new(vodozemac::megolm::SessionConfig::version_1());
            self.rooms.insert(
                room.into(),
                Room {
                    pickle: serde_json::to_value(group.pickle())?,
                    recipients: recipients.clone(),
                    membership: membership.into(),
                    created: now,
                    shared: false,
                    pending: None,
                },
            );
            // Discard removed/replaced device sessions, retaining no stale recipient authorization.
            self.sessions.retain(|pin, _| recipients.contains(pin));
            self.save()?;
        }
        if !self.rooms[room].shared {
            if self.rooms[room].pending.is_none() {
                let mut wanted = json!({});
                for d in devices {
                    if !self.sessions.contains_key(&d.pin()) {
                        wanted[&d.user][&d.id] = json!("signed_curve25519");
                    }
                }
                let claimed = if wanted.as_object().is_some_and(|o| !o.is_empty()) {
                    let reply = api.json(
                        "POST",
                        "/keys/claim",
                        Some(&json!({"one_time_keys":wanted,"timeout":5000})),
                        deadline,
                    )?;
                    if reply["failures"].as_object().is_some_and(|m| !m.is_empty()) {
                        return Err(Error::unavailable(
                            "Some Matrix recipient keys are unavailable; no message was sent",
                        ));
                    }
                    reply
                } else {
                    json!({})
                };
                let account = self.account()?;
                let group = GroupSession::from_pickle(decode(self.rooms[room].pickle.clone())?);
                let mut messages = json!({});
                for d in devices {
                    let pin = d.pin();
                    let mut session = if let Some(pickle) = self.sessions.get(&pin) {
                        Session::from_pickle(decode(pickle.clone())?)
                    } else {
                        let keys = claimed["one_time_keys"][&d.user][&d.id]
                            .as_object()
                            .ok_or("A Matrix recipient has no one-time encryption key; no message was sent")?;
                        if keys.len() != 1 {
                            return Err(Error::invalid(
                                "Matrix returned an ambiguous one-time key; no message was sent",
                            ));
                        }
                        let (id, signed) = keys.iter().next().unwrap();
                        if !id.starts_with("signed_curve25519:") {
                            return Err(Error::invalid(
                                "Matrix returned an unsigned one-time key; no message was sent",
                            ));
                        }
                        keys::verify(signed, &d.user, &d.id, &d.ed)?;
                        let one = Curve25519PublicKey::from_base64(
                            signed["key"].as_str().ok_or("Missing Matrix one-time key")?,
                        )
                        .map_err(|_| Error::invalid("Invalid Matrix one-time key"))?;
                        account
                            .create_outbound_session(
                                vodozemac::olm::SessionConfig::version_1(),
                                Curve25519PublicKey::from_base64(&d.curve)
                                    .map_err(|_| Error::invalid("Invalid Matrix device identity key"))?,
                                one,
                            )
                            .map_err(|_| Error::invalid("Matrix session key agreement failed; no message was sent"))?
                    };
                    let payload = json!({"type":"m.room_key","sender":self.user,"sender_device":self.device,"keys":{"ed25519":account.ed25519_key().to_base64()},
                        "recipient":d.user,"recipient_keys":{"ed25519":d.ed},"content":{"algorithm":MEGOLM,"room_id":room,"session_id":group.session_id(),"session_key":group.session_key().to_base64()}});
                    let encrypted = session.encrypt(payload.to_string()).map_err(|_| {
                        Error::unavailable("Matrix peer session needs renewal; choose Renew encryption sessions")
                    })?;
                    let (kind, bytes) = encrypted.to_parts();
                    messages[&d.user][&d.id] = json!({"algorithm":OLM,"sender_key":account.curve25519_key().to_base64(),"ciphertext":{&d.curve:{"type":kind,"body":vodozemac::base64_encode(bytes)}}});
                    self.sessions.insert(pin, serde_json::to_value(session.pickle())?);
                }
                self.rooms.get_mut(room).unwrap().pending =
                    Some(Share { transaction: txn()?, body: json!({"messages":messages}) });
                self.save()?;
            }
            let pending = self.rooms[room].pending.as_ref().unwrap();
            api.json(
                "PUT",
                &format!("/sendToDevice/m.room.encrypted/{}", enc(&pending.transaction)),
                Some(&pending.body),
                deadline,
            )?;
            let group = self.rooms.get_mut(room).unwrap();
            group.pending = None;
            group.shared = true;
            self.save()?;
        }
        let account = self.account()?;
        let room_state = self.rooms.get_mut(room).unwrap();
        let mut group = GroupSession::from_pickle(decode(room_state.pickle.clone())?);
        let encrypted = group.encrypt(
            json!({"type":"m.room.message","room_id":room,"content":{"msgtype":"m.text","body":text}}).to_string(),
        );
        room_state.pickle = serde_json::to_value(group.pickle())?;
        self.save()?;
        Ok(
            json!({"algorithm":MEGOLM,"sender_key":account.curve25519_key().to_base64(),"device_id":self.device,"session_id":group.session_id(),"ciphertext":encrypted.to_base64()}),
        )
    }
}
