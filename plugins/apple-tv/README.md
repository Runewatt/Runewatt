# Apple TV

Apple TVs on your local network, over the Companion protocol that Apple's own remote apps use. Each Apple TV gets a media player: on and off, play, pause, next and previous, volume steps (and a volume level when the Apple TV reports one), and its apps as sources, where picking one opens it. Each also gets a remote with every Siri Remote button. The plugin pairs with the 4-digit PIN the Apple TV shows, then talks to it directly, encrypted. Nothing goes through a cloud service.

**It does not show what is playing.** The Apple TV doesn't send the title, artwork or position over Companion. It sends them only over AirPlay's remote control channel, which this plugin does not speak. The player says `playing` or `paused` when the Apple TV reports which controls it offers, and `on` or `idle` otherwise.

- Package id: `runewatt.apple-tv`
- Domain: `apple_tv`
- Extension: `runewatt:lan` (mDNS discovery of `_companion-link._tcp.local.`, and TCP to the port each Apple TV announces)

## Setup

Apple TVs are found on the network by themselves. You can't type in an address: each Apple TV picks its Companion port when it starts and announces it over mDNS.

1. Turn on the Apple TV, and make sure it is on the same network as Runewatt.
2. If more than one Apple TV isn't paired yet, pick one under **Apple TV to pair** and save. The choices list the unpaired Apple TVs that were found.
3. Choose **Start pairing**. The Apple TV shows a 4-digit PIN.
4. Within 5 minutes, enter it as **PIN** and save. Pairing finishes by itself. If it doesn't, choose **Finish pairing**.

A wrong PIN ends that attempt, so choose **Start pairing** again for a new PIN. To pair one Apple TV again, for example after removing Runewatt from it, enter its name under **Apple TV to pair** and do the same. **Test connection** looks for Apple TVs again and connects to the paired ones.

## Notes

- **status**: functional prototype. It has native unit tests and harness tests against a fake Apple TV, but **it has not been tried with a real Apple TV yet.**
- **entities**: for each paired Apple TV, a device with:
  - a `media_player` (device class `tv`). It is `off`, `on`, `idle`, `playing` or `paused`, and carries `source_list` (the launchable apps) and `supported_features`. It also has `volume_level` while the Apple TV reports a level.
  - a `remote`, which is `on` or `off`.

  There is also one `connection` diagnostic sensor (`connected`, `needs_setup`, `needs_pairing`, `unavailable`), which the Setup panel reads.

  The entities are `unavailable` while their Apple TV can't be reached.
- **media_player services**:
  - `turn_on` and `turn_off` press the Siri Remote's wake and sleep buttons; `toggle` does whichever applies.
  - `media_play`, `media_pause`, `media_next_track` and `media_previous_track` are media control commands. `media_play_pause` presses the play/pause button.
  - `volume_up` and `volume_down` press the volume buttons.
  - `volume_set` works only while the Apple TV says it takes a level.
  - `select_source` opens an app by its name or its bundle id. The app list is read when the Apple TV connects and every 30 minutes, and again when a name isn't found.
- **remote.send_command**:
  - `command` takes one name or a list of up to 50. Names ignore case, and spaces or dashes count as underscores.
  - The names: `up`, `down`, `left`, `right`, `select` (also `ok`, `enter`, `center`), `menu` (also `back`), `home`, `play_pause`, `volume_up`, `volume_down`, `siri`, `screensaver`, `sleep`, `wake`, `channel_up`, `channel_down`, `guide`, `page_up`, `page_down`, `play`, `pause`, `next`, `previous`, `skip_forward` and `skip_backward` (10 seconds each way).
  - `num_repeats` is 1 to 20. `hold_secs`, up to 5, holds a button down, for example a long press of `home` or `select`. `delay_secs` is the pause between presses.
  - All the holds and pauses of one call may add up to at most 6 seconds.
- **pairing**:
  - Pair-setup uses SRP with the PIN, and both sides then keep long-term Ed25519 keys. The plugin's keys and each Apple TV's identity and public key are kept in plugin storage. They are never logged, and neither is the PIN.
  - The plugin gives its name to the Apple TV as "Runewatt" when it pairs.
  - Every connection starts with pair-verify. Everything after it is encrypted with ChaCha20-Poly1305, under keys derived for that session.
  - If the Apple TV refuses the stored pairing, because it was removed on the Apple TV, the connection sensor asks for pairing again.
- **renamed Apple TVs**: a paired Apple TV that stops being announced under its old name is matched by trying pair-verify with each new Apple TV that was found. The one that accepts the stored keys is the same Apple TV, so it keeps its entities under the new name and address.
- **how many**:
  - The host allows a plugin 8 connections. Up to seven Apple TVs stay connected, and one connection is kept free for pairing.
  - Any more Apple TVs are connected when a command is sent to them.
  - Each connected Apple TV is checked every 30 seconds.
  - A lost connection is retried after 5 seconds, then less often, doubling up to 5 minutes. Meanwhile the entities are `unavailable`, and the connection sensor says why.
- **not paired with what isn't an Apple TV**: iPhones, iPads, Macs and HomePods announce the same service. Only announcements whose `rpMd` model starts with `AppleTV` are offered for pairing.
- **robustness**:
  - Frames over 256 KiB close the connection.
  - Messages are decoded with depth, count and size limits, and malformed input is refused without panicking.
  - Connecting times out after 5 seconds, a request after 5 seconds, and a pairing step after 15 seconds.
- **not yet**:
  - What is playing (it needs AirPlay).
  - Typed text input.
  - Waking an Apple TV that has dropped off the network entirely (it is reached again once it answers).

## Testing

Unit tests: `cargo test --target <host triple> -p apple-tv --lib` in `plugins/`. Deterministic tests against a fake Apple TV (pairing, a wrong PIN, controls, power, remote buttons, losing and regaining the Apple TV, a removed pairing, several Apple TVs, a rename, and other devices that announce the same service): `cargo test -p runewatt-plugin-harness --test plugins apple_tv::`
