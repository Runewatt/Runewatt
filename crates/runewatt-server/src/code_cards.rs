//! Code cards (docs/code-cards.md): dashboard cards written in JavaScript, kept on their own in
//! `.storage/runewatt.code_cards` and placed on dashboards by id.
//!
//! Each card declares what it reads and calls, and `runewatt-pkg::code_card` checks it. Only an
//! admin writes cards: a card's code runs on everyone's dashboards that show it, within what
//! each viewer may do. Reading them takes `dashboards:read`, like the dashboards they're on.
//!
//! A card runs with a token of its own (`runewatt/code_cards/token`): what it declares and the
//! viewer may do, both, for an hour at most. runewatt-api's `card` module fences it.
//!
//! It runs in [`frame_routes`]: a page in a sandboxed frame, in an origin of its own, whose shim
//! (`code_card_shim.js`) starts the card's code in a worker without the network.

use axum::http::{HeaderValue, header};
use axum::response::IntoResponse;
use parking_lot::Mutex;
use runewatt_api::ext::{WsCommandSpec, WsError, WsExtension, WsFuture, WsRequest};
use runewatt_api::routes::RouteSpec;
use runewatt_api::scope::Need;
use runewatt_core::storage::Store;
use runewatt_pkg::code_card::validate_code_card;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;
use std::sync::LazyLock;

const STORE_KEY: &str = "runewatt.code_cards";
/// Most code cards a home keeps.
pub const MAX_CARDS: usize = 100;

pub struct CodeCards {
    store: Option<Store>,
    cards: Mutex<BTreeMap<String, Value>>,
}

impl CodeCards {
    /// Read the cards kept in `config_dir`. Cards that no longer pass the check are left out
    /// (and logged), so a stricter rule in a later version never runs an old card past it.
    pub fn load(config_dir: Option<&Path>) -> Arc<Self> {
        let store = Store::new(config_dir, STORE_KEY, 1, 1);
        let saved: BTreeMap<String, Value> = match store.as_ref().map(Store::load_or_default) {
            Some(Ok(v)) => v,
            Some(Err(e)) => {
                tracing::warn!("code cards unreadable, starting over: {e}");
                BTreeMap::new()
            }
            None => BTreeMap::new(),
        };
        let cards = saved
            .into_iter()
            .filter_map(|(id, card)| match validate_code_card(&card) {
                Ok(card) if card["id"] == id.as_str() => Some((id, card)),
                Ok(_) => None,
                Err(e) => {
                    tracing::warn!(card = %id, "a saved code card no longer passes the check, left out: {}", e.join("; "));
                    None
                }
            })
            .collect();
        Arc::new(Self { store, cards: Mutex::new(cards) })
    }

    pub fn list(&self) -> Vec<Value> {
        self.cards.lock().values().cloned().collect()
    }

    pub fn get(&self, id: &str) -> Option<Value> {
        self.cards.lock().get(id).cloned()
    }

    /// Check and keep `card`, replacing one with the same id. Answers what was kept.
    pub fn save(&self, card: &Value) -> Result<Value, WsError> {
        let card = validate_code_card(card).map_err(|e| WsError::invalid(e.join("; ")))?;
        let id = card["id"].as_str().unwrap_or_default().to_owned();
        let mut cards = self.cards.lock();
        if !cards.contains_key(&id) && cards.len() >= MAX_CARDS {
            return Err(WsError::invalid(format!("a home keeps at most {MAX_CARDS} code cards")));
        }
        let mut next = cards.clone();
        next.insert(id, card.clone());
        self.write(&next)?;
        *cards = next;
        Ok(card)
    }

    /// Forget a card. Answers whether there was one.
    pub fn delete(&self, id: &str) -> Result<bool, WsError> {
        let mut cards = self.cards.lock();
        if !cards.contains_key(id) {
            return Ok(false);
        }
        let mut next = cards.clone();
        next.remove(id);
        self.write(&next)?;
        *cards = next;
        Ok(true)
    }

