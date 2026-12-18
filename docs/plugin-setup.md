# Plugin setup

Runewatt 0.7.15 adds a shared setup section to the installation/settings panel. Installation
hands off to settings, saving stays in the panel, and **Done** closes it. Hue and UniFi are
the first adopters. MQTT follows in 0.7.16, including a real-server test against the built-in
broker and permission recovery. Matter follows in 0.7.17 with a server API probe, snapshot
validation and recovery tests. Telegram, Discord, Slack, Matrix and ntfy follow in 0.7.18
with connection checks and explicit test messages. Automated prerequisite detection and
Matter commissioning from the setup panel remain in TODO.

An optional signed `setup` field in `runewatt-plugin.json` declares the UI:

```json
{
  "setup": {
    "instructions": "Enter the bridge address. Press its link button before pairing.",
    "status_entity": { "domain": "sensor", "unique_id": "connection" },
    "test_service": "example_bridge.test_connection",
    "actions": [
      {
        "service": "example_bridge.pair",
        "title": "Pair bridge",
        "description": "Press the link button first. This also replaces a revoked key."
      }
    ]
  }
}
```

The status entity must be owned by this plugin, identified by its domain and persistent
unique ID. Friendly names and guessed entity IDs are never used. Its state is `connected`,
`needs_setup`, `needs_pairing` or `unavailable`; an optional string `error` attribute explains
the problem. Other states/missing observations mean `installed`, which does not imply a
working connection. Missing required settings override the result to `needs_setup`.
Stopped, disabled, revoked or crashed plugins cannot report connected from old state.

The test service must make a real protocol/authentication check and update that status
entity on success **and failure**. It receives an empty object and no entity targets. It
must not send a notification, change a device or retry a control command as a connection
test. Other setup actions may pair or authorize access, but only run when explicitly clicked.
When a provider has no read-only check (Slack incoming webhooks), testing must leave it
`installed` and explain the explicit delivery action. A partial check must name what it
verified and what remains unchecked; ntfy server health does not verify publishing access,
and Slack token authentication does not verify channel access.
Each action has a short description so its effect is visible before the click. There are at
most four extra actions; all services must belong to the plugin's declared domains, and
each must actually be registered by that plugin at invocation time.

The WebSocket commands `runewatt/plugins/setup_status {plugin_id}` and
`runewatt/plugins/setup_action {plugin_id, service}` require an admin, like saving config.
They return `{state, runtime, detail?}`, plus `action_error` if an invoked action fails.
The server rechecks the current package, ownership and enabled/revoked status. Actions
serialize with config/grant/install changes and use the existing host limits and grants.
The service response is discarded because pairing responses can contain credentials.
Configured secrets are redacted from errors; plugins must also avoid placing stored pairing
credentials in diagnostics or error messages. Existing masked settings behavior preserves
secrets when omitted from an update.

The UI polls status only while the panel is mounted, prevents overlapping reads and repeat actions,
and discards responses from a previous panel or operation. Status refreshes do not reset
unsaved form values. Changing permissions remains an independent choice; testing never
silently grants network access. Older plugins keep their settings form with no invented
connection result. Older servers cannot install packages using this new manifest field.

Translation files may provide `setup.instructions` and `setup.actions` keyed by exact
service name, with `title` and `description` text. Translation cannot change the status
entity or service names. The setup section is for plugins, not theme packs.

## Steps and links

`setup` may also carry numbered steps, links to the pages where a key or token is made, and
the settings that get a "How to get this" disclosure:

```json
{
  "setup": {
    "instructions": "Enter the console address and a Protect API key.",
    "status_entity": { "domain": "sensor", "unique_id": "connection" },
    "test_service": "unifi_protect.test_connection",
    "steps": [
      "Open UniFi Protect on the console with the button below, and sign in.",
      "Open Settings, then Control Plane, then Integrations, and create an API key."
    ],
    "links": [
      { "title": "Open UniFi Protect", "url": "https://{config.host}/protect/", "qr": true }
    ],
    "help_fields": ["api_key"]
  }
}
```

