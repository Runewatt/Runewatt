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
      - runewatt-config:/config
      - /dev:/host/dev:ro
    device_cgroup_rules:
      - "c 166:* rmw"   # ttyACM: ConBee, Zooz 800, ZBT-2, ...
      - "c 188:* rmw"   # ttyUSB: SONOFF, SkyConnect, ZBT-1, Aeotec, ...
```

With `docker run`: `--device-cgroup-rule="c 166:* rmw" --device-cgroup-rule="c 188:* rmw" -v /dev:/host/dev:ro`.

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
2. writes Zigbee2MQTT's settings in `radios/zigbee`: Home Assistant discovery on, its own web
   page off, a network key and PAN id made up for this network;
3. runs it with the stick and Runewatt's MQTT broker (docs/mqtt-broker.md) handed over, and
   starts it again if it stops (after 5 s, then 15 s, a minute, five minutes).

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
device names, and so on); Runewatt sets only the broker and the stick each time it starts it.

### Where it comes from

Zigbee2MQTT is free software under the GPL-3.0 license, made by its own authors
(https://github.com/Koenkk/zigbee2mqtt). Runewatt doesn't change it: the pack is the npm
release with its dependencies and the official Node.js runtime, built in the open by
`.github/workflows/radio-packs.yml` and published as a `pack-zigbee2mqtt-<version>` pre-release
on GitHub. `SOURCE.md` inside the pack says exactly which versions it holds and where their
sources are.

## Next

Z-Wave: Z-Wave JS run the same way.
