# HTTP devices

Devices with a local web API that no plugin knows yet. Describe them in JSON: the readings to take from `GET` answers (a JSON path or a regular expression) and the requests that switch, press or set something. They become sensors, binary sensors, switches, buttons and numbers. An AI agent that has worked a device out with Runewatt's network tools can write the description for you, and a `rest.request` service sends any request to these addresses for automations.

- Package id: `dev.runewatt.examples.rest`
- Domain: `rest`
- Needs the `runewatt:lan@0.1.0` extension (see [docs/plugins.md](../../docs/plugins.md#lan-access-runewattlan))

## Settings

- **Addresses** (`hosts`): the devices' addresses, like `192.168.1.60` or `pump.local:8080`. The plugin may talk to these and nothing else. An address without a port allows any port on that host.
- **Devices** (`devices`): the JSON below, one device or a list.
- **Poll** (`poll_seconds`, 30): how often readings are taken. A device can ask for a slower one.

## The format

```json
[
  {
    "name": "Pool",
    "url": "http://192.168.1.60",
    "headers": { "Authorization": "Bearer 0123abcd" },
    "entities": [
      { "type": "sensor", "name": "Water temperature", "get": "/status", "value": "temp",
        "unit": "°C", "device_class": "temperature", "precision": 1 },
      { "type": "sensor", "name": "Mode", "get": "/status", "value": "mode",
        "map": { "0": "idle", "1": "heating", "2": "cooling" } },
      { "type": "sensor", "name": "Firmware", "get": "/info.txt", "regex": "fw=([0-9.]+)" },
      { "type": "binary_sensor", "name": "Running", "get": "/status", "value": "pump" },
      { "type": "switch", "name": "Pump", "get": "/status", "value": "pump",
        "turn_on":  { "method": "POST", "path": "/pump", "body": { "state": "on" } },
        "turn_off": { "method": "POST", "path": "/pump", "body": { "state": "off" } } },
      { "type": "number", "name": "Speed", "get": "/status", "value": "flow.rpm",
        "min": 600, "max": 3450, "step": 50, "unit": "rpm",
        "set": { "method": "PUT", "path": "/speed", "body": { "rpm": "{value}" } } },
      { "type": "button", "name": "Backwash", "press": { "path": "/backwash" } }
    ]
  }
]
```

**A device** has a `name` and a `url` (paths are added to it). Optional: `headers` sent with every request (a login or a key), `poll_seconds`, `manufacturer`, `model`, and `id` when two devices share a name.

**An entity** has a `type` and a `name`, and optionally `id`, `icon`, `device_class`, `unit` and `state_class`.

- **Reading:** `get` is the path read each poll; every entity reading the same path shares one request. In a JSON answer, `value` says where: `temp`, `status.pump`, `sensors[0].value` (leave it out for the whole answer). For text answers, `regex` takes its first group (or the whole match). `scale` multiplies a number (`0.1` for tenths), `precision` sets the decimals, and `map` renames what the device says.
- **On or off:** binary sensors and switches read true, a non-zero number, or `on`, `1`, `true`, `yes`, `open` or `active` as on. Set `on` to say what on looks like instead (`"on": "RUN"`).
- **Sending:** switches need `turn_on` and `turn_off`, buttons `press` and numbers `set`. Each is a request: `method` (POST if left out), `path`, `body` (JSON, or text sent as it is) and `headers`. In a number's request, `{value}` is the number being set: a body string that is only `{value}` becomes the number itself, so `{"rpm": "{value}"}` sends `{"rpm": 1200}`. A path can carry a query: `/light?on=1`.
- **Without a reading:** a switch or number with no `get` shows what it was last asked; one with a `get` is read again after each request.

Sensors need `get`. A sensor with a `map` and no unit becomes an enum whose options are the map's values. Unknown fields are refused with an error naming them, so a typo shows up when the settings are saved.

## Asking an agent to write it

On **Plugins › Network**, inspect the device and copy the brief for an AI agent. It lists what Runewatt knows about the device, the tools the agent can use to probe it through Runewatt (`probe_network_host` and friends over MCP), and this format. Once the agent has found the requests that work, it gives you the Devices JSON to paste here. Ask it to check a request does no harm before it tries it.

## The service

`rest.request` sends one request to an allowed address and returns `status`, `ok`, and the answer as `json` (or as `text` when it isn't JSON, up to 64 KB):

```json
{ "url": "http://192.168.1.60/pump", "method": "POST", "body": { "state": "off" } }
```

## Notes

- **status**: functional prototype. Tried only against a fake device so far.
- **errors**: a reading that fails three polls in a row makes the entities that read it unavailable until it answers again. A value that isn't in the answer shows as unknown. A request answered with an HTTP error is reported to whoever asked.
- **HTTPS**: works; a device's own certificate is trusted the first time and pinned after that.
- **contract**: `lan:http:{config.hosts}`.

## Testing

Unit tests: `cargo test -p rest --target x86_64-pc-windows-msvc` (in `plugins/`). Deterministic tests against a fake pool controller: `cargo test -p runewatt-plugin-harness --test plugins rest::`
