# Google Drive

Keeps Runewatt's off-site backup copies in Google Drive. Backups are encrypted before they leave the server, and the backup key never goes with them, so Google (and this plugin) sees only encrypted files.

- Package id: `dev.runewatt.examples.google_drive`
- Domain: `google_drive` (it has no entities; it only answers the server's backup steps)
- Needs the `runewatt:backup@0.1.0` extension and the **Keep copies of your backups** permission (see [docs/plugins.md](../../docs/plugins.md#backup-storage-runewattbackup)).

## Setting up

It signs in with a Google OAuth client of your own, which asks only for `drive.file`: it can see the folder and files it made, and nothing else in your Drive, and no one else's client or quota is involved.

1. At console.cloud.google.com, make a project (or pick one) and turn on the **Google Drive API**.
2. Set up the **OAuth consent screen** (External is fine for a personal account) and set its publishing status to **In production**. While it's in testing, Google ends sign-ins after seven days. `drive.file` isn't a restricted scope, so this needs no review from Google.
3. Under **Credentials**, create an **OAuth client ID** of type **TVs and Limited Input devices**, and put its client ID and secret in the plugin's settings (`client_id`, `client_secret`). Save.
4. The plugin stops with a message like *sign in to Google Drive: open https://www.google.com/device, enter the code ABC-DEF-GHI and allow it, then restart the plugin*. Do that, then press **Restart** on the plugin's page. The plugin keeps the sign-in from then on.
5. In **Settings › Backups › Copy each backup to**, choose **Google Drive (a plugin)**.

The copies go in a folder in My Drive called **Runewatt backups**, made with the first copy; `folder` names it something else. Copies there beyond the number kept are deleted, so leave other files out of it. Since the plugin only sees what it made, a folder of that name made by hand is ignored and another is made. A refresh token from elsewhere can go in `refresh_token` instead of signing in. A different client ID asks for a new sign-in and makes a new folder.

## Notes

- **status**: functional prototype. Not tried against real Google Drive yet, only against a fake that follows the documented API.
- **protocol**: OAuth 2.0 device flow for limited-input devices (`oauth2.googleapis.com/device/code` and `/token`, scope `drive.file`). Drive API v3: `files.list` with a `q` search (following `nextPageToken`), folder creation, resumable uploads (`uploadType=resumable`, a new file or an update of the one with the same name) in parts of 1 MiB with `Content-Range`, ranged `alt=media` downloads, and `files.delete`.
- **contract**: `network:http` to `oauth2.googleapis.com` and `www.googleapis.com` only, and `backups:store`.
- **not yet**: signing in from the web app with a button; shared drives.
- **reference**: developers.google.com/drive/api/guides/manage-uploads, developers.google.com/identity/protocols/oauth2/limited-input-device

## Testing

Deterministic tests against a fake Google Drive (`crates/runewatt-plugin-harness/src/fakes/google_drive.rs`): `cargo test -p runewatt-plugin-harness --test plugins google_drive::`