    fn write(&self, cards: &BTreeMap<String, Value>) -> Result<(), WsError> {
        match &self.store {
            Some(s) => s.save(cards).map_err(|e| WsError::new("unknown_error", format!("couldn't save: {e}"))),
            None => Ok(()),
        }
    }
}

pub struct CodeCardsExt {
    pub cards: Arc<CodeCards>,
    pub auth: Arc<runewatt_api::auth::AuthStore>,
    /// Settings › Server › Code cards: no card runs while it's off.
    pub settings: Arc<crate::settings::Settings>,
}

impl CodeCardsExt {
    /// A token for `card_id`, shown to the caller (docs/code-cards.md).
    fn token(&self, req: &WsRequest) -> Result<Value, WsError> {
        not_a_link(req)?;
        if !self.settings.effective().code_cards {
            return Err(WsError::new("not_allowed", "Code cards are off: Settings › Server › Code cards"));
        }
        let id = card_id(req)?;
        let card = self.cards.get(&id).ok_or_else(|| WsError::not_found("No such code card"))?;
        let strings = |k: &str| -> Vec<String> {
            card[k]
                .as_array()
                .map(|a| a.iter().filter_map(Value::as_str).map(str::to_owned).collect())
                .unwrap_or_default()
        };
        let scopes = runewatt_api::card::card_scopes(&req.scopes, &strings("reads"), &strings("calls"));
        let (rec, token) = self.auth.mint_card(&req.principal, &id, scopes).map_err(|e| match e {
            runewatt_api::auth::TokenError::NotAllowed(m) => WsError::new("unauthorized", m),
            e => WsError::new("unknown_error", e.to_string()),
        })?;
        // Saving, deleting or turning code cards off revokes tokens; one minted from what was
        // read just before that mustn't survive it.
        if self.cards.get(&id).as_ref() != Some(&card) || !self.settings.effective().code_cards {
            let _ = self.auth.revoke(&rec.id);
            return Err(WsError::new("not_allowed", "This code card just changed: try again"));
        }
        Ok(json!({
            "token": token,
            "expires_at": rec.expires_at.map(|t| runewatt_core::time::isoformat(&t)),
            "scopes": rec.scopes,
        }))
    }
}

/// Revoke one card's tokens (`Some(id)`) or every card's. A failure to save is logged: the
/// tokens still run out within the hour.
pub fn revoke(auth: &runewatt_api::auth::AuthStore, card_id: Option<&str>) {
    match auth.revoke_cards(card_id) {
        Ok(0) => {}
        Ok(n) => tracing::info!(card = ?card_id, tokens = n, "code card tokens revoked"),
        Err(e) => tracing::warn!(card = ?card_id, "couldn't revoke code card tokens: {e}"),
    }
}

/// Whether a token sees a card: one that reads nothing, or one it may read some of what the
/// card reads. A card about entities the token can't read would show it nothing, so its source
/// and what it reads stay hidden too.
fn visible(scopes: &runewatt_api::scope::ScopeSet, card: &Value) -> bool {
    let reads: Vec<String> = card["reads"]
        .as_array()
        .map(|a| a.iter().filter_map(Value::as_str).map(str::to_owned).collect())
        .unwrap_or_default();
    reads.is_empty()
        || scopes.reads_all_entities()
        || runewatt_api::card::card_scopes(scopes, &reads, &[]).iter().any(|s| s.starts_with("states:read:"))
}

/// Code cards don't run on share links (docs/code-cards.md), so a link doesn't read them.
fn not_a_link(req: &WsRequest) -> Result<(), WsError> {
    if req.scopes.share().is_some() { Err(WsError::unauthorized()) } else { Ok(()) }
}

fn card_id(req: &WsRequest) -> Result<String, WsError> {
    req.str("card_id").map(str::to_owned).ok_or_else(|| WsError::invalid("card_id is required"))
}

