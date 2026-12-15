# Plugin API: decisions and evolution rules

This records why `runewatt:plugin@0.2.0` looks the way it does, the rules for changing it,
and what is still open. The reference for what each call does is the WIT itself
([`wit/v0.2.0/runewatt-plugin.wit`](../wit/v0.2.0/runewatt-plugin.wit)) and
[plugins.md](plugins.md). The async track (a working draft selected automatically) and what must
hold before it is frozen are in [wasi-0.3-plan.md](wasi-0.3-plan.md).

## Versions in the tree

| Contract | Status | Who uses it |
|---|---|---|
| `runewatt:plugin@0.2.0` | **current**, frozen | every SDK-built plugin (`runewatt-plugin-sdk` 0.2) |
| `runewatt:plugin@0.1.0` | previous (N-1), frozen, still loads | old packages; `plugins/compat-v0-1` keeps it tested |
| `runewatt:lan@0.1.0` | current extension | LAN plugins (`world imports`, combined with any core version) |
| `runewatt:udp@0.1.0` | current extension | UDP plugins (`govee`, `lifx`, `wiz`, `knx`, `bacnet`, `consoles`, ...) |
| `runewatt:udp@0.2.0` | additive discovery extension | fixed-group multicast receivers and backend local IPv4 address (`xtool`); declare alongside UDP 0.1 |
| `runewatt:udp@0.3.0` | additive IPv6 unicast extension | scoped address/port datagrams through SDK `udp_ipv6`; declare alongside UDP 0.1 |
| `runewatt:ble@0.1.0` | current extension | Bluetooth LE plugins (`ble-sensors`, `bthome`, `switchbot`) |
| `runewatt:serial@0.1.0` | current extension | plugins for devices on the host's serial ports (SDK `serial` module) |
| `runewatt:locale@0.1.0` | current extension | plugins that follow the home's language and regional settings (`virtual-thermostat`) |
| `runewatt:inventory@0.1.0` | current extension | complete inventory reconciliation, including older registry entries (`unifi`) |
| `runewatt:http-stream@0.1.0` | current extension | bounded internet HTTP response streams, including SSE (`miele`) |
| `runewatt:websocket@0.1.0` | current extension | outbound internet WebSockets: text and binary messages both ways (`xsense`) |
| `runewatt:scan@0.1.0` | current extension | the hosts Runewatt's own network scan matched to the plugin's manifest `discovery` patterns (`samsung-tv`) |
| `runewatt:smtp@0.1.0` | current extension | email sent by the host over SMTP, to internet or LAN mail servers (`email`) |
| `runewatt:media-relay@0.1.0` | current extension | addresses speakers play a plugin's media from, without the source's address or credentials (`subsonic`) |
| `runewatt:plugin@0.3.0-draft` | experimental, changes without notice | async implementations (`sdk/experimental`, `plugins/async-hello`) |
| `runewatt:lan@0.2.0-draft` | experimental, changes without notice | async LAN for draft plugins (`plugins/async-lan`) |

Every extension is import-only and self-contained, so it combines with any core version and
versions on its own. [wit/README.md](../wit/README.md) lists each one's capabilities.

UDP 0.2 adds an import-only `discovery` interface; the frozen UDP 0.1 sender contract
is unchanged. SDK `udp_discovery::MulticastReceiver` needs both the exact
`lan:udp-multicast:<group>:<port>` and `lan:udp-bind:<port>` grants. It binds one
exclusive fixed port, joins one IPv4 group, and admits LAN responses only for ten
seconds after this plugin sends to the same group and port using UDP 0.1. Both
versions share the four-socket and six-broadcast/multicast-per-minute limits;
ports below 1024, SSDP 1900 and mDNS 5353 remain reserved. TTL remains one.
`local_address()` returns the LAN backend's local IPv4 address, including when a
remote LAN agent is used, and needs a UDP discovery grant. Unsupported backends
and older agents fail explicitly; they never claim an unjoined receiver worked.
Discovery observation is not identity verification: plugins must validate their
protocol nonce and source, then perform a bounded live identity read before
labelling a result confirmed. A received packet does not grant additional access.

