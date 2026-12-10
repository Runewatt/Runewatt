# Reolink

Reolink cameras, video doorbells and NVRs (and the cameras on a Home Hub) through their local HTTP API: live video, motion and the camera's own person, vehicle, animal and package detection, doorbell presses, and the spotlight, infrared lights and siren on models that have them.

- Package id: `dev.runewatt.examples.reolink`
- Domain: `reolink` (service `reolink.ptz`)
- Needs the `runewatt:lan@0.1.0` extension (see [docs/plugins.md](../../docs/plugins.md#lan-access-runewattlan))

## Notes

- **status**: functional prototype. Written from Reolink's Camera HTTP API User Guide (v8) and the behavior of the open-source `reolink_aio` library; not tried with a real device yet.
- **addresses**: one per camera, doorbell or NVR in `hosts`. For cameras on an NVR or Home Hub, enter only the NVR or hub: each of its cameras becomes its own device. The server's `reolink` probe lists Reolink devices on the Local network page.
- **login**: the user name (`admin` by default) and password from the Reolink app. One login for every address. The password is only sent to the device (in the login request) and to Runewatt's own video relay; it's never in an entity or a log.
- **HTTPS**: recent firmware has HTTPS only, with the device's own certificate. It's trusted the first time and must stay the same after that; Runewatt's snapshot fetches trust the same certificate. Type `http://` before an address to use plain HTTP.
- **video**: RTSP on port 554, relayed by Runewatt. Some models ship with RTSP off; with **Turn on RTSP when it's off** (on by default) the plugin turns it on. Otherwise, turn it on in the Reolink app under Network > Advanced > Server settings.
- **entities** (per camera or NVR channel):
  - `camera`.
  - `binary_sensor`s: motion, and each detection the camera supports (person, vehicle, animal, face, package); a doorbell's press.
  - `light`: the spotlight of floodlight cameras, with brightness.
  - `switch`: the infrared lights (on means Auto).
  - `siren`: on until turned off, or a few plays with a `duration`.
- **PTZ**: `reolink.ptz` with `move` (left, right, up, down, zoom_in, zoom_out, stop), optional `speed` (1–64), or `preset` (a preset id).
- **polling**: motion and detection every `poll_seconds` (2). Channel status and light states every minute.
- **unavailable**: after three polls in a row the device doesn't answer; an NVR's camera when the NVR says it's offline.
- **battery cameras** (Argus and others) have no HTTP API: connect them to a Home Hub or NVR and add that.
- **contract**: `lan:http:{config.hosts}`, `lan:tcp:{config.hosts}:554`.
- **settings**: `hosts`, `username`, `password`, `open_ports` (on), `poll_seconds` (2).
- **not yet**: push events instead of polling, the sub stream, doorbell chimes and quick replies.

## Testing

Deterministic tests against a fake camera and NVR: `cargo test -p runewatt-plugin-harness --test plugins reolink::`