impl WsExtension for CodeCardsExt {
    fn commands(&self) -> Vec<WsCommandSpec> {
        let id = json!({"type": "object", "properties": {"card_id": {"type": "string"}}, "required": ["card_id"]});
        vec![
            WsCommandSpec::new(
                "runewatt/code_cards/list",
                Need::DashboardsRead,
                "Code cards: each one's source and what it reads and calls",
            ),
            WsCommandSpec::new("runewatt/code_cards/get", Need::DashboardsRead, "One code card by id")
                .params(id.clone()),
            WsCommandSpec::new(
                "runewatt/code_cards/save",
                Need::Admin,
                "Create or replace a code card (checked; sensitive services refused)",
            )
            .params(json!({"type": "object", "properties": {"card": {"type": "object"}}, "required": ["card"]})),
            WsCommandSpec::new("runewatt/code_cards/delete", Need::Admin, "Delete a code card").params(id.clone()),
            WsCommandSpec::new(
                "runewatt/code_cards/token",
                Need::DashboardsRead,
                "A token for one code card: what it declares and the caller may do, both, for an hour at most",
            )
            .params(id),
        ]
    }

    fn command(&self, ty: &str, req: WsRequest) -> Option<WsFuture> {
        let cards = self.cards.clone();
        match ty {
            "runewatt/code_cards/token" => {
                let me = Self { cards, auth: self.auth.clone(), settings: self.settings.clone() };
                Some(Box::pin(async move {
                    tokio::task::spawn_blocking(move || me.token(&req))
                        .await
                        .map_err(|e| WsError::new("unknown_error", e.to_string()))?
                }))
            }
            "runewatt/code_cards/list" => Some(Box::pin(async move {
                not_a_link(&req)?;
                Ok(Value::Array(cards.list().into_iter().filter(|c| visible(&req.scopes, c)).collect()))
            })),
            "runewatt/code_cards/get" => Some(Box::pin(async move {
                not_a_link(&req)?;
                cards
                    .get(&card_id(&req)?)
                    .filter(|c| visible(&req.scopes, c))
                    .ok_or_else(|| WsError::not_found("No such code card"))
            })),
            "runewatt/code_cards/save" => {
                let auth = self.auth.clone();
                Some(Box::pin(async move {
                    let card = req.msg.get("card").cloned().ok_or_else(|| WsError::invalid("card is required"))?;
                    tokio::task::spawn_blocking(move || {
                        let before = card["id"].as_str().and_then(|id| cards.get(id));
                        let saved = cards.save(&card)?;
                        // Screens showing the card stop running what it was: their tokens go, and
                        // the app fetches the card again with a new one.
                        if before.is_some_and(|b| ["source", "reads", "calls"].iter().any(|k| b[k] != saved[k])) {
                            revoke(&auth, saved["id"].as_str());
                        }
                        Ok(saved)
                    })
                    .await
                    .map_err(|e| WsError::new("unknown_error", e.to_string()))?
                }))
            }
            "runewatt/code_cards/delete" => {
                let auth = self.auth.clone();
                Some(Box::pin(async move {
                    let id = card_id(&req)?;
                    let gone = tokio::task::spawn_blocking(move || {
                        let gone = cards.delete(&id)?;
                        if gone {
                            revoke(&auth, Some(&id));
                        }
                        Ok::<_, WsError>(gone)
                    })
                    .await
                    .map_err(|e| WsError::new("unknown_error", e.to_string()))??;
                    if gone { Ok(Value::Null) } else { Err(WsError::not_found("No such code card")) }
                }))
            }
            _ => None,
        }
    }
}

/// Where a card's frame is served. Under `/api/` so the app's service worker leaves it alone.
pub const FRAME: &str = "/api/code_cards/frame";

const FRAME_SHIM: &str = include_str!("code_card_shim.js");
const FRAME_CSS: &str = include_str!("code_card_frame.css");

