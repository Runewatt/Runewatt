//! HTTPS to one BMC. A Redfish session first (one login, its token reused, deleted at
//! shutdown), HTTP Basic when the service has no sessions. Only paths under `/redfish/` on the
//! address the user entered are ever requested: the host follows no redirects, so this does,
//! a few hops at most and only to another Redfish path on the same address.
use runewatt_plugin_sdk::lan::{TlsExt, Trust, tls};
use runewatt_plugin_sdk::prelude::*;
use runewatt_plugin_sdk::serde_json;
use runewatt_plugin_sdk::util::base64_encode;
use serde::{Deserialize, Serialize};

/// The longest any one request may take. BMCs are slow, but a hung one must not hold the
/// plugin past the host's deadlines.
const MAX_TIMEOUT_MS: u64 = 6_000;
/// A request isn't started with less time than this left in the current call.
const MIN_TIMEOUT_MS: u64 = 1_000;
/// Most redirects one request follows.
const MAX_REDIRECTS: usize = 3;

#[derive(Debug)]
pub enum Fail {
    /// The BMC refused the user name or password. Never retried on its own: BMCs lock an
    /// account after a few failed logins.
    Auth(String),
    /// Busy or rate limited (HTTP 429 or 503): try again later.
    Busy(String),
    /// Not reachable, or not over TLS with the trusted certificate.
    Down(String),
    /// Out of time in this host call: the step waits for the next one.
    Later(String),
    /// The BMC answered with an error.
    Other(String),
}

impl Fail {
    pub fn text(&self) -> &str {
        match self {
            Fail::Auth(s) | Fail::Busy(s) | Fail::Down(s) | Fail::Later(s) | Fail::Other(s) => s,
        }
    }
}

impl From<Fail> for Error {
    fn from(f: Fail) -> Self {
        Error::msg(f.text())
    }
}

pub type Res<T> = std::result::Result<T, Fail>;

/// A session kept across restarts, so a restart reuses it instead of using up the BMC's
/// few session slots.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
struct Saved {
    token: String,
    #[serde(default)]
    location: Option<String>,
    /// Whose session it is: one saved for another user isn't reused.
    #[serde(default)]
    user: String,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Auth {
    None,
    Session { token: String, location: Option<String> },
    Basic,
}

pub struct Client {
    pub host: String,
    origin: String,
    trust: Trust,
    user: String,
    pass: String,
    pub auth: Auth,
    /// The service root's `Links.Sessions`.
    pub sessions: String,
    /// What a Basic login is checked against (the Systems collection).
    pub check: String,
    /// Wall-clock time (ms) by which the current host call must be done.
    pub deadline_ms: u64,
}

fn storage_key(host: &str) -> String {
    format!("session:{host}")
}

/// The path of a link the BMC gave, if it is a Redfish path. Absolute links lose their
/// origin: requests only ever go to the configured address.
pub fn local_path(link: &str) -> Option<String> {
    let path = if link.starts_with('/') {
        link
    } else {
        let (_, rest) = link.split_once("://")?;
        &rest[rest.find('/')?..]
    };
    let ok = path.starts_with("/redfish/")
        && path.len() <= 512
        && !path.contains("..")
        && !path.contains('\\')
        && path.bytes().all(|b| b.is_ascii_graphic() && b != b'#');
    ok.then(|| path.to_string())
}

/// Where a redirect from `path` on `host` leads, as a path (with its query), if it stays on that
/// address over HTTPS and under `/redfish/`. `location` may be relative. None for another
/// host, port or scheme, or for anything with a user name in it.
pub fn redirect_path(host: &str, path: &str, location: &str) -> Option<String> {
    let base = url::Url::parse(&format!("https://{host}{path}")).ok()?;
    let to = base.join(location.trim()).ok()?;
    let same = to.scheme() == "https"
        && to.host_str() == base.host_str()
        && to.port_or_known_default() == base.port_or_known_default()
        && to.username().is_empty()
        && to.password().is_none();
    if !same {
        return None;
    }
    let target = match to.query() {
        Some(q) => format!("{}?{q}", to.path()),
        None => to.path().to_string(),
    };
    local_path(&target)
}

/// Whether a request answered with `status` is sent again to where it was redirected: any
/// redirect for a GET, and for anything else only those that keep the method and body (307,
/// 308), which the server answered without acting on.
pub fn follows(method: &str, status: u16) -> bool {
    match status {
        301..=303 => method == "GET",
        307 | 308 => true,
        _ => false,
    }
}

/// The text of a Redfish error body, if it has one.
pub fn redfish_message(body: &[u8]) -> Option<String> {
    let v: Value = serde_json::from_slice(body).ok()?;
    let e = v.get("error")?;
    let msg = e
        .get("@Message.ExtendedInfo")
        .and_then(Value::as_array)
        .and_then(|a| a.iter().find_map(|i| i.get("Message").and_then(Value::as_str)))
        .or_else(|| e.get("message").and_then(Value::as_str))?;
    Some(msg.chars().take(300).collect())
}

impl Client {
    pub fn new(host: &str, trust: Trust, user: &str, pass: &str) -> Self {
        let auth = storage::get_json::<Saved>(&storage_key(host))
            .ok()
            .flatten()
            .filter(|s| s.user == user)
            .map_or(Auth::None, |s| Auth::Session { token: s.token, location: s.location });
        Client {
            host: host.to_string(),
            origin: format!("https://{host}"),
            trust,
            user: user.to_string(),
            pass: pass.to_string(),
            auth,
            sessions: "/redfish/v1/SessionService/Sessions".into(),
            check: "/redfish/v1/Systems".into(),
            deadline_ms: 0,
        }
    }

