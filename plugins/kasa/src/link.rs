//! Talking to one device: IOT JSON framed on TCP 9999, or JSON in KLAP-encrypted HTTP POSTs.

use runewatt_kasa::{self as kasa, Session, Transport};
use runewatt_plugin_sdk::http::Request;
use runewatt_plugin_sdk::lan::{TcpConn, Trust};
use runewatt_plugin_sdk::prelude::*;
use runewatt_plugin_sdk::serde_json;

const IO: Duration = Duration::from_secs(5);

/// The TP-Link account a KLAP device may want.
#[derive(Clone, Default)]
pub struct Account {
    pub email: String,
    pub password: String,
}

/// Why a KLAP device turned the handshake down: the account isn't the one it was set up with.
pub const NEEDS_ACCOUNT: &str =
    "wants the TP-Link account it was set up with: enter that account's email and password in the plugin's settings";

pub struct Link {
    pub host: String,
    pub transport: Transport,
    klap: Option<(Session, String)>,
}

impl Link {
    pub fn new(host: &str, transport: Transport) -> Self {
        Link { host: host.to_string(), transport, klap: None }
    }

    /// Send one JSON request and return the JSON answer.
    pub fn ask(&mut self, req: &Value, account: &Account) -> Result<Value> {
        match self.transport.clone() {
            Transport::Xor => self.ask_xor(req),
            Transport::Klap { version, port } => {
                let had_session = self.klap.is_some();
                match self.ask_klap(req, version, port, account) {
                    // The session may have expired (a day) or the device restarted: once more, fresh.
                    Err(_) if had_session => self.ask_klap(req, version, port, account),
                    r => r,
                }
            }
            Transport::Other(name) => Err(Error::unsupported(format!(
                "this device speaks TP-Link's older {name} handshake, which isn't supported yet"
            ))),
        }
    }

    fn ask_xor(&self, req: &Value) -> Result<Value> {
        let conn = TcpConn::connect(&self.host, kasa::IOT_PORT, IO)?;
        conn.write(&kasa::frame(req.to_string().as_bytes()))?;
        let header = conn.read_exact(4, IO)?;
        let len = kasa::frame_len(&header).ok_or_else(|| Error::msg(format!("{}: answer too long", self.host)))?;
        let body = conn.read_exact(len, IO)?;
        serde_json::from_slice(&kasa::xor_decrypt(&body))
            .map_err(|e| Error::msg(format!("{}: bad answer: {e}", self.host)))
    }

    fn url(&self, port: u16, path: &str) -> String {
        if port == 80 { format!("http://{}{path}", self.host) } else { format!("http://{}:{port}{path}", self.host) }
    }

    fn handshake(&self, version: u8, port: u16, account: &Account) -> Result<(Session, String)> {
        let mut local = [0u8; 16];
        getrandom::fill(&mut local).map_err(|e| Error::msg(format!("random: {e}")))?;
        let r = Request::post(self.url(port, "/app/handshake1"))
            .body(local.to_vec())
            .timeout(IO)
            .send_lan(Trust::PublicRoots)?;
        if r.status != 200 || r.body.len() < 48 {
            bail!("{}: the handshake was refused ({})", self.host, r.status);
        }
        let (remote, proof) = (&r.body[..16], &r.body[16..48]);
        let cookie = r
            .header("set-cookie")
            .and_then(kasa::session_cookie)
            .ok_or_else(|| Error::msg(format!("{}: no session in the handshake", self.host)))?;
        let auth = kasa::account_for(version, &local, remote, proof, account.email.trim(), &account.password)
            .ok_or_else(|| Error::msg(NEEDS_ACCOUNT))?;
        let r = Request::post(self.url(port, "/app/handshake2"))
            .header("Cookie", &cookie)
            .body(kasa::client_proof(version, &local, remote, &auth).to_vec())
            .timeout(IO)
            .send_lan(Trust::PublicRoots)?;
        if r.status != 200 {
            bail!("{}: the second handshake step was refused ({})", self.host, r.status);
        }
        Ok((Session::new(&local, remote, &auth), cookie))
    }

    fn ask_klap(&mut self, req: &Value, version: u8, port: u16, account: &Account) -> Result<Value> {
        if self.klap.is_none() {
            self.klap = Some(self.handshake(version, port, account)?);
        }
        let (session, cookie) = self.klap.as_mut().expect("session");
        let (seq, body) = session.encrypt(req.to_string().as_bytes());
        let cookie = cookie.clone();
        let r = Request::post(self.url(port, "/app/request"))
            .query("seq", seq.to_string())
            .header("Cookie", cookie)
            .body(body)
            .timeout(IO)
            .send_lan(Trust::PublicRoots);
        let r = match r {
            Ok(r) if r.status == 200 => r,
            Ok(r) => {
                self.klap = None;
                bail!("{}: answered {}", self.host, r.status);
            }
            Err(e) => {
                self.klap = None;
                return Err(e);
            }
        };
        let plain = self.klap.as_ref().and_then(|(s, _)| s.decrypt(seq, &r.body));
        let Some(plain) = plain else {
            self.klap = None;
            bail!("{}: couldn't read its answer", self.host);
        };
        serde_json::from_slice(&plain).map_err(|e| Error::msg(format!("{}: bad answer: {e}", self.host)))
    }

    /// A SMART request's `result`, or why it failed.
    pub fn smart(&mut self, req: &Value, account: &Account) -> Result<Value> {
        let v = self.ask(req, account)?;
        match v.get("error_code").and_then(Value::as_i64).unwrap_or(0) {
            0 => Ok(v.get("result").cloned().unwrap_or(Value::Null)),
            code => {
                let method = req.get("method").and_then(Value::as_str).unwrap_or("request");
                Err(Error::msg(format!("{}: {method} failed (error {code})", self.host)))
            }
        }
    }
}