/// The frame's own: the shim, inline and allowed by its hash alone, so no address can be loaded
/// as script (a card's `import()` included); workers made from the shim's `blob:`; its styles,
/// the WebSocket and nothing past this server. `sandbox` puts it in an origin of its own even
/// when it's opened by itself; only the app may show it.
static FRAME_CSP: LazyLock<String> = LazyLock::new(|| {
    use base64::Engine as _;
    use sha2::Digest as _;
    let hash = base64::engine::general_purpose::STANDARD.encode(sha2::Sha256::digest(FRAME_SHIM.as_bytes()));
    format!(
        "default-src 'none'; script-src 'sha256-{hash}'; worker-src blob:; style-src 'self'; img-src 'self' data: blob:; connect-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors 'self'; sandbox allow-scripts"
    )
});

static FRAME_PAGE: LazyLock<String> = LazyLock::new(|| {
    format!(
        "<!doctype html>\n<html lang=\"en\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width\"><title>Code card</title><link rel=\"stylesheet\" href=\"frame/frame.css\"></head><body><main id=\"card\" aria-live=\"polite\"></main><script>{FRAME_SHIM}</script></body></html>\n"
    )
});

fn frame_file(body: &'static str, kind: &'static str) -> axum::response::Response {
    let mut r = body.into_response();
    let h = r.headers_mut();
    h.insert(header::CONTENT_TYPE, HeaderValue::from_static(kind));
    h.insert(header::CONTENT_SECURITY_POLICY, HeaderValue::from_str(&FRAME_CSP).expect("ASCII"));
    h.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("SAMEORIGIN"));
    h.insert(header::REFERRER_POLICY, HeaderValue::from_static("no-referrer"));
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    // Nothing for the frame's camera, microphone or whereabouts.
    h.insert(
        axum::http::HeaderName::from_static("permissions-policy"),
        HeaderValue::from_static("camera=(), microphone=(), geolocation=(), display-capture=()"),
    );
    r
}

