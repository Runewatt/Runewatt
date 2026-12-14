# Google Cast

Google Cast devices on the local network: Chromecast, Google TV, Nest and Google Home speakers and displays, TVs and speakers with Chromecast built-in, and speaker groups. A media player for each, with what's playing, the app running, volume and mute; play, pause, stop, seek, turn off, and play a URL (which is how Runewatt's spoken announcements reach them).

- Package id: `runewatt.google-cast`
- Domain: `google_cast`
- Needs the `runewatt:lan@0.1.0` extension (see [docs/plugins.md](../../docs/plugins.md#lan-access-runewattlan)) and Runewatt v0.9.31 or later (`lan:tls:repin`)

## Setup

Nothing to set up on the devices: they are found on the network by mDNS (`_googlecast._tcp`). Enter an address under **Device addresses** if discovery can't see one (another subnet or VLAN, or mDNS blocked). Turn off **Include speaker groups** to leave the groups out. **Test connection** looks for devices again and says how many answer.

## Notes

- **status**: functional prototype. Not tried on a real device yet.
- **protocol**: CASTV2. TLS to port 8009 (a speaker group announces its own port), then messages framed as a 4-byte big-endian length and a protobuf `CastMessage` (protocol version, source and destination ids, namespace, and a UTF-8 JSON or binary payload), encoded by hand in [`src/proto.rs`](src/proto.rs). Namespaces used: `urn:x-cast:com.google.cast.tp.connection` (`CONNECT`, `CLOSE`), `.tp.heartbeat` (`PING`, `PONG` both ways), `.receiver` (`GET_STATUS`, `SET_VOLUME`, `LAUNCH`, `STOP`) and `.media` (`GET_STATUS`, `LOAD`, `PLAY`, `PAUSE`, `STOP`, `SEEK`). After `CONNECT` the device sends `RECEIVER_STATUS` and the app sends `MEDIA_STATUS` by itself whenever something changes, so nothing is polled; a `PING` every 5 seconds keeps the connection open, and 20 seconds of silence counts as a lost connection.
- **entities**: one media player per device (`cast-<id>`, the `id` from its mDNS record, or `cast-host-<address>` for an address typed in): `off` when no app runs (or only the ambient screen), `idle` when an app runs with nothing loaded, else `playing`, `paused` or `buffering`. Attributes: volume and mute, the app's name and id, and the media's title, artist, album, series, artwork, length and position. A `connection` diagnostic sensor says how many devices answer.
- **play_media**: an http(s) URL. Starts the Default Media Receiver (`CC1AD845`) when another app (or none) runs, then `LOAD`s the URL. The content type is taken from `media_content_type` when it is a MIME type, else from the URL's extension, else from the kind (`music`, `video`, `image`). Optional `extra`: `title`, `thumb` (an image URL) and `stream_type` (`live`).
- **connections**: the host allows a plugin 8 connections at once, so 7 devices stay connected; any more are visited in turn every 30 seconds or so, and a command to one of them opens a short connection. A device that stops answering is retried with a growing delay (5 seconds up to 5 minutes) and its player shows unavailable meanwhile.
- **certificates**: Cast devices present a self-signed certificate, trusted the first time it is seen (`Trust::TrustOnFirstUse`, pinned per address and port). Cast devices replace that certificate every few days, so the plugin asks for `lan:tls:repin:{discovered}` and `lan:tls:repin:{config.hosts}`: with them the host moves the pin to the new certificate (logged at info level) and the connection goes ahead. The cost: a machine on the network that took over a device's address would be accepted too. If those permissions are declined, a device is refused once its certificate changes, until its pin is cleared; the player shows unavailable and the connection sensor explains why.
- **not yet**: turning on (Cast devices have no power-on command), next and previous track, queues, the device's own name for an address typed in, and authenticating the device (the sender doesn't check the device's Cast certificate chain).
- **reference**: the CASTV2 protocol as documented by open-source Cast senders (the `cast_channel.proto` message definition, and the receiver and media namespaces described in the Google Cast developer documentation for Web Receivers and the Media Playback Messages reference).

## Testing

Unit tests: `cargo test --target <host triple> -p google-cast --lib` in `plugins/`. Deterministic tests against a fake Cast device: `cargo test -p runewatt-plugin-harness --test plugins google_cast::`
