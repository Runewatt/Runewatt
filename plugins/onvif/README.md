# ONVIF cameras

IP cameras and NVRs that speak ONVIF (Hikvision, Dahua, Amcrest, Reolink, Axis, Tapo and most others): the plugin asks each camera which streams it has and where they are, and every stream becomes a camera with live video in the web app. Motion, people, tamper and the camera's other events become sensors. Cameras that pan, tilt and zoom move with `onvif.ptz`, presets included. Runewatt plays the video itself ([docs/cameras.md](../../docs/cameras.md)); the plugin only says where it is.

- Package id: `dev.runewatt.examples.onvif`
- Domain: `onvif`
- Needs the `runewatt:lan@0.1.0` extension (see [docs/plugins.md](../../docs/plugins.md#lan-access-runewattlan))

## Setup

Turn ONVIF on in the camera's settings if it's off (it often is on Reolink and Tapo), and give the camera a fixed address in your router. Enter the addresses, one per line, with `:port` when the camera's ONVIF service isn't on port 80 (Hikvision and Reolink use 80 or 8000, Tapo 2020), and the user name and password. Some cameras keep ONVIF users apart from the app's: add one under ONVIF or Integration in the camera's settings.

## Notes

- **status**: functional prototype. Not tried on a real camera yet.
- **protocol**: SOAP 1.2 over HTTP to `/onvif/device_service`, signed with a WS-Security `UsernameToken` (the password as base64 of SHA-1 over a random nonce, the time and the password). The time is the camera's: `GetSystemDateAndTime`, which needs no sign-in, is asked first and every `check_seconds` after, so a camera with its clock off still takes the digest. Then `GetDeviceInformation` (make, model, firmware, serial number), `GetCapabilities` (where the media and PTZ services are), and from the media service `GetProfiles`, `GetStreamUri` (RTP over RTSP) and `GetSnapshotUri` for each profile.
- **addresses**: the addresses a camera gives (its services, streams and snapshots) are pointed at the address in the settings, keeping their port and path, since cameras behind another address or that don't know their own give ones the plugin couldn't reach.
- **entities**: one camera per H.264 or H.265 profile (`onvif-<serial>-<profile token>`): the first takes the camera's name (make and model, renamed as you like), the others add their profile's name (`Sub stream`). MJPEG profiles are left out. Attributes: `brand`, `model_name`, `profile`, `resolution`, `codec`, and for cameras that move, `ptz` and `presets` (their names). What a camera said is kept, so its cameras are there, unavailable, when it's away at a restart. Two missed checks in a row and they show as unavailable; when it answers again everything is asked again.
- **events**: a PullPoint subscription to the camera's event service (`CreatePullPointSubscription`), asked for news every 2 seconds (`PullMessages`, waiting up to a second), renewed every 5 minutes, and made again when the camera forgets it (after a restart). Requests to the subscription carry WS-Addressing headers and the reference parameters the camera gave. Events that say true or false become binary sensors on the camera's device, the first time each is heard (and kept, so they're there at a restart): motion (`RuleEngine/CellMotionDetector/Motion`, `VideoSource/MotionAlarm`), field detection, people, vehicles, pets, faces and visitors (as Reolink names them), tamper and scene changes, image too blurry, dark or bright, sound, digital inputs and relays; any other topic that says true or false too, named from its last part. Every change, true or false or not (line crossings, counts), is fired as `onvif_event` with `entity_id` (the camera), `device`, `host`, `topic`, `operation`, `source` and `data`. `events: false` turns the subscriptions off. A camera with no event service, or that refuses, is logged once and asked again each minute.

  ```yaml
  triggers:
    - trigger: event
      event_type: onvif_event
      event_data: { topic: "tns1:RuleEngine/LineDetector/Crossed" }
  ```
- **onvif.ptz**: on a camera entity. `move_mode`: `ContinuousMove` (the default; at `speed` 0 to 1 for `continuous_duration` seconds, 0.5 by default, then `Stop`), `RelativeMove` (by `distance` 0 to 1, 0.1 by default), `GotoPreset` (`preset`, its name or token) or `Stop`. `pan`: `LEFT` or `RIGHT`; `tilt`: `UP` or `DOWN`; `zoom`: `ZOOM_IN` or `ZOOM_OUT`.

  ```yaml
  action: onvif.ptz
  target: { entity_id: camera.reolink_e1_pro }
  data: { move_mode: GotoPreset, preset: Driveway }
  ```
- **contract**: `lan:http:{config.hosts}` (the services and snapshots, on any port) and `lan:tcp:{config.hosts}:554` (the streams). A camera that streams on another port is logged, and won't play.
- **not yet**: finding cameras by WS-Discovery, events pushed to Runewatt (base notification) instead of pulled, HTTP digest sign-in for cameras that refuse WS-Security, Media2 (`ver20/media`), RTSP on ports other than 554, a login per camera, two-way audio.
- **reference**: the ONVIF Core (events included), Media and PTZ specifications and the Application Programmer's Guide.

## Testing

Unit tests: `cargo test --target <host triple> -p onvif` in `plugins/`. Deterministic tests against fake cameras: `cargo test -p runewatt-plugin-harness --test onvif`
