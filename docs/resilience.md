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
read, or a disk going bad. Then:
- **A write that hits it:** the writer closes both its own connection and the readers' (so the
  file can be moved, even on Windows), moves the file aside, and starts a new one. The batch
  that hit the damage goes into the new file.
- **A read that hits it:** the read returns what memory has and tells the writer. The writer
  runs `PRAGMA quick_check` and replaces the file only if SQLite agrees. It checks at most once
  a minute.
- **Replacing fails** (say the disk is full): the writer tries again every minute until it works.

Readers wait while the file is swapped, so none of them sees a half-replaced database.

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
- **WebSocket** handlers run per connection, so a panic closes only that connection.
- **Restore-state saves** run on a blocking task whose panics are caught.

## Not covered yet

- Long soak runs, and fault injection under load. These go on cloud runners, not a
  developer machine.
