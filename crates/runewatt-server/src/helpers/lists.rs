//! Shared lists (kind `todo`): to-do lists Runewatt keeps itself, such as the groceries, that
//! every screen and automation reads and changes through the `todo` services, as any other
//! to-do list.
//!
//! The helper holds only the list's name and icon (`.storage/todo`, with the other helpers).
//! Its items are kept apart, one file a list (`.storage/todo_list.<id>`), written on every
//! change before it shows, so a change that was answered is never lost. The list's state is how
//! many items are still to do; `items_revision` moves with every change, which is what tells
//! open screens to read the list again.
//!
//! Each item has its own revision, so a change made from a stale copy (`expected_revision`) is
//! refused rather than written over someone else's.

use super::{Helpers, Item, item_id};
use runewatt_core::storage::Store;
use runewatt_core::{EntityId, ServiceCall, ServiceError};
use serde_json::{Map, Value, json};
use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

/// The most items one list holds.
pub(super) const MAX_LIST_ITEMS: usize = 1_000;
/// The most bytes one list takes when stored.
const MAX_LIST_BYTES: usize = 1024 * 1024;
/// The to-do features a list has: add, remove, change, move, due dates and times, descriptions.
pub(super) const FEATURES: u64 = 1 | 2 | 4 | 8 | 16 | 32 | 64;

/// One list's items, as kept.
#[derive(Debug, Default)]
pub(super) struct List {
    revision: u64,
    items: Vec<Item>,
    /// Its file couldn't be read (a disk or permissions error): it isn't shown, and nothing is
    /// saved over it.
    unreadable: bool,
}

/// The lists read so far, by helper id.
pub(super) type Lists = HashMap<String, List>;

fn store(dir: &Path, id: &str) -> Option<Store> {
    Store::new(Some(dir), &format!("todo_list.{id}"), 1, 1)
}

impl List {
    /// The list as stored, or an empty one. Items that aren't whole are left out.
    fn load(dir: Option<&Path>, id: &str) -> List {
        let Some(store) = dir.and_then(|d| store(d, id)) else { return List::default() };
        let v: Value = match store.load_or_default() {
            Ok(v) => v,
            Err(e) => {
                tracing::error!(list = %id, "the list can't be read, so it isn't shown or changed: {e}");
                return List { unreadable: true, ..List::default() };
            }
        };
        let items: Vec<Item> = v["items"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|i| i.as_object().filter(|i| whole(i)).cloned())
            .take(MAX_LIST_ITEMS)
            .collect();
        List { revision: v["revision"].as_u64().unwrap_or(0), items, unreadable: false }
    }

    /// How many items are still to do.
    pub(super) fn open(&self) -> usize {
        self.items.iter().filter(|i| i.get("status").and_then(Value::as_str) == Some("needs_action")).count()
    }

    fn with_status(&self, statuses: &[&str]) -> Vec<Value> {
        self.items
            .iter()
            .filter(|i| i.get("status").and_then(Value::as_str).is_some_and(|s| statuses.contains(&s)))
            .cloned()
            .map(Value::Object)
            .collect()
    }
}

/// Whether a stored item has what every item has.
fn whole(i: &Item) -> bool {
    let text = |k: &str| i.get(k).and_then(Value::as_str);
    text("uid").is_some_and(|u| !u.is_empty())
        && text("summary").is_some()
        && matches!(text("status"), Some("needs_action" | "completed"))
        && i.values().all(Value::is_string)
}

/// A new item's uid.
fn new_uid() -> String {
    format!("{:032x}", rand::random::<u128>())
}

/// The item a call names: by uid, else by name if only one item has it.
fn find(items: &[Item], key: &str) -> Result<usize, ServiceError> {
    let uid = |i: &Item| i.get("uid").and_then(Value::as_str) == Some(key);
    if let Some(at) = items.iter().position(uid) {
        return Ok(at);
    }
    let named: Vec<usize> = items
        .iter()
        .enumerate()
        .filter(|(_, i)| i.get("summary").and_then(Value::as_str) == Some(key))
        .map(|(n, _)| n)
        .collect();
    match named[..] {
        [at] => Ok(at),
        [] => Err(ServiceError::Validation(format!("There's no item {key:?} on the list"))),
        _ => Err(ServiceError::Validation(format!("More than one item is called {key:?}: name it by its uid"))),
    }
}

