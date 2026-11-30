//! Passkeys: signing in with the phone, laptop or security key you already unlock with your
//! face, fingerprint or PIN (WebAuthn; docs/accounts.md).
//!
//! Someone signed in adds a passkey to their account from Settings › Accounts; after that the
//! sign-in page's "Sign in with a passkey" button signs them in without a username or
//! password. A passkey belongs to the address it was made at (its *relying party*, the page's
//! host name), so it works there and at nothing else, which is what makes it impossible to
//! phish. Browsers allow passkeys only on https pages and on `localhost`, and never at an IP
//! address.
//!
//! Verification is done here, with `ring` for the signatures (ES256, EdDSA and RS256: every
//! kind authenticators make) and a small CBOR reader for the authenticator's data. Attestation
//! isn't asked for ("none"): any authenticator the person trusts is fine.

use super::*;
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use ring::signature::{self, RsaPublicKeyComponents, UnparsedPublicKey};

/// A passkey ceremony (adding one, or signing in with one) must be finished within this.
const CHALLENGE_LIFETIME: Duration = Duration::from_secs(5 * 60);
/// Unfinished ceremonies kept at once; past it, the oldest go.
const MAX_CHALLENGES: usize = 1000;
/// Passkeys one account may have.
pub const MAX_PASSKEYS: usize = 20;
/// The longest credential id WebAuthn allows.
const MAX_CREDENTIAL_ID: usize = 1023;
/// What the browser waits for the person, in milliseconds.
const TIMEOUT_MS: u64 = 5 * 60 * 1000;

const FLAG_USER_PRESENT: u8 = 0x01;
const FLAG_USER_VERIFIED: u8 = 0x04;
const FLAG_ATTESTED: u8 = 0x40;

/// A passkey: a public key whose private half never leaves the person's device.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct Passkey {
    /// The credential id, base64url.
    id: String,
    user_id: String,
    name: String,
    /// The host name it was made at, and the only place it works.
    rp_id: String,
    key: PublicKey,
    /// The authenticator's counter; 0 for the many that don't keep one.
    sign_count: u32,
    created_at: DateTime<Utc>,
    #[serde(default)]
    last_used_at: Option<DateTime<Utc>>,
}

impl Passkey {
    pub(super) fn user_id(&self) -> &str {
        &self.user_id
    }

    fn json(&self) -> Value {
        json!({
            "id": self.id,
            "name": self.name,
            "rp_id": self.rp_id,
            "created_at": self.created_at,
            "last_used_at": self.last_used_at,
        })
    }
}

/// A passkey's public key, in the form `ring` checks signatures with (base64url).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "alg")]
enum PublicKey {
    /// ECDSA P-256 with SHA-256 (COSE -7): the uncompressed point.
    #[serde(rename = "ES256")]
    Es256 { point: String },
    /// Ed25519 (COSE -8).
    #[serde(rename = "EdDSA")]
    Ed25519 { key: String },
    /// RSASSA-PKCS1-v1_5 with SHA-256 (COSE -257): modulus and exponent, big-endian.
    #[serde(rename = "RS256")]
    Rs256 { n: String, e: String },
}

impl PublicKey {
    /// From the COSE key an authenticator gives when a passkey is made.
    fn from_cose(c: &Cbor) -> Result<Self, &'static str> {
        let Cbor::Map(m) = c else { return Err("the public key isn't a COSE key") };
        let int = |k: i128| match cbor_get(m, k) {
            Some(Cbor::Int(v)) => Some(*v),
            _ => None,
        };
        let bytes = |k: i128| match cbor_get(m, k) {
            Some(Cbor::Bytes(b)) => Some(b.as_slice()),
            _ => None,
        };
        let b64 = |b: &[u8]| URL_SAFE_NO_PAD.encode(b);
        match (int(1), int(3)) {
            // EC2, ES256, P-256.
            (Some(2), Some(-7)) => {
                let (Some(1), Some(x), Some(y)) = (int(-1), bytes(-2), bytes(-3)) else {
                    return Err("an ES256 key must be on P-256");
                };
                if x.len() != 32 || y.len() != 32 {
                    return Err("an ES256 key has 32-byte coordinates");
                }
                let mut point = vec![4u8];
                point.extend_from_slice(x);
                point.extend_from_slice(y);
                Ok(Self::Es256 { point: b64(&point) })
            }
            // OKP, EdDSA, Ed25519.
            (Some(1), Some(-8)) => match (int(-1), bytes(-2)) {
                (Some(6), Some(x)) if x.len() == 32 => Ok(Self::Ed25519 { key: b64(x) }),
                _ => Err("an EdDSA key must be a 32-byte Ed25519 key"),
            },
            // RSA, RS256.
            (Some(3), Some(-257)) => match (bytes(-1), bytes(-2)) {
                (Some(n), Some(e)) => {
                    let n = strip_zeros(n);
                    if !(256..=1024).contains(&n.len()) || e.is_empty() || e.len() > 8 {
                        return Err("an RS256 key must be 2048 to 8192 bits");
                    }
                    Ok(Self::Rs256 { n: b64(n), e: b64(strip_zeros(e)) })
                }
                _ => Err("an RS256 key needs its modulus and exponent"),
            },
            _ => Err("this kind of passkey isn't supported: use ES256, EdDSA or RS256"),
        }
    }

    fn verify(&self, msg: &[u8], sig: &[u8]) -> bool {
        let d = |s: &str| URL_SAFE_NO_PAD.decode(s).unwrap_or_default();
        match self {
            Self::Es256 { point } => {
                UnparsedPublicKey::new(&signature::ECDSA_P256_SHA256_ASN1, d(point)).verify(msg, sig).is_ok()
            }
            Self::Ed25519 { key } => UnparsedPublicKey::new(&signature::ED25519, d(key)).verify(msg, sig).is_ok(),
            Self::Rs256 { n, e } => RsaPublicKeyComponents { n: d(n), e: d(e) }
                .verify(&signature::RSA_PKCS1_2048_8192_SHA256, msg, sig)
                .is_ok(),
        }
    }
}