/// The page a code card runs in, with its shim, and its styles (docs/code-cards.md). Public:
/// they're the same for everyone and hold nothing; the card and its token come from the app.
pub fn frame_routes() -> Vec<RouteSpec> {
    let file = |path: &str, id: &str, summary: &str, body: &'static str, kind: &'static str| {
        RouteSpec::get(path, id, "dashboards", Need::Public, summary, move || {
            axum::routing::get(move || async move { frame_file(body, kind) })
        })
        .hidden()
        .not_for_agents()
    };
    vec![
        file(
            FRAME,
            "code_card_frame",
            "The sandboxed page a code card runs in",
            &FRAME_PAGE,
            "text/html; charset=utf-8",
        ),
        file(
            &format!("{FRAME}/frame.css"),
            "code_card_css",
            "The code card frame's styles",
            FRAME_CSS,
            "text/css; charset=utf-8",
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card(id: &str) -> Value {
        json!({"id": id, "name": "Floor plan", "source": "function card(rw) {}", "reads": ["light.*"], "calls": ["light.toggle"]})
    }

    #[test]
    fn kept_across_restarts_and_checked() {
        let tmp = tempfile::tempdir().unwrap();
        let c = CodeCards::load(Some(tmp.path()));
        let kept = c.save(&card("plan")).unwrap();
        assert_eq!(kept["height"], 2, "normalized");
        assert!(c.save(&json!({"id": "bad", "name": "B", "source": "x", "calls": ["lock.unlock"]})).is_err());
        let again = CodeCards::load(Some(tmp.path()));
        assert_eq!(again.list(), vec![kept]);
        assert!(again.delete("plan").unwrap());
        assert!(!again.delete("plan").unwrap());
        assert!(CodeCards::load(Some(tmp.path())).list().is_empty());
    }

    /// A card saved by an older version that today's check refuses isn't loaded.
    #[test]
    fn a_saved_card_that_fails_the_check_is_left_out() {
        let tmp = tempfile::tempdir().unwrap();
        let store = Store::new(Some(tmp.path()), STORE_KEY, 1, 1).unwrap();
        let mut bad = card("old");
        bad["calls"] = json!(["lock.unlock"]);
        let mut wrong_id = card("other");
        wrong_id["id"] = json!("not-other");
        store.save(&json!({"old": bad, "other": wrong_id, "plan": card("plan")})).unwrap();
        let c = CodeCards::load(Some(tmp.path()));
        assert_eq!(c.list().len(), 1);
        assert!(c.get("plan").is_some());
    }

    /// The frame runs sandboxed in an origin of its own, reaches only this server, and is shown
    /// only by the app.
    #[test]
    fn a_cards_frame_is_sandboxed_and_reaches_only_this_server() {
        for part in [
            "default-src 'none'",
            "script-src 'sha256-",
            "worker-src blob:;",
            "connect-src 'self';",
            "form-action 'none'",
            "frame-ancestors 'self'",
            "; sandbox allow-scripts",
        ] {
            assert!(FRAME_CSP.contains(part), "{part}");
        }
        // No address can be loaded as script: only the inline shim, by its hash.
        let script_src = FRAME_CSP.split(';').find(|d| d.trim().starts_with("script-src")).unwrap();
        for never in ["'self'", "http", "blob:", "data:", "*", "strict-dynamic"] {
            assert!(!script_src.contains(never), "{never}");
        }
        for never in
            ["allow-same-origin", "unsafe-inline", "unsafe-eval", "allow-popups", "allow-forms", "allow-top-navigation"]
        {
            assert!(!FRAME_CSP.contains(never), "{never}");
        }
        let r = frame_file(&FRAME_PAGE, "text/html; charset=utf-8");
        assert_eq!(r.headers()[header::CONTENT_SECURITY_POLICY], FRAME_CSP.as_str());
        assert_eq!(r.headers()[header::X_FRAME_OPTIONS], "SAMEORIGIN");
        assert_eq!(r.headers()[header::REFERRER_POLICY], "no-referrer");
        // One inline script, the shim, whole: nothing in it can close the element early. No inline
        // style for the CSP to refuse.
        assert_eq!(FRAME_PAGE.matches("<script").count(), 1);
        assert!(FRAME_PAGE.contains(&format!("<script>{FRAME_SHIM}</script>")));
        let lower = FRAME_SHIM.to_ascii_lowercase();
        assert!(!lower.contains("</script") && !lower.contains("<!--") && !lower.contains("<script"));
        assert!(!FRAME_PAGE.contains("<style") && !FRAME_PAGE.contains("style="));
        assert!(FRAME_SHIM.contains("'fetch'") && FRAME_SHIM.contains("'importScripts'"));
    }

    /// runewatt-api fences card tokens with its own copy of the lists dashboards use.
    #[test]
    fn card_guards_match_the_dashboard_rules() {
        use runewatt_pkg::dashboard::{SAFE_SERVICES, SENSITIVE_DOMAINS};
        assert_eq!(runewatt_api::card::GUARD_DOMAINS, SENSITIVE_DOMAINS);
        assert_eq!(runewatt_api::card::SAFE_SERVICES, SAFE_SERVICES);
        assert_eq!(runewatt_api::card::INDIRECT_DOMAINS, runewatt_pkg::code_card::INDIRECT_DOMAINS);
        assert_eq!(runewatt_api::card::INDIRECT_SERVICES, runewatt_pkg::code_card::INDIRECT_SERVICES);
    }

    #[test]
    fn a_home_keeps_at_most_max_cards() {
        let c = CodeCards::load(None);
        for i in 0..MAX_CARDS {
            c.save(&card(&format!("c{i}"))).unwrap();
        }
        assert!(c.save(&card("one-more")).is_err());
        // Replacing one that's there is fine.
        c.save(&card("c0")).unwrap();
    }
}
