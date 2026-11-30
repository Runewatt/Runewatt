# Dropbox

Keeps Runewatt's off-site backup copies in Dropbox. Backups are encrypted before they leave the server, and the backup key never goes with them, so Dropbox (and this plugin) sees only encrypted files.

- Package id: `dev.runewatt.examples.dropbox`
- Domain: `dropbox` (it has no entities; it only answers the server's backup steps)
- Needs the `runewatt:backup@0.1.0` extension and the **Keep copies of your backups** permission (see [docs/plugins.md](../../docs/plugins.md#backup-storage-runewattbackup)).

## Setting up

It signs in with a Dropbox app of your own, so it can reach only that app's folder and no one else's key or quota is involved:

1. At dropbox.com/developers/apps, create an app with **App folder** access. On its Permissions tab, turn on `files.metadata.read`, `files.content.read` and `files.content.write`, and submit.
2. Put the app's key and secret in the plugin's settings (`app_key`, `app_secret`).
3. Open `https://www.dropbox.com/oauth2/authorize?client_id=<app key>&response_type=code&token_access_type=offline`, allow it, and paste the code it shows into `code`. Codes work once and expire within minutes. The plugin trades it for a refresh token, which it keeps, so the code can stay where it is (it's ignored once used) or be cleared. Leave `code` empty at first and the plugin's error names this address with your key in it.
4. In **Settings › Backups › Copy each backup to**, choose **Dropbox (a plugin)**.

`folder` puts the copies in a folder inside the app's folder (made when the first copy goes there). Copies there beyond the number kept are deleted, so give it a folder of its own. A refresh token from elsewhere can go in `refresh_token` instead of a code.

## Notes

- **status**: functional prototype. Not tried against real Dropbox yet, only against a fake that follows the documented API.
- **protocol**: Dropbox API v2. `files/list_folder` (and `/continue`), `files/get_metadata` and `files/delete_v2` on api.dropboxapi.com; upload sessions (`start`, `append_v2`, `finish`, 1 MiB a part) and ranged `files/download` on content.dropboxapi.com, with arguments in the `Dropbox-API-Arg` header (non-ASCII escaped, as Dropbox requires). Short-lived access tokens are renewed from the refresh token when Dropbox says one has expired.
- **contract**: `network:http` to `api.dropboxapi.com` and `content.dropboxapi.com` only, and `backups:store`.
- **not yet**: signing in from the web app with a button (it needs a redirect the plugin can't receive yet).
- **reference**: dropbox.com/developers/documentation/http/documentation

## Testing

Deterministic tests against a fake Dropbox (`crates/runewatt-plugin-harness/src/fakes/dropbox.rs`): `cargo test -p runewatt-plugin-harness --test plugins dropbox::`