- **`steps`**: at most 8 plain-text steps of 1 to 300 characters, no line breaks. The panel
  shows them as a numbered list under the instructions.
- **`links`**: at most 4, each `{title, url, qr?}`. `title` is 1 to 80 characters of plain
  text. `url` is up to 512 printable ASCII characters, with no credentials and no port of its
  own. It is one of:
  - **A fixed `https` address** on a host the plugin already talks to: one in its
    `network.allow` list, one under a `*.` pattern there, or another host with the same
    registered name (`pushover.net` for `api.pushover.net`). The registered name is the last
    two labels, or three under a country's shared second level (`example.co.uk`); shared
    hosting names (`github.io`, `amazonaws.com` and the like) only count as the exact host.
    A plugin without `network:http` can't have fixed links. A page anywhere else can only
    be named in a step's text, which is shown as plain text and never made into a link.
  - **`https://{config.<field>}/path` or `http://{config.<field>}/path`**, where the
    placeholder is the whole host and appears once. The field must be a string setting that
    is not a secret (`format: "password"`, or named like `password`, `secret`, `token`, `key`
    or `credential`), and one the plugin's own capabilities or `network.allow` name
    (`lan:http:{config.host}`), so the link goes to the device or server it already reaches.
    Plain `http` is allowed only here, for devices on the home network.

  `qr: true` offers a **Show QR code** button, to open the page on a phone.
- **`help_fields`**: up to 4 settings from `config_schema` that get a collapsed **How to get
  this** disclosure under them, showing the same steps and links. It needs steps or links.

The panel fills a placeholder from the settings as they stand in the form, saved or just
typed, since a key and the address it's made on are usually entered together. The value must
be a plain host name or IP address (IPv6 in brackets), optionally with a port: no scheme,
path, query, `@`, spaces or trailing dot, and the browser's parsed address must name exactly
that host. Until it does, the button shows disabled with "Enter the *setting* setting to use
this link." Secrets never fill a link.

Each link is a button that opens in a new tab with `rel="noopener noreferrer"` and no
referrer, with its destination host (and port) next to it. Nothing is opened, fetched or
looked up until someone clicks or scans: the QR code is drawn in the page by Runewatt's own
encoder (`web/src/utils/qr.ts`) as an SVG, only when asked for, with alt text naming the
host. Translation files may give `setup.steps.<n>` and `setup.links.<n>.title`; addresses are
never translated. Older servers refuse packages that use these fields.

## Sign in with a code, and prompts at the device

While its status entity reads `needs_pairing`, a plugin can ask the person to do something,
with one of two attributes:

```json
{"sign_in":{"url":"https://microsoft.com/devicelogin","code":"WDJB-MJHT",
  "url_complete":"https://microsoft.com/devicelogin?otc=WDJB-MJHT","expires_at":1765650000000}}
{"prompt":{"text":"Press the link button on the bridge.","expires_at":1765650000000}}
```

