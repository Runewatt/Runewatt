# Zigbee and Z-Wave USB sticks

**Settings › Radios** shows the Zigbee and Z-Wave sticks plugged into the machine Runewatt
runs on, what each one is, and whether Runewatt may use it. If it can't see or open them, the
page says what to add, with the values for your machine filled in.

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

## Next

Runewatt doesn't drive the sticks itself yet. Next: Zigbee2MQTT and Z-Wave JS fetched and run
by Runewatt on the built-in MQTT broker (docs/mqtt-broker.md), set up from this page with
nothing to configure. Until then, run them yourself and point them at the broker.