    /// Gives the current host call `ms` milliseconds from now.
    pub fn budget(&mut self, ms: u64) {
        self.deadline_ms = timers::now_ms() + ms;
    }

    /// Sends a request, following same-address redirects (see [`follows`]).
    fn send(&self, method: &str, path: &str, body: Option<&Value>, with_auth: bool) -> Res<Response> {
        let mut at = path.to_string();
        for _ in 0..MAX_REDIRECTS {
            let r = self.send_once(method, &at, body, with_auth)?;
            if !follows(method, r.status) {
                return Ok(r);
            }
            let Some(location) = r.header("Location").map(str::to_string) else { return Ok(r) };
            match redirect_path(&self.host, &at, &location) {
                Some(next) => {
                    debug!("{}: {at} redirected (HTTP {}) to {next}", self.host, r.status);
                    at = next;
                }
                None => {
                    let shown: String = location.chars().filter(|c| !c.is_control()).take(200).collect();
                    return Err(Fail::Other(format!(
                        "{} redirected {path} to {shown}, which isn't a Redfish path on the same BMC; not followed",
                        self.host
                    )));
                }
            }
        }
        let r = self.send_once(method, &at, body, with_auth)?;
        if follows(method, r.status) {
            return Err(Fail::Other(format!("{} redirected {path} more than {MAX_REDIRECTS} times", self.host)));
        }
        Ok(r)
    }

    fn send_once(&self, method: &str, path: &str, body: Option<&Value>, with_auth: bool) -> Res<Response> {
        let left = self.deadline_ms.saturating_sub(timers::now_ms());
        if left < MIN_TIMEOUT_MS {
            return Err(Fail::Later(format!("{} is answering slowly; the rest waits for the next refresh", self.host)));
        }
        let mut r = Request::new(method, format!("{}{path}", self.origin))
            .header("Accept", "application/json")
            .header("OData-Version", "4.0")
            .timeout(Duration::from_millis(left.min(MAX_TIMEOUT_MS)));
        if with_auth {
            match &self.auth {
                Auth::Session { token, .. } => r = r.header("X-Auth-Token", token),
                Auth::Basic => {
                    let pair = format!("{}:{}", self.user, self.pass);
                    r = r.header("Authorization", format!("Basic {}", base64_encode(pair.as_bytes())));
                }
                Auth::None => {}
            }
        }
        if let Some(b) = body {
            r = r.json(b).map_err(|e| Fail::Other(e.to_string()))?;
        }
        r.send_lan_with(tls(self.trust.clone()).no_hostname()).map_err(|e| {
            let why = e.to_string();
            if why.contains("certificate") {
                Fail::Down(format!(
                    "{}'s certificate is not the one trusted for it ({why}). If the BMC got a new certificate, \
                     update the fingerprint or forget the old one in the plugin's network settings",
                    self.host
                ))
            } else if e.is_denied() {
                Fail::Down(format!("Runewatt may not reach {}: allow it in the plugin's network settings", self.host))
            } else {
                Fail::Down(format!("Cannot reach the BMC at {}: {why}", self.host))
            }
        })
    }