`sign_in` is a code to enter on another device (the OAuth device authorization grant, RFC
8628, or a service's own PIN link). The panel shows the code large with a copy button, the
address as a link, a QR code of `url_complete` (or `url`), and a countdown, and asks for
the status every 2 seconds, so it turns to Connected by itself once the plugin's own polling
signs in. `url` must be `https` without credentials or a fragment; `url_complete` is dropped
unless it is on the same host; codes are plain text up to 64 bytes. `prompt` is up to 280
characters of plain text. `expires_at` is Unix milliseconds by the plugin's clock; the server
turns it into `expires_in` seconds, so a wrong browser clock can't skew the countdown. Both
are dropped in any other state, a `sign_in` that carries a configured secret is never shown,
and secrets are redacted from prompt text. Put the same request in words in `error`, which
older servers show instead.

The SDK's `setup` module has `SignIn` and `Prompt` (each with `attributes()`), and
`setup::device::Flow`, a whole device sign-in: it starts or resumes a code (kept in storage,
so a restart shows the same one), polls on its timer at the service's interval, honors
`slow_down`, starts a new code when one runs out (four times, then it waits for a "Get a new
code" action), and hands back the token response. OneDrive and Google Drive use it.

## Browser sign-in that comes back to Runewatt

For an OAuth authorization code flow, a plugin can let Runewatt catch the provider's redirect,
so signing in is one click: no redirect URL to register or type, nothing to paste. Manifest
format 1.8 adds `setup.oauth`:

```json
{"setup":{"actions":[{"service":"miele.authorize","title":"Sign in with Miele","description":"..."}],
  "oauth":{"start":"miele.authorize","finish":"miele.finish"}}}
```

`start` must be one of the setup actions, and `finish` another service of the plugin's own
(not the test service). When the panel runs `start`, it sends the page's origin, and the
server calls the service with `{"redirect_uri":"<origin>/api/runewatt/oauth/callback",
"state":"<64 hex>"}`. The plugin builds the provider's sign-in link with exactly that redirect
and state, keeps what it needs for the exchange (such as a PKCE verifier), and reports it as
`authorization_url` while `needs_pairing`. Seeing that redirect in the link, the panel takes
the tab to the provider. The provider sends the browser to the callback route, a public route
that accepts each state once, within 10 minutes, for the plugin that started it (a newer
sign-in replaces it). The server rechecks the package as for any setup action, then calls
`finish` with `{"callback_url":"<the full address the browser came back to>"}` and sends the
browser to the plugin's settings, or shows a page with the plugin's redacted error and a
link back. The plugin still checks the state and redirect itself, and exchanges the code.

The SDK's `setup::redirect` has it: `Redirect::from_call` reads what the server sent (or
`Redirect::new` makes a state for a redirect of the plugin's own, for pasting by hand),
`authorization_url` builds the sign-in link, `Pkce` makes an S256 verifier and challenge,
`callback_url` reads the finish argument, and `Redirect::code` returns the code once the
callback matches the redirect and state. The provider must accept a redirect it hasn't seen
registered, or one registered per Runewatt address; Miele does. Without `origin` (another
client, or an older web app) the start action gets no arguments, so keep a by-hand fallback.

Plugins may publish named configuration suggestions on their owned setup status entity:

```json
{"config_choices":{"host":[{"value":"192.168.1.25","label":"Workshop cutter","description":"Model and serial verified by a live read"}]}}
```

The setup response exposes them only while the plugin runs, for declared, editable string
settings or lists of strings. Secret, read-only, fixed-enum and undeclared fields are excluded.
Values are bounded and deduplicated; labels/descriptions are plain text and configured secrets
are removed. At most 12 fields, 64 options per field and 16 KiB of suggestions are returned.
Selecting an option changes only the draft. Manual entry remains available, and the user
must save explicitly; suggestions cannot grant access, pair devices or overwrite saved settings.
The normal config validator still applies when saving. Refreshed options never reset unsaved
drafts. A discovery announcement alone must be labeled unverified; only a successful protocol
identity check can be described as verified. Plugins must clear outdated choices when account,
network, credentials or scan lifetime changes.

Tests cover the real server with Hue/UniFi Wasm packages (missing configuration, denied
network access, credential preservation, disabled plugins and admin/ownership enforcement),
the existing protocol fixtures, and UI installation/pairing/error recovery. Successful
live-hardware/account verification is recorded separately in TODO.

Notification setup tests cover bot/webhook selection, sanitized failures, explicit delivery,
Matrix membership/encryption and ntfy health. Real-server tests verify secret preservation,
method changes, disabled actions and denied optional network grants. Status reflects the
last explicit setup check, resets when settings reload, and is not continuous monitoring.

Open-Meteo uses the same panel from v0.7.27. Missing coordinates show needs setup;
its forecast test respects the persisted cache and retry deadline. The status detail
explains cached results. Automatic refreshes update connection/error status too, and a
location or credential change invalidates the old cache. Tests cannot grant internet access.