fn strip_zeros(b: &[u8]) -> &[u8] {
    let start = b.iter().position(|&x| x != 0).unwrap_or(b.len());
    &b[start..]
}

// ---- CBOR (RFC 8949), only as much as WebAuthn needs ----

#[derive(Debug, Clone, PartialEq)]
enum Cbor {
    Int(i128),
    Bytes(Vec<u8>),
    Text(String),
    Array(Vec<Cbor>),
    Map(Vec<(Cbor, Cbor)>),
    /// true, false, null, undefined, floats: never needed, skipped over.
    Simple,
}

const CBOR_MAX_DEPTH: usize = 8;
const CBOR_MAX_ITEMS: u64 = 256;

struct CborReader<'a> {
    b: &'a [u8],
    pos: usize,
}

impl<'a> CborReader<'a> {
    fn take(&mut self, n: u64) -> Option<&'a [u8]> {
        let n = usize::try_from(n).ok()?;
        let end = self.pos.checked_add(n).filter(|&e| e <= self.b.len())?;
        let s = &self.b[self.pos..end];
        self.pos = end;
        Some(s)
    }

    fn uint(&mut self, n: usize) -> Option<u64> {
        Some(self.take(n as u64)?.iter().fold(0u64, |acc, &x| acc << 8 | u64::from(x)))
    }

    fn item(&mut self, depth: usize) -> Option<Cbor> {
        if depth > CBOR_MAX_DEPTH {
            return None;
        }
        let first = *self.take(1)?.first()?;
        let (major, info) = (first >> 5, first & 31);
        let arg = match info {
            0..=23 => u64::from(info),
            24 => self.uint(1)?,
            25 => self.uint(2)?,
            26 => self.uint(4)?,
            27 => self.uint(8)?,
            // Indefinite lengths: authenticators don't use them.
            _ => return None,
        };
        Some(match major {
            0 => Cbor::Int(i128::from(arg)),
            1 => Cbor::Int(-1 - i128::from(arg)),
            2 => Cbor::Bytes(self.take(arg)?.to_vec()),
            3 => Cbor::Text(String::from_utf8(self.take(arg)?.to_vec()).ok()?),
            4 if arg <= CBOR_MAX_ITEMS => Cbor::Array((0..arg).map(|_| self.item(depth + 1)).collect::<Option<_>>()?),
            5 if arg <= CBOR_MAX_ITEMS => Cbor::Map(
                (0..arg).map(|_| Some((self.item(depth + 1)?, self.item(depth + 1)?))).collect::<Option<_>>()?,
            ),
            6 => self.item(depth + 1)?,
            7 => Cbor::Simple,
            _ => return None,
        })
    }
}

/// The first CBOR item in `b`, and how many bytes it took.
fn cbor_decode(b: &[u8]) -> Option<(Cbor, usize)> {
    let mut r = CborReader { b, pos: 0 };
    let item = r.item(0)?;
    Some((item, r.pos))
}

fn cbor_get(m: &[(Cbor, Cbor)], key: i128) -> Option<&Cbor> {
    m.iter().find(|(k, _)| *k == Cbor::Int(key)).map(|(_, v)| v)
}

fn cbor_get_text<'a>(m: &'a [(Cbor, Cbor)], key: &str) -> Option<&'a Cbor> {
    m.iter().find(|(k, _)| matches!(k, Cbor::Text(t) if t == key)).map(|(_, v)| v)
}

// ---- What the authenticator signs ----

struct AuthenticatorData {
    rp_id_hash: [u8; 32],
    flags: u8,
    sign_count: u32,
    /// When a passkey is made: its credential id and public key.
    credential: Option<(Vec<u8>, PublicKey)>,
}

fn parse_authenticator_data(b: &[u8]) -> Result<AuthenticatorData, &'static str> {
    const BAD: &str = "the authenticator's data is malformed";
    if b.len() < 37 {
        return Err(BAD);
    }
    let rp_id_hash: [u8; 32] = b[..32].try_into().map_err(|_| BAD)?;
    let flags = b[32];
    let sign_count = u32::from_be_bytes(b[33..37].try_into().map_err(|_| BAD)?);
    let credential = if flags & FLAG_ATTESTED != 0 {
        // AAGUID (16), credential id length (2), credential id, COSE key.
        let rest = b.get(37 + 16..).ok_or(BAD)?;
        let len = usize::from(u16::from_be_bytes(rest.get(..2).ok_or(BAD)?.try_into().map_err(|_| BAD)?));
        if len == 0 || len > MAX_CREDENTIAL_ID {
            return Err(BAD);
        }
        let id = rest.get(2..2 + len).ok_or(BAD)?.to_vec();
        let (cose, _) = cbor_decode(&rest[2 + len..]).ok_or(BAD)?;
        Some((id, PublicKey::from_cose(&cose)?))
    } else {
        None
    };
    Ok(AuthenticatorData { rp_id_hash, flags, sign_count, credential })
}

