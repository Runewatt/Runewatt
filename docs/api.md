# Runewatt API: scoped tokens, OpenAPI, MCP

Everything a client can do goes through one declared API. Each REST route and WebSocket command
declares the token scope it needs; the server enforces exactly that declaration, publishes it in
`/api/openapi.json`, and exposes the same operations to AI agents through a thin MCP endpoint.
Contract: [`docs/contracts/v0.3-api.md`](contracts/v0.3-api.md).

## Tokens

`runewatt_` + 43 base64url characters (256 random bits). Shown once; stored as SHA-256 only.

| Field | Meaning |
|---|---|
| `id` | `tok_<ULID>` |
| `name`, `kind` | label; `user` · `mcp` · `card` (a code card's, made only by the server: [code cards](code-cards.md#card-tokens)) · `share` ([share links](sharing.md)) · `session` (a sign-in with a password, [accounts](accounts.md#sessions)) |
| `hint` | last 4 characters of the secret (`""` for pre-v0.3 tokens) |
| `scopes` | see below |
| `expires_at` | default 90 days, max 365; `"never"` admin-only |
| `last_used_at` | updated at most every 5 minutes |
| `created_by` | the user the token acts as |

Rules (all enforced in `AuthStore::mint` / `revoke_as`, tested in `tests/integration/scopes.rs`):

- a token never mints a scope it doesn't hold (`states:read:light.*` can mint `states:read:light.k*`,
  not `states:read:*`, not `states:read:light*`), never mints `admin` unless it is an admin, and
  never mints a token that outlives itself (or one that never expires, if it expires);
- a non-admin token can only revoke its own user's tokens whose scopes it covers;
- revoking closes that token's live WebSocket sessions immediately (expiry and CLI revocations
  within 10 s);
- `hth_…` tokens from v0.1/v0.2 keep working with scope `admin`;
- HA's `auth/long_lived_access_token` needs `tokens:manage` and copies the caller's scopes;
- a session (someone signed in with a password) acts as its account: what it makes isn't revoked
  with it and isn't capped by its expiry, and its scopes are its account's role, now.

### Scopes

