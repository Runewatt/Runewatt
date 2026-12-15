# Runewatt WIT packages

Each released version lives in its own directory and is **frozen**: never edit a released
WIT file. New versions are new directories. The host generates bindings per version and
dispatches on the manifest's `api` field. It supports the current version N and the
previous version N-1. The decisions behind the current contract, and the rules for
changing it, are in [docs/plugin-api.md](../docs/plugin-api.md).

| dir | package | status |
|---|---|---|
| `v0.2.0/` | `runewatt:plugin@0.2.0` | **current** |
| `v0.1.0/` | `runewatt:plugin@0.1.0` | previous (N-1), still loads |
| `lan/v0.1.0/` | `runewatt:lan@0.1.0` | current optional extension |
| `locale/v0.1.0/` | `runewatt:locale@0.1.0` | current optional extension: language, regional settings, run-time translation ([docs/localization.md](../docs/localization.md)) |
| `udp/v0.1.0/` | `runewatt:udp@0.1.0` | current optional extension: UDP datagrams to and from LAN devices, under `lan:udp*` grants ([docs/plugins.md](../docs/plugins.md#udp-runewattudp)) |
| `udp/v0.2.0/` | `runewatt:udp@0.2.0` | additive optional discovery extension: fixed-group multicast receivers and local IPv4 address, alongside UDP 0.1; same grants, budgets and reserved-port rules ([docs/plugin-api.md](../docs/plugin-api.md)) |
| `udp/v0.3.0/` | `runewatt:udp@0.3.0` | additive scoped IPv6 unicast extension; declare alongside UDP 0.1 for existing destination/bind grants; no multicast or discovery ([docs/plugin-api.md](../docs/plugin-api.md)) |
| `ble/v0.1.0/` | `runewatt:ble@0.1.0` | current optional extension: Bluetooth LE advertisements and GATT connections, under `ble:*` grants ([docs/plugins.md](../docs/plugins.md#bluetooth-runewattble)) |
| `serial/v0.1.0/` | `runewatt:serial@0.1.0` | current optional extension: serial ports on the host (USB serial adapters included), under `dev:serial:*` grants ([docs/plugins.md](../docs/plugins.md#serial-ports-runewattserial)) |
| `backup/v0.1.0/` | `runewatt:backup@0.1.0` | current optional extension: keeping Runewatt's off-site backup copies, under the `backups:store` grant ([docs/plugins.md](../docs/plugins.md#backup-storage-runewattbackup)) |
| `inventory/v0.1.0/` | `runewatt:inventory@0.1.0` | current optional extension: reconcile only the calling plugin's complete inventory; no extra capability ([docs/plugins.md](../docs/plugins.md#complete-inventories-runewattinventory)) |
| `http-stream/v0.1.0/` | `runewatt:http-stream@0.1.0` | current optional extension: bounded internet GET responses and SSE under the existing `network:http` grant ([docs/plugin-api.md](../docs/plugin-api.md)) |
| `websocket/v0.1.0/` | `runewatt:websocket@0.1.0` | current optional extension: outbound WebSockets (text and binary) to allowed internet hosts under the existing `network:http` grant ([docs/plugin-api.md](../docs/plugin-api.md)) |
| `scan/v0.1.0/` | `runewatt:scan@0.1.0` | current optional extension: the hosts the server's own network scan matched to this plugin's manifest `discovery` patterns, under `lan:discover:hosts` ([docs/plugins.md](../docs/plugins.md#hosts-runewatts-scan-matched-runewattscan)) |
| `smtp/v0.1.0/` | `runewatt:smtp@0.1.0` | current optional extension: email sent by the host, to internet mail servers under `network:http` or LAN ones under `lan:tcp` grants ([docs/plugin-api.md](../docs/plugin-api.md)) |
| `media-relay/v0.1.0/` | `runewatt:media-relay@0.1.0` | current optional extension: short-lived Runewatt addresses speakers play a plugin's media from, fetched by the server under the plugin's existing `lan:http` or `network:http` grants ([docs/plugins.md](../docs/plugins.md#media-for-speakers-runewattmedia-relay)) |
| `experimental/v0.3.0-draft/` | `runewatt:plugin@0.3.0-draft` | experimental async (WASI 0.3); **not frozen**, changes without notice |
| `lan/experimental/v0.2.0-draft/` | `runewatt:lan@0.2.0-draft` | async LAN for draft plugins; reuses 0.1's types; **not frozen** |

The stable worlds are WASI-0.2 compatible (no `async` functions, `stream` or `future`
types), so guests in any language with p2 tooling can target them. The draft is the
exception: it is the WASI 0.3 track, loaded only when the server setting
**Experimental async plugins** is on. See [docs/wasi-0.3-plan.md](../docs/wasi-0.3-plan.md).

## Extensions

`runewatt:lan` is an **import-only** extension with its own `types` (error and HTTP
records) and a `world imports` (`http-local`, `tcp`, `discovery`, `keystore`, `wake`,
`listener`, `advertise`). It adds no exports, so the handler surface is unchanged, and it
combines with any core version:

```wit
world plugin {
    include runewatt:plugin/plugin@0.2.0;
    include runewatt:lan/imports@0.1.0;
}
```

The SDK ([`sdk/wit/world.wit`](../sdk/wit/world.wit)) and the harness
([`crates/runewatt-plugin-harness/wit/world.wit`](../crates/runewatt-plugin-harness/wit/world.wit))
both use that world, with the other extensions below included the same way. wit-component
drops the imports a plugin never calls, so a cloud-only plugin's component contains no
`runewatt:lan` imports and loads on a host without the extension. A plugin that does import
`runewatt:lan/*` must declare `"extensions": ["runewatt:lan@0.1.0"]` in its manifest and
request `lan:*` capabilities; see [docs/plugins.md](../docs/plugins.md#lan-access-runewattlan).

`runewatt:locale` follows the same rules: import-only, self-contained, declared as
`"extensions": ["runewatt:locale@0.1.0"]`. It needs no capability. So does `runewatt:udp`,
declared as `"extensions": ["runewatt:udp@0.1.0"]`, with `lan:udp:<target>:<port>`,
`lan:udp-broadcast:<port>`, `lan:udp-multicast:<group>:<port>` and `lan:udp-bind:<port>`
capabilities, `runewatt:ble`, declared as `"extensions": ["runewatt:ble@0.1.0"]`, with
`ble:scan:service:<uuid>`, `ble:scan:manufacturer:<company>`, `ble:scan:name:<prefix>` and
`ble:connect:{discovered}` or `ble:connect:{config.<key>}`, and `runewatt:serial`, declared as
`"extensions": ["runewatt:serial@0.1.0"]`, with `dev:serial:usb:<vid>:<pid>` (four hex digits
each) or `dev:serial:{config.<key>}`. One plugin has a serial port open at a time, and the
sticks Runewatt runs Zigbee2MQTT and Z-Wave JS on are never handed out.

Bindings that need several packages pass every directory, e.g.
`path: ["wit/v0.2.0", "wit/lan/v0.1.0", "wit"]`. The draft also needs `wit/v0.2.0`,
because it imports 0.2's synchronous interfaces, and the LAN draft needs `wit/lan/v0.1.0`
for the same reason (`sdk/experimental/wit/world.wit` combines the two drafts).
