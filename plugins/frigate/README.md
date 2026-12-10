# Frigate

Frigate, the open-source NVR with object detection: each Frigate camera with live video and its latest picture, whether a person, car or other tracked object is in view of each camera and each zone and how many, and Frigate's own health.

- Package id: `dev.runewatt.examples.frigate`
- Domain: `frigate`
- Needs the `runewatt:lan@0.1.0` extension (see [docs/plugins.md](../../docs/plugins.md#lan-access-runewattlan))

## Notes

- **status**: functional prototype. Written from Frigate 0.14's HTTP API; not tried with a real Frigate yet.
- **address**: `host` like `192.168.1.20` (port 5000, no sign-in) or `https://192.168.1.20:8971` with `username` and `password` (Frigate's sign-in; its own certificate is trusted on first use). The plugin signs in again when Frigate stops taking the session.
- **video**: cameras with a go2rtc restream play live from `rtsp://<host>:8554/<camera>` (set `rtsp_username`/`rtsp_password` if the restream has a login); the rest show pictures from `/api/<camera>/latest.jpg`. When signed in, Runewatt fetches pictures with the session cookie.
- **entities** (per enabled camera, each its own device):
  - `camera`: `recording` or `idle` (its record setting).
  - per tracked object, and per zone and the objects it watches: an occupancy `binary_sensor` (attribute `count`) and a count `sensor`, from the events in progress every `poll_seconds` (2). False positives don't count.
  - diagnostic: camera fps and detection fps; for Frigate, each detector's inference speed and how full recordings storage is.
- **unavailable**: everything after three polls in a row Frigate doesn't answer; a camera on its own when it drops out of Frigate's stats.
- **contract**: `lan:http:{config.host}`, `lan:tcp:{config.host}:8554`.
- **not yet**: turning detection, recording or snapshots on and off (Frigate takes those over MQTT), clips and the review timeline.

## Testing

Deterministic tests against a fake Frigate: `cargo test -p runewatt-plugin-harness --test plugins frigate::`
