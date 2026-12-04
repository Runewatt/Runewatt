# Zigbee and Z-Wave USB sticks

**Settings › Radios** shows the Zigbee and Z-Wave sticks plugged into the machine Runewatt
runs on, what each one is, and whether Runewatt may use it. If it can't see or open them, the
page says what to add, with the values for your machine filled in.

Zigbee sticks can be set up from the same page: Runewatt runs Zigbee2MQTT for them (below).

Runewatt finds sticks by the name Linux gives each USB serial device in `/dev/serial/by-id`
(maker, product and serial number). That name stays the same whichever port a stick is in and
whatever order things start in, unlike `/dev/ttyUSB0`.

Recognized by name: SONOFF Zigbee 3.0 Dongle Plus (P and E), Nabu Casa SkyConnect, ZBT-1 and
ZBT-2, ConBee II and III, SMLIGHT SLZB-07, TI CC2531 and CC2652 sticks, zig-a-zig-ah,
ZiGate, Zooz 700 and 800 sticks, Aeotec Z-Stick Gen5, Nabu Casa ZWA-2, and the Nortek
HUSBZB-1 (both radios). Others show as a USB serial adapter.

## Docker

A container can't see USB devices until it's given them. Instead of passing each stick by its
path (which you'd have to look up, and which changes when you swap sticks), give Runewatt the
host's `/dev` read-only at `/host/dev` and permission for USB serial devices:

```yaml
services:
  runewatt:
    image: ghcr.io/runewatt/runewatt:latest
    network_mode: host
    volumes:
      - ./config:/config
      - /dev:/host/dev:ro
    device_cgroup_rules:
      - "c 166:* rmw"   # ttyACM: ConBee, Zooz 800, ZBT-2, ...
      - "c 188:* rmw"   # ttyUSB: SONOFF, SkyConnect, ZBT-1, Aeotec, ...
```

Sticks plugged in later work without a restart. Read-only is enough: it stops Runewatt
changing `/dev`, not talking to the sticks. The cgroup rules let it open USB serial devices
and nothing else.

The image's `runewatt` user is in the `dialout` group (id 20), which owns USB serial devices
on Debian, Ubuntu and Raspberry Pi OS. On a host where another group owns them, the Radios
page shows the `group_add` line to add.

## systemd

The service in `packaging/runewatt.service` keeps Runewatt away from devices. To let it use
USB sticks, run `sudo systemctl edit runewatt`, add this and restart it:

```ini
[Service]
PrivateDevices=no
PrivateUsers=no
DeviceAllow=char-ttyUSB rw
DeviceAllow=char-ttyACM rw
SupplementaryGroups=dialout
```

## Zigbee

With a Zigbee stick plugged in, **Settings › Radios** offers **Set up Zigbee**. Runewatt then:

1. downloads Zigbee2MQTT with the Node runtime it runs on (about 60 MB, once) into
   `radios/packs` in its config folder, and checks it against the SHA-256 built into Runewatt;
2. writes Zigbee2MQTT's settings in `radios/zigbee`: Home Assistant discovery on, a network key
   and PAN id made up for this network;
3. runs it with the stick and Runewatt's MQTT broker (docs/mqtt-broker.md) handed over, its web
   page on this machine only (`127.0.0.1`, a free port), and starts it again if it stops (after
   5 s, then 15 s, a minute, five minutes).

Zigbee2MQTT announces each paired device on the broker, and the MQTT plugin turns those
announcements into entities. Install the MQTT plugin from Plugins if you haven't; it uses
Runewatt's broker without being told. **Pair a device** on the same page lets new devices join
for about four minutes. **Show the log** shows what Zigbee2MQTT said lately.

**Turn off Zigbee** stops it and keeps the network and paired devices for next time. Backups
include `radios/zigbee` (the network key and the devices) and leave the download out; restored
on a new machine with the same stick, Zigbee comes back on the same network.

Needs Linux on a 64-bit Intel, AMD or ARM processor (a Raspberry Pi 4 or 5 with a 64-bit OS),
which is what the Docker image runs on anyway. Runewatt only ever runs the Zigbee2MQTT built for
it, so it can't be pointed at another version; a newer one comes with a Runewatt update.

Zigbee2MQTT's settings in `radios/zigbee/configuration.yaml` are yours to change (channel,
device names, and so on); Runewatt sets only the broker, the stick and where its web page
listens each time it starts it.

