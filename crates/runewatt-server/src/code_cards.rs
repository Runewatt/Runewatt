//! Code cards (docs/code-cards.md): dashboard cards written in JavaScript, kept on their own in
//! `.storage/runewatt.code_cards` and placed on dashboards by id.
//!
//! Each card declares what it reads and calls, and `runewatt-pkg::code_card` checks it. Only an
//! admin writes cards: a card's code runs on everyone's dashboards that show it, within what
//! each viewer may do. Reading them takes `dashboards:read`, like the dashboards they're on.

use parking_lot::Mutex;
use runewatt_api::ext::{WsCommandSpec, WsError, WsExtension, WsFuture, WsRequest};
use runewatt_api::scope::Need;
use runewatt_core::storage::Store;
use runewatt_pkg::code_card::validate_code_card;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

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

pub struct CodeCardsExt(pub Arc<CodeCards>);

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
            WsCommandSpec::new("runewatt/code_cards/delete", Need::Admin, "Delete a code card").params(id),
        ]
    }

    fn command(&self, ty: &str, req: WsRequest) -> Option<WsFuture> {
        let cards = self.0.clone();
        match ty {
            "runewatt/code_cards/list" => Some(Box::pin(async move {
                not_a_link(&req)?;
                Ok(Value::Array(cards.list()))
            })),
            "runewatt/code_cards/get" => Some(Box::pin(async move {
                not_a_link(&req)?;
                cards.get(&card_id(&req)?).ok_or_else(|| WsError::not_found("No such code card"))
            })),
            "runewatt/code_cards/save" => Some(Box::pin(async move {
                let card = req.msg.get("card").cloned().ok_or_else(|| WsError::invalid("card is required"))?;
                tokio::task::spawn_blocking(move || cards.save(&card))
                    .await
                    .map_err(|e| WsError::new("unknown_error", e.to_string()))?
            })),
            "runewatt/code_cards/delete" => Some(Box::pin(async move {
                let id = card_id(&req)?;
                let gone = tokio::task::spawn_blocking(move || cards.delete(&id))
                    .await
                    .map_err(|e| WsError::new("unknown_error", e.to_string()))??;
                if gone { Ok(Value::Null) } else { Err(WsError::not_found("No such code card")) }
            })),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card(id: &str) -> Value {
        json!({"id": id, "name": "Floor plan", "source": "export default () => {}", "reads": ["light.*"], "calls": ["light.toggle"]})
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
