//! Browser-bound, live-admin grants for the sandboxed radio frontends.
use axum::http::{HeaderMap, Method, header};
use parking_lot::Mutex;
use runewatt_api::auth::AuthStore;
use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

pub const COOKIE: &str = "__Secure-runewatt-radio";
pub const CSRF: &str = "x-runewatt-radio";

pub struct Grant {
    pub token_id: String,
    pub radio: String,
    pub cookie: String,
    pub csrf: String,
    pub expires: Instant,
}

#[derive(Default)]
pub struct Access(pub Mutex<HashMap<String, Grant>>);

pub fn random() -> String {
    use rand::RngCore;
    let mut bytes = [0; 24];
    rand::rngs::OsRng.fill_bytes(&mut bytes);
    hex::encode(bytes)
}

impl Access {
    pub fn issue(&self, ticket: &str, radio: &str, token_id: &str) -> String {
        let cookie = random();
        let mut grants = self.0.lock();
        grants.retain(|_, g| g.expires > Instant::now());
        // Bound memory independently of the radio process's own ticket limit.
        if grants.len() >= 64
            && let Some(oldest) = grants.iter().min_by_key(|(_, g)| g.expires).map(|(k, _)| k.clone())
        {
            grants.remove(&oldest);
        }
        grants.insert(
            ticket.into(),
            Grant {
                token_id: token_id.into(),
                radio: radio.into(),
                cookie: cookie.clone(),
                csrf: random(),
                expires: Instant::now() + Duration::from_secs(8 * 3600),
            },
        );
        format!(
            "{COOKIE}={cookie}; Path=/api/radios/{radio}/ui/{ticket}/; HttpOnly; Secure; SameSite=None; Max-Age=28800"
        )
    }

    pub fn revoke(&self, token_id: &str) {
        self.0.lock().retain(|_, g| g.token_id != token_id);
    }

    /// The cookie's proof, where `cookie` is this link's and its admin's sign-in still holds.
    #[cfg(test)]
    pub fn valid(&self, auth: &AuthStore, radio: &str, ticket: &str, cookie: &str) -> Option<String> {
        self.check(auth, radio, ticket, cookie).filter(|c| c.cookie).map(|c| c.csrf)
    }

    /// The link's grant, while it lasts and its admin's sign-in still holds, and whether
    /// `cookie` is its cookie. A sandboxed page's own requests often come without the cookie:
    /// browsers that keep cookies from other sites' pages count its origin as one of those,
    /// and scripts it loads on demand are fetched without credentials. So the page's proof
    /// stands in for the cookie, and its static files need neither ([`permitted`]).
    pub fn check(&self, auth: &AuthStore, radio: &str, ticket: &str, cookie: &str) -> Option<Check> {
        let grants = self.0.lock();
        let g = grants.get(ticket)?;
        if g.radio != radio || g.expires <= Instant::now() {
            return None;
        }
        auth.principal_by_token_id(&g.token_id).filter(runewatt_api::auth::Principal::is_admin)?;
        Some(Check { csrf: g.csrf.clone(), cookie: crate::radio_ui::same(g.cookie.as_bytes(), cookie.as_bytes()) })
    }
}

/// A link's live grant, as a request finds it.
pub struct Check {
    /// The page's proof.
    pub csrf: String,
    /// The request carries the grant's cookie.
    pub cookie: bool,
}

/// The request carries the page's proof: in a header, or (websockets) a subprotocol.
pub fn proved(headers: &HeaderMap, csrf: &str) -> bool {
    if headers.get(CSRF).is_some_and(|v| crate::radio_ui::same(v.as_bytes(), csrf.as_bytes())) {
        return true;
    }
    let protocol = format!("runewatt-radio.{csrf}");
    headers
        .get(header::SEC_WEBSOCKET_PROTOCOL)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.split(',').any(|p| p.trim() == protocol))
}

pub fn cookie(headers: &HeaderMap) -> String {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .find_map(|v| v.trim().strip_prefix(&format!("{COOKIE}=")))
        .unwrap_or_default()
        .to_owned()
}

