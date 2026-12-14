# UniFi Protect

Local UniFi Protect cameras, doorbells, floodlights, sensors and chimes through the
console's Protect Integration API: snapshots and live video, motion and smart detections,
and doorbell rings you can use as automation triggers.

This is its own plugin rather than part of UniFi Network because Protect is a separate
application with its own API key and permissions, and it often runs on a different
console (an NVR or a second Cloud Key) from the gateway that runs Network. Each plugin
gets its own address and key. When both run on one console, discovery suggests both.

## Setup

1. In UniFi Protect, open **Settings > Control Plane > Integrations** and create an API
   key. A UniFi Network key or a cloud Site Manager key won't work. Once the address is
   entered, the setup panel's **Open UniFi Protect** button (or its QR code, for a phone)
   opens `https://<console>/protect/`, and **How to get this** under the key repeats the steps.
2. Enter the address of the console that runs Protect, without `https://` or a path.
   That is often not your gateway. A console without Protect answers with its web page,
   and the connection sensor says so.
3. **Test connection** (`unifi_protect.test_connection`) checks the key and rereads every
   device. The `UniFi Protect connection` sensor shows the Protect version, device counts,
   whether live updates are flowing, and any error.

The console gets local HTTPS requests to the configured host only. Its certificate is
pinned on first use. Live updates use two WebSockets on the same address and port.

## Entities

Every camera, floodlight, sensor and chime is a device under the console, with its
model and MAC address. The console's own device carries its address so it joins the
device UniFi Network made for it. Camera devices stay separate from Network's, because
Runewatt never joins devices that have cameras.

- **Cameras:** a `camera` entity with snapshots and live video, plus one for the package
  camera on doorbells that have one. A motion sensor, a sensor for each of person, vehicle,
  animal and package the camera detects, a `Detection` event entity and a diagnostic
  connectivity sensor.
- **Doorbells:** a `Doorbell` event entity (device class `doorbell`) and a ring sensor that
  stays on for ten seconds. A camera whose model name says doorbell gets them at once; any
  camera that rings gets them at its first ring.
- **Floodlights:** light on and motion sensors. **Sensors:** door, window or garage door by
  how it is mounted, leak for leak sensors, motion, temperature, humidity, light level and
  battery. **Chimes:** connectivity. **Console:** its alarm mode (`disabled`, `arming`,
  `armed`, `breach`).

## Automations

The event entities list their device triggers, so the automation editor offers them for
the camera's device: **doorbell · pressed** on doorbells, and **motion · detected**,
**person · detected** and so on for every camera. Each fires once per Protect event, as
`unifi_protect_event`. A smart detection that adds a type partway through (a person, then
a vehicle) fires each type once. Events that arrive more than five minutes after they
started (after a reconnect, say) update sensors but fire nothing.

## Live video and snapshots

Live video comes from the camera's RTSP stream. Protect hands out `rtsps://` addresses on
port 7441; Runewatt uses the same stream unencrypted on port 7447 (`rtsp://<console>:7447/<alias>`),
which Protect serves for every stream it has turned on. When the stream at the chosen
quality is off, the plugin turns it on through the API, unless **Turn on video streams as needed**
is off. Then only streams you turned on in Protect are used, and cameras without one show
snapshots only. The package camera always uses the `package` stream.

Snapshots come from the API's `cameras/<id>/snapshot` with the API key. That needs a
Runewatt server that sends an `X-API-Key` snapshot header (host feature
`camera-snapshot-api-key`); older servers show live video only.

## Behavior

- A full read (every `poll_seconds`, default 60, and on Test connection) rereads the
  console, every camera, light, sensor and chime. Only a complete read removes devices,
  through `runewatt:inventory@0.1.0`. A failed read marks everything unavailable and
  removes nothing.
- The devices stream applies changes as they happen: state, renames, new and removed
  devices. The events stream turns motion and detection sensors on until Protect ends the
  event. An event Protect never ends lapses after ten minutes; an event that arrives
  already ended shows for five seconds. When the events stream drops, open events end.
  Both streams reopen with backoff from five seconds to five minutes.
- Last run's entities come back unavailable at startup until the console answers.
  Changing to another console removes the old console's entities after the first good read.
- The API key goes only to the configured console, in the `X-API-Key` header, and never in
  logs or entity attributes.

## Limits and verification

Controls (light modes, chime rings, PTZ, talkback, alarm arming) and audio detections are
not implemented, and none are advertised. The unencrypted RTSP port 7447 is Protect's long-standing
behavior, but a probe of a real console couldn't confirm it, so it is unverified. Live
hardware verification remains outstanding: the tests run against a fake console built from
the official UniFi Protect 7.2.105 Integration API schema, retrieved 2026-12-13 (SHA-256
`1d43b82969c3f792719572d2bf05956305f7ec5287c406e822bc97a8ea2b0de3`).

Tests: `cargo test -p runewatt-plugin-harness --test plugins unifi_protect::`, after
building the plugin with `plugins/build.sh`.
