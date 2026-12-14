# Backups

A backup is one encrypted file holding the config directory: registries, dashboards,
automations, settings, plugins with their data and grants, and token digests. Restoring it on
a new machine brings the house back as it was, and existing access tokens keep working.

Runewatt makes one every day at 03:00 (the home's time zone) and keeps the newest seven. In
the web app, **Settings, Backups** lists them, makes one now, downloads one, restores one,
and sets when they're made, how many are kept, and where they go. A server that's off at backup time makes
the backup when it next starts. Old backups are deleted only after a new one is made, so a
backup that fails (a full disk, a folder that's gone) leaves the earlier ones alone. It's tried
again an hour later, and Settings shows why it failed.

Backups in the config folder are lost with the machine. Copy each one off it
([Off-site copies](#off-site-copies)), point **Folder** at a disk or network share mounted on
this machine, or download one now and then.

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
- damaged copies (`*.corrupt-*`), temporary files, the plugin catalog cache and the map tile
  cache (`map-tiles/`);
- `history.db` and `traces.db`, unless you pass `--history`. Long-term statistics
  (`statistics.db`) are always in. They can be large, and the house
  works without them.

Making a backup while the server runs is safe. Settings files are always written whole, and
SQLite databases are copied with `VACUUM INTO`, which gives a consistent copy of a database
in use.

From v0.7.67 this includes `mqtt-retained.db`: retained MQTT announcements and radio-topic
restrictions return with the restored home. Private radio control payloads are excluded
from that store. Retained device commands replay when a device subscribes, as they do
after an ordinary broker restart.

## Off-site copies

After each backup, Runewatt can copy it to storage away from this machine:

- **S3-compatible storage:** Backblaze B2, Cloudflare R2, Wasabi, MinIO, Amazon S3 and others.
  The address is the endpoint, the bucket and a folder if you like:
  `https://s3.eu-central-003.backblazeb2.com/my-bucket/runewatt`. The region comes from the
  address (`s3.<region>.<provider>`, `auto` for R2, else `us-east-1`) unless you give one. The
  user name is the access key id, the password the secret key.
- **A WebDAV folder:** Nextcloud, ownCloud, or a NAS that serves WebDAV (Synology, QNAP). The
  address is the folder's: `https://cloud.example.com/remote.php/dav/files/me/Runewatt`. The
  folder is made if it isn't there. Use an app password where the service has them.
- **A plugin:** a plugin you've installed and allowed to **Keep copies of your backups** is
  listed too, as "Dropbox (a plugin)", say. It needs none of the address, user name or password
  settings here (it has its own), only how many to keep. There's one for **Dropbox**
  ([plugins/dropbox](../plugins/dropbox/README.md)), which signs in with a Dropbox app of your
  own, and one for **OneDrive** ([plugins/onedrive](../plugins/onedrive/README.md)), which
  signs in with a Microsoft app registration of your own and a code entered at
  microsoft.com/devicelogin, one for **Google Drive**
  ([plugins/google-drive](../plugins/google-drive/README.md)), which signs in with a Google OAuth
  client of your own and a code entered at google.com/device, and one for **SFTP**
  ([plugins/sftp](../plugins/sftp/README.md)), for a NAS or any machine on your network with an
  SSH server: it signs in with a key of its own that you add to `authorized_keys`. Writing one: [plugins.md](plugins.md#backup-storage-runewattbackup).

The address starts with `https://`. Plain `http://` sends the password in the clear, so it's
taken only for storage on your own network: an address like `192.168.1.10`, or a name like
`nas.local` or `nas`.

Set them up in **Settings, Backups, Off-site copies**. The newest backup is copied within a
minute of being made, or of choosing a new place; the newest seven copies there are
kept (**Keep the newest there**). A copy that fails is tried again an hour later, and the
Backups page says why it failed. **Copy now** copies straight away, which also checks the
settings.

Backups are encrypted before they leave, and the backup key never goes with them, so the
storage holds files nobody can open without the key. Give Runewatt a bucket or folder of its own,
since copies there beyond the number kept are deleted, and a key that can only reach that
bucket or folder. The password is kept in the config folder (and so in backups, encrypted) and
never shown again. Requests don't follow redirects, so credentials only go to the address given.
Amazon takes at most 5 GiB in one go, so a larger backup (with a lot of history) isn't copied to
S3.

### Restoring from an off-site copy

On a new machine: install Runewatt, sign in with the first-run token, set up the same off-site
copies, then on the Backups page press **See what's there** and **Bring back** next to a backup.
It comes into the backup folder, and Runewatt offers to restore it, which takes the backup key.

## Restoring

### From the web app

In **Settings, Backups**, press **Restore** next to a backup, type the backup key, and press
**Restore and restart**. To restore onto a new machine, install Runewatt there, sign in with the
first-run token, and use **Upload a backup** first.

1. The whole backup is opened and checked while Runewatt runs. A wrong key or a damaged file
   changes nothing.
2. Runewatt restarts. As it starts, before it reads anything, what's in the config directory
   moves to a `.before-restore-<time>` folder inside it and the backup's files take its place.
   The backup key and the backups folder stay where they are, and so do history and automation
   runs when the backup doesn't have them.
3. The page reloads into the restored house. Sign in again if your session isn't in it.

The key is asked for even for a backup this server made and could open itself: otherwise
anyone holding an admin token could put an older house back, with its older accounts and
tokens. `runewatt backup key` on the server shows it.

A backup this server didn't make (uploaded, as on a new machine, or brought back from off-site
storage) takes a code as well, whatever key it's made with: this house's key can be shown once
through the web app, so an admin token could have it. Runewatt writes it to its log when you press **Restore and
restart** (`docker logs runewatt`, or `journalctl -u runewatt`), and the page asks for it. It
works for 15 minutes, and a wrong one makes a new one. That line goes to the console only, never
to Settings › Logs or `/api/error_log`, so an access token can't read it, and a token alone can't upload a house of its own making (accounts it knows, code for the radio
programs) and restore it. Runewatt remembers the backups it made in `backups.made` in the config
folder; backups already in the folder when it first started keeping that list count as its own
if they're made with this house's key.

Runewatt restarts itself, keeping the same process (in Docker and under systemd, nothing else
notices). If it doesn't come back, start it again: a restore that's waiting goes in as it
starts. The config directory is never moved, so this works with Docker's `/config` mount, which
the command line's restore can't move aside.

Delete the `.before-restore-` folder once the restored house looks right. It's never put in a
backup.

### From the command line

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
| Copy each backup to | Nowhere else | S3-compatible storage, or a WebDAV folder |
| Address, Region, Access key or user name, Secret key or password | (empty) | Where off-site copies go, and how to sign in there |
| Keep the newest there | 7 | Older off-site copies are deleted after a new one is copied |

`runewatt backup create` without `--out` writes to `backups/` in the config directory,
whatever the folder setting says.

## API

`runewatt/backups/list`, `runewatt/backups/create` (`history`), `runewatt/backups/delete`
(`name`), `runewatt/backups/restore` (`name`, `key`; Runewatt restarts half a second after it
answers), `runewatt/backups/key`, and for off-site copies `runewatt/backups/offsite/copy`,
`runewatt/backups/offsite/list` and `runewatt/backups/offsite/fetch` (`name`) over the WebSocket; `GET /api/runewatt/backups/{name}` to
download one and `POST /api/runewatt/backups` (the file as the body, up to 16 GiB) to upload one.
All need an admin token. Downloads and uploads aren't offered to agents over MCP.

## Not yet

- Plugins for other places (there are ones for Dropbox, OneDrive, Google Drive and SFTP). Off-site
  copies can go to any plugin that implements [`runewatt:backup`](plugins.md#backup-storage-runewattbackup).
- SFTP to servers with only RSA or ECDSA host keys, or without `chacha20-poly1305@openssh.com`.
- S3 backups over 5 GiB (multipart uploads).
- Off-site copies from the command line.
