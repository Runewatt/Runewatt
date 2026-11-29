# Writing this Runewatt plugin (for AI coding agents)

You're helping someone connect a device to Runewatt, a home server, by writing a plugin.
The plugin is Rust compiled to a WebAssembly component (`wasm32-wasip2`). Runewatt runs it
in a sandbox that can reach only what its manifest asks for and the person approves.

The goal is a plugin that turns one kind of device into entities (switches, lights,
sensors...) the person can see and control. Keep it small and specific to their device.

## The files

| File | What it is |
| --- | --- |
| `pkg/runewatt-plugin.json` | The manifest: id, name, what entity types it makes, the capabilities it asks for and why, and its settings (`config_schema`). |
| `src/lib.rs` | The plugin. Start from the example: one switch for a device with a local HTTP API. |
| `.github/workflows/release.yml` | Builds and publishes a release when a `v*` tag is pushed. Leave it as it is. |
| `.github/workflows/ci.yml` | Builds and tests every push. |

First, in the manifest set `id` to `io.github.<owner>.<repo>` (lowercase; dots, letters,
digits, `_` and `-`), and set `name`, `description`, `authors` and `domains` (one short
lowercase word for this plugin, not a Home Assistant domain like `light` or `switch`).
Rename the crate in `Cargo.toml` to match.

## Find out what the device speaks

Work from facts about the person's own device, in this order:

1. **Official local API.** Search for the model plus "local API", "LAN API", "developer".
   Many devices document HTTP/JSON, a TCP text protocol, or UDP.
2. **Existing open-source integrations.** Home Assistant integrations, Homebridge plugins,
   Node-RED nodes and Python libraries for the device describe its protocol: ports,
   paths, message formats, how it pairs or authenticates. Read them for the protocol facts
   and write fresh code here. Don't copy their code.
3. **What it announces.** Many devices announce themselves with mDNS or SSDP. Ask the
   person to run `avahi-browse -art` (Linux), `dns-sd -B _services._dns-sd._udp` (macOS) or
   an mDNS browser app. The service type (`_shelly._tcp`) is what goes in a
   `lan:discover:mdns:` capability.
4. **What it listens on.** Ask for the device's IP address and run `nmap -sV <ip>` on it, with
   the person's permission, on their own network. Then try `curl http://<ip>/` and
   common paths.
5. **What the vendor app sends.** For an HTTP API, mitmproxy shows the requests the phone app
   makes. For anything else, Wireshark (or PCAPdroid on Android) captures the LAN
   traffic between the app and the device. Ask the person to do this and paste you the
   requests and answers.

Only work with devices the person owns. Don't get around a lock, account or license
they don't control. If the device only works through the vendor's cloud, say so: the plugin
then calls that cloud with the person's own account (see "Cloud APIs" below).

Write down what you learn as a short protocol note at the top of `src/lib.rs`: paths and
messages, with an example answer. The tests use it.

## Capabilities (ask for the least that works)

Each capability goes in `capabilities` with a `reason` the person will read on the consent
screen. Write the reason for them ("Talks to the plug at the address you enter"), not for
a developer.

| Need | Capability |
| --- | --- |
| HTTP to the address the person types into setting `host` | `lan:http:{config.host}` |
| A TCP connection to that address on a port | `lan:tcp:{config.host}:8899` (or `:{config.port}`) |
| UDP to that address | `lan:udp:{config.host}:4210` (and add `"runewatt:udp@0.1.0"` to `extensions`) |
| Finding devices by mDNS | `lan:discover:mdns:_shelly._tcp.local.`, then `lan:http:{discovered}` to talk to what it found |
| Finding devices by SSDP | `lan:discover:ssdp:<search target>` |
| Bluetooth LE | `ble:scan:...` and `ble:connect:{discovered}` (add `"runewatt:ble@0.1.0"`) |
| A serial port (USB serial stick, RS-485 adapter) | `dev:serial:{config.port}` or `dev:serial:usb:0403:6001` (add `"runewatt:serial@0.1.0"`; `runewatt_plugin_sdk::serial`) |
| A cloud API | `network:http`, with the hosts listed in the manifest's `"network": {"allow": ["api.example.com"]}` |
| Reading other entities | `entities:read:sensor.outdoor_*` (as narrow as possible) |

The serial port extension is in the SDK from v0.3.132 on: to use it, move the tag in
`Cargo.toml` (and `RUNEWATT_TAG` in both workflows) to that release or later.

LAN capabilities need `"runewatt:lan@0.1.0"` in `extensions` (already there). Prefer
`{config.host}` and `{discovered}` over address ranges. A plugin can't reach the router's
admin page, the internet through `lan:`, or any address it didn't declare. Calls outside
its grants fail with a "denied" error that names the missing capability.

