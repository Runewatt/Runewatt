//! Devices that get notifications (docs/notifications.md): each browser or installed app that
//! turned notifications on is a Web Push subscription kept with its account, and the server's
//! VAPID key that signs every push. The encryption and signing are in `crate::push`.

use super::accounts::check_name;
use super::*;
use crate::push::{self, PushRequest, VapidKey};
use base64::Engine as _;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};

/// The most devices one account can have notifications on.
pub const MAX_PUSH_DEVICES: usize = 20;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct PushDevice {
    id: String,
    user_id: String,
    name: String,
    endpoint: String,
    /// The browser's P-256 key and auth secret, base64url.
    p256dh: String,
    auth: String,
    created_at: DateTime<Utc>,
    #[serde(default)]
    last_sent_at: Option<DateTime<Utc>>,
}

impl PushDevice {
    pub(super) fn user_id(&self) -> &str {
        &self.user_id
    }

    fn json(&self) -> Value {
        let service = push::check_endpoint(&self.endpoint).map(|(_, who)| who).unwrap_or("unknown");
        json!({
            "id": self.id,
            "name": self.name,
            "service": service,
            // So the browser can tell which is itself. Only ever shown to its own account.
            "endpoint": self.endpoint,
            "created_at": self.created_at,
            "last_sent_at": self.last_sent_at,
        })
    }
}

/// Who a notification is for.
#[derive(Debug, Clone, Default)]
pub struct PushTargets {
    /// Names, usernames, account ids or device ids; empty for everyone.
    pub names: Vec<String>,
}

/// What happened to one push.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PushOutcome {
    Sent,
    /// The push service says the subscription is gone (404 or 410): forget the device.
    Gone,
    Failed,
}

impl AuthStore {
    /// The server's VAPID key, made the first time it's needed.
    fn vapid(&self) -> Result<VapidKey, TokenError> {
        let bad = |e: push::PushError| TokenError::Invalid(e.to_string());
        if let Some(k) = &self.data.read().vapid_key {
            return VapidKey::from_pkcs8(&STANDARD.decode(k).map_err(|e| TokenError::Invalid(e.to_string()))?)
                .map_err(bad);
        }
        let mut d = self.data.write();
        if let Some(k) = &d.vapid_key {
            return VapidKey::from_pkcs8(&STANDARD.decode(k).map_err(|e| TokenError::Invalid(e.to_string()))?)
                .map_err(bad);
        }
        let key = VapidKey::generate().map_err(bad)?;
        d.vapid_key = Some(STANDARD.encode(key.pkcs8()));
        self.save(&d)?;
        Ok(key)
    }

    /// The public key browsers subscribe with (`applicationServerKey`).
    pub fn push_public_key(&self) -> Result<String, TokenError> {
        Ok(self.vapid()?.public_key())
    }

    /// The devices `user_id` gets notifications on, newest first.
    pub fn push_devices_of(&self, user_id: &str) -> Vec<Value> {
        self.reload_if_changed();
        let d = self.data.read();
        let mut mine: Vec<&PushDevice> = d.push_devices.iter().filter(|p| p.user_id == user_id).collect();
        mine.sort_by_key(|p| std::cmp::Reverse(p.created_at));
        mine.into_iter().map(PushDevice::json).collect()
    }

    /// Whether `device_id` is one of `user_id`'s devices.
    pub fn owns_push_device(&self, user_id: &str, device_id: &str) -> bool {
        self.data.read().push_devices.iter().any(|p| p.id == device_id && p.user_id == user_id)
    }

    /// Keep a browser's subscription (`PushSubscription.toJSON()`) for `user_id`. The same
    /// browser subscribing again replaces what it had, even under another account.
    pub fn push_subscribe(&self, user_id: &str, subscription: &Value, name: &str) -> Result<Value, TokenError> {
        let name = check_name(name)?;
        let endpoint = subscription.get("endpoint").and_then(Value::as_str).unwrap_or_default();
        push::check_endpoint(endpoint).map_err(|e| TokenError::Invalid(e.to_string()))?;
        let keys = subscription.get("keys");
        let field = |k: &str| keys.and_then(|v| v.get(k)).and_then(Value::as_str).unwrap_or_default();
        let (p256dh, auth) =
            push::check_keys(field("p256dh"), field("auth")).map_err(|e| TokenError::Invalid(e.to_string()))?;
        let mut d = self.data.write();
        let user = d.users.iter().find(|u| u.id == user_id).ok_or(TokenError::NotFound)?;
        if user.system_generated {
            return Err(TokenError::NotAllowed("a system account can't get notifications".into()));
        }
        d.push_devices.retain(|p| p.endpoint != endpoint);
        if d.push_devices.iter().filter(|p| p.user_id == user_id).count() >= MAX_PUSH_DEVICES {
            return Err(TokenError::Invalid(format!(
                "an account can have notifications on at most {MAX_PUSH_DEVICES} devices"
            )));
        }
        let device = PushDevice {
            id: format!("push_{}", ulid::Ulid::generate()),
            user_id: user_id.into(),
            name,
            endpoint: endpoint.into(),
            p256dh: URL_SAFE_NO_PAD.encode(p256dh),
            auth: URL_SAFE_NO_PAD.encode(auth),
            created_at: Utc::now(),
            last_sent_at: None,
        };
        let out = device.json();
        d.push_devices.push(device);
        self.save(&d)?;
        drop(d);
        tracing::info!(target: "runewatt::audit", user = %user_id, "notifications turned on for a device");
        Ok(out)
    }