/// Set (or with null, clear) an item's due date or time and description from a call.
fn set_details(item: &mut Item, data: &Map<String, Value>) {
    for (from, to) in [("due_date", "due"), ("due_datetime", "due"), ("description", "description")] {
        match data.get(from) {
            Some(Value::String(s)) => {
                item.insert(to.into(), json!(s));
            }
            Some(Value::Null) => {
                item.remove(to);
            }
            _ => {}
        }
    }
}

/// Make a change (`add_item`, `update_item`, `remove_item`, `remove_completed_items`,
/// `move_item`) to a list's items, already checked by the to-do router. Changed items get
/// revision `rev`. Returns whether anything changed.
pub(super) fn apply(
    items: &mut Vec<Item>,
    service: &str,
    data: &Map<String, Value>,
    rev: u64,
) -> Result<bool, ServiceError> {
    let key = || data.get("item").and_then(Value::as_str).unwrap_or_default();
    let fresh = |items: &[Item], at: usize| match data.get("expected_revision").and_then(Value::as_str) {
        Some(r) if items[at].get("revision").and_then(Value::as_str) != Some(r) => {
            Err(ServiceError::Validation("The item changed since it was read: reload the list and try again".into()))
        }
        _ => Ok(()),
    };
    match service {
        "add_item" => {
            if items.len() >= MAX_LIST_ITEMS {
                return Err(ServiceError::Validation(format!("A list holds at most {MAX_LIST_ITEMS} items")));
            }
            let mut item = Item::new();
            item.insert("uid".into(), json!(new_uid()));
            item.insert("summary".into(), json!(key().trim()));
            item.insert("status".into(), json!("needs_action"));
            set_details(&mut item, data);
            item.insert("revision".into(), json!(rev.to_string()));
            items.push(item);
        }
        "update_item" => {
            let at = find(items, key())?;
            fresh(items, at)?;
            let item = &mut items[at];
            let before = item.clone();
            if let Some(name) = data.get("rename").and_then(Value::as_str) {
                item.insert("summary".into(), json!(name.trim()));
            }
            if let Some(status) = data.get("status").and_then(Value::as_str) {
                item.insert("status".into(), json!(status));
            }
            set_details(item, data);
            if *item == before {
                return Ok(false);
            }
            item.insert("revision".into(), json!(rev.to_string()));
        }
        "remove_item" => {
            let at = find(items, key())?;
            fresh(items, at)?;
            items.remove(at);
        }
        "move_item" => {
            let uid = |key: &str| {
                items.iter().position(|i| i.get("uid").and_then(Value::as_str) == Some(key)).ok_or_else(|| {
                    ServiceError::Validation("That item isn't on the list any more: reload it and try again".into())
                })
            };
            let from = uid(key())?;
            let after = match data.get("previous_uid").and_then(Value::as_str) {
                Some(p) if p == key() => return Err(ServiceError::Validation("An item can't go after itself".into())),
                Some(p) => Some(uid(p)?),
                None => None,
            };
            let to = match after {
                Some(a) if a < from => a + 1,
                Some(a) => a,
                None => 0,
            };
            if to == from {
                return Ok(false);
            }
            let item = items.remove(from);
            items.insert(to, item);
        }
        "remove_completed_items" => {
            let before = items.len();
            items.retain(|i| i.get("status").and_then(Value::as_str) != Some("completed"));
            return Ok(items.len() != before);
        }
        other => return Err(ServiceError::Validation(format!("A list has no action {other}"))),
    }
    Ok(true)
}

