# Accounts

A home is run by more than one person. Each person gets an account. An account can be an
**admin**, who can change how the home is set up, or a **member**, who uses the home: sees it,
controls it, follows its history and dashboards. The first account is the **owner**, made on
first run. The owner is always an active admin and can't be removed.

If setup is interrupted, opening the app returns the sole owner without a password to
**Finish setting up your account**. Signed out, the app first asks for the owner access token
from the config folder's `initial_token` file (or the first-start logs). Signed in as the owner,
it asks for a username and a password twice before opening the home. Refreshing or restarting
does not skip this step. An empty installation creates its owner and token on startup as usual.
An existing home with more than one person keeps its normal sign-in flow.

The public `/auth/providers` response includes `runewatt_setup_required`, a boolean hint with
no account details or credentials. It grants no access: completing setup uses the same
authenticated owner-only credential command as Settings › Accounts.

People sign in with a username and password, the way they do in Home Assistant. Access tokens
([api.md](api.md#tokens)) still work alongside, for scripts, wall tablets, AI agents and share
links.

## Adding someone

In the web app, this is **Settings › Accounts**. Everybody sees their own account there and can
change their password. Admins also see **People**: everyone who can use the home. From there they
add someone with a name, username and password, give a password to an account that has none,
reset a password, change a username, make someone an admin or a member, turn an account off, or
remove it. The owner, signed in with the first-run token, gives themself a username and password
on the same page.

An admin adds an account, then gives it a username and password. Over the WebSocket, these are
Home Assistant's own commands:

| Command | Who | What |
| --- | --- | --- |
| `config/auth/list` | admins | every account, with its username and group |
| `config/auth/create` `{name, group_ids?}` | admins | add an account; `group_ids` is `["system-admin"]` for an admin, `["system-users"]` (the default) for a member |
| `config/auth/update` `{user_id, name?, is_active?, group_ids?}` | admins | rename an account, turn it off or on, make it an admin or a member |
| `config/auth/delete` `{user_id}` | admins | remove an account, its password and every token it has |
| `config/auth_provider/homeassistant/create` `{user_id, username, password}` | admins | give an account a username and password |
| `config/auth_provider/homeassistant/admin_change_password` `{user_id, password}` | admins | set someone's password; they're signed out everywhere |
| `config/auth_provider/homeassistant/admin_change_username` `{user_id, username}` | admins | change the username an account signs in with |
| `config/auth_provider/homeassistant/change_password` `{current_password, new_password}` | anyone signed in | change your own password; you're signed out everywhere else |

Rules:

- Usernames are compared trimmed and lowercased, and are unique. A password has at least 8
  characters.
- The owner is always an active admin. Nobody can turn off, demote or remove their own account,
  so there's always an admin who can put things right.
- Only the owner sets the owner's username and password. Another admin can't sign the owner out
  everywhere by resetting them.
- Turning an account off, or making it an admin or a member, closes its open connections at
  once. If it's still on, its apps reconnect with what it may do now.
- The owner starts with the first-run token, not a password. To sign in with a password, the
  owner gives their own account a username and password like anyone else's (Settings › Accounts,
  **Give yourself a password**).
- The first-run token never expires. Once the owner has a password or a passkey, Settings ›
  Accounts offers to revoke it. Revoking it (there, under Tokens, or with `runewatt-server token revoke`)
  also deletes its `initial_token` file from the config folder, at once or at the next start.
- The web app adds an account and its password as one step. If the password is refused (a taken
  username, say), it removes the account again, so no account is left that nobody can sign in to.

## What a member may do

A member's sessions hold these scopes ([api.md](api.md#scopes)):

`states:read:*`, `services:call:*`, `events:subscribe:*`, `history:read`, `registry:read`,
`config:read`, `dashboards:read`, `automations:read`, `tokens:manage`

So a member can see and control everything, and can make tokens and share links with no more
access than that. A member can't change devices, areas, dashboards, automations, plugins or
settings. As in Home Assistant, a member can still call services that change things, such as
`scene.create` or `script.reload`.

An admin's sessions hold `admin`. What a session may do follows its account: promote someone
and their next connection is an admin's, without signing in again.

## Signing in

Signing in works as it does in Home Assistant, so its login page and its phone apps
(docs/mobile-app.md) can sign in
as well as Runewatt's own web app:

1. `GET /auth/providers` lists how people can sign in: one provider, of type `homeassistant`.
2. `POST /auth/login_flow` with `{client_id, redirect_uri, handler: ["homeassistant", null]}`
   starts a sign-in and answers with a form asking for `username` and `password`.
   - `client_id` is the app's address, a URL.
   - `redirect_uri` is where the app wants the result. It must be on the same site as
     `client_id`, so a sign-in's result is never sent to another site. Home Assistant's phone
     apps use their own `homeassistant://auth-callback`.
3. `POST /auth/login_flow/{flow_id}` with `{client_id, username, password}`. A wrong username
   or password answers with the form again and `errors.base = "invalid_auth"`. The right ones
   answer with `type: "create_entry"` and a code in `result`.
4. `POST /auth/token`, form-encoded, with `grant_type=authorization_code`, `code` and
   `client_id`. It answers with `access_token`, `refresh_token`, `token_type: "Bearer"` and
   `expires_in: 1800`. A code works once, within 10 minutes, for the app it was made for.
5. When the access token runs out, the same endpoint with `grant_type=refresh_token`,
   `refresh_token` and `client_id` gives a new one. Only the app that signed in can use its
   refresh token.
6. To sign out, `POST /auth/token` with `action=revoke` and `token=<refresh token>`, or
   `POST /auth/revoke` with `token`. Signing out always answers 200.

Wrong passwords, codes and refresh tokens count towards the same ban as wrong tokens: 10 from
one address in 10 minutes bans it for 15 minutes. A username that doesn't exist takes as long to
refuse as a wrong password, so trying doesn't tell which usernames exist.

## Passkeys

A passkey signs you in with your phone's or laptop's fingerprint, face or PIN instead of a
password. The private key never leaves your device. Runewatt keeps only the public half, so
there's nothing on the server to steal or guess.

- **Add one** in Settings › Accounts › Passkeys, signed in as yourself. The browser asks which
  device to keep it on, and for your fingerprint, face or PIN. Add one on each device you use.
  After you sign in with a password on a device where passkeys work, Runewatt offers once to
  **Save a passkey** there, the same thing in one tap.
- **Sign in** by tapping the **Username** field: browsers that can (Chrome, Edge, Safari, and
  Firefox on most systems) list your passkeys for that address in its autofill, and choosing one
  signs you in. **Sign in with a passkey** does the same with the browser's own prompt. No
  username is needed either way.
- **Rename or remove** them on the same page. Removing an account removes its passkeys.

A passkey belongs to the address it was made at, its host name: one made at
`https://home.tail1234.ts.net` works there (and on names under it), and nowhere else. That is
why a passkey can't be phished. It also means:

- Passkeys need an **https** address. [docs/remote-access.md](remote-access.md) gives your
  home one with Tailscale, Cloudflare Tunnel or Pangolin. The one exception is
  `http://localhost`.
- They never work at an **IP address**, such as `http://192.168.1.20:9288`. Use the server's
  name.
- A passkey made at one of your home's addresses doesn't work at another. Add one at each
  address you sign in from.

The device must check it's you (WebAuthn's *user verification*). Passkeys of type ES256 (P-256),
EdDSA (Ed25519) and RS256 work, which covers every phone, laptop and security key. Attestation
isn't asked for, so any authenticator you trust will do. A passkey whose signature counter goes
backwards is refused, because that means it was copied.

