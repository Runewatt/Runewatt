use runewatt_plugin_sdk::serde_json;
use runewatt_plugin_sdk::{
    http::{Request, Response},
    prelude::*,
};
use std::{cell::Cell, time::Instant};
pub struct Api {
    pub base: String,
    pub token: String,
    pub transport: fn(Request) -> Result<Response>,
    retry_at: Cell<u64>,
}
impl Api {
    pub fn new(base: String, token: String, transport: fn(Request) -> Result<Response>) -> Self {
        Self { base, token, transport, retry_at: Cell::new(0) }
    }
    pub fn request(&self, method: &str, path: &str, body: Option<&Value>, deadline: Instant) -> Result<(u16, Value)> {
        self.raw(method, path, body, deadline, true)
    }
    fn raw(
        &self,
        method: &str,
        path: &str,
        body: Option<&Value>,
        deadline: Instant,
        authenticated: bool,
    ) -> Result<(u16, Value)> {
        if timers::now_ms() < self.retry_at.get() {
            return Err(Error::unavailable(
                "Matrix is rate limited (429); wait before trying again; no message was sent",
            ));
        }
        let remaining = deadline.saturating_duration_since(Instant::now()).min(Duration::from_secs(8));
        if remaining.is_zero() {
            return Err(Error::unavailable("Matrix request timed out; delivery is unconfirmed"));
        }
        let url = format!("{}/_matrix/client/v3{path}", self.base);
        let request = match method {
            "GET" => Request::get(url),
            "POST" => Request::post(url),
            "PUT" => Request::put(url),
            _ => unreachable!(),
        };
        let mut request = request.timeout(remaining);
        if authenticated {
            request = request.bearer(&self.token);
        }
        if let Some(body) = body {
            request = request.json(body)?;
        }
        let response = (self.transport)(request).map_err(|_| {
            Error::unavailable(
                "Matrix request failed. Check network access and plugin permissions; delivery is unconfirmed",
            )
        })?;
        if response.body.len() > 512 * 1024 {
            return Err(Error::unavailable("Matrix response exceeded the size limit; no further message was sent"));
        }
        let value: Value = serde_json::from_slice(&response.body).unwrap_or(Value::Null);
        if response.status == 429 {
            let delay = value["retry_after_ms"].as_u64().unwrap_or(60_000).clamp(1000, 300_000);
            self.retry_at.set(timers::now_ms().saturating_add(delay));
            return Err(Error::unavailable("Matrix is rate limited (429); try again later; no message was sent"));
        }
        Ok((response.status, value))
    }
    pub fn json(&self, method: &str, path: &str, body: Option<&Value>, deadline: Instant) -> Result<Value> {
        let (status, value) = self.request(method, path, body, deadline)?;
        Self::success(status, value)
    }
    pub fn public_json(&self, method: &str, path: &str, body: Option<&Value>, deadline: Instant) -> Result<Value> {
        let (status, value) = self.raw(method, path, body, deadline, false)?;
        if matches!(status, 401 | 403) {
            return Err(Error::invalid(format!(
                "Matrix sign-in was rejected ({status}). Check the username and password; nothing was stored"
            )));
        }
        Self::success(status, value)
    }
    fn success(status: u16, value: Value) -> Result<Value> {
        if !(200..300).contains(&status) {
            return Err(if matches!(status, 401 | 403) {
                Error::invalid(format!(
                    "Matrix refused the request ({status}). Check the access token and room membership; no message was sent"
                ))
            } else {
                Error::unavailable(format!(
                    "Matrix refused the request ({status}); delivery is unconfirmed. No automatic retry was made"
                ))
            });
        }
        if !value.is_object() {
            return Err(Error::unavailable("Matrix returned an unreadable response; delivery is unconfirmed"));
        }
        Ok(value)
    }
}
pub fn enc(s: &str) -> String {
    runewatt_plugin_sdk::util::percent_encode(s)
}
pub fn txn() -> Result<String> {
    let mut bytes = [0; 16];
    getrandom::fill(&mut bytes).map_err(|_| Error::msg("Could not create a transaction ID; no message was sent"))?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}
pub fn deadline() -> Instant {
    Instant::now() + Duration::from_secs(15)
}