/// base64url, with or without padding.
fn unb64(s: &str) -> Option<Vec<u8>> {
    URL_SAFE_NO_PAD.decode(s.trim_end_matches('=')).ok()
}

fn b64_field(v: &Value, key: &str) -> Result<Vec<u8>, &'static str> {
    v.get(key).and_then(Value::as_str).and_then(unb64).ok_or("the passkey's answer is missing a part")
}

/// The scheme and host of an origin (`https://home.example:8443` → `https`, `home.example`).
fn scheme_and_host(origin: &str) -> Option<(String, String)> {
    let o = crate::login::origin(origin)?;
    let (scheme, authority) = o.split_once("://")?;
    if authority.starts_with('[') {
        return Some((scheme.into(), authority[..=authority.find(']')?].into()));
    }
    let host = authority.rsplit_once(':').map_or(authority, |(h, _)| h);
    Some((scheme.into(), host.trim_end_matches('.').into()))
}

/// The relying party id passkeys made at this page get: its host name. Browsers allow
/// passkeys only on https pages (or at `localhost`), and never at an IP address.
pub fn rp_id_for(origin: &str) -> Result<String, TokenError> {
    let (scheme, host) =
        scheme_and_host(origin).ok_or_else(|| TokenError::Invalid("that isn't a web address".into()))?;
    let local = host == "localhost" || host.ends_with(".localhost");
    if host.starts_with('[') || host.parse::<IpAddr>().is_ok() {
        return Err(TokenError::Invalid(
            "passkeys don't work at an IP address: open Runewatt by its name, such as its Tailscale address".into(),
        ));
    }
    if scheme != "https" && !local {
        return Err(TokenError::Invalid(
            "passkeys need a secure (https) address: open Runewatt at its Tailscale or other https address".into(),
        ));
    }
    Ok(host)
}

/// Whether a page at `origin` may use passkeys made for `rp_id`: the same host, or a host
/// under it.
fn origin_matches(origin: &str, rp_id: &str) -> bool {
    rp_id_for(origin).is_ok_and(|host| host == rp_id || host.ends_with(&format!(".{rp_id}")))
}

/// `clientDataJSON`, checked: the right ceremony, at a page the passkey belongs to. Answers
/// the challenge it was for.
fn client_data(raw: &[u8], ty: &str) -> Result<(String, String), &'static str> {
    let v: Value = serde_json::from_slice(raw).map_err(|_| "the passkey's answer is malformed")?;
    if v.get("type").and_then(Value::as_str) != Some(ty) {
        return Err("the passkey answered a different question");
    }
    if v.get("crossOrigin").and_then(Value::as_bool) == Some(true) {
        return Err("passkeys can't be used from inside another site");
    }
    let challenge = v.get("challenge").and_then(Value::as_str).ok_or("the passkey's answer has no challenge")?;
    let origin = v.get("origin").and_then(Value::as_str).ok_or("the passkey's answer has no origin")?;
    Ok((challenge.trim_end_matches('=').to_owned(), origin.to_owned()))
}

pub(super) struct Challenge {
    started: Instant,
    /// Who asked for it ([`address_of`]); unspecified for a signed-in account adding a passkey.
    from: IpAddr,
    rp_id: String,
    purpose: Purpose,
}

enum Purpose {
    Add { user_id: String },
    SignIn { client_id: String },
}

/// Why a passkey didn't sign anyone in, in words for the person.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum PasskeyError {
    #[error("That passkey isn't known here. It may have been removed: sign in another way.")]
    Unknown,
    #[error("That passkey didn't work. Try again.")]
    Invalid,
    #[error("That account is turned off.")]
    Inactive,
}

impl AuthStore {
    fn new_challenge(&self, rp_id: String, purpose: Purpose, from: IpAddr) -> String {
        let challenge = URL_SAFE_NO_PAD.encode(rand::random::<[u8; 32]>());
        let from = address_of(from);
        let mut m = self.passkey_challenges.lock();
        make_room_from(&mut m, from, MAX_CHALLENGES, CHALLENGE_LIFETIME, |c| c.started, |c| c.from);
        m.insert(challenge.clone(), Challenge { started: Instant::now(), from, rp_id, purpose });
        challenge
    }

    /// A challenge is answered once, within its lifetime.
    fn take_challenge(&self, challenge: &str) -> Option<Challenge> {
        self.passkey_challenges.lock().remove(challenge).filter(|c| c.started.elapsed() < CHALLENGE_LIFETIME)
    }

    /// The passkeys of an account, newest first.
    pub fn passkeys_of(&self, user_id: &str) -> Vec<Value> {
        self.reload_if_changed();
        let d = self.data.read();
        let mut keys: Vec<&Passkey> = d.passkeys.iter().filter(|p| p.user_id == user_id).collect();
        keys.sort_by_key(|p| std::cmp::Reverse(p.created_at));
        keys.into_iter().map(Passkey::json).collect()
    }