    fn status_fail(&self, r: &Response, what: &str, path: &str) -> Fail {
        let detail = redfish_message(&r.body).map(|m| format!(": {m}")).unwrap_or_default();
        let host = &self.host;
        match r.status {
            401 => Fail::Auth(format!("{host} refused the user name or password{detail}")),
            403 => Fail::Other(format!("The BMC user may not {what} ({path}) on {host}{detail}")),
            404 => Fail::Other(format!("{host} has no {path}{detail}")),
            429 | 503 => Fail::Busy(format!("{host} is busy (HTTP {}); trying again later", r.status)),
            s => Fail::Other(format!("{host} answered HTTP {s} to {path}{detail}")),
        }
    }

    /// Logs in: a new session, or Basic where the service has no session login.
    pub fn login(&mut self) -> Res<()> {
        self.forget();
        let body = json!({ "UserName": self.user, "Password": self.pass });
        let r = self.send("POST", &self.sessions.clone(), Some(&body), false)?;
        match r.status {
            200..=299 => {
                if let Some(token) = r.header("X-Auth-Token").filter(|t| !t.is_empty() && t.len() <= 4096) {
                    let location = r.header("Location").and_then(local_path).or_else(|| {
                        r.json::<Value>()
                            .ok()
                            .and_then(|v| v.get("@odata.id").and_then(Value::as_str).and_then(local_path))
                    });
                    let saved = Saved { token: token.to_string(), location, user: self.user.clone() };
                    let _ = storage::set_json(&storage_key(&self.host), &saved);
                    self.auth = Auth::Session { token: saved.token, location: saved.location };
                    return Ok(());
                }
            }
            401 | 403 => return Err(Fail::Auth(format!("{} refused the user name or password", self.host))),
            429 | 503 => return Err(self.status_fail(&r, "log in", &self.sessions)),
            _ => {}
        }
        // No session service (or no token from it): Basic on every request instead.
        self.auth = Auth::Basic;
        let r = self.send("GET", &self.check.clone(), None, true)?;
        if r.ok() {
            return Ok(());
        }
        self.auth = Auth::None;
        Err(self.status_fail(&r, "log in", &self.check))
    }

    /// GETs a resource the BMC serves without a login (the service root).
    pub fn get_open(&mut self, path: &str) -> Res<Value> {
        let r = self.send("GET", path, None, false)?;
        if !r.ok() {
            return Err(self.status_fail(&r, "read", path));
        }
        r.json().map_err(|_| Fail::Other(format!("{} does not answer like a Redfish service at {path}", self.host)))
    }

    /// GETs a Redfish resource, logging in (again) once if the BMC asks for it.
    pub fn get(&mut self, path: &str) -> Res<Value> {
        let r = self.authorized("GET", path, None, "read")?;
        r.json().map_err(|_| Fail::Other(format!("{} sent something other than JSON for {path}", self.host)))
    }

    /// POSTs an action. Only a 401 (the request was refused before it did anything) is sent
    /// again, after logging in; nothing else is ever retried.
    pub fn post(&mut self, path: &str, body: &Value) -> Res<Response> {
        self.authorized("POST", path, Some(body), "do that")
    }

    fn authorized(&mut self, method: &str, path: &str, body: Option<&Value>, what: &str) -> Res<Response> {
        let fresh = self.auth == Auth::None;
        if fresh {
            self.login()?;
        }
        let mut r = self.send(method, path, body, true)?;
        if r.status == 401 && !fresh {
            // The session expired or the BMC was restarted.
            self.login()?;
            r = self.send(method, path, body, true)?;
        }
        if r.ok() { Ok(r) } else { Err(self.status_fail(&r, what, path)) }
    }

