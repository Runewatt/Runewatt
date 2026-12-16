# Cameras

MQTT cameras are supported from v0.7.61. They publish still frames through MQTT; the
plugin keeps the current picture in memory and the existing signed snapshot endpoint
serves it to authorized viewers. The card/drawer skips video negotiation for these
snapshot-only cameras. See [MQTT camera behavior](mqtt-coverage.md#camera-snapshots-v0761).

Providers may return `snapshot_content: true` from private `camera.stream_source` and
answer `camera.content_source` / `camera.content_chunk` using the bounded image-content
contract. The host advertises `camera-content` for this behavior. Source replies and
frame bytes stay outside entity attributes; `snapshot_only: true` tells viewers to
start with snapshots. Snapshot responses recheck token access after loading a frame,
including token revocation during that read.

Runewatt plays live video and sound from RTSP cameras in the browser, and sends the browser's
microphone to cameras with a speaker (push-to-talk). Plugins describe a camera; the core does the
video and sound. The core connects to each camera once, however many people are watching, and
relays the video without re-encoding it.

```
camera ──RTSP/TCP──▶ runewatt-server ──▶ WebRTC (UDP, lowest delay, home network)
          (once)          │        ──▶ WebSocket stream (WebCodecs; through proxies, remote)
                          │        ──▶ snapshots (/api/camera_proxy, the last resort)
plugin ◀── camera.stream_source ──┘   (where the camera is and its login; never sent to browsers)
```

## How a camera plays

1. **The plugin owns a `camera.*` entity** and answers the hidden service
   `camera.stream_source` (a service on the entity, called with `return_response`):

   ```json
   {"stream_url": "rtsp://192.168.1.40:554/stream1",
    "snapshot_url": "http://192.168.1.40/snap.jpg",
    "username": "admin", "password": "…"}
   ```

   Provide `stream_url`, `snapshot_url`, or `snapshot_content: true`; a camera with only a snapshot shows
   pictures without live video. `snapshot_headers` (an object) sends a session the plugin
   signed in for with each snapshot request, like a login cookie, or an API key; only
   `Authorization`, `Cookie` and `X-API-Key` (host feature `camera-snapshot-api-key`) are taken,
   and they stay out of logs. Frigate's and UniFi Protect's plugins use it. Credentials can also be in the URL (`rtsp://user:pass@…`); the
   separate fields win. The core asks again on every connection, so a changed password or
   address applies the next time someone watches.

2. **The core checks the address against the plugin's own grants** before connecting:
   `lan:tcp:<host>:<port>` for the stream and `lan:http:<host>` for snapshots. These are the same
   checks the plugin's own sockets go through (docs/plugins.md, LAN safety). The IP is resolved
   once and pinned for the connection, so a DNS answer can't change it after the check. A camera
   owned by something other than a plugin (a built-in integration) isn't checked.

3. **One connection per camera.** The first viewer starts RTSP (interleaved TCP, so it works
   through NAT and firewalls). Frames since the last key frame are cached, so the next viewer
   starts immediately. The connection closes 10 s after the last viewer leaves, so switching
   dashboards doesn't reconnect. A dropped camera reconnects with backoff (1 s to 30 s), and
   timestamps keep rising across reconnects.

4. **The browser picks the best way in** (`web/src/camera/stream.ts`):
   - **WebRTC.** The browser sends an offer through `runewatt/camera/webrtc`. The server is
     ICE-lite and offers a host candidate on each local address (or the one set in Settings).
     The camera's own H.264 or H.265 is packetized straight into RTP. If it can't connect within
     8 s (UDP blocked, or a remote browser), the player moves on.
   - **The WebSocket stream.** The same frames are decoded in the browser with WebCodecs and
     drawn on a canvas. It works through anything that passes WebSockets: a reverse proxy, a
     tunnel, remote access.
   - **Snapshots** every 2 s, if the camera has a snapshot address.
   - Against plain Home Assistant, the player shows the camera's `entity_picture`.

   The player starts muted. A sound button shows once the camera's sound arrives, and a
   hold-to-talk button on cameras the viewer may talk through (see [Sound](#sound) and
   [Talk](#talk)).

   Dashboards show a snapshot that refreshes every 10 s by default, as HA's
   `camera_view: auto` does. Set the Image card's `camera_view: live` to play the video on the
   card. Opening a camera (the entity drawer) always plays it live. Players stop while the
   browser tab is hidden.

## Sound

The core sets up the camera's first audio track alongside the video: AAC (`MPEG4-GENERIC`,
AAC-hbr), PCMU, PCMA or Opus. A camera without one, or with another codec, plays without
sound; a failed audio SETUP is logged and the video carries on.

- **WebRTC.** The answer has an audio track in the same media stream as the video (one
  `msid`), so the browser keeps them in step. PCMU and PCMA at 8 kHz mono and Opus are sent as
  the camera sent them. AAC is decoded in the server and encoded to Opus (or to PCMU or PCMA
  for a browser that offers no Opus), in 20 ms packets. Both run in-process in pure Rust
  (`symphonia-codec-aac`, MPL-2.0, and `opus-pure`, BSD-3-Clause); no ffmpeg. Video and sound
  carry the camera's own timestamps; a jump in the camera's sound clock of more than half a
  second restarts the sound's timestamps instead of stretching it. A codec the browser can't
  take is left out, and the video plays on its own.
- **The WebSocket stream** sends sound only when asked (`?audio=1`), as the camera sent it;
  the browser decodes it (WebCodecs `AudioDecoder` for AAC and Opus, G.711 in JavaScript) and
  plays it with Web Audio, a little ahead (80 ms) of when it arrives, skipping ahead when it
  falls more than half a second behind. It isn't lip-synced to the canvas beyond both
  arriving together.

Anyone who may watch a camera may unmute it.

## Talk

Push-to-talk sends the browser's microphone to the camera over WebRTC, one send-only audio
track, as PCMU or PCMA at 8 kHz: the G.711 flavor the camera takes, so the server only
relays it. The browser needs a secure page (https, or localhost) to use the microphone, and
asks the person first. Talk needs WebRTC; it doesn't go over the WebSocket stream.

The owner says how to reach the speaker in its `camera.stream_source` answer, and marks the
entity with the attribute `talk: true`:

- `"talk": "backchannel"`: the ONVIF RTSP backchannel (ONVIF Streaming Specification, 5.3).
  The core opens a second RTSP session to the `stream_url` with
  `Require: www.onvif.org/ver20/backchannel`, sets up the SDP's `a=sendonly` PCMU or PCMA
  track over interleaved TCP, and sends the browser's packets as RTP on it, with
  `GET_PARAMETER` keepalives and a `TEARDOWN` at the end. A camera that answers
  `551 Option not supported` has no backchannel, and the person is told so. The `onvif`
  plugin marks profiles with an audio output this way.
- `"talk": "plugin"`: for cameras with a talk protocol of their own. The core calls the
  owner's hidden entity services, with `return_response`: `talk_start` (its answer may say
  `{"codec": "pcmu"}` or `"pcma"`, PCMU by default), then `talk_audio` with
  `{"codec", "audio"}` (base64 G.711, 8 kHz mono, a fifth of a second per call, at most
  1600 bytes, one call at a time; 5 s to answer each), then `talk_stop`. `talk_stop` doesn't
  come when a session is cut off (the token was revoked, the server stopped), so a plugin
  should also stop a few seconds after the last `talk_audio`.

Talk is a risky control: it needs a token that may call `camera.talk`
(`services:call:camera.talk`, or a wider `services:call` scope; `camera` is a sensitive
domain, so it is high risk) as well as reading the camera. Guest share links never talk,
whatever their dashboards hold. Each attempt is written to the activity log, with whether
it worked.

Bounds: one person talks through a camera at a time and 8 across all cameras; a session
lasts at most 5 minutes; packets over 1280 bytes, or more than 100 a second, are dropped;
at most about a second of sound waits for the camera; each backchannel step (connect,
DESCRIBE, SETUP, PLAY) gets 10 s; the camera's replies are capped (head 16 KiB, 64 headers,
body 64 KiB, session id 256 characters). Revoking the token ends the session at once.

## API

| What | Scope | Notes |
|---|---|---|
| WS `runewatt/camera/stream {entity_id}` | `states:read` for that camera | Returns `{entity_id, token, expires_at, stream_path, snapshot_path, webrtc, audio, talk, status: {state, message?}, params: {codec, width, height} \| null}`. `state` is `idle`, `connecting`, `live` or `retrying` (with the reason). `audio`: sound is on in Settings; `talk`: this token may talk through this camera now. |
| WS `runewatt/camera/webrtc {entity_id, offer}` | `states:read` for that camera | Returns `{answer}` (SDP), with the camera's sound if the offer has an audio section. Offers are capped at 64 KiB. |
| WS `runewatt/camera/talk {entity_id, offer}` | `states:read` for that camera and `services:call` for `camera.talk`; never a share link | Returns `{answer}` (SDP) for an offer with one send-only audio track offering PCMU or PCMA. See [Talk](#talk). |
| `GET /api/camera_proxy/{entity_id}?token=` | the camera token, or a bearer token that can read the camera | A JPEG/PNG/WebP still, as HA's route returns. It is sent with `nosniff`, a sandboxing CSP and `no-store`. SVG and other non-images are refused (502), and anything over 8 MiB too. |
| `GET /api/runewatt/camera/{entity_id}/stream?token=[&audio=1]` | the camera token | A WebSocket (format below). `audio=1` adds the camera's sound. |

A camera the token can't read answers exactly like one that doesn't exist (`not_found`). Neither
HTTP route is offered to MCP agents.

**Camera tokens** are signed with HMAC-SHA256 by a key made at startup. Each is bound to one camera
and to the API token that asked for it, and lasts 5 minutes. Players ask for a new one when it's
about to run out. Revoking the API token ends its streams and WebRTC sessions at once. The key
isn't saved, so a restart invalidates outstanding camera tokens (players fetch new ones).

**Stream format.** Text messages are JSON:
- `{"type":"params","codec":"avc1.64001f","width":1920,"height":1080}` comes first, and again if
  the camera changes. `codec` is an RFC 6381 string ready for `VideoDecoder.configure`.
- `{"type":"status","state":"connecting"|"retrying"|"waiting","message":…}` arrives every 2 s
  while no video is flowing.
- With `audio=1`: `{"type":"audio","codec":"mp4a.40.2"|"ulaw"|"alaw"|"opus","sample_rate":16000,"channels":1,"description":…}`
  before the first sound, and again if it changes. `codec` is the WebCodecs name; `description`
  (base64 AudioSpecificConfig) comes for AAC only.

Binary messages are one access unit each: `[flags: u8, bit 0 = key frame][timestamp: u64 BE,
90 kHz][Annex B, with SPS/PPS before every key frame]`. Decode it with no `description`. A viewer
that falls behind skips to the next key frame instead of building up delay.

With `audio=1`, binary messages with flag bit 1 (value 2) set are one audio frame each, as the
camera sent it (an AAC raw frame, G.711 bytes or an Opus packet), with its timestamp on the same
90 kHz clock as the video. A viewer that falls behind loses sound frames rather than waiting.

## Settings

Settings → Server → Cameras. Changes apply after a restart.

| Setting | Default | What it does |
|---|---|---|
| WebRTC video | on | Off: browsers use the WebSocket stream. |
| WebRTC address | empty (every local address, IPv4 first, at most 3, plus loopback) | Set it when Runewatt runs in a container on a bridge network, to the address browsers can reach. |
| Viewers per camera | 8 (1–64) | How many may watch one camera at once. Runewatt still connects to the camera only once. |
| Camera sound | on | Off: cameras play without sound, and their audio track isn't set up. |
| Talk through cameras | on | Off: no push-to-talk. Talk also needs WebRTC video on. |

At most 64 WebRTC sessions run at a time, across all cameras.

## Writing a camera plugin

See `plugins/rtsp-camera` (docs/integrations.md, S7). In outline:

- Register a `camera` entity: `entity_domains: ["camera"]` in the manifest. Camera is a
  sensitive domain, so it is marked on the consent sheet.
- Grant `lan:tcp:{config.host}:{config.rtsp_port}` (and `lan:http:{config.host}` for
  snapshots). A `{config.key}` port uses the config schema's default when the user left the
  field empty.
- Answer `camera.stream_source` from `on_service_call`.
- Check `host.info().features` for `camera-stream` if the plugin should behave differently on
  hosts without camera support.
- Set `supported_features: 2` (HA's `STREAM`) and `frontend_stream_type: "web_rtc"` so HA
  clients know the camera streams.
- For a camera with a speaker, set the attribute `talk: true` and add `"talk": "backchannel"`
  (ONVIF backchannel on the RTSP stream) or `"talk": "plugin"` (answer `talk_start`,
  `talk_audio` and `talk_stop`) to the `camera.stream_source` answer. See [Talk](#talk).

## Limits (today)

- **Codecs:** H.264 and H.265 only (no MJPEG cameras). Over WebRTC, H.265 plays only in browsers
  that offer it (Safari, and recent Chrome on hardware that decodes it). Otherwise the
  WebSocket stream is used, if WebCodecs can decode it.
- **Sound and talk are untested with real cameras.** They are tested against a fake RTSP
  camera (AAC and PCMU sound, a PCMA backchannel) and str0m peers standing in for browsers,
  and the web player with unit tests; no physical camera or real browser has played or
  talked yet.
- **Sound:** AAC-LC only for WebRTC (HE-AAC/SBR and other AAC profiles aren't transcoded,
  so those cameras play without sound over WebRTC, and over the WebSocket stream only if the
  browser's `AudioDecoder` takes them). G.711 passes through WebRTC only at 8 kHz mono.
  Over the WebSocket stream, sound and picture are kept close, not lip-synced.
- **Talk:** WebRTC only (UDP must reach the server, so not from outside the home network
  without a VPN), G.711 only (cameras whose backchannel wants AAC or G.726 can't be talked
  through), and the ONVIF backchannel only on the RTSP stream address (no Media2 audio
  output configuration, no vendor protocols built in: a plugin brings those). The microphone
  needs https.
- **RTSP only:** no `rtsps://`, no HLS output for older browsers. A
  browser without WebRTC or WebCodecs gets snapshots.
- **No recording**, timeline or object detection. Those belong to an NVR (Frigate,
  Blue Iris, the camera's own app). A plugin can expose its events as entities, as `onvif`
  does with motion, people and tamper.
- **No `camera.snapshot` / `camera.record` / `camera.play_stream` services**, and
  `entity_picture` doesn't carry a rotating `access_token` as HA's does. HA clients that build
  `/api/camera_proxy` URLs themselves use their bearer token.
- Camera tokens don't survive a restart (see above).