    /// What the browser needs to make a passkey for `user_id` at the page `origin`
    /// (`PublicKeyCredentialCreationOptions`, in WebAuthn's JSON form).
    pub fn passkey_add_start(&self, user_id: &str, origin: &str) -> Result<Value, TokenError> {
        let rp_id = rp_id_for(origin)?;
        let (user, username, existing) = {
            let d = self.data.read();
            let user = d.users.iter().find(|u| u.id == user_id).cloned().ok_or(TokenError::NotFound)?;
            if user.system_generated {
                return Err(TokenError::NotAllowed("a system account can't sign in".into()));
            }
            let mine: Vec<&Passkey> = d.passkeys.iter().filter(|p| p.user_id == user_id).collect();
            if mine.len() >= MAX_PASSKEYS {
                return Err(TokenError::Invalid(format!("an account can have at most {MAX_PASSKEYS} passkeys")));
            }
            let existing: Vec<Value> =
                mine.iter().filter(|p| p.rp_id == rp_id).map(|p| json!({"type": "public-key", "id": p.id})).collect();
            let username = d.credentials.iter().find(|c| c.user_id == user_id).map(|c| c.username.clone());
            (user, username, existing)
        };
        let unspecified = IpAddr::V4(std::net::Ipv4Addr::UNSPECIFIED);
        let challenge = self.new_challenge(rp_id.clone(), Purpose::Add { user_id: user_id.into() }, unspecified);
        Ok(json!({
            "challenge": challenge,
            "rp": {"id": rp_id, "name": "Runewatt"},
            "user": {
                "id": URL_SAFE_NO_PAD.encode(user.id.as_bytes()),
                "name": username.unwrap_or_else(|| user.name.clone()),
                "displayName": user.name,
            },
            "pubKeyCredParams": [
                {"type": "public-key", "alg": -8},
                {"type": "public-key", "alg": -7},
                {"type": "public-key", "alg": -257},
            ],
            "timeout": TIMEOUT_MS,
            "attestation": "none",
            "authenticatorSelection": {"residentKey": "required", "requireResidentKey": true, "userVerification": "required"},
            "excludeCredentials": existing,
        }))
    }

    /// Keep the passkey the browser made (`credential`: a `PublicKeyCredential` in WebAuthn's
    /// JSON form) for `user_id`, named `name`.
    pub fn passkey_add_finish(&self, user_id: &str, credential: &Value, name: &str) -> Result<Value, TokenError> {
        let bad = |m: &str| TokenError::Invalid(m.to_owned());
        let name = check_name(name)?;
        let response = credential.get("response").ok_or_else(|| bad("the passkey's answer is missing a part"))?;
        let raw_client_data = b64_field(response, "clientDataJSON").map_err(bad)?;
        let (challenge, origin) = client_data(&raw_client_data, "webauthn.create").map_err(bad)?;
        let c = self.take_challenge(&challenge).ok_or_else(|| bad("that took too long: try again"))?;
        let Purpose::Add { user_id: for_user } = &c.purpose else { return Err(bad("that took too long: try again")) };
        if for_user != user_id {
            return Err(bad("that passkey was started by someone else"));
        }
        if !origin_matches(&origin, &c.rp_id) {
            return Err(bad("the passkey was made at a different address"));
        }
        let attestation = b64_field(response, "attestationObject").map_err(bad)?;
        let Some((Cbor::Map(att), _)) = cbor_decode(&attestation) else {
            return Err(bad("the passkey's answer is malformed"));
        };
        let Some(Cbor::Bytes(raw_auth)) = cbor_get_text(&att, "authData") else {
            return Err(bad("the passkey's answer is malformed"));
        };
        let auth = parse_authenticator_data(raw_auth).map_err(bad)?;
        if auth.rp_id_hash[..] != Sha256::digest(c.rp_id.as_bytes())[..] {
            return Err(bad("the passkey was made for a different address"));
        }
        if auth.flags & FLAG_USER_PRESENT == 0 || auth.flags & FLAG_USER_VERIFIED == 0 {
            return Err(bad("the device didn't check it was you (a fingerprint, face or PIN)"));
        }
        let (id, key) = auth.credential.ok_or_else(|| bad("the passkey's answer has no key"))?;
        if let Some(raw_id) = credential.get("rawId").and_then(Value::as_str).and_then(unb64)
            && raw_id != id
        {
            return Err(bad("the passkey's answer doesn't add up"));
        }
        let passkey = Passkey {
            id: URL_SAFE_NO_PAD.encode(&id),
            user_id: user_id.into(),
            name,
            rp_id: c.rp_id,
            key,
            sign_count: auth.sign_count,
            created_at: time::now(),
            last_used_at: None,
        };
        let out = passkey.json();
        {
            let mut d = self.data.write();
            if !d.users.iter().any(|u| u.id == user_id) {
                return Err(TokenError::NotFound);
            }
            if d.passkeys.iter().any(|p| p.id == passkey.id) {
                return Err(bad("that passkey is already added"));
            }
            if d.passkeys.iter().filter(|p| p.user_id == user_id).count() >= MAX_PASSKEYS {
                return Err(bad(&format!("an account can have at most {MAX_PASSKEYS} passkeys")));
            }
            d.passkeys.push(passkey);
            self.save(&d)?;
        }
        tracing::info!(target: "runewatt::audit", user = %user_id, "passkey added");
        Ok(out)
    }

