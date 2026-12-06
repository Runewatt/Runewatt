# OneDrive

Keeps Runewatt's off-site backup copies in OneDrive. Backups are encrypted before they leave the server, and the backup key never goes with them, so Microsoft (and this plugin) sees only encrypted files.

- Package id: `dev.runewatt.examples.onedrive`
- Domain: `onedrive` (it has no entities; it only answers the server's backup steps)
- Needs the `runewatt:backup@0.1.0` extension and the **Keep copies of your backups** permission (see [docs/plugins.md](../../docs/plugins.md#backup-storage-runewattbackup)).

## Setting up

It signs in with a Microsoft app registration of your own, which asks only for `Files.ReadWrite.AppFolder`: it can reach its own folder (under **Apps** in your OneDrive) and nothing else, and no one else's app is involved.

1. At entra.microsoft.com, open **App registrations › New registration**. Pick personal Microsoft accounts (or any account, if you'll use a work or school one), and leave the redirect address empty.
2. Under **Authentication**, turn on **Allow public client flows**. Under **API permissions**, add the Microsoft Graph delegated permission `Files.ReadWrite.AppFolder`.
3. Put the app's **Application (client) ID** in the plugin's settings (`client_id`), and save.
4. The plugin stops with a message like *sign in to OneDrive: open https://microsoft.com/devicelogin, enter the code ABCD-EFGH and allow it, then restart the plugin*. Do that, then press **Restart** on the plugin's page within 15 minutes. The plugin keeps the sign-in from then on.
5. In **Settings › Backups › Copy each backup to**, choose **OneDrive (a plugin)**.

`folder` puts the copies in a folder inside the app's folder (made when the first copy goes there). Copies there beyond the number kept are deleted, so give it a folder of its own. `tenant` is `common` unless set: `consumers` limits sign-in to personal accounts, and an organization's domain or directory ID to that organization. A refresh token from elsewhere can go in `refresh_token` instead of signing in. Changing the client ID or tenant asks for a new sign-in.

## Notes

- **status**: functional prototype. Not tried against a real OneDrive yet, only against a fake that follows the documented API.
- **protocol**: Microsoft identity platform device code flow (`/oauth2/v2.0/devicecode` and `/token`, scope `Files.ReadWrite.AppFolder offline_access`), refresh tokens replaced on every renewal. Microsoft Graph v1.0 under `/me/drive/special/approot`: listing `children` (following `@odata.nextLink`), item metadata, `DELETE`, `createUploadSession` (replace on conflict) with parts of 960 KiB sent to the session's address with `Content-Range`, and ranged downloads from `@microsoft.graph.downloadUrl` (fetched again if it has expired). The session and download addresses carry their own authorization, so the sign-in only goes to Graph.
- **contract**: `network:http` to `login.microsoftonline.com`, `graph.microsoft.com`, and OneDrive's upload and download hosts (`api.onedrive.com`, `*.1drv.com`, `*.microsoftpersonalcontent.com`, `*.sharepoint.com`), and `backups:store`.
- **not yet**: signing in from the web app with a button; work and school accounts haven't been tried, and some organizations don't allow app folders.
- **reference**: learn.microsoft.com/graph/api/resources/onedrive, learn.microsoft.com/entra/identity-platform/v2-oauth2-device-code

## Testing

Deterministic tests against a fake OneDrive (`crates/runewatt-plugin-harness/src/fakes/onedrive.rs`): `cargo test -p runewatt-plugin-harness --test plugins onedrive::`