**Open Zigbee2MQTT** opens Zigbee2MQTT's own page in a new tab, through Runewatt (see
[the radio programs' own pages](#the-radio-programs-own-pages)): each device's settings and
firmware updates, groups, bindings, and a map of the network.

### Where it comes from

Zigbee2MQTT is free software under the GPL-3.0 license, made by its own authors
(https://github.com/Koenkk/zigbee2mqtt). Runewatt doesn't change it: the pack is the npm
release with its dependencies and the official Node.js runtime, built in the open by
`.github/workflows/radio-packs.yml` and published as a `pack-zigbee2mqtt-<version>` pre-release
on GitHub. `SOURCE.md` inside the pack says exactly which versions it holds and where their
sources are.

## Z-Wave without another container

With a Z-Wave stick plugged in, **Settings › Radios › Set up Z-Wave** has Runewatt run
[Z-Wave JS UI](https://github.com/zwave-js/zwave-js-ui) for it, the same way as Zigbee:

1. It downloads a pack for this machine (Linux on amd64 or arm64, about 74 MB) into
   `radios/packs`, checks its SHA-256 against the one built into Runewatt, and unpacks it.
2. It writes `radios/zwave/settings.json`: the stick, Runewatt's broker with its own login,
   Home Assistant discovery and events on, statistics off, and security keys (S0, S2 and S2
   Long Range) made from the system's random source. Z-Wave JS UI doesn't make keys itself.
3. It runs Z-Wave JS UI with its data in `radios/zwave`, its web page on this machine only
   (`127.0.0.1`, a free port), and nothing of Runewatt's own environment. If it stops, Runewatt
   starts it again, waiting longer each time it fails in a row.

Devices are announced on the broker in Home Assistant's discovery format, so with the MQTT
plugin installed they show up as entities.

### Adding and removing devices

**Add a device** starts Z-Wave inclusion for 60 seconds, secure (S2) when the device supports
it. For an S2 device the Radios page then asks which security classes to grant (what the device
asks for is ticked; locks and garage doors need Access Control) and for its PIN: the first
five digits of the key printed on the device or its QR code label. The rest of the key is shown
so you can check it's the right device.

**Add by QR code** takes the text of the Z-Wave QR code on a device or its box (a long number
starting with `90`): paste what a phone's camera app shows when it reads the code, or, in a
browser that can read QR codes itself (Chrome on Android, for one), press **Scan** to read it
with the camera. Then:

- an **S2** code adds the device at once, secure, with the security it asks for and no PIN to
  type (the code holds its key). Put it in pairing mode as usual;
- a **SmartStart** code puts it on the SmartStart list, and it joins by itself, usually within a
  few minutes of being powered on (or reset if it was paired before). Z-Wave JS UI lists a new
  Long Range device turned off, so its own page can ask which protocol to use; Runewatt turns it
  on, as an ordinary Z-Wave mesh device. Z-Wave JS UI's own page shows and edits the list.

**Remove a device** starts exclusion. It works for any Z-Wave device, whichever hub it was
paired with before, and is the usual first step for one that was.

All of this goes through Z-Wave JS UI's MQTT API (`zwave/_CLIENTS/ZWAVE_GATEWAY-runewatt/api/...`)
and its controller events (`zwave/_EVENTS/ZWAVE_GATEWAY-runewatt/controller/...`). Over
Runewatt's WebSocket API (admin): `runewatt/radios/zwave/start {path?}`, `stop`, `add`,
`remove`, `stop_pairing`, `grant {classes}`, `pin {pin}`, `add_qr {code}` (the status, with
`added`: `now` or `listed`) and `log`; `runewatt/radios/list` has a `zwave` status. When Z-Wave
JS UI answers one of these with a failure, the Radios page says why.

### Backups

Backups keep `radios/zwave`: the security keys and Z-Wave JS UI's view of the network (the
devices themselves are remembered by the stick). Losing the keys means re-adding every secure
device, so keep backups on. The pack, Z-Wave JS's device database (`.config-db`) and its logs
are left out; they're downloaded or made again.

`settings.json` is yours to change in Z-Wave JS UI's own settings too; Runewatt sets only the
stick, the broker and discovery each time it starts it, and fills in keys and defaults that
are missing.

### Where it comes from

Z-Wave JS UI is free software under the MIT license, made by its own authors. The pack is the
npm release with its dependencies and the official Node.js runtime, built by
`.github/workflows/radio-packs.yml` and published as a `pack-zwave-js-ui-<version>` pre-release;
`SOURCE.md` inside says which versions it holds.

### Z-Wave JS UI's own page

What the Radios page doesn't do is in Z-Wave JS UI's own page: each device's settings, firmware
updates, the network's health and its map. **Open Z-Wave JS UI** on the Radios page opens it in
a new tab, through Runewatt, so there's no other port to open or address to remember.

## The radio programs' own pages

Zigbee2MQTT and Z-Wave JS UI listen on localhost only. Open Runewatt over **HTTPS**, then
use **Open Zigbee2MQTT** or **Open Z-Wave JS UI**. An authenticated admin request to
`POST /api/radios/<radio>/session` installs a Secure, HttpOnly cookie restricted to that radio
page's path. The URL alone grants no access in another browser. Runewatt forwards neither
this cookie nor your Runewatt bearer token to the radio program.

Every proxied request rechecks that the originating sign-in is active and still has admin
privileges. Signing out closes its radio grants (including manually entered token sessions);
revoking the token, disabling the account, or removing admin privileges also ends access.
WebSockets check each message and close within one second while idle; streaming HTTP replies
also stop when access is lost. Existing rendered content cannot be erased from the browser,
but further requests and live updates stop. Grants are additionally bounded to eight hours
and expire when Runewatt or the radio program restarts.

The sandbox uses an opaque origin, so its requests carry a separate in-memory proof in
addition to the browser cookie. Other websites' sandboxed frames cannot issue API commands
using the cookie alone. The browser must allow the secure cookie on these sandboxed requests;
if it blocks it, access fails closed. The old WebSocket link-only commands no longer open a
page; clients must use the authenticated bootstrap.

A page is that program's code, showing what devices and MQTT clients tell it. So it runs
sandboxed, in an origin of its own: if a device name got script into it, that script couldn't
read your Runewatt sign-in or reach Runewatt's other tabs. The page's own storage is a stand-in
that lasts until the tab closes, so its settings (a theme, a table's columns) don't stay between
visits.
