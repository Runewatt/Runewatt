# Resilience

A home server runs unattended, often on an SD card that can lose power at any moment. Runewatt
should keep running through whatever that leaves behind. When it can't, it should stop safely
and say why. Each guarantee below has a test that breaks things on purpose.

## Storage (`.storage/`)

Every save writes a temp file, syncs it, moves the old file to `<key>.bak` and renames the
new one into place. On unix the directory is synced as well, so the rename survives power
loss.

| What's left behind | What happens on the next start |
|---|---|
| A half-written temp file | It's deleted. The store reads as it was before that save |
| The old file moved, the new one not in place yet | The backup is used and written back |
| A truncated, zeroed, garbage or wrong-shaped file | A copy is kept as `<key>.corrupt-<time>` (at most 3 per store). The backup is used and written back |
| Both the file and its backup unreadable | Registries and home settings start empty, with the damaged copy kept. **Auth refuses to start**, leaving the file in place: an empty auth store would reset every user and token, and a restart must never mistake damage for a fresh install |
| An I/O error (permissions, a missing disk) | Start fails. Starting empty and saving later would destroy a file that was only unreadable for a moment |

A failed write, such as a full disk, leaves the old file and no temp files.

Tests: `runewatt-core/src/storage.rs` (`recovery_tests`):
- a crash at every step of a save;
- six kinds of damage;
- no usable backup;
- I/O errors;
- failed writes;
- the cap on damaged copies;
- 400 random steps of saves, crashes, truncations and deletions, checking that a clean save
  is always read back and nothing unsaved ever is.

`runewatt-server/tests/integration/resilience.rs` starts real servers on damaged config directories.

Automations, helpers, server settings, dashboards, dashboard themes and dashboard metadata are
things the server can run without. A damaged file with no usable backup starts empty (the damaged copy is
kept). If a disk or permissions error stops Runewatt reading one, the server still starts
without it, and refuses to save over that file until a restart can read it: what's in it isn't
known, and saving over it would destroy it. `runewatt import-ha` stops rather than write over a
helpers file it can't read. Tests: `an_unreadable_helpers_file_is_never_saved_over` in
`tests/integration/helpers.rs`, `unreadable_automations_are_never_saved_over` in `tests/integration/automations.rs`,
`unreadable_saved_settings_are_never_saved_over` in `settings.rs` and
`unreadable_stores_are_never_saved_over` in `dashboards.rs`. Each fails without its guard.

## Installed plugins (`plugins/runewatt-plugins.lock`)

The list of installed plugins is saved the same way: written and synced under a temporary
name, the old one moved to `.bak`, the new one renamed into place. A missing or damaged file
falls back to the `.bak`. If neither can be read, the server starts without plugins and
refuses to install or remove any, leaving the file for repair. Before, a damaged list stopped
the server from starting at all. The known revocations file is saved and read the same way.
Tests: `the_lockfile_survives_crashes_and_damage` in `runewatt-pkg/src/install.rs` and
`a_damaged_plugin_list_doesnt_stop_the_server` in `tests/integration/resilience.rs`.

## Databases (`history.db`, `traces.db`)

If SQLite says a database is damaged (not a database, or corrupt), it's moved aside as
`<name>.corrupt-<time>` and a fresh one is started. History and automation runs are worth less
than a server that keeps recording. Any other error, such as permissions, keeps history in
memory and logs a warning.

Damage can also turn up later, while the server runs: a bad page that opening the file never
read, a disk going bad, or the file truncated or swapped underneath the server (then the
server's own tables seem to be gone, which counts as damage too). Then:
- **A write that hits it:** the writer closes both its own connection and the readers' (so the
  file can be moved, even on Windows), moves the file aside, and starts a new one. The batch
  that hit the damage goes into the new file.
- **A read that hits it:** the read returns what memory has and tells the writer. The writer
  runs `PRAGMA quick_check` and replaces the file only if SQLite agrees. It checks at most once
  a minute.
- **A write fails some other way** (anything but busy, locked, full, read-only or permission
  errors): the writer runs the same check, at most once a minute.
- **Replacing fails** (say the disk is full): the writer tries again every minute until it works.

Readers wait while the file is swapped, so none of them sees a half-replaced database.

At shutdown, each writer writes its last batch, checkpoints, and closes both its connection and
the readers'. The files are released even if something still holds the recorder, so they can
be backed up, moved or replaced as soon as `shutdown` returns.

## Background loops

The automation engine, the history recorder, the home zone and the registries' save thread
each run as one long-lived loop. A bug that panics while handling one event would end the
loop for good, while the server still looks healthy. Each unit of work runs under
`runewatt_core::guard::guard`, which logs the panic and moves on to the next event. The log is
rate-limited, and the count is in `guard::panics()`.

The history and automation-runs writer threads do the same per batch. A panic loses that
batch: its transaction is rolled back and the writer's caches are dropped. The thread carries on
with the next batch, so history keeps reaching the disk.