    /// Ends the session, if there is one, so it doesn't hold one of the BMC's few slots.
    pub fn logout(&mut self) {
        if let Auth::Session { location: Some(loc), .. } = &self.auth {
            let loc = loc.clone();
            self.budget(4_000);
            match self.send("DELETE", &loc, None, true) {
                Ok(r) if r.ok() || matches!(r.status, 401 | 404) => {
                    let _ = storage::delete(&storage_key(&self.host));
                }
                // Unreachable: the next start reuses the token instead.
                _ => return,
            }
        }
        self.auth = Auth::None;
    }

    /// Drops the current login without telling the BMC (it was already refused).
    pub fn forget(&mut self) {
        if self.auth != Auth::None {
            let _ = storage::delete(&storage_key(&self.host));
        }
        self.auth = Auth::None;
    }

    pub fn auth_kind(&self) -> &'static str {
        match self.auth {
            Auth::Session { .. } => "session",
            Auth::Basic => "basic",
            Auth::None => "none",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redirects_stay_on_the_bmc_under_redfish() {
        let h = "192.168.0.127";
        let from = "/redfish/v1/Systems?$expand=.($levels=1)";
        assert_eq!(redirect_path(h, from, "/redfish/v1/Systems/").as_deref(), Some("/redfish/v1/Systems/"));
        assert_eq!(
            redirect_path(h, from, "https://192.168.0.127/redfish/v1/Systems/?$expand=.($levels=1)").as_deref(),
            Some("/redfish/v1/Systems/?$expand=.($levels=1)")
        );
        assert_eq!(
            redirect_path(h, "/redfish/v1/Systems", "Systems/1").as_deref(),
            Some("/redfish/v1/Systems/1"),
            "relative to the path it came from"
        );
        assert_eq!(
            redirect_path("bmc.lan:8443", "/redfish/v1/", "https://BMC.lan:8443/redfish/v1/x").as_deref(),
            Some("/redfish/v1/x")
        );
        for away in [
            "https://10.0.0.9/redfish/v1/Systems/",
            "https://192.168.0.127:8443/redfish/v1/Systems/",
            "http://192.168.0.127/redfish/v1/Systems/",
            "https://user@192.168.0.127/redfish/v1/Systems/",
            "//evil.example/redfish/v1/",
            "/login.html",
            "/redfish/../cgi/login.cgi",
        ] {
            assert_eq!(redirect_path(h, from, away), None, "{away}");
        }
    }

    #[test]
    fn only_safe_redirects_are_followed() {
        assert!(follows("GET", 301) && follows("GET", 302) && follows("GET", 307) && follows("GET", 308));
        assert!(!follows("POST", 301) && !follows("POST", 302) && !follows("POST", 303));
        assert!(follows("POST", 307) && follows("DELETE", 308));
        assert!(!follows("GET", 200) && !follows("GET", 304) && !follows("GET", 404));
    }

    #[test]
    fn local_paths_drop_origins_and_refuse_escapes() {
        assert_eq!(local_path("https://other/redfish/v1/Systems/1").as_deref(), Some("/redfish/v1/Systems/1"));
        assert_eq!(
            local_path("/redfish/v1/Systems?$expand=.($levels=1)").as_deref(),
            Some("/redfish/v1/Systems?$expand=.($levels=1)")
        );
        assert_eq!(local_path("/redfish/v1/../x"), None);
        assert_eq!(local_path("/api/v1"), None);
    }

    #[test]
    fn redfish_error_messages_are_read() {
        let body = br#"{"error":{"code":"Base.1.0.GeneralError","message":"m","@Message.ExtendedInfo":[{"Message":"Bad expand."}]}}"#;
        assert_eq!(redfish_message(body).as_deref(), Some("Bad expand."));
        assert_eq!(redfish_message(b"<html>"), None);
    }
}