    pub fn rename_passkey(&self, user_id: &str, passkey_id: &str, name: &str) -> Result<Value, TokenError> {
        let name = check_name(name)?;
        let mut d = self.data.write();
        let p =
            d.passkeys.iter_mut().find(|p| p.id == passkey_id && p.user_id == user_id).ok_or(TokenError::NotFound)?;
        p.name = name;
        let out = p.json();
        self.save(&d)?;
        Ok(out)
    }

    pub fn delete_passkey(&self, user_id: &str, passkey_id: &str) -> Result<(), TokenError> {
        let mut d = self.data.write();
        let before = d.passkeys.len();
        d.passkeys.retain(|p| !(p.id == passkey_id && p.user_id == user_id));
        if d.passkeys.len() == before {
            return Err(TokenError::NotFound);
        }
        self.save(&d)?;
        drop(d);
        tracing::info!(target: "runewatt::audit", user = %user_id, "passkey removed");
        Ok(())
    }

    /// What the browser needs to sign in to the app `client_id` (the page's own address)
    /// with a passkey (`PublicKeyCredentialRequestOptions`, in WebAuthn's JSON form). Any of
    /// the passkeys made at that address will do: the person picks one.
    pub fn passkey_sign_in_start(&self, client_id: &str) -> Result<Value, TokenError> {
        self.passkey_sign_in_start_from(client_id, IpAddr::V4(std::net::Ipv4Addr::UNSPECIFIED))
    }

    /// [`Self::passkey_sign_in_start`] for a visitor at `from`, which counts against that
    /// address ([`make_room_from`]).
    pub fn passkey_sign_in_start_from(&self, client_id: &str, from: IpAddr) -> Result<Value, TokenError> {
        let rp_id = rp_id_for(client_id)?;
        let challenge = self.new_challenge(rp_id.clone(), Purpose::SignIn { client_id: client_id.into() }, from);
        Ok(json!({
            "challenge": challenge,
            "rpId": rp_id,
            "timeout": TIMEOUT_MS,
            "userVerification": "required",
            "allowCredentials": [],
        }))
    }