/// Opaque sandbox origins cannot use SameSite cookies. A second, in-memory proof protects
/// API calls from other sites' null-origin sandboxes, and it's only in the page a cookie gets.
/// Without it: the page itself, with the cookie, and the program's static files (scripts,
/// styles, pictures, fonts: the same for everyone who installs it) to any live link. fetch()
/// cannot forge Sec-Fetch-Dest.
pub fn permitted(method: &Method, headers: &HeaderMap, path: &str, csrf: &str, cookie: bool) -> bool {
    if proved(headers, csrf) {
        return true;
    }
    if method != Method::GET {
        return false;
    }
    let dest = headers.get("sec-fetch-dest").and_then(|v| v.to_str().ok()).unwrap_or_default();
    if matches!(dest, "document" | "iframe") {
        return cookie;
    }
    // Never exempt an API endpoint merely because another site embeds it as an image/script.
    matches!(dest, "script" | "style" | "image" | "font")
        && [
            ".js", ".mjs", ".css", ".png", ".jpg", ".jpeg", ".webp", ".gif", ".svg", ".ico", ".woff", ".woff2", ".ttf",
            ".otf",
        ]
        .iter()
        .any(|extension| path.ends_with(extension))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn copied_urls_revocation_demotion_and_logout_fail_closed() {
        let auth = AuthStore::load(None).unwrap();
        let owner = auth.create_user("owner", true).unwrap();
        let admin = auth.create_user("admin", true).unwrap();
        let (token, _) = auth.create_token(&admin.id, "browser").unwrap();
        let access = Access::default();
        let cookie_header = access.issue("ticket", "zigbee", &token.id);
        assert!(cookie_header.contains("HttpOnly; Secure; SameSite=None"));
        let secret = access.0.lock()["ticket"].cookie.clone();
        assert!(access.valid(&auth, "zigbee", "ticket", "").is_none());
        assert!(access.valid(&auth, "zwave", "ticket", &secret).is_none());
        assert!(access.valid(&auth, "zigbee", "ticket", &secret).is_some());
        access.revoke(&token.id);
        assert!(access.valid(&auth, "zigbee", "ticket", &secret).is_none());
        access.issue("ticket", "zigbee", &token.id);
        let secret = access.0.lock()["ticket"].cookie.clone();
        auth.update_user(&owner.id, &admin.id, None, None, Some(false)).unwrap();
        assert!(access.valid(&auth, "zigbee", "ticket", &secret).is_none());
        auth.update_user(&owner.id, &admin.id, None, None, Some(true)).unwrap();
        auth.revoke(&token.id).unwrap();
        assert!(access.valid(&auth, "zigbee", "ticket", &secret).is_none());
    }

    #[test]
    fn null_origin_alone_cannot_authorize_api_requests() {
        let mut h = HeaderMap::new();
        h.insert(header::ORIGIN, "null".parse().unwrap());
        h.insert("sec-fetch-dest", "empty".parse().unwrap());
        for cookie in [true, false] {
            assert!(!permitted(&Method::GET, &h, "/api/command", "proof", cookie));
            assert!(!permitted(&Method::POST, &h, "/api/command", "proof", cookie));
        }
        h.insert(CSRF, "wrong".parse().unwrap());
        assert!(!permitted(&Method::POST, &h, "/api/command", "proof", true));
        // The proof alone will do: the page's own calls, from a browser that keeps the cookie
        // from it.
        h.insert(CSRF, "proof".parse().unwrap());
        assert!(permitted(&Method::POST, &h, "/api/command", "proof", false));
        h.remove(CSRF);
        h.insert(header::SEC_WEBSOCKET_PROTOCOL, "runewatt-radio.proof".parse().unwrap());
        assert!(permitted(&Method::GET, &h, "/api/command", "proof", false));
        h.remove(header::SEC_WEBSOCKET_PROTOCOL);
        h.insert("sec-fetch-dest", "image".parse().unwrap());
        assert!(!permitted(&Method::GET, &h, "/api/command", "proof", true));
        // Static files load without the cookie (scripts loaded on demand come without it).
        assert!(permitted(&Method::GET, &h, "/assets/logo.png", "proof", false));
        h.insert("sec-fetch-dest", "script".parse().unwrap());
        assert!(permitted(&Method::GET, &h, "/assets/HomePage-B7KgDGKA.js", "proof", false));
        assert!(!permitted(&Method::POST, &h, "/assets/HomePage-B7KgDGKA.js", "proof", false));
        // The page itself, where the proof is, only with the cookie.
        h.insert("sec-fetch-dest", "document".parse().unwrap());
        assert!(permitted(&Method::GET, &h, "/api/command", "proof", true));
        assert!(!permitted(&Method::GET, &h, "/", "proof", false));
        assert!(!permitted(&Method::POST, &h, "/api/command", "proof", true));
    }

    #[test]
    fn a_grant_holds_without_its_cookie_but_says_so() {
        let auth = AuthStore::load(None).unwrap();
        let admin = auth.create_user("admin", true).unwrap();
        let (token, _) = auth.create_token(&admin.id, "browser").unwrap();
        let access = Access::default();
        access.issue("ticket", "zigbee", &token.id);
        let secret = access.0.lock()["ticket"].cookie.clone();
        assert!(access.check(&auth, "zigbee", "ticket", &secret).unwrap().cookie);
        let bare = access.check(&auth, "zigbee", "ticket", "").unwrap();
        assert!(!bare.cookie && bare.csrf == access.0.lock()["ticket"].csrf);
        assert!(access.check(&auth, "zigbee", "other", "").is_none());
        assert!(access.check(&auth, "zwave", "ticket", &secret).is_none());
        auth.revoke(&token.id).unwrap();
        assert!(access.check(&auth, "zigbee", "ticket", "").is_none());
    }
}