UDP 0.3 adds the `ipv6` interface without changing UDP 0.1 or 0.2. An endpoint
contains an IPv6 literal, destination port and backend interface scope ID. A
link-local address requires an explicit nonzero scope; a configured identity such
as `[fe80::1234%12]:5540` authorizes only that interface. Missing scopes are never
guessed, and link-local CIDRs do not authorize arbitrary interfaces. The existing
`lan:udp:<target>:<port>` and optional `lan:udp-bind:<port>` grants still apply;
declaring the extension alone grants no networking. Sockets are IPv6-only.

The interface sends at most 1232 bytes and receives complete datagrams of at most
2048 bytes. Receive arguments must specify 1..2048 bytes and 0..100 milliseconds;
zero polls, and oversized packets fail instead of being truncated. Production host
operations also have a 250-millisecond ceiling covering session-lock contention,
state persistence and final permission checks. A canceled read restores any consumed
packet only to its still-valid owning socket. Replies must
match the address, scope and port of a successfully contacted, currently authorized
peer. Old and new UDP versions share socket and send budgets. Dropping, revoking
or replacing an instance invalidates its sockets. The LAN agent carries scope
unchanged, using its own interface indexes; an older agent rejects the new request.
Public, loopback, mapped, multicast and reserved discovery destinations remain
unavailable.

`ipv6.browse-mdns` runs mDNS on the host (or LAN agent) and returns each answer's
IPv6 endpoints with their interface scope, SRV port and TXT data. It needs the
`lan:discover:mdns:<type>` grant (declare `runewatt:lan@0.1.0` for it) and shares
that discovery budget. Answered endpoints become `{discovered}` for IPv6 sends only,
with exactly that scope and port; they never widen TCP, HTTP or UDP 0.1 targets, and
a bare link-local answer from discovery v0.1 authorizes no interface. Backends that
cannot report scope fail as unsupported. This transport alone does not implement a
Matter controller.

The HTTP stream extension provides GET-only response resources through SDK `http_stream::Response`.
It uses the existing `network:http` approval and exact configured HTTP allowlist, with the same
public-address resolver, redirect refusal and proxy restrictions as buffered HTTP. At most four
responses may be open per instance. Opening is bounded by ten seconds (or the smaller host HTTP
timeout); reads return at most 64 KiB and wait at most one second, including contention. An empty
chunk means idle, `None` means EOF, and the ordinary cumulative HTTP response size limit closes
oversized responses. Plugins must reconnect deliberately, bound their application framing, and
treat replacement subscriptions as new baselines. Dropping a resource closes it; reconfiguration
and instance replacement invalidate all responses. Permission/configuration checks run again after
pending reads, so an old response cannot deliver bytes into a new account configuration. No LAN
permission is added by this extension.

The WebSocket extension opens outbound WebSockets through SDK `websocket::HostWebSocket`. It
adds no permission: the existing `network:http` approval covers it, and a socket may only go
where a buffered HTTP request could. The URL must be `wss://` to a host in the plugin's
`network.allow`; `ws://` needs `allow_insecure_http`, as `http://` does, and still never
reaches a private address. Opening uses the same public-address resolver (the connection is
pinned to the address that passed the check), platform TLS verification and proxy rules as
HTTP. A redirect or any answer other than the upgrade is an error. The plugin chooses the path
and query (signed URLs work), up to 32 extra headers (the host-managed ones are refused:
`Host`, `Connection`, `Upgrade`, `Sec-WebSocket-*`, hop-by-hop and proxy headers) and up to 8
offered subprotocols; the server's choice is `protocol()`.