    /// The account a passkey's answer (`credential`: a `PublicKeyCredential` in WebAuthn's
    /// JSON form) signs in to, for the app `client_id`.
    pub fn passkey_sign_in_finish(&self, client_id: &str, credential: &Value) -> Result<User, PasskeyError> {
        use PasskeyError::Invalid;
        self.reload_if_changed();
        let response = credential.get("response").ok_or(Invalid)?;
        let raw_client_data = b64_field(response, "clientDataJSON").map_err(|_| Invalid)?;
        let (challenge, origin) = client_data(&raw_client_data, "webauthn.get").map_err(|_| Invalid)?;
        let c = self.take_challenge(&challenge).ok_or(Invalid)?;
        let Purpose::SignIn { client_id: for_client } = &c.purpose else { return Err(Invalid) };
        if for_client != client_id || !origin_matches(&origin, &c.rp_id) {
            return Err(Invalid);
        }
        let id = credential
            .get("rawId")
            .or_else(|| credential.get("id"))
            .and_then(Value::as_str)
            .and_then(unb64)
            .ok_or(Invalid)?;
        let id = URL_SAFE_NO_PAD.encode(id);
        let passkey = self.data.read().passkeys.iter().find(|p| p.id == id).cloned().ok_or(PasskeyError::Unknown)?;
        if passkey.rp_id != c.rp_id {
            return Err(PasskeyError::Unknown);
        }
        let raw_auth = b64_field(response, "authenticatorData").map_err(|_| Invalid)?;
        let sig = b64_field(response, "signature").map_err(|_| Invalid)?;
        let auth = parse_authenticator_data(&raw_auth).map_err(|_| Invalid)?;
        if auth.rp_id_hash[..] != Sha256::digest(passkey.rp_id.as_bytes())[..]
            || auth.flags & FLAG_USER_PRESENT == 0
            || auth.flags & FLAG_USER_VERIFIED == 0
        {
            return Err(Invalid);
        }
        let mut signed = raw_auth.clone();
        signed.extend_from_slice(&Sha256::digest(&raw_client_data));
        if !passkey.key.verify(&signed, &sig) {
            return Err(Invalid);
        }
        if let Some(handle) = response.get("userHandle").and_then(Value::as_str).filter(|h| !h.is_empty())
            && unb64(handle).as_deref() != Some(passkey.user_id.as_bytes())
        {
            return Err(Invalid);
        }
        // A counter that went backwards means the passkey was copied.
        if (auth.sign_count != 0 || passkey.sign_count != 0) && auth.sign_count <= passkey.sign_count {
            tracing::warn!(target: "runewatt::audit", user = %passkey.user_id, "a passkey's counter went backwards: it may have been copied");
            return Err(Invalid);
        }
        let user = {
            let mut d = self.data.write();
            let user = d.users.iter().find(|u| u.id == passkey.user_id).cloned().ok_or(PasskeyError::Unknown)?;
            if !user.is_active {
                return Err(PasskeyError::Inactive);
            }
            if let Some(p) = d.passkeys.iter_mut().find(|p| p.id == passkey.id) {
                p.sign_count = auth.sign_count;
                p.last_used_at = Some(time::now());
            }
            if let Err(e) = self.save(&d) {
                tracing::warn!("couldn't save a passkey's use: {e}");
            }
            user
        };
        Ok(user)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ring::rand::SystemRandom;
    use ring::signature::{EcdsaKeyPair, Ed25519KeyPair, KeyPair, RsaKeyPair};

    const PAGE: &str = "https://home.tail1234.ts.net";

    fn cbor_head(major: u8, n: u64, out: &mut Vec<u8>) {
        let m = major << 5;
        match n {
            0..=23 => out.push(m | n as u8),
            24..=0xff => out.extend([m | 24, n as u8]),
            0x100..=0xffff => {
                out.push(m | 25);
                out.extend((n as u16).to_be_bytes());
            }
            _ => {
                out.push(m | 26);
                out.extend((n as u32).to_be_bytes());
            }
        }
    }

    fn cbor_int(v: i64, out: &mut Vec<u8>) {
        if v >= 0 { cbor_head(0, v as u64, out) } else { cbor_head(1, (-1 - v) as u64, out) }
    }

    fn cbor_bytes(b: &[u8], out: &mut Vec<u8>) {
        cbor_head(2, b.len() as u64, out);
        out.extend_from_slice(b);
    }

    fn cbor_text(s: &str, out: &mut Vec<u8>) {
        cbor_head(3, s.len() as u64, out);
        out.extend_from_slice(s.as_bytes());
    }

    /// A pretend authenticator with one key.
    enum Device {
        Ed(Ed25519KeyPair),
        Ec(EcdsaKeyPair),
        Rsa(RsaKeyPair),
    }

    impl Device {
        fn ed() -> Self {
            let rng = SystemRandom::new();
            let pk8 = Ed25519KeyPair::generate_pkcs8(&rng).unwrap();
            Self::Ed(Ed25519KeyPair::from_pkcs8(pk8.as_ref()).unwrap())
        }

        fn ec() -> Self {
            let rng = SystemRandom::new();
            let alg = &signature::ECDSA_P256_SHA256_ASN1_SIGNING;
            let pk8 = EcdsaKeyPair::generate_pkcs8(alg, &rng).unwrap();
            Self::Ec(EcdsaKeyPair::from_pkcs8(alg, pk8.as_ref(), &rng).unwrap())
        }

        fn rsa() -> Self {
            Self::Rsa(RsaKeyPair::from_der(include_bytes!("testdata/rsa-2048-test-only.der")).unwrap())
        }

        fn cose(&self) -> Vec<u8> {
            let mut o = Vec::new();
            match self {
                Self::Ed(k) => {
                    cbor_head(5, 4, &mut o);
                    for (key, v) in [(1, 1), (3, -8), (-1, 6)] {
                        cbor_int(key, &mut o);
                        cbor_int(v, &mut o);
                    }
                    cbor_int(-2, &mut o);
                    cbor_bytes(k.public_key().as_ref(), &mut o);
                }
                Self::Ec(k) => {
                    let p = k.public_key().as_ref();
                    cbor_head(5, 5, &mut o);
                    for (key, v) in [(1, 2), (3, -7), (-1, 1)] {
                        cbor_int(key, &mut o);
                        cbor_int(v, &mut o);
                    }
                    cbor_int(-2, &mut o);
                    cbor_bytes(&p[1..33], &mut o);
                    cbor_int(-3, &mut o);
                    cbor_bytes(&p[33..65], &mut o);
                }
                Self::Rsa(k) => {
                    let pubk: RsaPublicKeyComponents<Vec<u8>> = k.public().into();
                    cbor_head(5, 4, &mut o);
                    for (key, v) in [(1, 3), (3, -257)] {
                        cbor_int(key, &mut o);
                        cbor_int(v, &mut o);
                    }
                    cbor_int(-1, &mut o);
                    cbor_bytes(&pubk.n, &mut o);
                    cbor_int(-2, &mut o);
                    cbor_bytes(&pubk.e, &mut o);
                }
            }
            o
        }

        fn sign(&self, msg: &[u8]) -> Vec<u8> {
            let rng = SystemRandom::new();
            match self {
                Self::Ed(k) => k.sign(msg).as_ref().to_vec(),
                Self::Ec(k) => k.sign(&rng, msg).unwrap().as_ref().to_vec(),
                Self::Rsa(k) => {
                    let mut sig = vec![0; k.public().modulus_len()];
                    k.sign(&signature::RSA_PKCS1_SHA256, &rng, msg, &mut sig).unwrap();
                    sig
                }
            }
        }
    }

    fn auth_data(rp_id: &str, flags: u8, count: u32, attested: Option<(&[u8], &Device)>) -> Vec<u8> {
        let mut a = Sha256::digest(rp_id.as_bytes()).to_vec();
        a.push(flags | if attested.is_some() { FLAG_ATTESTED } else { 0 });
        a.extend(count.to_be_bytes());
        if let Some((id, dev)) = attested {
            a.extend([0u8; 16]);
            a.extend((id.len() as u16).to_be_bytes());
            a.extend_from_slice(id);
            a.extend(dev.cose());
        }
        a
    }

    fn client(ty: &str, challenge: &str, origin: &str) -> Vec<u8> {
        serde_json::to_vec(&json!({"type": ty, "challenge": challenge, "origin": origin, "crossOrigin": false}))
            .unwrap()
    }

    fn b64(b: &[u8]) -> String {
        URL_SAFE_NO_PAD.encode(b)
    }

    /// What the browser sends back after making a passkey.
    fn made(options: &Value, dev: &Device, id: &[u8], origin: &str, flags: u8) -> Value {
        let rp_id = options["rp"]["id"].as_str().unwrap();
        let mut att = Vec::new();
        cbor_head(5, 3, &mut att);
        cbor_text("fmt", &mut att);
        cbor_text("none", &mut att);
        cbor_text("attStmt", &mut att);
        cbor_head(5, 0, &mut att);
        cbor_text("authData", &mut att);
        cbor_bytes(&auth_data(rp_id, flags, 0, Some((id, dev))), &mut att);
        json!({
            "id": b64(id), "rawId": b64(id), "type": "public-key",
            "response": {
                "clientDataJSON": b64(&client("webauthn.create", options["challenge"].as_str().unwrap(), origin)),
                "attestationObject": b64(&att),
            },
        })
    }

    /// What the browser sends back after signing in with a passkey.
    fn used(options: &Value, dev: &Device, id: &[u8], user_id: &str, count: u32) -> Value {
        let rp_id = options["rpId"].as_str().unwrap();
        let auth = auth_data(rp_id, FLAG_USER_PRESENT | FLAG_USER_VERIFIED, count, None);
        let cd = client("webauthn.get", options["challenge"].as_str().unwrap(), PAGE);
        let mut signed = auth.clone();
        signed.extend_from_slice(&Sha256::digest(&cd));
        json!({
            "id": b64(id), "rawId": b64(id), "type": "public-key",
            "response": {
                "clientDataJSON": b64(&cd),
                "authenticatorData": b64(&auth),
                "signature": b64(&dev.sign(&signed)),
                "userHandle": b64(user_id.as_bytes()),
            },
        })
    }

    fn store_with_owner() -> (AuthStore, User) {
        let store = AuthStore::load(None).unwrap();
        let user = store.create_user("Sam", true).unwrap();
        (store, user)
    }

    const UP_UV: u8 = FLAG_USER_PRESENT | FLAG_USER_VERIFIED;

    #[test]
    fn every_kind_of_passkey_signs_in() {
        for (dev, id) in [(Device::ed(), b"ed-key".as_slice()), (Device::ec(), b"ec-key"), (Device::rsa(), b"rsa-key")]
        {
            let (store, user) = store_with_owner();
            let opts = store.passkey_add_start(&user.id, PAGE).unwrap();
            assert_eq!(opts["rp"]["id"], "home.tail1234.ts.net");
            let added = store.passkey_add_finish(&user.id, &made(&opts, &dev, id, PAGE, UP_UV), "Phone").unwrap();
            assert_eq!(added["name"], "Phone");
            assert_eq!(store.passkeys_of(&user.id).len(), 1);

            let client_id = format!("{PAGE}/");
            let opts = store.passkey_sign_in_start(&client_id).unwrap();
            let who = store.passkey_sign_in_finish(&client_id, &used(&opts, &dev, id, &user.id, 0)).unwrap();
            assert_eq!(who.id, user.id);
            // Its challenge is spent.
            assert_eq!(
                store.passkey_sign_in_finish(&client_id, &used(&opts, &dev, id, &user.id, 0)).unwrap_err(),
                PasskeyError::Invalid
            );
            assert!(store.passkeys_of(&user.id)[0]["last_used_at"].is_string());
        }
    }

    #[test]
    fn a_passkey_works_only_where_it_was_made() {
        let (store, user) = store_with_owner();
        let dev = Device::ed();
        let opts = store.passkey_add_start(&user.id, PAGE).unwrap();
        // Made at another site: refused.
        let e = store.passkey_add_finish(&user.id, &made(&opts, &dev, b"k", "https://evil.example", UP_UV), "x");
        assert!(e.unwrap_err().to_string().contains("different address"));
        let opts = store.passkey_add_start(&user.id, PAGE).unwrap();
        store.passkey_add_finish(&user.id, &made(&opts, &dev, b"k", PAGE, UP_UV), "Laptop").unwrap();

        // Signing in at another address the passkey wasn't made for.
        let other = "https://runewatt.local.example/";
        let opts = store.passkey_sign_in_start(other).unwrap();
        let mut answer = used(&opts, &dev, b"k", &user.id, 0);
        assert_eq!(store.passkey_sign_in_finish(other, &answer).unwrap_err(), PasskeyError::Invalid);

        // A forged signature.
        let client_id = format!("{PAGE}/");
        let opts = store.passkey_sign_in_start(&client_id).unwrap();
        answer = used(&opts, &Device::ed(), b"k", &user.id, 0);
        assert_eq!(store.passkey_sign_in_finish(&client_id, &answer).unwrap_err(), PasskeyError::Invalid);

        // The code goes only to the app that asked.
        let opts = store.passkey_sign_in_start(&client_id).unwrap();
        answer = used(&opts, &dev, b"k", &user.id, 0);
        assert_eq!(
            store.passkey_sign_in_finish("https://home.tail1234.ts.net:8443/", &answer).unwrap_err(),
            PasskeyError::Invalid
        );

        // An unknown passkey.
        let opts = store.passkey_sign_in_start(&client_id).unwrap();
        answer = used(&opts, &dev, b"gone", &user.id, 0);
        assert_eq!(store.passkey_sign_in_finish(&client_id, &answer).unwrap_err(), PasskeyError::Unknown);
    }

    #[test]
    fn the_device_must_check_its_you() {
        let (store, user) = store_with_owner();
        let opts = store.passkey_add_start(&user.id, PAGE).unwrap();
        let e = store.passkey_add_finish(&user.id, &made(&opts, &Device::ed(), b"k", PAGE, FLAG_USER_PRESENT), "x");
        assert!(e.unwrap_err().to_string().contains("fingerprint"));
    }

    #[test]
    fn copied_passkeys_and_turned_off_accounts_dont_sign_in() {
        let (store, user) = store_with_owner();
        let member = store.create_user("Jordan", false).unwrap();
        let dev = Device::ec();
        let opts = store.passkey_add_start(&member.id, PAGE).unwrap();
        store.passkey_add_finish(&member.id, &made(&opts, &dev, b"k", PAGE, UP_UV), "Key").unwrap();
        let client_id = format!("{PAGE}/");
        let sign_in = |count| {
            let opts = store.passkey_sign_in_start(&client_id).unwrap();
            store.passkey_sign_in_finish(&client_id, &used(&opts, &dev, b"k", &member.id, count))
        };
        sign_in(5).unwrap();
        assert_eq!(sign_in(5).unwrap_err(), PasskeyError::Invalid, "a counter that didn't go up");
        sign_in(6).unwrap();
        store.update_user(&user.id, &member.id, None, Some(false), None).unwrap();
        assert_eq!(sign_in(7).unwrap_err(), PasskeyError::Inactive);
    }

    #[test]
    fn passkeys_are_renamed_and_removed_by_their_owner_only() {
        let (store, user) = store_with_owner();
        let other = store.create_user("Jordan", false).unwrap();
        let opts = store.passkey_add_start(&user.id, PAGE).unwrap();
        let p = store.passkey_add_finish(&user.id, &made(&opts, &Device::ed(), b"k", PAGE, UP_UV), "Phone").unwrap();
        let id = p["id"].as_str().unwrap();
        // Someone else's start can't finish yours.
        let opts = store.passkey_add_start(&other.id, PAGE).unwrap();
        assert!(store.passkey_add_finish(&user.id, &made(&opts, &Device::ed(), b"k2", PAGE, UP_UV), "x").is_err());
        assert!(matches!(store.rename_passkey(&other.id, id, "Mine"), Err(TokenError::NotFound)));
        assert_eq!(store.rename_passkey(&user.id, id, "Work phone").unwrap()["name"], "Work phone");
        assert!(matches!(store.delete_passkey(&other.id, id), Err(TokenError::NotFound)));
        store.delete_passkey(&user.id, id).unwrap();
        assert!(store.passkeys_of(&user.id).is_empty());
    }

    #[test]
    fn addresses_passkeys_work_at() {
        assert_eq!(rp_id_for("https://Home.Example:8443/x").unwrap(), "home.example");
        assert_eq!(rp_id_for("http://localhost:9288").unwrap(), "localhost");
        assert!(rp_id_for("http://home.example").unwrap_err().to_string().contains("https"));
        assert!(rp_id_for("https://192.168.1.20:9288").unwrap_err().to_string().contains("IP address"));
        assert!(rp_id_for("https://[::1]:9288").unwrap_err().to_string().contains("IP address"));
        assert!(origin_matches("https://a.home.example", "home.example"));
        assert!(!origin_matches("https://evilhome.example", "home.example"));
        assert!(!origin_matches("http://home.example", "home.example"));
    }

    #[test]
    fn cbor_is_read_carefully() {
        // {1: 2, 3: -7, "a": h'0102', 4: [true, null]}
        let b = [0xa4, 0x01, 0x02, 0x03, 0x26, 0x61, b'a', 0x42, 1, 2, 0x04, 0x82, 0xf5, 0xf6];
        let (v, used) = cbor_decode(&b).unwrap();
        assert_eq!(used, b.len());
        let Cbor::Map(m) = v else { panic!() };
        assert_eq!(cbor_get(&m, 3), Some(&Cbor::Int(-7)));
        assert_eq!(cbor_get_text(&m, "a"), Some(&Cbor::Bytes(vec![1, 2])));
        // Truncated, too long, too deep, indefinite.
        assert!(cbor_decode(&b[..5]).is_none());
        assert!(cbor_decode(&[0x5a, 0xff, 0xff, 0xff, 0xff]).is_none());
        assert!(cbor_decode(&[0x81; 20]).is_none());
        assert!(cbor_decode(&[0x9f, 0xff]).is_none());
    }
}