    pub fn rename_push_device(&self, user_id: &str, device_id: &str, name: &str) -> Result<Value, TokenError> {
        let name = check_name(name)?;
        let mut d = self.data.write();
        let p = d
            .push_devices
            .iter_mut()
            .find(|p| p.id == device_id && p.user_id == user_id)
            .ok_or(TokenError::NotFound)?;
        p.name = name;
        let out = p.json();
        self.save(&d)?;
        Ok(out)
    }

    /// Stop sending to a device: by its id, or by its endpoint (the browser unsubscribing).
    pub fn delete_push_device(&self, user_id: &str, device_id_or_endpoint: &str) -> Result<(), TokenError> {
        let mut d = self.data.write();
        let before = d.push_devices.len();
        d.push_devices.retain(|p| {
            !(p.user_id == user_id && (p.id == device_id_or_endpoint || p.endpoint == device_id_or_endpoint))
        });
        if d.push_devices.len() == before {
            return Err(TokenError::NotFound);
        }
        self.save(&d)?;
        Ok(())
    }

    /// The requests that deliver `payload` (the notification's JSON) to every device of the
    /// people `targets` names, active accounts only. Answers each with its device's id.
    pub fn push_requests(
        &self,
        targets: &PushTargets,
        payload: &[u8],
    ) -> Result<Vec<(String, PushRequest)>, TokenError> {
        self.reload_if_changed();
        let key = self.vapid()?;
        let now = Utc::now().timestamp();
        let d = self.data.read();
        let wanted: Vec<String> =
            targets.names.iter().map(|n| n.trim().to_lowercase()).filter(|n| !n.is_empty()).collect();
        let picked = |p: &PushDevice| {
            let Some(user) = d.users.iter().find(|u| u.id == p.user_id && u.is_active) else { return false };
            if wanted.is_empty() {
                return true;
            }
            let username = d.credentials.iter().find(|c| c.user_id == user.id).map(|c| c.username.as_str());
            wanted.iter().any(|w| {
                *w == p.id.to_lowercase()
                    || *w == user.id.to_lowercase()
                    || *w == user.name.to_lowercase()
                    || Some(w.as_str()) == username
            })
        };
        let mut out = Vec::new();
        for p in d.push_devices.iter().filter(|p| picked(p)) {
            let decode = |s: &str| URL_SAFE_NO_PAD.decode(s).unwrap_or_default();
            match push::request(&key, &p.endpoint, &decode(&p.p256dh), &decode(&p.auth), payload, now) {
                Ok(r) => out.push((p.id.clone(), r)),
                Err(push::PushError::Invalid(e)) if e.contains("at most") => return Err(TokenError::Invalid(e)),
                Err(e) => tracing::warn!(device = %p.id, "can't send a notification to this device: {e}"),
            }
        }
        Ok(out)
    }