Elsewhere:
- **Plugins** are supervised: a crash restarts them with backoff, and repeated crashes disable
  them (`runewatt-plugin-host/src/manager.rs`).
- **HTTP handlers:** a panic answers `500` and is counted in `guard::panics()`. The connection
  and every other request carry on.
- **Refused request bodies:** an error answered to a request with a body (too large,
  unauthorized, ...) says `Connection: close`. The body may not have been read, so the
  connection can't carry another request. Without the header a client would reuse it, and its
  next request would fail.
- **WebSocket** handlers run per connection, so a panic closes only that connection.
- **Restore-state saves** run on a blocking task whose panics are caught.
- **Helpers:** the loop that follows renamed helper entities, and the task that finishes each
  timer, run their work under `guard` too.
- **Backups and stopping:** stopping waits (up to two minutes) for a backup being made, and no
  new one starts once stopping has begun. A backup is written under a temporary name and
  renamed when complete, so one cut short (the process killed, or that wait running out) never
  looks like a backup; the next start removes such leftovers once they're a day old. Tested in
  `tests/integration/backup.rs` (`stopping_waits_for_a_backup_being_made`), which fails without the wait.

## Soak runs

`crates/runewatt-server/tests/soak.rs` runs a real server under steady load. It has three
segments, with a restart between each one. The load is state writes, service calls, automation
runs, history and trace reads, WebSocket clients that come and go (some drop mid-stream), and a
stream of bad requests: malformed JSON, oversized bodies, bad tokens, half-sent requests,
sockets that never authenticate. In the middle segment it damages `history.db` in place and
rewrites `traces.db` while both are open.

It checks that:
- a health probe every 200 ms never fails or takes over 5 s;
- requests that should work all succeed, apart from a handful while the damaged files are
  replaced;
- nothing panics;
- memory levels off after the first segment;
- both damaged files were set aside;
- history from the last segment is on disk, and the file passes `quick_check`.

`soak.yml` runs it weekly on a cloud runner, for 30 minutes or as long as you ask. It's ignored
by default; for a short run by hand:
`RUNEWATT_SOAK_SECS=30 cargo test -p runewatt-server --test soak -- --ignored --nocapture`.

## Killing the process

`crates/runewatt-server/tests/crash.rs` runs the real binary under load and kills it (SIGKILL,
or `TerminateProcess` on Windows) at a different moment each time, then starts it again on
the same config folder. The load writes everything the server keeps: states (history), new and
revoked tokens (the auth store), automation saves (the automations file) and automation runs
(traces).

After every kill it checks that:
- nothing is treated as damaged: no `.corrupt-` copy anywhere, and both databases pass
  `quick_check`;
- history on disk only grows;
- every token the server confirmed creating still works, and the newest confirmed revokes
  still hold;
- every automation comes back as the version the server confirmed saving, or a later one it
  was sent.

A killed process keeps everything that reached the OS, so nothing confirmed may go missing.
It runs 5 kills with the other tests, and 200 in the weekly soak workflow. Its first run found
a race in the auth store: a check for changes made by another process (`runewatt-server token
...`) could put back a copy of the file read while another request was saving, so a token that
had just been confirmed stopped working. Fixed in v0.3.11, with a stress test
(`auth::tests::a_reload_never_loses_a_token_minted_meanwhile`).

## Changes that race each other

Two requests changing the same store at the same time must both land, or one must cleanly
replace the other. Never a mix, and never a confirmed change that is quietly undone.

- **Tokens.** Every save holds the auth store's lock, and so does the check for changes made
  by another process. Test: `auth::tests::a_reload_never_loses_a_token_minted_meanwhile`.
- **Home settings** (name, location, units). A change copies, edits, saves and swaps in the
  settings under one lock. Test: `racing_home_setting_changes_both_land` in
  `tests/integration/resilience.rs`. Before, two changes to different fields could lose one.
- **Automations.** A save, delete or on/off switch updates the stored record and then the
  running engine in one step, so the engine always runs what is stored. Test:
  `racing_saves_leave_the_engine_running_what_is_stored` in `tests/integration/automations.rs`.
- **Helpers.** A create, change or delete holds one lock from reading the list to saving it.
  Test: `helpers_made_at_once_are_all_kept` in `tests/integration/helpers.rs`, where twelve connections
  each make one; before, some were lost every time.
- **Dashboards and server settings** already took one lock for the whole change.

## Connections

Every open connection uses a file handle, and so does every save, database and plugin. Clients
that connect and then misbehave must not be able to use them all up
(`runewatt-api/src/serve.rs`):

- **A request's head must arrive within 30 seconds**, counted from when the server starts
  waiting for it. That closes sockets that connect and send nothing, send a request a byte at a
  time, or sit idle after a response. Before v0.3.14 each of these stayed open for good.
