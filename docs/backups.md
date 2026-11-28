# Backups

A backup is one encrypted file holding the config directory: registries, dashboards,
automations, settings, plugins with their data and grants, and token digests. Restoring it on
a new machine brings the house back as it was, and existing access tokens keep working.

Runewatt makes one every day at 03:00 (the home's time zone) and keeps the newest seven. In
the web app, **Settings, Backups** lists them, makes one now, downloads one, and sets when
they're made, how many are kept, and where they go. A server that's off at backup time makes
the backup when it next starts. Old backups are deleted only after a new one is made, so a
backup that fails (a full disk, a folder that's gone) leaves the earlier ones alone. It's tried
again an hour later, and Settings shows why it failed.

Backups in the config folder are lost with the machine. Point **Folder** at a disk or network
share mounted on this machine, or download one now and then.

From the command line:

```sh
runewatt backup create                 # into backups/ in the config directory
runewatt backup create --out /mnt/usb  # a dated file there
runewatt backup create --history       # with history and automation runs
runewatt backup info runewatt-20261128-143000.rwbackup
runewatt backup key                    # show the backup key
runewatt backup restore runewatt-20261128-143000.rwbackup --key ABCD-EFGH-...
```

Pass `-c <dir>` before the subcommand when the config directory isn't the default, as with
`serve`. Under the systemd unit, run them as the service's user, so the files stay readable by
the server.

## The backup key

Backups are encrypted with a random key, not a passphrase, so there's nothing to guess. The
first backup makes the key and saves it as `backup.key` in the config directory. **Keep a copy
somewhere other than this machine.** A backup of a machine that's gone can't be opened without
it.

The web app shows the key once, to an administrator (Settings, Backups, **Show the key**).
After that only `runewatt backup key` on the server shows it. A leaked admin token isn't
enough to download a backup and read what's in it. The command line prints the key when it
makes it.

The key is never put in a backup. A backup on a USB stick or in someone else's cloud is
useless to whoever finds it. Each backup names the key it needs by a short id, so
`backup info` tells you which key to look for.

## What's in it

Everything in the config directory except:

- `backup.key`, `initial_token` (the first-run token) and `.runewatt.lock`;
- `backups/`, any other `.rwbackup` file, and earlier `*.before-restore-*` directories;
- damaged copies (`*.corrupt-*`), temporary files, and the plugin catalog cache;
- `history.db` and `traces.db`, unless you pass `--history`. They can be large, and the house
  works without them.

Making a backup while the server runs is safe. Settings files are always written whole, and
SQLite databases are copied with `VACUUM INTO`, which gives a consistent copy of a database
in use.

## Restoring

Stop the server first: `restore` refuses while one is running on the directory. Restoring:

1. opens and checks the whole backup, changing nothing if the key is wrong or the file is
   damaged, cut short, or edited;
2. unpacks it next to the config directory;
3. moves the current directory aside as `<dir>.before-restore-<time>` and puts the restored
   one in its place.

The config directory's backup key stays. If the backup has no history, the current history and
automation runs stay too. Delete the `before-restore` directory once the restored house looks
right.

## The format

A `.rwbackup` file is the magic `RWBACKUP`, a JSON header (format, when, which Runewatt, which
key, file count, whether history is in), then a zip of the directory encrypted with
XChaCha20-Poly1305 in 1 MiB chunks. Each chunk's nonce carries its position and whether it's
the last, and the header is bound to every chunk. So a backup that's cut short, has chunks
swapped or reordered, or has its header changed won't open.

## Settings

| Setting | Default | |
|---|---|---|
| Back up | Every day | Every day, every Sunday, or only when asked |
| At | 3 | The hour, in the home's time zone |
| Keep the newest | 7 | Older backups in the folder are deleted after a new one is made |
| History and automation runs | Off | In scheduled backups too |
| Folder | (empty) | Empty: `backups/` in the config directory; relative paths are inside it |

`runewatt backup create` without `--out` writes to `backups/` in the config directory,
whatever the folder setting says.

## API

`runewatt/backups/list`, `runewatt/backups/create` (`history`), `runewatt/backups/delete`
(`name`) and `runewatt/backups/key` over the WebSocket, and `GET /api/runewatt/backups/{name}`
to download one. All need an admin token. The download isn't offered to agents over MCP.

## Not yet

- Restoring from the web app. Restoring replaces the directory the running server uses, so
  for now it's done with the server stopped.
- Destinations other than a path (a plugin-provided one, such as a NAS or cloud storage).