`entity_domains` lists every entity type the plugin creates (`switch`, `light`, `sensor`,
`binary_sensor`, `climate`, `cover`, `fan`, `media_player`, `select`, `number`, `button`...).
`lock`, `cover`, `alarm_control_panel`, `camera`, `siren` and `valve` are flagged to the
person as sensitive; ask for them only if the device is one.

## The SDK

`use runewatt_plugin_sdk::prelude::*;` brings in what most plugins need:

- `Plugin`: `init(config)` (read settings with `config.de()?`, register entities, start
  timers), `on_timer(name)`, `on_service_call(call)`, `on_config_changed(config)`.
  `export_plugin!(YourType);` at the end.
- `Entity::register(EntityDescription::new("switch", unique_id).name(..).device(&dev), state, attrs)`,
  then `entity.set(state, attributes)` (skips unchanged writes) and `entity.unavailable()`.
  States and attributes follow Home Assistant's conventions for each entity type (a light's
  `brightness` is 0 to 255, `rgb_color` is `[r, g, b]`, and so on).
- `DeviceInfo::new(identifier, name).manufacturer(..).model(..).mac(..)` groups entities into a device.
- `Request::get(url) / post(url)`, `.json(&body)?`, `.header(..)`, `.timeout(..)`, then
  `.send_lan(Trust::PublicRoots)?` for LAN devices or `.send()?` for the cloud. Responses:
  `.error_for_status()?`, `.json::<T>()?`, `.text()?`.
- `runewatt_plugin_sdk::lan`: `TcpConn` for TCP protocols, `browse_mdns`, `search_ssdp`, `wake_on_lan`.
- `timers::every("poll", Duration::from_secs(15))?`, `timers::after(..)`, `timers::cancel(..)`.
- `storage::get_json / set_json` for things to remember (tokens, pairing keys).
- `info!`, `warn!`, `debug!` for logs. Never log passwords or tokens.
- Errors: return `Err(Error::invalid("..."))` for a bad request from the person, `bail!(..)`
  for a setup problem. Use `call.unsupported()` for services the plugin doesn't handle.

A setting whose name looks like a secret (`password`, `token`, `api_key`) or that has
`"format": "password"` in the schema is never shown back to anyone after it's saved.

Read the SDK's source for the full API: `~/.cargo/git/checkouts/runewatt-*/*/sdk/src/` after
the first build, or https://github.com/Runewatt/Runewatt/tree/main/sdk/src. More examples, one
per device type, are in https://github.com/Runewatt/Runewatt/tree/main/plugins: `wled` (HTTP
and mDNS), `jvc-projector` (TCP), `bthome` (Bluetooth), `ecobee` (a cloud API).

## Build and test

```sh
cargo test                                          # unit tests, on your machine
cargo build --release --target wasm32-wasip2        # the plugin
```

Keep the parsing of device answers and the building of requests in plain functions, and test
them with real example answers from the protocol note (see the tests at the end of
`src/lib.rs`). The sandboxed calls themselves only run inside Runewatt.

To check the package, install `rwp` (`cargo install --git https://github.com/Runewatt/Runewatt
--tag v0.3.83 runewatt-pkg --bin rwp`), then:

```sh
cp target/wasm32-wasip2/release/*.wasm pkg/plugin.wasm
rwp pack pkg -o plugin.rwp && rwp inspect plugin.rwp
```

`rwp inspect` shows the capabilities the way the person will see them.

## Release and install

1. Bump `version` in `pkg/runewatt-plugin.json` (and `Cargo.toml`).
2. Commit, then tag and push: `git tag v0.1.0 && git push origin main v0.1.0` (the tag must
   match the manifest version).
3. The Release workflow publishes a GitHub release with the `.rwp`.
4. In Runewatt: **Plugins › Browse › Install from GitHub**, paste `owner/repo`, review the
   capabilities, install, and fill in the settings.

In a public repository the release carries a build attestation, and Runewatt shows the plugin
as built by this repository. A private one works too: in Runewatt, sign in to GitHub under
**Install from GitHub › In a private repository?** with a fine-grained token that can read
the repository's contents. Its plugins install as not verified (GitHub doesn't attest builds
in private repositories).

## Done means

- The device's state shows correctly within one poll after it changes, including when it's
  changed from its own app or buttons.
- Every control works, and the entity shows "unavailable" when the device is unplugged
  (and recovers when it comes back).
- `cargo test` passes with tests built from real device answers.
- The manifest asks for nothing the plugin doesn't use, and each reason is a plain sentence.
- The README says what devices it supports and what to type into each setting.