Messages are text or binary, both ways, at most 1 MiB each (`websocket_max_message`). The
host answers pings and completes the closing handshake; the plugin sees `Closed { code,
reason }` once, as its last event, and later calls fail. Close codes: 1000 normal, 1006 the
connection dropped, 1008 the plugin fell behind, 1009 a message was too large, or the
server's own. Each instance holds at most 4 sockets (`websocket_max_sockets`); a connect waits
at most 15 s (`websocket_connect_timeout`, or the caller's shorter timeout). Received
messages wait in a queue of at most 256 messages and 2 MiB; a plugin that stops reading loses
the connection (1008), never host memory. `receive` waits at most 1000 ms, and 0 polls, so a
plugin drains its sockets from a timer. Dropping a socket closes it; reconfiguration, stop,
restart, disable and uninstall close every socket, in process and in a separate plugin
process alike (the sockets live in the server, never in the plugin process). A plugin must
reconnect deliberately, with backoff, and re-read state after a reconnect.

The SMTP extension (`wit/smtp/v0.1.0`, SDK `smtp::send` and `smtp::check`) sends email. The
host, not the plugin, speaks SMTP: a plugin passes the server settings (host, port, security,
optional username and password) and one message's parts (sender, optional sender name, 1–10
recipients, subject, plain-text body), and learns whether the server took it. `check`
connects, secures the connection and signs in, then quits without sending. It adds no
permission of its own; where the server is decides which existing grant covers it:

- **Internet servers** need `network:http` with the host in `network.allow` (usually
  `"{config.host}"`). The server process resolves the name, refuses non-public addresses
  (as for HTTP) and connects to the address that passed; the certificate is verified by the
  platform for the configured name. Plain sessions are refused.
- **LAN servers** (a private address, or a name ending in `.local`, `.lan` or `.home.arpa`,
  or without a dot) need `runewatt:lan@0.1.0` and a `lan:tcp:<target>:<port>` grant (usually
  `lan:tcp:{config.host}:{config.port}`). The connection goes through the plugin's LAN
  session, with its checks, audit and rate limits; TLS runs on top, verified the same way. A
  public name that resolves to a private address is refused on both paths.
- **Plain** (no TLS) is accepted only for a LAN server and never with a username or password.
  It is the admin's choice in the plugin's settings, for a relay on their own network.

Each plugin runs one session at a time and at most 60 an hour, 10 at once
(`smtp_sessions_per_hour`, `smtp_session_burst`; checks count), and a session lasts at most
60 s (`smtp_max_timeout`); past the budget, calls fail with `limit-exceeded`. Sessions run in
the server process, so they work the same in process and in a separate plugin process. The
harness's `FakeSmtp` applies the same checks and records each session. What the host
guarantees, whatever the plugin does:

- **Headers are the host's.** `smtp::prepare` writes Date, Message-ID, From, To, Subject and
  the MIME headers itself. Addresses must be plain ASCII `local@domain.tld` (dot-atom local
  part, DNS labels; no quotes, brackets, comments or IP literals), so no address can carry
  a command or a header. Subjects (200 characters) and sender names (64) refuse every control
  character, CR and LF included, and are sent as RFC 2047 encoded words when not plain ASCII.
  The body (64 KiB) is base64 `text/plain; charset=utf-8`, so no line of it can end the DATA
  phase; lines are dot-stuffed anyway. At most 10 recipients (duplicates sent once), 128 KiB
  encoded, and `Auto-Submitted: auto-generated`.
- **TLS is required unless the admin chose otherwise for a LAN server.** Implicit TLS (465)
  handshakes before the greeting; STARTTLS (587) is required when chosen and the session
  stops if the server doesn't offer it (no downgrade). Bytes that arrive between the
  STARTTLS reply and the handshake stop the session (no response injection). The
  certificate must match the configured host name. Plain sessions are only for LAN servers
  and never carry a password: a login without TLS is refused before connecting.
- **All or nothing.** If any recipient is refused, the host sends RSET and QUIT, so no one
  gets the message. The server's SIZE limit is checked before MAIL FROM.
- **Errors are safe to show.** They carry reply codes and fixed text, never the server's
  words, the password or the message; refused credentials, permanent refusals, "try later"
  replies and unconfirmed delivery (the connection dropped after the final dot) are told
  apart. `Login`'s `Debug` redacts the password.

When it is linked, internet servers will be reached under `network:http` with the host in
`network.allow` (public addresses only, resolved and pinned by the host, as for WebSockets),
LAN servers under a `lan:tcp:<target>:<port>` grant through the LAN session's checks and
audit, with a per-plugin message budget. No new permission kind is planned.

The host accepts stable APIs 0.1 and 0.2 and the exact async contract `0.3.0-draft` by default. There is no async setting: the manifest selects the contract, and component linking verifies that the plugin actually implements it. Stable plugins keep their separate synchronous engine. Other prereleases are rejected; a mismatched component fails to load rather than falling back. Embedders can still restrict supported contracts through host policy.

