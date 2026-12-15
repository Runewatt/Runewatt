# Task lists

v0.7.30 adds task-list actions, scoped live reads, an editor in the entity panel, and
the [CalDAV Tasks provider](../plugins/caldav-todo/README.md).

## Actions

| Action | Fields |
|---|---|
| `todo.get_items` | Optional `status`: `needs_action`, `completed`, or an array of both. Defaults to incomplete tasks. Returns response data. |
| `todo.add_item` | Required `item` title; optional `description` and either `due_date` or `due_datetime`. |
| `todo.update_item` | Required `item` UID or unique title; at least one of `rename`, `status`, `description`, `due_date`, `due_datetime`. |
| `todo.remove_item` | Required `item` UID or unique title. |
| `todo.remove_completed_items` | No fields. |
| `todo.move_item` | Required `item` UID; optional `previous_uid`, the item it goes after (first without one). One list only, and only lists advertising the move feature (8): shared lists do. |

Select one or more `todo` entities using normal action targets. Providers receive only
their own entities. Read results are keyed by entity ID, each containing `items` with
`uid`, `summary`, `status`, optional `due` and `description`. Equal titles are not merged.
An update may use `null` to clear a description or due value. Dates use `YYYY-MM-DD`.
Date/time inputs accept explicit RFC 3339 offsets or local timestamps in the home's
timezone; ambiguous/nonexistent local times require an offset. Providers receive UTC
timestamps. Do not set both due fields.

```yaml
action: todo.add_item
target:
  entity_id: todo.household
data:
  item: Replace the air filter
  due_date: '2026-12-25'
```

Providers advertising `supports_revision: true` may return a `revision` per item.
Clients can send that value as `expected_revision` on update/remove. Such providers
must reject stale revisions. Other providers reject this extension instead of silently
ignoring it. The entity panel captures the revision when opening an edit.

Requests are limited to 256 target lists, 10,000 total items and 4 MiB of results.
Titles/UIDs are at most 1,024 bytes, descriptions 8 KiB. Providers may impose smaller
limits. Invalid inputs and missing owners fail before writes. Multi-provider reads
fail in full on missing, malformed, oversized or timed-out answers. Writes are not
atomic across providers: an unconfirmed change requires a refresh before retrying.

## Live reads

WebSocket `todo/item/list` accepts `entity_id` and returns `{"items":[...]}`, including
both statuses. `todo/item/subscribe` acknowledges the subscription then sends the same
shape on changes. Standard `unsubscribe_events` closes it. Both require only
`states:read` for that specific entity; they do not grant write access.

HA's `todo/item/move` (`entity_id`, `uid`, optional `previous_uid`) is `todo.move_item`, with
the same permission checks as calling it. The To-do list card moves items by dragging their
handle, or with the arrow keys on it.

Providers set `items_revision` whenever task data or item revisions change, even if
the number of incomplete tasks remains constant. State or timezone changes also cause
a refresh. Unavailable subscriptions send `{"items":null,"error":"unavailable"}` and
remain subscribed for recovery. They never represent a failed read as an empty list.
Clients retain their last display but disable edits until fresh data arrives.

The host advertises `todo-services` through feature discovery. Task providers should
check that feature rather than compare host version strings.
