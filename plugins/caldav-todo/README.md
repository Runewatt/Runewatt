# CalDAV Tasks

Requires Runewatt 0.7.30 or later. Connect an existing CalDAV account to read, create,
edit, complete, reopen and delete tasks. Open a task-list entity to use its controls.
The same operations are available to automations through the standard
[`todo` actions](../../docs/tasks.md).

Enter the account endpoint, calendar-home URL, or a task collection URL, including its
trailing slash, plus a username and app password. Internet servers require HTTPS.
Local servers may use HTTP or HTTPS with a trusted certificate and the separate local
network permission. Credentials stay on the configured origin; redirects are rejected.
OAuth login, self-signed certificates and creating collections are not supported.

The connection check discovers VTODO collections and reads the first. It does not write
a test task. The account must have write permission to save edits. Servers must return
strong item ETags and honor conditional PUT/DELETE requests. The home timezone is used
for floating due times unless you configure an IANA timezone override. Date-only due
values remain dates; timed values retain their instant. Ambiguous floating times fail
with an error instead of guessing an offset. Timed writes use whole seconds.

## Synchronization and conflicts

Each task uses its UID, so equal titles remain separate. Actions may identify a task by
UID or a unique exact title. Updates and deletes use `If-Match`; creation uses
`If-None-Match: *`. The UI also sends the revision it originally displayed. Changes
made elsewhere cannot silently overwrite an open draft. Refresh and review the latest
task before editing again after a conflict.

Writes are sent once. If the server's acknowledgment is lost, refresh before retrying:
the operation may already have happened. The UI preserves an unsuccessful edit's draft
and original revision. Multi-item operations are not transactions; earlier changes may
have succeeded before a later failure. Unknown iCalendar fields, alarms and timezone
components are preserved when editing. Completing a recurring master changes that
master; it does not generate the next occurrence. Individual recurring overrides and
resources containing several VTODOs are rejected. Custom non-IANA timezone definitions
are not interpreted. A DURATION without DUE is preserved but not shown as a computed due.

Lists refresh no sooner than once a minute, processing one due list per five-second
timer tick. Large inventories therefore take longer to cycle. Inventory refreshes
hourly. Failures back off to 16 minutes, mark the list unavailable, and retain inventory;
a complete successful discovery removes missing lists. Only inventory is persisted.
Restart requires fresh reads. Password changes retain identity; another account gets
separate list identities.

Limits: 64 lists, 2,000 resources per list, 128 KiB per resource, 1 MiB server response,
512 KiB returned items, and 64 mutations per call. Calls share a 7.5-second network
budget with at most two seconds per request. Limits cause errors, never silent
truncation. This provider does not support manual reordering.

## Verification

Wasm tests exercise CRUD, conditional writes, stale drafts, lost acknowledgments,
duplicate titles, Unicode folding, preservation of alarms, bounds, independent network
permissions, inventory removal and restart. Real-server tests cover installation,
setup, secret preservation and denied permissions. UI tests cover draft retention,
live updates, races, supported actions and complete continuous lists.

Live CRUD and external-edit checks pass against Radicale 3.9.0. Other CalDAV servers
remain unverified. Use the disposable loopback server described in the
[calendar verification instructions](../caldav/README.md#verification), then run:

```sh
python plugins/caldav-todo/tests/seed_radicale.py
cargo test -p runewatt-plugin-harness --test plugins caldav_todo::live_radicale -- --ignored
```

The seed creates only `/alice/tasks/` in that synthetic account. The test creates its
own uniquely named task and deletes it after verification. Stop the disposable server
afterward; Radicale and its Python dependencies are not included in Runewatt.
