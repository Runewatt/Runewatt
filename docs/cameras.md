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

Runewatt plays live video from RTSP cameras in the browser. Plugins describe a camera; the core
does the video. The core connects to each camera once, however many people are watching, and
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

   Dashboards show a snapshot that refreshes every 10 s by default, as HA's
   `camera_view: auto` does. Set the Image card's `camera_view: live` to play the video on the
   card. Opening a camera (the entity drawer) always plays it live. Players stop while the
   browser tab is hidden.

## API

| What | Scope | Notes |
|---|---|---|
| WS `runewatt/camera/stream {entity_id}` | `states:read` for that camera | Returns `{entity_id, token, expires_at, stream_path, snapshot_path, webrtc, status: {state, message?}, params: {codec, width, height} \| null}`. `state` is `idle`, `connecting`, `live` or `retrying` (with the reason). |
| WS `runewatt/camera/webrtc {entity_id, offer}` | `states:read` for that camera | Returns `{answer}` (SDP). Offers are capped at 64 KiB. |
| `GET /api/camera_proxy/{entity_id}?token=` | the camera token, or a bearer token that can read the camera | A JPEG/PNG/WebP still, as HA's route returns. It is sent with `nosniff`, a sandboxing CSP and `no-store`. SVG and other non-images are refused (502), and anything over 8 MiB too. |
| `GET /api/runewatt/camera/{entity_id}/stream?token=` | the camera token | A WebSocket (format below). |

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

Binary messages are one access unit each: `[flags: u8, bit 0 = key frame][timestamp: u64 BE,
90 kHz][Annex B, with SPS/PPS before every key frame]`. Decode it with no `description`. A viewer
that falls behind skips to the next key frame instead of building up delay.

## Settings

Settings → Server → Cameras. Changes apply after a restart.

| Setting | Default | What it does |
|---|---|---|
| WebRTC video | on | Off: browsers use the WebSocket stream. |
| WebRTC address | empty (every local address, IPv4 first, at most 3, plus loopback) | Set it when Runewatt runs in a container on a bridge network, to the address browsers can reach. |
| Viewers per camera | 8 (1–64) | How many may watch one camera at once. Runewatt still connects to the camera only once. |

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

## Limits (today)

- **Codecs:** H.264 and H.265 only (no MJPEG cameras). Over WebRTC, H.265 plays only in browsers
  that offer it (Safari, and recent Chrome on hardware that decodes it). Otherwise the
  WebSocket stream is used, if WebCodecs can decode it.
- **No audio**, and no two-way talk.
- **RTSP only:** no `rtsps://`, no HLS output for older browsers. A
  browser without WebRTC or WebCodecs gets snapshots.
- **No recording**, timeline or object detection. Those belong to an NVR (Frigate,
  Blue Iris, the camera's own app). A plugin can expose its events as entities, as `onvif`
  does with motion, people and tamper.
- **No `camera.snapshot` / `camera.record` / `camera.play_stream` services**, and
  `entity_picture` doesn't carry a rotating `access_token` as HA's does. HA clients that build
  `/api/camera_proxy` URLs themselves use their bearer token.
- Camera tokens don't survive a restart (see above).