## Why 0.2 instead of growing 0.1

0.1 had several choices that would have forced an incompatible change as soon as anyone
built on them: numeric timer ids, string-only errors from plugins, an untyped event
`origin`, a missing way to ask what the host supports, and no path to change config
without a restart. Fixing these in a new frozen version now is cheaper than carrying
workarounds later. 0.1 plugins keep running unchanged (N-1).

## Decisions

1. **Frozen versions, one directory each.** Released WIT is never edited. A change means
   a new version directory, new host bindings (`v0_2.rs`, ...), and dispatch on the
   manifest's `api` (`manager::ApiVersion`). All version-independent rules (capabilities,
   quotas, naming) live once in `runtime.rs`, so every version enforces the same policy.

2. **One typed `error`, in both directions.** Host calls and plugin handlers return the
   same variant: `denied`, `not-found`, `invalid`, `conflict`, `limit-exceeded`,
   `unavailable`, `timeout`, `unsupported`, `internal`. A plugin's `invalid` reaches Home
   Assistant clients as `service_validation_error` (the caller's mistake), not a server
   error, and `unsupported` from `on-config-changed` means
   "restart me instead". 0.1 handlers could only return a string, so the host could not
   tell a caller mistake from a plugin bug.

3. **Strings for Home Assistant vocabularies, enums for Runewatt's own.** Domains, device
   classes, units, state classes and entity categories are HA's sets. They grow every HA
   release, so a WIT enum would go stale within months. They stay `string`. Closed sets
   that Runewatt owns are enums: `error`, `log-level`, `event-origin`, `response-mode`.

4. **Feature discovery: `host.info` and `host.capabilities`.** `info()` returns the
   contract version, the host build and a list of feature names. Plugins test for
   features instead of comparing versions. Features so far:
   - `http-webdav`: `network:http` accepts PROPFIND and REPORT under the existing URL permissions.
   - `todo-services`: standard task actions and scoped item reads/subscriptions (docs/tasks.md).
   - `config-reload`: `on-config-changed` is called before falling back to a restart.
   - `entity-extra`: `entity-description.extra` keys are applied.
   - `tag-scans`: a permitted source event with `tag_scan: true`, `tag_id` and an owned
     event `entity_id` marked `tag_scanner: true` produces a native `tag_scanned` event.
     The host requires an available reader and derives its device ID from the registry;
     incoming device/plugin IDs cannot override that identity. Tag IDs are nonempty,
     at most 255 UTF-8 bytes and contain no control characters. A source event cannot
     simultaneously request a device trigger or be named `tag_scanned` itself.
   - `tracker-location`: opt-in `extra.resolve_tracker_location` resolves device tracker
     coordinates or `in_zones` against zones covered by its entity-read grants.
   - `entity-force-update`: boolean `extra.force_update` records identical reports as
     state changes and history samples. Ownership and write-rate limits still apply.
   - `camera-stream`: the host plays video for `camera` entities whose owner answers
     `camera.stream_source` (docs/cameras.md).

   - `camera-content`: private `camera.stream_source` can return `snapshot_content: true`.
     The signed camera snapshot endpoint then reads the provider using the image-content
     contract below in the `camera` domain. `snapshot_only: true` in entity attributes
     lets viewers skip video transports. See [cameras](cameras.md).
   - `camera-snapshot-api-key`: `snapshot_headers` from `camera.stream_source` may carry
     `X-API-Key` besides `Authorization` and `Cookie`, for devices that take an API key.
   - `image-content`: `runewatt/image/read` serves `image.*` content to scoped viewers.
     The core privately asks the owner for `content_source`: either `{revision, url}`
     (HTTP(S), checked against the owner's LAN grants), or `{revision, size, content_type}`.
     Byte sources answer `content_chunk` with `{revision, offset, data}`; `data` is base64
     for the next 32 KiB (short only at EOF). Requests carry the exact entity and revision.
     Changed content must reject old revisions. Replies stay below the existing JSON limit;
     image bytes/URLs belong outside entity attributes. Supported browser formats are PNG,
     JPEG, WebP and GIF. The core bounds total size, concurrency and read time.

   `capabilities()` lists what the user actually granted, so a plugin can switch off an
   optional feature up front instead of waiting for `denied`. **New behavior inside an
   existing version is announced by a new feature name, never by a version check.**

5. **Named timers.** `timers.schedule(key, delay-ms, repeat-ms)` and `cancel(key)`.
   Scheduling an existing name replaces it, and `on-timer(key)` tells the plugin which
   timer fired without it keeping an id table. Numeric ids leaked host bookkeeping into
   every plugin and made "replace the poll timer" a three-step race.

6. **Subscriptions carry an entity filter.** `subscribe({event-type, entity-ids})`. The
   host drops non-matching events before they wake the plugin, which matters once a home
   has thousands of entities. Subscribing to the same type again replaces the filter.

7. **`entities.update-many`.** Batches up to 256 updates in one crossing and returns one
   result per entry. Bridges (MQTT, Z-Wave) update dozens of entities per poll.

8. **Re-registering updates the description.** `register` with a known
   (domain, unique-id) re-attaches to the same entity id and replaces its metadata. A
   plugin can rename an entity or fix its device class without the user losing history.

9. **Fuller `device-info`.** It gains `connections` (MAC, Zigbee and similar),
   `model-id`, `serial-number` and `via-device`, matching HA's device registry, so bridges
   can model hub → child devices. For security, a connection that matches another
   integration's device is dropped instead of merging the two devices. The exception is a
   MAC the host itself sees at the device's LAN address: a plugin may give that address as
   an `("ip", ..)` connection (SDK `DeviceInfo::address`) on a device without `via-device`,
   if its `lan:` grants reach it; the host never guesses one. It looks the MAC up in its
   neighbor table, never for the router or itself, and joins the device
   with another integration's device that has the same MAC. It never joins two devices of
   the same plugin, a hub's children, or a device with a lock, alarm panel or camera; the
   owner can separate a join from the device page. The older device stays, and the joined
   one's id still names it (`former_ids`), so automations, scripts, device triggers and
   links made with either id keep working; separating gives the id back to its own device.

10. **An escape hatch for entity fields: `extra`.** `entity-description` has
    `enabled-by-default` plus `extra: option<json>`. The host applies only keys in
    `bridge::ENTITY_EXTRA_KEYS` (`translation_key`, `force_update` and
    `resolve_tracker_location`) and ignores the rest. When HA
    adds an entity field, Runewatt allow-lists the key and announces it through the
    `entity-extra` feature. No new contract version is needed.

    The SDK's `EntityDescription::force_update(bool)` selects forced reporting. Use
    `Entity::report` for a new measurement even when its value repeats; `Entity::set`
    continues to skip identical writes locally. The option belongs to the description,
    not the state attributes. Re-registering replaces it; omitting it disables forcing.
    Older hosts ignore it, so plugins needing repeated history samples should check
    `host_info::has_feature("entity-force-update")` (available from v0.7.42).

11. **Incoming and outgoing calls are separate types.** `service-call` (to the plugin)
    always carries a `context`. `outgoing-call` (from the plugin) has none: the host
    fills in the context from the call chain, so a plugin cannot forge a user or parent
    context.

12. **`on-config-changed`.** The server validates the new config against the schema and
    offers it to the running plugin. `Ok` means it was applied live. `unsupported` (the
    SDK default) means restart with the new config, as 0.1 always did. The
    virtual-thermostat example applies tick and sensor changes live and asks for a
    restart only on a rename.

13. **`runewatt:lan` stands alone.** It has its own `types` (error, HTTP records) and a
    `world imports`. It combines with any core version, so the extension and the core
    contract version independently. `runewatt:udp`, `runewatt:ble`, `runewatt:serial` and
    `runewatt:locale` follow the same rule. The SDK world includes the core world and every
    extension ([`sdk/wit/world.wit`](../sdk/wit/world.wit)).

14. **JSON payloads stay strings.** Attributes, event data, service data, responses and
    config cross as JSON text, the shape HA uses. The host validates and size-caps it.
    A WIT-typed value tree would cost more to cross the boundary and gain nothing for
    HA-shaped data.

15. **The draft reuses 0.2's synchronous interfaces.** `runewatt:plugin@0.3.0-draft`
    imports `types`, `host`, `entities`, `storage`, `log` and `config` from 0.2. Only the
    interfaces that benefit from async are redefined (`services`, `events`, `timers`,
    `http`, the exports). Fixes to those shared interfaces therefore land once, and the
    final 0.3 can keep them.

16. **The draft's `events.subscribe` is `async` and returns a `stream<event>`.** It is
    async so that the subscription is registered before the call returns. An event fired
    right after `subscribe` resolves is never missed. Without that guarantee every
    "subscribe, then act" plugin would race. When the plugin falls behind and the
    per-stream queue (the mailbox size) is full, new events are dropped, the same as the
    sync mailbox.

17. **The experimental SDK is a separate crate.** Cargo features unify across a
    workspace. An `experimental` feature on `runewatt-plugin-sdk` would switch every plugin
    in the workspace to the draft world. `runewatt-plugin-sdk-experimental` (`sdk/experimental`)
    is its own crate, version 0.0.x.

18. **Setup guidance is signed data, not code.** A manifest's `setup` block can carry
    numbered `steps`, `links` to where a key is made (with an optional QR code) and
    `help_fields` that get a "How to get this" disclosure ([plugin-setup.md](plugin-setup.md#steps-and-links)).
    Links can't carry data out: a fixed link is `https` to a host the plugin already declares
    in `network.allow` (or the same registered name), and the only dynamic part allowed is
    a whole host taken from a non-secret setting the plugin's own capabilities reach. So a
    link names no party the person hasn't already agreed the plugin may talk to, and nothing
    a plugin learns at run time, a secret above all, can get into a link or QR code. A link
    to a page on another host has to go in the steps as text, where it isn't clickable.

## Rules for changing the API

- **Additive and behavior-compatible?** Ship it inside the current version and add a
  feature name to `v0_2::FEATURES`. Examples: a new `extra` key, a new error message,
  a raised limit.
- **New function, new field, new variant case?** That needs a new version (0.3). WIT
  records and variants cannot grow without breaking existing components.
- **New HA vocabulary value?** Nothing to do, because those are strings.
- **Removing anything?** Only by dropping a version from the supported range, and only
  N-2 and older.
- Every version gets a fixture plugin that is built from its own frozen WIT, not the SDK,
  plus a host test that loads it (`previous_contract_still_runs`).

## Migrating a plugin from 0.1 to 0.2 (SDK users)

Bump `runewatt-plugin-sdk` to 0.2 and set `"api": "0.2.0"` in the manifest.

| 0.1 | 0.2 |
|---|---|
| `timers::set_interval(d)` / `set_timeout(d)` → id | `timers::every("name", d)` / `after("name", d)`; `cancel("name")` |
| `fn on_timer(&mut self, id: u64)` | `fn on_timer(&mut self, timer: &str)` |
| `events::subscribe("state_changed")` + filter in `on_event` | `events::subscribe_entities("state_changed", &[id])` |
| `Err("text".into())` from handlers | still works (becomes `internal`); prefer `invalid!(...)`, `Error::unsupported(..)`, `Error::not_found(..)` |
| `event.origin == "LOCAL"` | `event.origin == EventOrigin::Local` |
| restart on every config save | optional `fn on_config_changed(&mut self, config)` |

The deprecated `set_interval`/`set_timeout` shims remain in the 0.2 SDK. They use the
fixed names `"interval"` and `"timeout"`, so two of them replace each other: move to
named timers.

## Open issues

- **Entity-filtered subscriptions for non-entity events.** The filter matches
  `data.entity_id` only. Device triggers (`zha_event`, `device_id`) may need a second
  key.
- **LAN session contention (host, not contract).** One plugin's `runewatt:lan` calls share
  one session. In the async draft, reads and accepts wait without holding it, but
  connect, LAN HTTP and discovery hold it for their duration, so a slow connect delays
  the same plugin's other LAN calls (never another plugin's). Splitting the session's
  policy check from its I/O would remove this.

Resolved in the draft (see [wasi-0.3-plan.md](wasi-0.3-plan.md)): context propagation
for async plugins (`call-scope`), and async `runewatt:lan` (`runewatt:lan@0.2.0-draft`).
