# Sony BRAVIA

Sony BRAVIA TVs (2013 and later Android and Google TV models, and BRAVIA professional displays) over their local IP control: power, volume and mute, inputs and apps as sources, play, pause and skip, and any remote button.

- Package id: `dev.runewatt.examples.bravia`
- Domain: `bravia`
- Needs the `runewatt:lan@0.1.0` extension (see [docs/plugins.md](../../docs/plugins.md#lan-access-runewattlan))

## Setup

On the TV, open Settings › Network & Internet › Home network › IP control. Set **Authentication** to "Normal and Pre-Shared Key" and choose a **Pre-shared key**; turn on **Remote start** so Runewatt can turn the TV on. Enter the same key in the plugin's settings. TVs are found on the network by themselves; enter an address under **TV addresses** for one that isn't.

## Notes

- **status**: functional prototype. Not tried on a real TV yet.
- **protocol**: JSON-RPC over HTTP (port 80) to `/sony/<service>`, with the key in an `X-Auth-PSK` header: `system` (`getSystemInformation`, `getPowerStatus`, `setPowerStatus`, `getRemoteControllerInfo`), `audio` (`getVolumeInformation`, `setAudioVolume`, `setAudioMute`), `avContent` (`getCurrentExternalInputsStatus`, `getPlayingContentInfo`, `setPlayContent`) and `appControl` (`getApplicationList`, `setActiveApp`). Remote buttons are IRCC codes, named by the TV, posted as a SOAP action to `/sony/IRCC`. TVs answer SSDP searches for `urn:schemas-sony-com:service:ScalarWebAPI:1`.
- **entities**: one media player per TV (`bravia-<serial>`): on or off, volume, mute, the input showing (named by its label on the TV) and what's on it. Inputs come first in the source list, then apps.
- **services**: `bravia.send_command` presses a remote button by the TV's name for it (`Home`, `Back`, `Confirm`, `Up`, `Netflix`, `Input`, `Num1` ...); `bravia.discover` looks for new TVs.
- **not yet**: turning on with Wake-on-LAN when Remote start is off, the TV tuner's channels, the PIN pairing older TVs use instead of a key, and what an app is playing.
- **reference**: Sony's BRAVIA Professional Display IP control documentation (pro-bravia.sony.net).

## Testing

Unit tests: `cargo test --target <host triple> -p bravia` in `plugins/`. Deterministic tests against a fake TV: `cargo test -p runewatt-plugin-harness --test plugins bravia::`
