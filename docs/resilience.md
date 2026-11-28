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

`runewatt-server/tests/resilience.rs` starts real servers on damaged config directories.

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

## Not covered yet

- Killing the process mid-write, under load (the storage tests cover interrupted saves one
  write at a time).
- Process isolation for plugins (see STATUS.md).