| Scope | Grants |
|---|---|
| `states:read:<glob>` | states, `subscribe_entities`, events, history, registry entries for matching entity ids |
| `services:call:<domain>[.<service>]` / `services:call:*` | call services — **every resolved target** (explicit, `area_id`, `device_id`, `entity_id: all`) must also be readable |
| `events:subscribe:<glob>` / `events:fire:<glob>` | subscribe to / fire matching event types |
| `history:read`, `config:read` | history (readable entities only); config, services list, event list |
| `registry:read` / `registry:write` | full registry metadata (never states) / edits |
| `plugins:read` / `plugins:manage` | plugin status / install, grants, config |
| `dashboards:read` / `dashboards:write` | dashboards |
| `dashboard:<id>[:control]` | share links only (1-16 per link): a dashboard, and its controls with `:control` ([sharing](sharing.md)) |
| `automations:read` / `automations:propose` / `automations:write` | read automations whose entities the token can read / save drafts that stay off until approved / save, turn on and run ([automations](automations.md#permissions)) |
| `tokens:manage` | create/revoke tokens |
| `mcp` | use `/api/mcp` |
| `admin` | everything (only for admin users) |

Globs are lowercase ids with an optional single **trailing** `*` (`light.*`, `sensor.kitchen_*`,
`*`), which keeps "does A cover B" exact.

Without `states:read`, an entity is invisible: filtered from lists, `404` when asked for directly,
dropped from event streams (including `state_changed` and `call_service` events that name it),
skipped in history, and excluded from MCP `find_entities`.

### Managing tokens

| | WebSocket | REST |
|---|---|---|
| catalog | `runewatt/tokens/scopes` | `GET /api/runewatt/tokens/scopes` |
| list | `runewatt/tokens/list` | `GET /api/runewatt/tokens` |
| create | `runewatt/tokens/create {name, scopes, expires_in_days?, kind?, pin?}` → `{token, record}` | `POST /api/runewatt/tokens` |
| revoke | `runewatt/tokens/revoke {token_id}` | `DELETE /api/runewatt/tokens/{token_id}` |

CLI (acts as the owner, no policy limits):

```sh
runewatt-server token create --name "Kitchen tablet" --scope 'states:read:*' --scope config:read --expires 30
runewatt-server token create --name agent --kind mcp --scope mcp --scope 'states:read:*' --scope services:call:light
runewatt-server token list
runewatt-server token revoke tok_01J…
```

Settings › Access tokens has presets for AI assistants, all `kind: mcp` with `mcp`,
`states:read:*` and `config:read`: **look only** adds `history:read`; **lights** adds
`services:call:light`; **writes automations** adds `history:read` and `automations:propose`
(drafts for you to turn on); **runs the home** adds `history:read` and `services:call:*`, whose
risky calls ask first ([MCP](#asking-first)).

## Registries

Floors, labels, areas, devices and entities are edited with Home Assistant's WebSocket commands,
with a token that has `registry:write`. The web app uses the same commands: **Settings → Areas**
(floors and labels too), **Settings** in an entity's panel, and a device's labels on its page.

| Command | Does |
| --- | --- |
| `config/floor_registry/create` | Make a floor: `name` (up to 255 characters), and `icon`, `aliases`, `level` (a whole number from -1000 to 1000, `0` the ground floor). Returns the floor with its `floor_id` |
| `config/floor_registry/update` | `floor_id` and the fields to change |
| `config/floor_registry/delete` | `floor_id`. Its areas are left on no floor |
| `config/label_registry/create` | Make a label: `name`, and `icon`, `color`, `description`. Returns the label with its `label_id` |
| `config/label_registry/update` | `label_id` and the fields to change |
| `config/label_registry/delete` | `label_id`. It comes off every area, device and entity that has it |
| `config/area_registry/create` | Make an area: `name`, and `icon`, `aliases`, `picture`, `floor_id`, `labels` |
| `config/area_registry/update` | `area_id` and the fields to change |
| `config/area_registry/delete` | `area_id`. Its devices and entities are left without an area |
| `config/device_registry/update` | `device_id`, and `area_id`, `name_by_user`, `disabled_by`, `labels` |
| `runewatt/device/prefer_source` | `device_id` (or the id of a device joined into it, see `former_ids`), `platform` (or `null`): on a device several plugins provide, show only that plugin's entities (the others get `hidden_by: "source"`), or all again |
| `runewatt/device/separate` | `device_id`, `platform`: that plugin's part becomes a device of its own (its old id when free), never joined back. Returns `{device, separated}` |
| `config/entity_registry/update` | `entity_id`, and `name`, `icon`, `area_id`, `labels`, `hidden_by`, `disabled_by`, `new_entity_id`. Returns `{"entity_entry": ...}` |
| `config/entity_registry/remove` | `entity_id`, for an entity that nothing provides any more |

A field left out stays as it is; `null` clears it. `disabled_by` and `hidden_by` take `"user"`
or `null`. `floor_id` and each of `labels` (up to 100) must be a floor or label that exists;
`labels` replaces the whole list.

`config/floor_registry/list` and `config/label_registry/list` (also `GET
/api/runewatt/registries/floors` and `/labels`) need only a token that can read something: one
limited to some entities sees the floors of the areas it can see, and the labels on what it can
read. An automation, script or scene gets labels through its entity's entry.

A service call (or an automation, script or scene action) can target `floor_id` and `label_id` as
well as `area_id` and `device_id`. A floor reaches the entities in its areas, and the devices in
them; a label reaches the entities that have it, and those of the devices and areas that have it.
As with areas, disabled, hidden, config and diagnostic entities are left out.

A name or icon given to an entity shows in its state at once, and stays whenever whatever
provides the entity writes its state again. Clearing it brings back the provider's own. A
disabled entity has no state until it's enabled again.

### Area photos

An area can have one photo, which its area cards show. Set it from **Settings → Areas** or
with these commands:

| Command | Scope | Does |
| --- | --- | --- |
| `runewatt/areas/set_photo` | `registry:write` | `area_id`, `data`: a JPEG, PNG or WebP picture of at most 3 MiB, base64-encoded. Returns the area |
| `runewatt/areas/clear_photo` | `registry:write` | `area_id`. Returns the area |
| `runewatt/areas/photo` | none beyond seeing the area | `area_id`: `{area_id, photo_id, content_type, data}`, the photo as a base64 JPEG. Only for areas the token can see |

Runewatt checks an upload's first bytes (SVG, GIF and anything else is refused), decodes it with
size limits, turns it the way the camera was held, shrinks it to 2048 pixels on its long edge
and keeps it re-encoded as a JPEG, so nothing else in the file (such as where it was taken) is
kept. Photos live in `area-photos/` in the config folder, so backups include them. The area's
`picture` then reads `photo:<sha256 of the kept JPEG>`; photos no area points at are removed
(when another is set or cleared, and when Runewatt starts).

An entity's id (`new_entity_id`, same domain) can change only where what provides the entity
follows the change: helpers ([helpers.md](helpers.md)), and entities nothing provides yet (such
as ones brought over from Home Assistant). A plugin keeps using the id it registered, so for its
entities the command answers `not_supported`; give them a name instead. For the same reason an
entity a plugin still provides can't be removed (it would come back), only disabled.

## Activity log

`GET /api/runewatt/activity` (and the WebSocket command `runewatt/activity/list`, same filters), scope
`history:read`: who changed what, newest first.

Every change made through the API (a service call, a state write, a fired event, a dashboard action)
gets a fresh context that is registered with the person, token and transport behind it: `rest`,
`websocket` or `mcp`. An automation run is registered too, as `via: "automation"` with
`token_id: "automation.<id>"`, its alias as `token_name`, and whoever last saved it as the user. A [script](scripts.md) run is the same, with `token_kind: "script"` and `token_id: "script.<id>"`. A [scene](scenes.md) changes things as whoever turned it on. What's said to a [voice satellite](voice.md) is the satellite's, as `via: "voice"` with `token_kind: "satellite"`, its `assist_satellite` entity as `token_id`, its name as `token_name` and `user_name`, and no user id; a sentence sent to `conversation/process` or `POST /api/conversation/process` is the sender's. A request that `read_api` / `run_api` dispatches is marked as MCP inside the
server (Hoard's `OVER_MCP`), so an agent's changes say "via MCP" even though they run through the
REST router. The log follows the event bus and records `call_service` (with the entity ids the
call resolved to), `state_changed` (old and new state; attribute-only updates are skipped) and
other fired events whose context is attributed. Attribution passes down the causal chain: an event
whose `parent_id` is attributed is attributed too, so the light a plugin turns on while handling an
agent's call, or a service the plugin calls in turn, is listed under the agent with `direct: false`.

```json
{"time": "2026-11-26T21:38:39.285Z", "kind": "state_changed", "entity_id": "light.porch",
 "from": "off", "to": "on", "direct": true, "context_id": "01M8CW…",
 "actor": {"user_name": "Owner", "token_kind": "mcp", "via": "mcp",
           "user_id": "…", "token_id": "tok_…", "token_name": "house-agent"}}
```

| Filter | |
|---|---|
| `entity_id` | entries about this entity (state changes, and calls that targeted it) |
| `token_id` | changes made with this token (Settings → Access tokens → Activity uses it) |
| `via` | `rest`, `websocket`, `mcp`, `automation`, `voice` or `system` |
| `audit` | `true`: only the audit entries below |
| `since` | RFC 3339 time |
| `before` | RFC 3339 time: entries before it, to page back |
| `limit` | 1–500, default 100 |

Visibility: admins see everything. Other tokens see entries about entities they can read (every
target, for a service call; a call with no entity targets if they may make that call), event types
they may subscribe to, and everything their own token did. Other tokens' ids and names are shown
only to admins (an automation's id and alias are always shown).

**Audit entries.** Every command or REST call that changes settings (anything needing the registry,
plugins, dashboards, automations, tokens or admin scope, minus the reads among them, plus password,
passkey, push and share changes) is also listed as `kind: "change"`, whether or not it worked:

```json
{"kind": "change", "command": "config/entity_registry/update",
 "target": {"entity_id": "light.porch", "name": "Porch"}, "fields": ["icon"],
 "ok": true, "entity_ids": ["light.porch"], "actor": {…}}
```

`target` keeps only identifying values (ids, names, the plugin, the dashboard's id and title);
`fields` names everything else the request set, never its values, so passwords, keys and settings
stay out of the log. A failure has `ok: false` and `error`. Each start is a `kind: "system"` entry,
`event` `started` or, when the version differs from the last start's, `updated` (`detail` has
`version` and `previous`), with `via: "system"`. Only admins and the token that made a change see
its entry. Settings › Audit log lists them. Audit entries are kept for 400 days (or as long as
history, if that's longer) and the size limit never removes them.

The log is kept in `history.db` with state history, for as long as history is (10 days by
default; the size limit removes the oldest days of both), so it survives restarts. The latest
4,000 entries are also in memory, and a listing continues on disk past them. With history kept
in memory only (`history_days` 0), the log is in memory only too and starts empty when the server
starts. Strings are clipped to 128 bytes, and 16,384 contexts are remembered for attribution.

The entity view in the web app shows who made the last change ("Changed 2 minutes ago by Sam,
from the app"), and so does the logbook card, for tokens with `history:read`.

## Server log

The server keeps its own recent log in memory: info, warnings and errors, the newest 2,000
records or 1 MiB, whichever is smaller, from the last start. It keeps these whatever `RUST_LOG`
says; `RUST_LOG` only decides what the console shows. Settings › Logs shows them live, with a
level filter, search, copy and download. They are admin-only:

- `runewatt/logs` (WebSocket) returns `{"records": [{"seq", "at", "level", "target", "message"}], "kept", "bytes", "dropped", "max_records", "max_bytes"}`, oldest first. `level` (`all`, `info`, `warning`, `error`) is the lowest level wanted, `query` (at most 200 characters) is text the message or target contains in any case, and `limit` is 1 to 2,000, the newest that match.
- `runewatt/logs/subscribe` sends `{"records": [r]}` for each new record that matches the same filters, or `{"records": [], "missed": n}` when the reader fell behind.
- `GET /api/error_log` returns the records as plain text, one per line.

Secrets are taken out before a record is kept, so neither the page nor the API can show them.
Fields named like a token, password, secret, key, cookie or authorization are kept as
`[redacted]`, and the message text loses Authorization header values, `Bearer` and `Basic`
credentials, `name=value` pairs with such names, Runewatt access tokens, JSON web tokens,
passwords in URLs and webhook ids. Control characters are escaped and a message is cut at 4 KiB.

Two things are left out on purpose. Plugin output stays in each plugin's own log (Plugins, then a
plugin's Logs; `/plugins?logs=<plugin id>` opens it), so it isn't kept twice. The code that
confirms a backup restore is printed on the console only: it proves access to the server
itself, which an admin token alone must not give (docs/backups.md).

## History

`GET /api/runewatt/history?entity_ids=a,b&start_time=&end_time=&no_attributes=&minimal_response=`
(scope `history:read`) and the HA WebSocket command `history/history_during_period` return state
history in HA's format. Unreadable entities are skipped; at most 100 per call. `start_time`
defaults to a day ago.

## Logbook

The WebSocket commands `logbook/get_events` and `logbook/event_stream` (scope `history:read`) list
changes of state in the compatible API's shape, oldest first: `{when, entity_id, state, name,
context_id, context_user_id, context_event_type, context_domain, context_service, context_name}`,
with `when` in epoch seconds. Runewatt adds `context_actor`, the activity log's actor as the caller
may see it (other people's token names only for admins, as in the activity log).

- Parameters: `start_time` (required), `end_time` (default now), `entity_ids` (up to 100; default
  every entity the token can read, up to 5,000 of them) and `limit` (1 to 5,000, the default: the
  newest entries are kept). The window is at most 31 days; unreadable entities are skipped, and at
  most 500,000 history points are read for one request.
- Entries are changes of state read from history, so the logbook reaches back as far as history
  does. Attribute-only updates aren't entries, and entities that change all the time are left out:
  sensors with a unit or a `state_class`, counters and proximity.
- The cause comes from the activity log: an automation's run says `automation_triggered` with the
  automation's name in `context_name`, a script's `script_started`, and a service call its domain
  and service. Share links get no causes.
- `logbook/event_stream` sends `{events, start_time, end_time}` with the window's entries so far,
  then `{events: [entry]}` as each change happens, until `end_time` (or until unsubscribed, when
  there is none).

Long-term statistics (docs/statistics.md) come from HA's `recorder/statistics_during_period`,
`recorder/list_statistic_ids` and `recorder/get_statistics_metadata`, with the same scope and
the same skipping.
The energy page's settings (docs/energy.md) use HA's `energy/get_prefs`, `energy/validate` and
`energy/info` (scope `history:read`) and `energy/save_prefs` (admin). Runewatt's own
`runewatt/energy/cost` (hourly cost at the rate in force, for slots given as `bounds`) and
`runewatt/energy/rates` (the rates now and their next change) take the same `history:read` scope.

The recorder keeps two layers:
- **Memory**: the last 48 hours, bounded by bytes (1 MiB per entity, 64 MiB in total).
- **Disk**: `history.db` (SQLite, WAL) in the config directory. A writer thread stores changes in
  batches, so a slow disk never holds up a state change; if it falls far behind, points are
  dropped and counted rather than queued without bound. Attribute-only updates within 5 seconds
  of a change update that row instead of adding one, each entity is capped at 120 rows a minute
  (the newest state always wins), and identical attributes are stored once. Every hour it
  deletes rows older than **Keep history for**, then the oldest days until it is under **History
  size limit** (Settings → Server → History; defaults 10 days and 1024 MiB; 0 days keeps history
  in memory only). Both settings apply after a restart.

A read uses memory alone when memory reaches back to the start of the window, and otherwise reads
the older part from disk. One read returns at most 50,000 points. Automation replays
([automations](automations.md#replay)) read the same history.

## Templates

Templates ([the syntax](automations.md#templates)) can be rendered from outside, as in Home
Assistant:

- **`render_template`** (WebSocket, scope `states:read`) takes `template`, and optionally
  `variables` and `report_errors`. It answers with an event right away and again each time the
  result changes. The event holds `result` (a number or list keeps its type) and `listeners`
  (what it read: `entities`, `domains`, `all`, `time`). It renders again when an entity it read
  changes, at most once a second, and each minute if it reads the time or iterates every state.
  A template that fails fails the command (`template_error`). With `report_errors`, the failure
  comes as an event instead, `{"error": ..., "level": "ERROR"}`, and the subscription carries on.
  `timeout`, `strict` and `entity_ids` are accepted and ignored.
- **`POST /api/template`** (scope `states:read`) takes `{"template": ..., "variables": ...}` and
  answers with the result as text, or `400` with `{"message": "Error rendering template: ..."}`.

Both read states with the token's permissions. Reading an entity the token can't read is an
error, and iterating `states` skips what it can't read. The area, floor, label and device
functions show only the devices, areas, floors and labels its readable entities are on, in or
have, unless the token holds `registry:read` or reads every entity. Share links can't use either.
Unlike Home Assistant, neither needs an admin.

## Running actions and following triggers

- **`execute_script`** (WebSocket) runs `sequence`, a script's actions
  ([scripts.md](scripts.md)), once with `variables`, and answers when they end with
  `{"context": ..., "response": null}`. A sequence with mistakes fails with `invalid_format`,
  and a run that fails fails with `home_assistant_error`. Nothing is saved, and no `script.*`
  entity appears.
- **`subscribe_trigger`** (WebSocket) takes `trigger`, one trigger or a list
  ([automations.md](automations.md)), and `variables`. It sends
  `{"variables": {"trigger": ...}, "context": ...}` each time a trigger fires, until
  `unsubscribe_events` or the connection ends. A server follows at most 200 at once.

As when saving an automation, each works out the least scopes its actions or triggers need. The
token must hold them, or the command fails with `unauthorized`, and every call a run makes is
checked again. Changes a run makes are the caller's in the activity log. Share links can't use
either. Unlike Home Assistant, neither needs an admin.

## Weather forecasts

- **`weather/subscribe_forecast`** (WebSocket, scope `states:read` covering the entity) takes
  `entity_id` and `forecast_type` (`daily`, `hourly` or `twice_daily`). It answers with an event
  `{"type": ..., "forecast": [...]}` right away and again each time that forecast changes, or
  `null` if it goes. The forecast is the entity's `forecast`, `forecast_hourly` or
  `forecast_twice_daily` attribute, as plugins' weather entities keep them, or else the answer of
  `weather.get_forecasts` (a bridged Home Assistant's). An entity with neither fails with
  `not_supported`, and one the token can't read with `not_found`.

## Cameras

Full details in [cameras](cameras.md).

| Route or command | Auth | Returns |
|---|---|---|
| WS `runewatt/camera/stream {entity_id}` | `states:read` covering the camera | a 5-minute camera token, `stream_path`, `snapshot_path`, whether WebRTC is on, the camera's status and stream parameters |
| WS `runewatt/camera/webrtc {entity_id, offer}` | `states:read` covering the camera | `{answer}`: SDP from the ICE-lite server |
| `GET /api/camera_proxy/{entity_id}` | `?token=` (camera token) or a bearer token that can read it | a still image (HA's route) |
| `GET /api/runewatt/camera/{entity_id}/stream?token=` | camera token | WebSocket: `params`/`status` JSON and binary `[flags][u64 ts, 90 kHz][Annex B]` frames |

A camera token is bound to one camera and to the API token that asked for it. Revoking that
token ends its streams. Neither HTTP route is offered to MCP agents.

## Maps and places

The location picker (Settings › Home › Pick on a map) finds addresses and shows a street map
through the server, which asks OpenStreetMap for the person, so the browser only ever talks to
Runewatt. All three need `admin`, and all three refuse while Settings › Home › Maps and
places › Look up places and maps online is off (WebSocket `not_allowed`, HTTP 403).

| Route or command | Returns |
|---|---|
| WS `runewatt/geo/search {query, limit?, language?}` | `[{name, detail, lat, lon, kind}]`: up to `limit` (1–10, default 6) places from Nominatim for a `query` of 3–200 characters, `detail` being the full address |
| WS `runewatt/geo/reverse {lat, lon, language?}` | the place at a point as above, or `null` when there's no address there |
| `GET /api/map/tiles/{z}/{x}/{y}.png` | a 256 px OpenStreetMap tile, `z` 0–19; anything off the grid is 404 |
| WS `runewatt/geo/skyline` | for anyone signed in: `{lat, lon, step, layers}`, how high the land around the home rises in degrees, every `step` (0.5) degrees of bearing from north, in three layers (far 25–80 km, middle 6–25 km, near 0.8–6 km), or `null` while the home's location isn't set. It takes no place: only the home's is looked up |

- **Politeness.** Every request carries `User-Agent: Runewatt/<version>
  (+https://github.com/Runewatt/Runewatt)` and nothing about the person or the home.
  Lookups go one a second for the whole server; a few callers wait up to 3 s for their turn,
  and more are turned away (`lp.online_busy`). The web app waits for a pause in typing (or
  Enter) and needs 3 characters. Answers are kept in memory for 6 hours (512 at most).
- **Tiles** are fetched two at a time, at most 8 a second after a burst of 24; a request that
  would wait more than 6 s gets 429 with `Retry-After`. They're kept on disk in
  `<config>/map-tiles` up to about 50 MB, least recently used first out, for as long as the
  tile server's `Cache-Control`/`Expires` allow (7 days when it doesn't say), then checked
  again with `If-None-Match`/`If-Modified-Since`. A kept tile is served when the tile server
  can't be reached. The folder isn't backed up. Nothing is fetched ahead of what's on screen.
- **The skyline** comes from the public Terrain Tiles on AWS
  (`elevation-tiles-prod.s3.amazonaws.com`, zoom 10, about 30 to 60 tiles around the home),
  fetched four at a time the first time it's asked for, worked out from 10 m above the ground at
  the home with the earth's curve taken off, and kept in `<config>/skyline.json`. Only a new
  home location fetches again; a failure isn't retried for 10 minutes. With the setting off it's
  `not_allowed`, and the sky draws made-up hills. The elevation data's sources and their
  credits are listed at <https://github.com/tilezen/joerd/blob/master/docs/attribution.md>.
- **Failures.** A Nominatim error or timeout is `unknown_error` with the translation key
  `lp.online_unreachable`; the picker says so and keeps its offline city list. Tiles that
  don't load put the built-in world map back.
- The tile route isn't offered to MCP agents.

## Declaring routes and commands (for contributors)

- REST: `runewatt_api::routes::RouteSpec` — the router is built from the specs, an enforcement layer
  checks the declared `Need` before the handler runs, undeclared routes are refused, and the same
  specs generate OpenAPI and the MCP tools. Server-provided routes go through
  `runewatt_api::router_with(state, &opts, extra)`.
- WebSocket: `WsExtension::commands()` (required) returns `WsCommandSpec`s; the dispatcher checks
  the `Need` before calling the extension and answers `unknown_command` for anything undeclared.
- Inside handlers use `principal.scopes` / `req.scopes` (`can_read_entity`, `can_call`, …) for
  entity-level filtering; a command or page that shows an entity the caller can't read mustn't
  give away its state or name. Never name a WebSocket param `id` (it's HA's message id). The
  needs a route or command can declare are `runewatt_api::scope::Need`.

## OpenAPI

`GET /api/openapi.json` (any valid token): OpenAPI 3.1 with `x-runewatt-scope` on every operation,
tags = areas (`states`, `services`, `events`, `config`, `history`, `automations`, `registries`,
`plugins`, `dashboards`, `tokens`, `meta`, plus others a part of the server adds, such as
`scripts`, `scenes` and `auth`), and the WebSocket commands under `x-runewatt-websocket`
(`name, summary, scope, params, result, subscription`). It is generated from the same
declarations the server enforces, so it can't drift.

## MCP

`POST /api/mcp` — MCP Streamable HTTP (JSON-RPC 2.0, protocol `2025-06-18`, also `2025-03-26`,
`2024-11-05`), `Authorization: Bearer runewatt_…` with the `mcp` scope. `initialize` returns an
`Mcp-Session-Id` (bound to the token); notifications get `202`; `GET` is `405` (no server stream);
`DELETE` ends the session. Clients that accept only `text/event-stream` get a one-event stream.

| Tool | |
|---|---|
| `list_api_areas` | areas, descriptions, operation counts, how many this token may call |
| `describe_api {area? , operation_id?}` | an area's operations, or one operation's params, body/response schema (with referenced schemas), required scope, `you_can_call`, which `tool` runs it, an example invocation |
| `read_api {operation_id, path_params?, query?}` | runs a `GET` operation through the same REST router and enforcement layer as the same token; refuses anything else. Annotated `readOnlyHint` |
| `run_api {operation_id, path_params?, query?, body?}` | the same for every operation that changes something (`POST`, `PUT`, `PATCH`, `DELETE`); refuses `GET`s |
| `find_entities {query, domain?, area?, limit?, offset?}` | search readable entities by id, name or area |

Reads and changes are separate tools (the Hoard pattern) so an MCP client can allow `read_api`
without asking and confirm each `run_api`. Path params are percent-encoded; the WebSocket, MCP and
OpenAPI routes aren't callable. `call_api`, the single tool before the split, still works for
existing clients (any method) but isn't listed.

### Asking first

Some `run_api` calls don't run at first (since v0.4.35). A call that would change:

- more than 10 entities at once (`entity_id: "all"`, an area, a device; a scene counts its
  members),
- any lock, alarm panel or cover, through its own domain's services or another's
  (`homeassistant.turn_off`),
- tokens (`create_token`, `revoke_token`), or delete an automation, scene or script, or import
  a Home Assistant configuration,

answers instead, changing nothing:

```json
{"confirm_required": true, "done": false,
 "why": ["it changes a lock"],
 "preview": {"service": "lock.unlock", "entity_count": 1,
             "entities": [{"entity_id": "lock.front_door", "name": "Front Door", "state": "locked"}]},
 "confirm": "9f2c…", "expires_in_seconds": 300,
 "next": "Nothing was changed. Show the person what this would do …"}
```

The same call again with `"confirm": "9f2c…"` runs it. The code is good once, for five minutes,
for this token and exactly these arguments; if what the call would touch has changed since (more
lights in the room, say), a new preview comes back. Only calls the token may make are
previewed: one it can't make is refused as before, and a preview names only entities the token
can read. It's a pause for the person, not a lock: an agent can repeat the call itself, so the
token's scopes are still what limits it. MCP clients that ask before each `run_api` show the
second call, preview in view. REST and WebSocket clients aren't asked.

The `initialize` instructions describe the workflow for writing automations: `find_entities`,
`validate_automation`, `dry_run_automation` (and `replay_automation` over recorded history),
then `save_automation` (a draft, with `automations:propose`). See [automations](automations.md#for-ai-agents).
They also describe helping add a device no integration covers, with `plugins:manage`:
`list_network_hosts`, `inspect_network_host` (open ports and what they answer) and
`probe_network_host` (one HTTP, TCP or UDP request and its answer), limited to hosts the last
network scan listed. Plugins › Network › Inspect copies a brief for an agent that starts from
there. See [plugins](plugins.md#inspecting-a-device-with-an-ai-agent-v0617).

Output over 128 KiB is cut (lists keep a prefix with `truncated: {returned, total}`). Every tool call
is logged on the `runewatt::audit` target with the token name, kind, tool, operation and status.

Client config (any MCP client that reads a JSON server list):

```json
{
  "mcpServers": {
    "runewatt": {
      "type": "http",
      "url": "http://127.0.0.1:9288/api/mcp",
      "headers": { "Authorization": "Bearer runewatt_YOUR_TOKEN" }
    }
  }
}
```

Smoke test:

```sh
curl -s http://127.0.0.1:9288/api/mcp -H "Authorization: Bearer $TOKEN" \
  -H 'Content-Type: application/json' -H 'Accept: application/json, text/event-stream' \
  -d '{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"list_api_areas","arguments":{}}}'
```
