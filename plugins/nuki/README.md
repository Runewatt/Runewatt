# Nuki

`runewatt.nuki` brings Nuki Smart Locks and Nuki Openers into Runewatt through a Nuki Bridge
on your own network, with the bridge's official HTTP API. No Nuki account and no cloud are
involved: Runewatt talks only to the bridge.

## Setup

1. In the Nuki app, open **Manage bridge** (Settings, Manage my devices) and turn on the
   **HTTP API**. The app shows the bridge's IP address, port (usually 8080) and API token.
2. Under **Bridges**, add the bridge with that address, port and token, and save. Up to
   four bridges. **Find bridges** lists the bridges Runewatt can see (Runewatt's own network
   scan, and Nuki's discovery service at `api.nuki.io` when its permission is allowed) in
   the connection sensor's `found` attribute.
3. Optional, for instant updates: enter this Runewatt server's address under **Push
   updates** (as the bridge sees it, like `192.168.1.10`) and allow the permission to accept
   connections from your network. Runewatt registers a callback on the bridge. Without it,
   the bridge's saved states are read every 30 seconds (**Refresh**, 10 seconds to an hour).
4. Optional: set an **Unlock code** (4 to 12 digits). Then every unlock and unlatch from
   Runewatt must give it.
5. **Test connection** reads every bridge now. The connection sensor shows **Connected**
   with the number of locks and Openers.

A refused token, or an HTTP API that has been turned off, shows **Needs setup** with what to
fix. The plugin then tries again only every 30 minutes, so it doesn't keep hammering the
bridge with a bad token. The token is checked against the time, so the bridge's clock and
this server's clock must agree to within about a minute.

## What you get

For each Smart Lock and Nuki Smart Door (unique ids start with `lock-{nukiId}`) and Opener
(`opener-{nukiId}`):

| Entity | Unique id | Notes |
|---|---|---|
| Lock (`lock`) | `{kind}-{nukiId}` | `locked`, `unlocked`, `locking`, `unlocking`, `open`, `opening`, `jammed`, `unknown`. Lock, unlock and **open** (unlatch for a Smart Lock, the electric strike for an Opener). Attributes: `nuki_state` (the bridge's own state name), `model`, `nuki_id`, `code_format`, and for an Opener `continuous_mode`. |
| Door (`binary_sensor`, door) | `{kind}-{nukiId}-door` | Only when a door sensor is paired. `on` is open. A door sensor that is calibrating, uncalibrated or in an unknown state reads `unknown`. |
| Battery (`sensor`, %) | `{kind}-{nukiId}-battery` | Models whose bridge reports a percentage. |
| Battery low (`binary_sensor`, battery) | `{kind}-{nukiId}-battery_low` | The bridge's critical battery flag. |
| Charging (`binary_sensor`, battery charging) | `{kind}-{nukiId}-charging` | Models with a rechargeable battery pack. |
| Keypad battery low (`binary_sensor`, battery) | `{kind}-{nukiId}-keypad_battery_low` | When a Nuki Keypad is paired. |
| Last ring (`sensor`, timestamp) | `opener-{nukiId}-last_ring` | Openers only. Each new ring also fires a `nuki_ring` event with `entity_id` and `time`. |

A `connection` sensor (`needs_setup`, `unavailable` or `connected`) carries `error`, and per
bridge whether it was reached, its device count, firmware and whether push updates work.

An Opener in continuous mode (ring to open stays on) reads as `unlocked`. Continuous mode
and Lock 'n' Go are deliberately not offered as switches or buttons: a switch would let
anything that can flip switches open the door, bypassing the protections the `lock` domain
has.

## Unlocking is protected

- `lock` is a security-sensitive domain in Runewatt. Unlocking from the web app needs a
  second tap, an AI agent asks first, and a share link needs its PIN to unlock.
- With an **Unlock code** set, `lock.unlock` and `lock.open` must carry it as `code` (the
  web app asks for it, because the lock's `code_format` says digits). The code is compared
  in constant time. After five wrong codes, unlocking pauses for five minutes. Locking
  never asks for the code.
- Commands are sent once and never repeated by the plugin. If the bridge doesn't answer in
  time, the error says the lock may still have moved.
- The API token, the unlock code and the callback's secret address are never written to the
  log or to entity attributes.

## How it talks to the bridge

- Every request carries `ts`, `rnr` and `hash` = SHA-256 of `ts,rnr,token` instead of the
  token, so the token never crosses the network, and a `(ts, rnr)` pair is never reused.
- The bridge answers one request at a time and is slow. The plugin reads only `/list` (the
  states the bridge already holds), never `/lockState` (which wakes each lock and drains its
  battery), and one request at a time.
- Commands use `/lockAction` with `nowait=1`, so the bridge answers at once. The lock shows
  `locking`, `unlocking` or `opening` until the callback, or the reads 3, 10 and 30 seconds
  later, report where it ended up.
- When a bridge can't be reached, it is tried again after 15 seconds, then twice as long
  each time, up to five minutes. Its devices show as unavailable after two failed reads in a
  row.
- Push updates: the bridge posts each change to
  `http://{your address}:{port}/runewatt-nuki/{secret}`. Only posts from a configured
  bridge's address, to that exact secret path, are accepted. The bridge allows three
  callbacks: if three are already registered by something else, the connection sensor says
  so, and the plugin keeps reading `/list` instead. Callbacks Runewatt registered earlier for
  an old address are removed. With callbacks working, `/list` is still read every five
  minutes, in case a post was lost.

## Permissions

| Capability | Why |
|---|---|
| `lan:http:{config.bridges.address}` | Talk to the bridges you enter, and only those. |
| `lan:listen:callback` (optional) | Accept the bridge's push updates. |
| `lan:discover:hosts` (optional) | List bridges Runewatt's network scan recognized by their maker. |
| `network:http` to `api.nuki.io` (optional) | Nuki's discovery service, for Find bridges. Nothing about your locks is sent. |

## Limits and what is unverified

- Tested only against a fake bridge in the plugin harness, built from the published API
  document. It has **not** been run against a real Nuki Bridge, Smart Lock or Opener.
- Uses the hashed token. The current API document marks it as deprecated in favor of the
  encrypted token (`ctoken`, xsalsa20poly1305), which is not implemented yet. Bridges with
  current firmware still accept the hashed token.
- The Nuki Smart Lock 3.0 Pro and 4.0 can be reached over Wi-Fi or Matter without a
  bridge. Without a bridge, use the Matter integration instead. This plugin needs a bridge
  (hardware or software bridge).
- The bridge's `/auth` (press the bridge button to get a token) isn't used; copy the
  token from the app.
- Keypads and other accessories aren't devices of their own. A keypad's battery shows on the
  lock it is paired with.

## References

- Nuki Bridge HTTP API, version 1.13 (Nuki Home Solutions, PDF from developer.nuki.io).
- [pynuki](https://github.com/pschmitt/pynuki), an open Python client for the same API,
  for the hashed-token details and the device type numbers.