impl Helpers {
    /// The list kept for a list helper, read from its file the first time.
    fn list_entry<'a>(&self, lists: &'a mut Lists, id: &str) -> &'a mut List {
        lists.entry(id.to_owned()).or_insert_with(|| List::load(self.config_dir.as_deref(), id))
    }

    /// A list helper's state (items still to do) and the attributes that say what it can do.
    pub(super) fn list_state(&self, item: &Item, attrs: &mut Map<String, Value>) -> String {
        let mut lists = self.lists.lock();
        let list = self.list_entry(&mut lists, item_id(item));
        attrs.insert("supported_features".into(), json!(FEATURES));
        attrs.insert("supports_revision".into(), json!(true));
        attrs.insert("items_revision".into(), json!(list.revision.to_string()));
        if list.unreadable { "unavailable".into() } else { list.open().to_string() }
    }

    /// A new list helper starts empty, whatever a list of the same id once held.
    pub(super) fn list_new(&self, id: &str) {
        if let Some(s) = self.config_dir.as_deref().and_then(|d| store(d, id))
            && let Err(e) = s.remove()
        {
            tracing::warn!(list = %id, "couldn't clear an old list's items: {e}");
        }
        self.lists.lock().insert(id.to_owned(), List::default());
    }

    /// A deleted list helper's items go with it.
    pub(super) fn list_gone(&self, id: &str) {
        self.lists.lock().remove(id);
        if let Some(s) = self.config_dir.as_deref().and_then(|d| store(d, id))
            && let Err(e) = s.remove()
        {
            tracing::warn!(list = %id, "couldn't delete a deleted list's items: {e}");
        }
    }

    /// A `todo` service on list helpers.
    pub(super) async fn list_call(self: Arc<Self>, call: ServiceCall) -> Result<Option<Value>, ServiceError> {
        let read = call.service == "get_items";
        let statuses: Vec<&str> = call
            .data
            .get("status")
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(Value::as_str).collect())
            .unwrap_or_else(|| vec!["needs_action"]);
        let mut response = Map::new();
        for eid in call.targets() {
            let Some((id, item)) = self.list_helper(eid) else {
                return Err(ServiceError::Failed(format!("{eid} isn't a list")));
            };
            let changed = {
                let mut lists = self.lists.lock();
                let list = self.list_entry(&mut lists, &id);
                if list.unreadable {
                    return Err(ServiceError::Failed(format!("{eid} couldn't be read: see the log")));
                }
                if read {
                    response.insert(eid.to_string(), json!({"items": list.with_status(&statuses)}));
                    continue;
                }
                let mut items = list.items.clone();
                let rev = list.revision + 1;
                if !apply(&mut items, &call.service, &call.data, rev)? {
                    false
                } else {
                    let data = json!({"revision": rev, "items": items});
                    if serde_json::to_vec(&data).map_or(usize::MAX, |b| b.len()) > MAX_LIST_BYTES {
                        return Err(ServiceError::Validation("The list is full: remove some items first".into()));
                    }
                    if let Some(s) = self.config_dir.as_deref().and_then(|d| store(d, &id)) {
                        s.save(&data).map_err(|e| ServiceError::Failed(format!("Saving the list: {e}")))?;
                    }
                    list.items = items;
                    list.revision = rev;
                    true
                }
            };
            if changed {
                self.publish(eid, "todo", &item, String::new(), Some(call.context.clone()));
            }
        }
        Ok(read.then_some(Value::Object(response)))
    }

    /// The list helper behind an entity: its id and settings.
    fn list_helper(&self, eid: &EntityId) -> Option<(String, Item)> {
        let inner = self.inner.lock();
        let (domain, id) = inner.entities.get(eid)?;
        if *domain != "todo" {
            return None;
        }
        Some((id.clone(), inner.item(domain, id)?.clone()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn data(v: Value) -> Map<String, Value> {
        v.as_object().unwrap().clone()
    }

    fn summaries(items: &[Item]) -> Vec<&str> {
        items.iter().map(|i| i["summary"].as_str().unwrap()).collect()
    }

    #[test]
    fn items_are_added_checked_off_renamed_and_cleared() {
        let mut items = Vec::new();
        assert!(apply(&mut items, "add_item", &data(json!({"item": " Milk "})), 1).unwrap());
        assert!(apply(&mut items, "add_item", &data(json!({"item": "Eggs", "due_date": "2026-12-20"})), 2).unwrap());
        assert_eq!(summaries(&items), ["Milk", "Eggs"]);
        assert_eq!(items[0]["status"], "needs_action");
        assert_eq!(items[1]["due"], "2026-12-20");
        assert_ne!(items[0]["uid"], items[1]["uid"]);

        assert!(apply(&mut items, "update_item", &data(json!({"item": "Milk", "status": "completed"})), 3).unwrap());
        assert_eq!(items[0]["status"], "completed");
        assert_eq!(items[0]["revision"], "3");
        // The same change again changes nothing.
        assert!(!apply(&mut items, "update_item", &data(json!({"item": "Milk", "status": "completed"})), 4).unwrap());

        let uid = items[1]["uid"].as_str().unwrap().to_owned();
        let rename = json!({"item": uid, "rename": "Brown eggs", "due_date": null, "description": "a dozen"});
        assert!(apply(&mut items, "update_item", &data(rename), 5).unwrap());
        assert_eq!(items[1]["summary"], "Brown eggs");
        assert!(items[1].get("due").is_none());
        assert_eq!(items[1]["description"], "a dozen");

        assert!(apply(&mut items, "remove_completed_items", &Map::new(), 6).unwrap());
        assert_eq!(summaries(&items), ["Brown eggs"]);
        assert!(!apply(&mut items, "remove_completed_items", &Map::new(), 7).unwrap());
        assert!(apply(&mut items, "remove_item", &data(json!({"item": "Brown eggs"})), 8).unwrap());
        assert!(items.is_empty());
    }

    #[test]
    fn a_change_from_a_stale_copy_or_to_an_unclear_item_is_refused() {
        let mut items = Vec::new();
        apply(&mut items, "add_item", &data(json!({"item": "Bread"})), 1).unwrap();
        apply(&mut items, "add_item", &data(json!({"item": "Bread"})), 2).unwrap();
        let both = apply(&mut items, "update_item", &data(json!({"item": "Bread", "status": "completed"})), 3);
        assert!(matches!(both, Err(ServiceError::Validation(_))));
        let missing = apply(&mut items, "remove_item", &data(json!({"item": "Jam"})), 3);
        assert!(matches!(missing, Err(ServiceError::Validation(_))));

        let uid = items[0]["uid"].as_str().unwrap().to_owned();
        let stale = json!({"item": uid, "status": "completed", "expected_revision": "0"});
        assert!(apply(&mut items, "update_item", &data(stale), 3).is_err());
        assert_eq!(items[0]["status"], "needs_action");
        let current = json!({"item": uid, "status": "completed", "expected_revision": "1"});
        assert!(apply(&mut items, "update_item", &data(current), 3).unwrap());
    }

    #[test]
    fn a_list_holds_a_bounded_number_of_items() {
        let mut items = Vec::new();
        for n in 0..MAX_LIST_ITEMS {
            apply(&mut items, "add_item", &data(json!({"item": format!("item {n}")})), 1).unwrap();
        }
        assert!(apply(&mut items, "add_item", &data(json!({"item": "one more"})), 2).is_err());
    }

    #[test]
    fn a_stored_list_reads_back_without_damaged_items() {
        let dir = tempfile::tempdir().unwrap();
        let good = json!({"uid": "a1", "summary": "Milk", "status": "needs_action", "revision": "1"});
        let bad = json!({"uid": "a2", "summary": "Eggs", "status": "lost"});
        store(dir.path(), "groceries").unwrap().save(&json!({"revision": 4, "items": [good, bad, 7]})).unwrap();
        let list = List::load(Some(dir.path()), "groceries");
        assert_eq!(list.revision, 4);
        assert_eq!(list.items.len(), 1);
        assert_eq!(list.open(), 1);
        assert_eq!(list.with_status(&["completed"]).len(), 0);
        assert!(!List::load(Some(dir.path()), "other").unreadable);
    }

    #[test]
    fn items_move_after_another_or_to_the_top() {
        let mut items = Vec::new();
        for (n, name) in ["Milk", "Eggs", "Bread", "Jam"].iter().enumerate() {
            apply(&mut items, "add_item", &data(json!({"item": name})), n as u64).unwrap();
        }
        let uid = |items: &[Item], n: usize| items[n]["uid"].as_str().unwrap().to_owned();
        let (milk, bread, jam) = (uid(&items, 0), uid(&items, 2), uid(&items, 3));
        // Down: Milk after Bread.
        assert!(apply(&mut items, "move_item", &data(json!({"item": milk, "previous_uid": bread})), 5).unwrap());
        assert_eq!(summaries(&items), ["Eggs", "Bread", "Milk", "Jam"]);
        // Up: Jam after Eggs.
        let eggs = uid(&items, 0);
        assert!(apply(&mut items, "move_item", &data(json!({"item": jam, "previous_uid": eggs})), 6).unwrap());
        assert_eq!(summaries(&items), ["Eggs", "Jam", "Bread", "Milk"]);
        // To the top, with no item before it.
        assert!(apply(&mut items, "move_item", &data(json!({"item": milk})), 7).unwrap());
        assert_eq!(summaries(&items), ["Milk", "Eggs", "Jam", "Bread"]);
        // Where it already is: nothing changes.
        assert!(!apply(&mut items, "move_item", &data(json!({"item": milk})), 8).unwrap());
        assert!(apply(&mut items, "move_item", &data(json!({"item": milk, "previous_uid": milk})), 8).is_err());
        assert!(apply(&mut items, "move_item", &data(json!({"item": "Milk"})), 8).is_err(), "by uid only");
        assert!(apply(&mut items, "move_item", &data(json!({"item": milk, "previous_uid": "gone"})), 8).is_err());
    }
}