- **At most half the open-file limit (64 to 4096) is used for connections.** WebSockets count
  as well, for as long as they're open. Past that, new connections wait in the system's queue
  until one closes, and the other half stays free for the server's own files. At start the
  server raises its open-file limit as far as it's allowed, because containers often start
  with 1024.
- **One address gets only its share.** A sixteenth of the connections (16 to 128) per
  address, an IPv6 /64 counting as one address; this machine, the tailnet and trusted proxies,
  which many clients come through, get half. A connection past its address's share is closed
  at once, so one client can't take every slot.
- **A request body must keep coming.** The time spent waiting for one may be at most a minute
  plus the time its bytes so far would take at 4 KiB/s. A client trickling a body is cut off;
  a large upload (a backup, a plugin package) over a slow link still arrives as long as it
  keeps up that rate. Time the server spends between reads doesn't count.
- **Accepting carries on through errors.** Out of file handles, it waits a second and tries
  again.

An authenticated WebSocket is no longer HTTP, so the 30 seconds don't apply to it. A WebSocket
that hasn't authenticated is closed after 10 seconds (`ws.rs`). After that:

- **The server pings each WebSocket every 30 seconds.** If 90 seconds pass with nothing from
  the client, not even the pong, the connection is closed. A client that leaves the network
  without closing (a phone out of range, a laptop put to sleep) sends nothing. If it had no
  subscriptions, nothing was written to it either, so no write could fail. Before v0.3.16 such
  a socket stayed open for good and kept its slot. Browsers and Home Assistant clients answer
  pings on their own.
- **A client that reads too slowly is disconnected** once 4096 messages or 16 MiB are queued
  for it.

Tests: `tests/integration/connections.rs` checks six things:
- 40 stalled sockets against 16 slots are all closed, and a real request gets through as soon
  as slots free up;
- an idle keep-alive connection is closed;
- WebSockets outlive the timeout, hold their slots, and free them when they close;
- a WebSocket whose client stops reading is closed and its slot freed, while one that keeps
  reading stays open;
- a request body sent a byte at a time is cut off, while one that keeps up arrives;
- connections past one address's share are closed at once.

`tests/file_limit.rs` (Linux and macOS) runs the real binary with 256 file handles, then
connects 400 sockets at once. Saves made over an open WebSocket meanwhile must all land, and
nothing may log "too many open files".

## The clock

A Raspberry Pi has no clock of its own. It starts from the time it last saved, and the network
corrects it a little later, often by days. Someone can also set the clock by hand. Each second
the automation engine compares the clock with one that only counts time really passed. When
they disagree by more than 30 seconds, the clock jumped:
- time, time_pattern and sun triggers whose moment fell inside the jump are skipped, not all
  fired at once;
- `for` timers keep the time they had left;
- after a jump back, triggers carry on from the corrected time.

Before v0.3.14, a jump forward fired every daily trigger it crossed (the 07:00 blinds and the
23:00 lock, together), and a jump back stopped time triggers until the clock caught up. Tests:
`clock_watch_tells_a_jump_from_time_passing`, `a_clock_jumping_forward_fires_nothing_it_skipped`
and `a_clock_set_back_keeps_time_triggers_running` in `runewatt-automation/src/tests.rs`.

The systemd unit starts after `time-sync.target`, so where the system waits for the network
time, Runewatt starts on the corrected clock.

## One server per directory

Two servers on one config directory would each save their own view of the registries over the
other's, and write to the same databases. At start the server takes an OS lock on
`.runewatt.lock` in the directory, and a second server refuses to start
(`runewatt-server/src/dir_lock.rs`). A server that crashes or is killed releases the lock with
the process. The token and plugin commands of the CLI still work against a running server.
Restoring a backup and importing from Home Assistant take the same lock, so neither can happen
under a running server.

The Home Assistant importer reads files written by another program, so it expects them to be
odd. An entry it can't read is listed and left out, a file it can't read is listed, and saved
states of Runewatt's own that can't be read are copied aside and started over.
`damaged_files_never_stop_the_import` in `ha_import.rs` swaps every value in every file for one
of the wrong type, one at a time, and cuts every file short, about 1,400 imports in all.

Backups themselves are in docs/backups.md. Tests: `tests/integration/backup.rs` checks that a backup taken
while the server runs restores into a working house on another machine, with the owner's token
and the history. The unit tests in `backup.rs` check that a wrong key, a changed byte, a missing
end, extra data and a file outside the directory each restore nothing and leave the old
directory as it was.

## Not covered yet

- Power loss. Saves sync the file and, on unix, the directory, and SQLite runs in WAL mode with
  `synchronous = NORMAL`, which can lose the last transactions on power loss but never damages
  the file. Nothing here cuts the power.
- A clock that jumps far forward while the server is off. History and automation runs older
  than their retention (by the new time) are deleted at the next start. The server can't tell
  this from having really been off that long.
- Process isolation for plugins (see [process-isolation.md](process-isolation.md)).
