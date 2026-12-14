# Runewatt core server

Three crates: **runewatt-core** (runtime + data model), **runewatt-api** (HA-compatible HTTP/WS),
**runewatt-server** (binary + wiring + everything built in: the recorder, automations, helpers,
plugins, the demo integration and more).

```
           ┌──────────────── runewatt-server ────────────────┐
 clap/env ─┤ start(): load core → onboard → demo → serve   │
           │            │                    ▲             │
           │            ▼                    │             │
           │   runewatt-api::router(AppState{Runewatt, AuthStore, LoginLimiter})
           │     REST /api/*      WS /api/websocket   static SPA (--web-dir)
           └────────────┬───────────────────────────────────┘
                        ▼
  runewatt-core::Runewatt { bus: EventBus, states: StateMachine, services: ServiceRegistry,
                        registries: {entities, devices, areas}, config: CoreConfig }
                        └── persisted to <config>/.storage/* (HA envelope, atomic, 0600)
```

## Module map

| Crate / module | Purpose |
|---|---|
| `core::entity_id` | `EntityId` (HA `VALID_ENTITY_ID` rules, ≤255, domain ≤64), `slugify` |
| `core::context` | `Context {id (ULID), parent_id, user_id}` |
| `core::state` | `State` — exact HA JSON key order; `as_compressed()` / `compressed_diff()` for `subscribe_entities` |
| `core::state_machine` | `StateMachine::set/remove/get/all` with HA `last_changed`/`last_updated`/`last_reported` semantics; fires `state_changed` (under the write lock, so bus order = write order) or `state_reported` |
| `core::event` | `EventBus` (tokio broadcast, cap 8192), `Subscription` (type filter, lag-tolerant, listener counts) |
| `core::service` | `ServiceRegistry` — `register`/`register_fn`/`remove`/`call`; `SupportsResponse`; required-field checks; target expansion (`entity_id` incl. `all`, `device_id`, `area_id` via device inheritance) |
| `core::registry` | Entity / device (2026.8 shape: `config_entry_id`, `config_subentry_id`, `parent_device_id`; deprecated `config_entries`/`via_device_id` derived) / area registries |
| `core::storage` | `.storage/<key>` JSON with `{version, minor_version, key, data}`, atomic writes, 0600 files / 0700 dir. `DebouncedStore`: registries mark themselves dirty and a background thread writes the latest snapshot at most every 2 s, flushed on shutdown (v0.2 gate H1-b) |
| `core::config` | `CoreConfig` + `/api/config` payload |
| `core::runewatt` | `Runewatt` handle, components list, run state |
| `api::auth` | Users (`is_owner`, `is_admin`), usernames and Argon2id passwords, sessions (kind `session`: refresh tokens, with 30-minute access tokens signed per session; see docs/accounts.md), scoped tokens (`runewatt_` + 43 base64url chars, SHA-256 at rest; kind, expiry, last used; legacy `hth_` = `admin`), minting/revocation rules, `LoginLimiter` (10 failures / 10 min → 15 min IP ban) |
| `api::scope` | Scope grammar, `ScopeSet` (`can_read_entity`, `can_call`, `can_subscribe`, `covers_all`), `Need` (what a route/command requires) |
| `api::routes` | `RouteSpec`: REST routes built from declarations + the enforcement layer (default deny) |
| `api::tokens` | `runewatt/tokens/*` (WS) and `/api/runewatt/tokens` (REST) |
| `api::openapi` | `/api/openapi.json` generated from the declarations |
| `api::mcp` | `/api/mcp`, the five-tool MCP endpoint (see `docs/api.md`) |
| `api::login` | HA's login flow over HTTP (`/auth/login_flow`, `/auth/token`, `/auth/revoke`), passkeys (`/auth/passkey/*`); see docs/accounts.md |
| `api::users` | Accounts over the WebSocket with HA's commands (`config/auth/*`, `config/auth_provider/homeassistant/*`) |
| `api::activity` | The activity log: who changed what, and through which door (REST, WebSocket or MCP) |
| `api::rest` | REST endpoints |
| `api::ws` | WebSocket protocol |
| `server::demo` | Demo light (dimmable), switch, sun-elevation sensor, two devices, "Living Room" area |

## HA API coverage