Over the API:

- `runewatt/passkeys/list` lists your passkeys: `id`, `name`, `rp_id` (the address it works
  at), `created_at` and `last_used_at`.
- `runewatt/passkeys/add/start` with `origin` (the page's own address) answers the options for
  the browser's `navigator.credentials.create`, in WebAuthn's JSON form.
  `runewatt/passkeys/add/finish` with `credential` (the browser's answer, binary parts in
  base64url) and a `name` keeps it.
- `runewatt/passkeys/rename` with `passkey_id` and `name`, and `runewatt/passkeys/delete` with
  `passkey_id`, work on your own passkeys only.
- `POST /auth/passkey/start` with `{client_id}` (the page's own address) answers `{options}` for
  `navigator.credentials.get`. `POST /auth/passkey/finish` with `{client_id, credential}`
  answers `{result}`, a code for `/auth/token` exactly like step 3 of signing in above.
- Each start must be finished within 5 minutes, once. A passkey that doesn't sign in counts
  towards the same ban as a wrong password.

## Sessions

Each sign-in is a **session**: a token of kind `session`, named after the browser or app
("Firefox on Linux", "Home Assistant app (iOS)"). Sessions are listed with an account's other
tokens (`runewatt/tokens/list`) and can be revoked the same way, which signs that device out.

- A session ends after 90 days without being used. Using it moves the end along.
- Its refresh token is only for `/auth/token`. It isn't accepted as an access token.
- Access tokens last 30 minutes. They aren't stored: each is signed with its session's own key,
  so they keep working across a restart and stop the moment the session is revoked, its account
  is turned off or its password is changed.
- What you make while signed in, such as a token for a wall tablet or a share link, is yours.
  It doesn't stop when you sign out of that browser, and it can be made never to expire if
  you're an admin.
- So it doesn't stop when your password changes either. If someone else may have used your
  account, look through Settings › Access tokens for tokens you don't know and revoke them;
  after a password change, Settings › Accounts points there.

## What's stored

Accounts, usernames, password hashes, passkeys' public keys, tokens, the devices that get
notifications and the key that signs them (docs/notifications.md) are kept in
`<config>/.storage/auth`, mode 0600.

- Passwords are hashed with Argon2id. Tokens and refresh tokens are kept as SHA-256 digests only.
- Each session's signing key is kept as it is, as Home Assistant keeps its `jwt_key`s. Anyone
  who can read the file could make access tokens for those sessions, so keep it unreadable to
  everyone else (it's made that way).

Each account's app settings, such as what it has seen in What's new, are kept separately in
`<config>/.storage/runewatt.user_data` ([core.md](core.md)).
