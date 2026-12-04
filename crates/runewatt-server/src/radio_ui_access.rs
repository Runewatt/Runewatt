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

    pub fn valid(&self, auth: &AuthStore, radio: &str, ticket: &str, cookie: &str) -> Option<String> {
        let grants = self.0.lock();
        let g = grants.get(ticket)?;
        if g.radio != radio
            || g.expires <= Instant::now()
            || !crate::radio_ui::same(g.cookie.as_bytes(), cookie.as_bytes())
        {
            return None;
        }
        auth.principal_by_token_id(&g.token_id).filter(runewatt_api::auth::Principal::is_admin)?;
        Some(g.csrf.clone())
    }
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
/// API calls from other sites' null-origin sandboxes. Only navigations and browser-loaded
/// static resources can omit it; fetch() cannot forge Sec-Fetch-Dest.
pub fn permitted(method: &Method, headers: &HeaderMap, path: &str, csrf: &str) -> bool {
    if headers.get(CSRF).is_some_and(|v| crate::radio_ui::same(v.as_bytes(), csrf.as_bytes())) {
        return true;
    }
    let protocol = format!("runewatt-radio.{csrf}");
    if headers
        .get(header::SEC_WEBSOCKET_PROTOCOL)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.split(',').any(|p| p.trim() == protocol))
    {
        return true;
    }
    if method != Method::GET {
        return false;
    }
    let dest = headers.get("sec-fetch-dest").and_then(|v| v.to_str().ok()).unwrap_or_default();
    if matches!(dest, "document" | "iframe") {
        return true;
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
        assert!(!permitted(&Method::GET, &h, "/api/command", "proof"));
        assert!(!permitted(&Method::POST, &h, "/api/command", "proof"));
        h.insert(CSRF, "wrong".parse().unwrap());
        assert!(!permitted(&Method::POST, &h, "/api/command", "proof"));
        h.insert(CSRF, "proof".parse().unwrap());
        assert!(permitted(&Method::POST, &h, "/api/command", "proof"));
        h.remove(CSRF);
        h.insert(header::SEC_WEBSOCKET_PROTOCOL, "runewatt-radio.proof".parse().unwrap());
        assert!(permitted(&Method::GET, &h, "/api/command", "proof"));
        h.remove(header::SEC_WEBSOCKET_PROTOCOL);
        h.insert("sec-fetch-dest", "image".parse().unwrap());
        assert!(!permitted(&Method::GET, &h, "/api/command", "proof"));
        assert!(permitted(&Method::GET, &h, "/assets/logo.png", "proof"));
        h.insert("sec-fetch-dest", "document".parse().unwrap());
        assert!(permitted(&Method::GET, &h, "/api/command", "proof"));
        assert!(!permitted(&Method::POST, &h, "/api/command", "proof"));
    }
}