**REST** — `GET /api/`, `GET /api/config`, `GET /api/core/state`, `GET /api/states`,
`GET|POST|DELETE /api/states/{entity_id}` (POST/DELETE admin-only; 201 + `Location` on create),
`GET /api/services`, `POST /api/services/{domain}/{service}[?return_response]` (returns states
changed in the call's context, or `{changed_states, service_response}`), `GET /api/events`,
`POST /api/events/{event_type}` (admin-only; `state_changed` refused), `GET /api/calendars` and
`GET /api/calendars/{entity_id}?start=…&end=…` (`states:read` per calendar; docs/calendars.md).

**WebSocket** — `auth_required → auth → auth_ok | auth_invalid` (10 s timeout, close on failure),
strictly increasing ids (`id_reuse`), batched (array) client messages accepted,
`ping`, `supported_features` (accepted; server never batches), `auth/current_user`, `get_states`,
`get_config`, `get_services`, `get_panels` (empty), `frontend/get_themes` (empty),
`frontend/get_user_data` and `frontend/set_user_data` (each account's app settings, kept on the
server; not for share links; 100 keys of up to 64 KiB each), `call_service`
(runs concurrently; result `{context, response?}`), `fire_event` (admin), `subscribe_events`
(no type = admin; non-admin limited to HA's allowlist), `unsubscribe_events`,
`subscribe_entities` (initial `a`, then `a`/`c`/`r` diffs with `s/a/c/lc/lu`),
`config/entity_registry/list|get|list_for_display|update|remove`,
`config/device_registry/list|update`, `config/area_registry/list|create|update|delete`,
`config/floor_registry/list|create|update|delete`, `config/label_registry/list|create|update|delete`
(`floor_id` and `label_id` targets resolve like `area_id`),
`config/auth/*` and `auth/long_lived_access_token` (accounts and tokens, docs/accounts.md),
`person/*`, `render_template`, `subscribe_trigger`, `execute_script`,
`persistent_notification/subscribe` and `persistent_notification/get` (docs/notifications.md),
and from server extensions
`history/history_during_period`, `logbook/get_events` and `logbook/event_stream` (docs/api.md),
`runewatt/calendars/events` (docs/calendars.md), `recorder/*` statistics (docs/statistics.md)
and `energy/*` (docs/energy.md).
Error codes used: `invalid_format`, `id_reuse`, `not_found`, `unknown_command`, `unauthorized`,
`not_allowed`, `service_validation_error`, `home_assistant_error`. Slow clients are disconnected once
4096 messages **or 16 MiB** are queued (v0.2 gate N2).

`/api/error_log` returns the server's recent log as text, admins only (docs/api.md#server-log).

**Not yet**: `/api/history` (REST; the WS history command exists), `/api/logbook`,
server-side message coalescing, config entries.

**HA fidelity details.**
- Area and device targets skip disabled, hidden and `entity_category` (config/diagnostic)
  entities, as HA's `async_extract_referenced_entity_ids` does. Explicit entity ids still reach
  them.
- Match-all (`*`) event subscribers don't receive `state_reported` or `homeassistant_close`
  (HA's `EVENTS_EXCLUDED_FROM_MATCH_ALL`).
- **Restore state:** on shutdown and every 15 minutes, the last state of every *registered*
  entity is saved to `.storage/core.restore_state`. On start, those entities come back as
  `unavailable` with their attributes plus `"restored": true` until their integration sets
  them, which is what HA shows. Unregistered states (`POST /api/states`) are not restored,
  like HA.

## Server-side pieces (runewatt-server)

| Module | Purpose |
|---|---|
| `entity_services` | `EntityServiceRouter`: HA's entity-platform dispatch. Integrations *claim* entities with a handler; the router registers each domain's standard services (`light.turn_on`, `climate.set_temperature`, `cover.open_cover`, …) once, splits each call's resolved targets by owner and calls every owner with only its own entities. Owners run concurrently, each with a deadline; the call succeeds if any owner did (partial success, failures logged). Secret fields (`code`) only go to owners whose entities were named explicitly. The demo integration and every plugin use it. |
| `recorder` | History fed by `state_changed`; serves `history/history_during_period` (minimal/compressed format, start-time state included). Two layers: the last 48 h in memory, bounded in bytes (attributes over 16 KiB aren't recorded, identical attributes are shared, ≤ 1 MiB and 2,880 points per entity, ≤ 64 MiB total, evicting from the largest series), and `history.db` (SQLite) on disk for as long as Settings › Server › History keeps it, purged by age and size. |
| `restore` | `core.restore_state`: periodic + shutdown save, start-up placeholders (see above). |
| `plugins` | `PluginSystem` (install/verify/load/unload, catalogs, stats) and the `runewatt/plugins/*` WS API; `plugins::bridge::CoreBridge` implements the plugin host's `HostBridge` on runewatt-core. See docs/plugins.md → Host integration. |
| `settings` | Server settings changed from the web (`runewatt/settings/*`), on top of the start-up flags. See [Settings](#settings). |

The other modules have their own pages: `automations` (docs/automations.md), `scripts`,
`scenes`, `helpers`, `person` and `zone` (docs/scripts.md, docs/scenes.md, docs/helpers.md,
docs/people.md), `dashboards` (docs/dashboards.md), `statistics` and `energy`
(docs/statistics.md, docs/energy.md), `camera` (docs/cameras.md), `mobile_app` and `notify`
(docs/mobile-app.md, docs/notifications.md), `backup` and `offsite` (docs/backups.md),
`ha_bridge` and `ha_import` (docs/ha-bridge.md, docs/migrating-from-home-assistant.md),
`mqtt_broker` (docs/mqtt-broker.md), and `radios`, `zigbee` and `zwave` (docs/radios.md).

**WebSocket extensions.** Commands outside HA's core protocol are provided through
`runewatt_api::ext::WsExtension` (one-shot `command` or validated `subscribe`), registered with
`AppState::with_extension`. Unknown commands fall through every extension to `unknown_command`.

## Security defaults

- Binds `127.0.0.1:9288` unless told otherwise.
- First run creates an owner/admin and prints a token once; it is also written to
  `<config>/initial_token` (0600). Only SHA-256 digests are stored, and Argon2id hashes for
  passwords (docs/accounts.md).
- Everything under `/api` needs a bearer token (WS authenticates in-band, as HA does), and every
  REST route and WS command declares the scope it needs; undeclared ones are refused. Limited
  tokens only see entities their `states:read` globs match — see `docs/api.md`.
- CORS only for the home's own addresses (Settings › Home › Addresses: external, internal and
  other addresses, read at each request) and the origins allowed for other web apps (Settings ›
  Server, or `--cors-origin`). Origins match by scheme, host and port. 1 MiB request bodies, 4 MiB WS messages.
- `nosniff`, `X-Frame-Options: DENY`, `Referrer-Policy: no-referrer`, COOP, Permissions-Policy,
  strict CSP with `connect-src 'self'`. The UI served by Runewatt can only talk to that server;
  run the UI from the dev server to point it elsewhere.
- Revoked tokens: the auth store is re-read when its file changes (so `runewatt-server token
  revoke` takes effect in a running server), and every WebSocket re-checks its token every 10 s
  and closes if it was revoked.
- The failed-login ban table is capped at 10,000 addresses (expired entries first, then oldest
  non-banned).

## Settings

Nearly every option is a **setting** you change in the web app (Settings), with a search box
that finds it by name or description. Command-line flags only give starting values:

- A setting saved in the web app wins over its flag. **Reset** clears it, going back to the flag.
- Saved settings live in `<config>/.storage/runewatt.settings`, so backups and restores include
  them. An unknown or invalid saved value is dropped with a warning instead of stopping Runewatt.
- The home's own settings (name, location, units, time zone, currency, addresses) are HA's core
  config and are saved in `core.config`; changing one fires `core_config_updated`.
- Each setting says when it applies: **now**, **restarts plugins** (running plugins are reloaded
  under the new value: Local network and Plugin limits), or **after restart** (Runewatt shows
  "Restart Runewatt to apply" until it has restarted).
- Only the config folder (`--config-dir`), the listen address (`--bind`), the web folder
  (`--web-dir`) and `--allow-unsigned` are start-up only; they're shown read-only under
  Settings › Server. These three folder and address flags also read `RUNEWATT_CONFIG_DIR`,
  `RUNEWATT_BIND` and `RUNEWATT_WEB_DIR`, for containers. Other environment variables the server
  reads:
  - `RUNEWATT_PLUGIN_ISOLATION` (`--plugin-isolation`; docs/systemd.md), and the plugin
    process's tuning variables (docs/process-isolation.md#environment-variables);
  - `PUID` and `PGID`, the user to switch to when started as root (docs/docker.md);
  - `TZ`, the home's time zone on first start;
  - `RUNEWATT_BACKUP_KEY`, for `backup restore`;
  - `RUNEWATT_LAN_LOOPBACK=1`, which keeps plugin sockets on this machine for tests
    (docs/development.md#testing).

| Page | Settings |
|---|---|
| Home | name; coordinates (one field: latitude and longitude, pasted from a map, a map link or degrees-minutes-seconds), elevation, home radius; units, time zone, currency, country, language; external, internal and other addresses; trusted proxies (docs/tailscale.md) |
| Local network | announce address (mDNS), extra LAN hosts, this machine's addresses, gateways, first listener port; the built-in MQTT broker (on or off, port, user name, password, devices without a password) |
| Plugins | run plugins, engine (Cranelift / Pulley), experimental async plugins, separate plugin process (docs/process-isolation.md); catalog address, name, refresh interval, system proxy; local catalogs |
| Plugin limits | memory and work per call, call and start-up time; service-call deadline, calls at once, missed answers; restart back-off and crash limit; entities, state memory, update and event rates; timers and subscriptions; storage; log rate; message, attribute, request and response sizes |
| Server | allowed web origins (CORS), demo house; how long to keep history and automation runs, and their size limits; camera WebRTC, its address, viewers per camera; read-only start-up values |
| Home Assistant | bridge mode: address, access token, entities to mirror or leave out, diagnostic entities, HA actions to offer (docs/ha-bridge.md) |
| Backups | how often and at what hour, how many to keep, history included or not, folder; off-site copies (docs/backups.md) |
| Radios | no settings of its own: the Zigbee and Z-Wave sticks plugged in, and what Runewatt needs to use them (docs/radios.md) |

Every setting is declared once in `crates/runewatt-server/src/settings.rs` (page, section, label,
help, the values it takes, how it maps onto the server options, when it applies). The web pages
are built from that declaration, so adding a setting needs no web code. WebSocket API (admin):

```jsonc
{"type": "runewatt/settings/get"}
// -> {pages: [{id, label, blurb}],
//     settings: [{key, page, section, label, help, unit, kind, applies, value, default, saved}],
//     restart_pending: [key], startup: [{label, value, flag}]}
{"type": "runewatt/settings/update", "changes": {"max_entities": 200, "lan_advertise_ip": null}}
// -> the same view. null resets a setting. Values are checked first (ranges, addresses, and
//    rules across settings); if any is refused nothing changes.
```

### Temperature units

**Settings › Home › Units** picks Metric (°C, km) or US units (°F, mi). Devices report in whatever unit
they use, and Runewatt converts before a state is stored, so the web app, the API, automations
and history all read one unit (`crates/runewatt-core/src/units.rs`):

| Entity | Converted |
|---|---|
| `sensor` with `device_class: temperature` and a unit of °C, °F or K | the state and `unit_of_measurement` |
| `climate`, `water_heater` with a `temperature_unit` attribute | current and target temperatures, the low and high targets, min and max; `target_temp_step` becomes 0.5 °C or 1 °F |
| `weather` with a `temperature_unit` | temperature, apparent temperature, dew point, and the same in each forecast |

- Readings keep the device's precision, plus one decimal going from °F to °C: 70 °F reads 21.1 °C,
  and 21.5 °C reads 70.7 °F.
- `climate.set_temperature` and `water_heater.set_temperature` are asked in the home's unit and
  reach the device in its own, rounded to its own step. A call to thermostats in different units
  goes to each in its unit.
- Changing the setting converts everything at once, without restarting plugins.
- An entity that doesn't say its unit is taken to be in the home's unit already.
- Plugins always see their own entities' calls in the unit they reported in. Mirrored Home
  Assistant entities are converted from Home Assistant's own units (docs/ha-bridge.md).

## Running

```sh
cargo run -p runewatt-server -- --config-dir ./runewatt-config            # demo entities on
cargo run -p runewatt-server -- --web-dir web/dist --cors-origin http://localhost:5173
cargo run -p runewatt-server -- token create --name "tablet" --scope 'states:read:*' --scope config:read
TOKEN=$(cat runewatt-config/initial_token)
curl -H "Authorization: Bearer $TOKEN" localhost:9288/api/states
```

## Integration points for the plugin `HostBridge`

Everything goes through a cloned `runewatt_core::Runewatt`:

| Plugin capability | Core call |
|---|---|
| set state | `runewatt.states.set(EntityId, state, Attributes, SetStateOptions{force_update, context})` |
| remove state | `runewatt.states.remove(&EntityId, Option<Context>)` |
| read state | `runewatt.states.get(&id)` / `all()` / `all_in_domain(d)` |
| register entity | `runewatt.register_entity(EntityRegistration{domain, platform, unique_id, original_name, device_id, ..})` → `EntityEntry.entity_id` |
| register device | `runewatt.registries.devices.get_or_create(DeviceInfo{identifiers, name, ..})` |
| fire event | `runewatt.bus.fire(event_type, data, Context)` |
| subscribe | `let mut sub = runewatt.bus.subscribe(Some("state_changed")); sub.recv().await` (drop = unsubscribe) |
| claim an entity for entity services | `router.claim(entity_id, owner, handler)` (see `entity_services`) |
| register service | `runewatt.services.register(domain, service, ServiceDescription{fields, target, supports_response, ..}, handler)` where `handler: Arc<dyn Fn(ServiceCall) -> BoxFuture<'static, Result<Option<Value>, ServiceError>>>`; `ServiceCall.targets()` gives resolved entity ids, `call.context` should be used for resulting state writes |
| unregister service | `runewatt.services.remove(domain, service)` |
| call service | `runewatt.services.call(domain, service, data, target, Context, return_response).await` |
| mark loaded | `runewatt.add_component(name)` |