    /// Note what became of pushes: forget devices whose subscription is gone.
    pub fn push_delivered(&self, outcomes: &[(String, PushOutcome)]) {
        let mut d = self.data.write();
        let now = Utc::now();
        let mut changed = false;
        for (id, outcome) in outcomes {
            match outcome {
                PushOutcome::Gone => {
                    let before = d.push_devices.len();
                    d.push_devices.retain(|p| &p.id != id);
                    changed |= d.push_devices.len() != before;
                }
                PushOutcome::Sent => {
                    if let Some(p) = d.push_devices.iter_mut().find(|p| &p.id == id) {
                        p.last_sent_at = Some(now);
                        changed = true;
                    }
                }
                PushOutcome::Failed => {}
            }
        }
        if changed && let Err(e) = self.save(&d) {
            tracing::warn!("saving notification devices: {e}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ring::agreement;
    use ring::rand::{SecureRandom, SystemRandom};

    fn subscription(endpoint: &str) -> Value {
        let rng = SystemRandom::new();
        let k = agreement::EphemeralPrivateKey::generate(&agreement::ECDH_P256, &rng).unwrap();
        let public = k.compute_public_key().unwrap();
        let mut auth = [0u8; 16];
        rng.fill(&mut auth).unwrap();
        json!({ "endpoint": endpoint, "keys": { "p256dh": URL_SAFE_NO_PAD.encode(public.as_ref()), "auth": URL_SAFE_NO_PAD.encode(auth) } })
    }

    fn store() -> (tempfile::TempDir, AuthStore, String, String) {
        let dir = tempfile::tempdir().unwrap();
        let s = AuthStore::load(Some(dir.path())).unwrap();
        s.ensure_owner().unwrap();
        let owner = s.users().remove(0);
        let sam = s.create_user("Sam", false).unwrap();
        s.add_credential(&sam.id, "sam", "correct horse battery").unwrap();
        (dir, s, owner.id, sam.id)
    }

    #[test]
    fn devices_are_kept_per_account_and_a_browser_subscribing_again_replaces_itself() {
        let (dir, s, owner, sam) = store();
        let key = s.push_public_key().unwrap();
        assert_eq!(URL_SAFE_NO_PAD.decode(&key).unwrap().len(), 65);
        let a = s.push_subscribe(&owner, &subscription("https://fcm.googleapis.com/fcm/send/a"), "Pixel").unwrap();
        assert_eq!(a["service"], "Google");
        s.push_subscribe(&sam, &subscription("https://web.push.apple.com/b"), "iPhone").unwrap();
        // The same browser, signed in as Sam now.
        s.push_subscribe(&sam, &subscription("https://fcm.googleapis.com/fcm/send/a"), "Pixel").unwrap();
        assert!(s.push_devices_of(&owner).is_empty());
        assert_eq!(s.push_devices_of(&sam).len(), 2);

        // Kept across restarts, with the same key.
        let again = AuthStore::load(Some(dir.path())).unwrap();
        assert_eq!(again.push_public_key().unwrap(), key);
        assert_eq!(again.push_devices_of(&sam).len(), 2);

        for bad in [
            subscription("https://example.com/push"),
            json!({ "endpoint": "https://fcm.googleapis.com/x", "keys": { "p256dh": "AAAA", "auth": "AAAA" } }),
            json!({}),
        ] {
            assert!(matches!(s.push_subscribe(&sam, &bad, "x"), Err(TokenError::Invalid(_))), "{bad}");
        }
        assert!(s.push_subscribe(&sam, &subscription("https://fcm.googleapis.com/c"), " ").is_err());

        let id = s.push_devices_of(&sam)[0]["id"].as_str().unwrap().to_string();
        assert!(matches!(s.rename_push_device(&owner, &id, "Mine now"), Err(TokenError::NotFound)));
        assert_eq!(s.rename_push_device(&sam, &id, "Kitchen iPad").unwrap()["name"], "Kitchen iPad");
        assert!(matches!(s.delete_push_device(&owner, &id), Err(TokenError::NotFound)));
        s.delete_push_device(&sam, "https://fcm.googleapis.com/fcm/send/a").unwrap();
        assert_eq!(s.push_devices_of(&sam).len(), 1);
    }

    #[test]
    fn notifications_go_to_whoever_is_named_and_gone_devices_are_forgotten() {
        let (_dir, s, owner, sam) = store();
        s.push_subscribe(&owner, &subscription("https://fcm.googleapis.com/o"), "Owner's phone").unwrap();
        s.push_subscribe(&sam, &subscription("https://fcm.googleapis.com/s1"), "Sam's phone").unwrap();
        s.push_subscribe(&sam, &subscription("https://updates.push.services.mozilla.com/s2"), "Sam's laptop").unwrap();
        let to = |names: &[&str]| {
            s.push_requests(&PushTargets { names: names.iter().map(ToString::to_string).collect() }, b"{}").unwrap()
        };
        assert_eq!(to(&[]).len(), 3);
        assert_eq!(to(&["sam"]).len(), 2, "by username");
        assert_eq!(to(&["SAM"]).len(), 2, "by name, any case");
        assert_eq!(to(&[&owner]).len(), 1, "by account id");
        let laptop = to(&["sam"]).into_iter().find(|(_, r)| r.endpoint.contains("mozilla")).unwrap().0;
        assert_eq!(to(&[&laptop]).len(), 1, "by device id");
        assert!(to(&["nobody"]).is_empty());
        assert!(s.push_requests(&PushTargets::default(), &vec![b'x'; push::MAX_PAYLOAD + 1]).is_err());

        let phone = to(&["sam"]).into_iter().find(|(_, r)| r.endpoint.contains("s1")).unwrap().0;
        s.push_delivered(&[(phone.clone(), PushOutcome::Gone), (laptop.clone(), PushOutcome::Sent)]);
        let left = s.push_devices_of(&sam);
        assert_eq!(left.len(), 1);
        assert_eq!(left[0]["id"], laptop.as_str());
        assert!(left[0]["last_sent_at"].is_string());

        // A deactivated account gets nothing; a removed one loses its devices.
        s.update_user(&owner, &sam, None, Some(false), None).unwrap();
        assert!(to(&["sam"]).is_empty());
        s.delete_user(&owner, &sam).unwrap();
        assert!(s.push_devices_of(&sam).is_empty());
    }
}
