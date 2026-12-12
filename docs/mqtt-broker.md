# The built-in MQTT broker

Runewatt has its own MQTT broker, so devices that talk MQTT don't need a Mosquitto container
next to it. It's on unless you turn it off in **Settings › Local network › MQTT broker**.

- **Devices** (a SofaBaton X2 hub, ESPHome, Shelly, Tasmota, Zigbee2MQTT, Z-Wave JS) connect to
  the machine Runewatt runs on, port 1883, with the user name and password shown in Settings.
  The password is made up on first start (it's also in `mqtt_password` in the config folder);
  type your own there to change it.
- **Plugins** reach it as `runewatt`, port 1883, which is the broker address the MQTT and
  SofaBaton plugins start with. Nothing else to fill in: their connection stays inside
  Runewatt, needs no password, and works even when devices can't reach the broker (the port
  is taken, say). A plugin still needs its grant for `lan:tcp:{config.broker}:1883`.

## A SofaBaton X2

1. In the SofaBaton app, open the X2 hub's settings and turn on the Home Assistant link
   (MQTT).
2. Broker: the address of the machine Runewatt runs on. Port 1883. User name and password: the
   ones in Settings › Local network › MQTT broker.
3. Install the SofaBaton plugin and leave its broker as `runewatt`. The hub turns up as soon as
   it says anything on the broker.

## Tasmota

Plugins › Browse lists the Tasmota devices Runewatt finds (press **Look again** to have it ask
every address on your network). **Use Runewatt's broker** on one sets its host, port, user name
and password to this broker's for you, asking for the device's web password if it has one. It
restarts and the Tasmota plugin picks it up. See [plugins.md](plugins.md) ("Device pages and
setup").

## Docker

With host networking (docs/docker.md), the broker is on the machine's port 1883 already. With
bridge networking, publish the port too: `-p 1883:1883`, or in Compose:

```yaml
    ports:
      - "9288:9288"
      - "1883:1883"
```

## What it does, and doesn't

MQTT 3.1.1 (and 3.1): retained messages, wills, `+` and `#` wildcards, keepalive, user name
and password. From v0.7.24, subscriptions can request QoS 0, 1 or 2. Delivery uses the highest
matching subscription level, capped by the publisher's level. Overlapping filters produce
one delivery. Retained messages and wills preserve their publication level. Runewatt's own
internal radio-control publications remain QoS 0.

QoS 1 waits for PUBACK; QoS 2 completes the PUBREC/PUBREL/PUBCOMP exchange. Duplicate QoS 2
publications are suppressed until release, and duplicate PUBREC replies resend only PUBREL.
An acknowledgment confirms broker receipt, not that a device executed a command. These
behaviors follow the [MQTT delivery rules](https://docs.oasis-open.org/mqtt/mqtt/v3.1.1/os/mqtt-v3.1.1-os.html).

Each connection permits 128 incomplete handshakes in either direction. Outbound bursts wait
behind that window, up to 10,000 queued/incomplete messages or 16 MiB of retained delivery
data (one packet up to the 16 MiB packet limit can enter an empty queue). The transport queue
has its own 10,000-message/16 MiB cap. A full reliable-delivery queue closes that client;
QoS 0 traffic can still be dropped when a client is behind. Missing acknowledgments close
the connection after 60 seconds, even if it sends keepalive traffic. Repeated acknowledgments
do not extend that deadline. Larger retained discovery sets flow through the window as
acknowledgments arrive.

Not there: MQTT 5 (clients are told to use 3.1.1), TLS, sessions that outlive their connection
(`clean session` off is accepted but nothing is kept for the client while it's away), and
access rules you set yourself. There is no replay of unacknowledged deliveries across
reconnects or restarts. Retained messages have separate durable storage.

From v0.7.67, retained messages are saved in `mqtt-retained.db` in the config directory.
Discovery, state and availability announcements return after a restart without devices
publishing them again. Original QoS levels survive too. An empty retained publication
deletes the saved value; a non-retained publication does not replace it. This also applies
to retained commands: a device subscribing after a restart receives the saved command.
Use command retention only when that replay is intended. MQTT 3.1.1 does not report a
retained value's original age, so an expiry-based sensor can consider replayed state fresh.

Retained writes and deletions commit before delivery or MQTT acknowledgment. If storage is
full, busy or unwritable, the broker closes the publishing connection without acknowledging
the retained update and keeps the previous value. A later retry can succeed once storage
recovers. Limits are 64 MiB of topic/payload data and 100,000 retained topics; the SQLite
database is capped at 128 MiB, with a bounded rollback journal. Deletes and smaller
replacements can free capacity. A damaged, oversized or unsupported database prevents
startup with an error, preserving the file instead of silently discarding it. Normal
encrypted backups include a consistent snapshot of retained data and topic restrictions.

**The radio programs' controls are theirs.** Zigbee2MQTT and Z-Wave JS UI, when Runewatt runs
them (docs/radios.md), sign in with a user name and password of their own, not the one devices
share. Their control topics answer only to them and to Runewatt: Z-Wave JS UI's API
(`zwave/_CLIENTS/+/api/#`, which can run code) and controller events (which ask for a device's
PIN), and Zigbee2MQTT's `bridge/request`,
`bridge/response` and `bridge/info` (which can save code as an extension, or hand out the
network key). Plugins, devices and anonymous clients can't publish there, and don't hear what's
said there, whatever they subscribe to. Nothing retained there from before Runewatt started the
program is kept, and nobody else can connect with the program's client id. Their devices' own
topics stay open, so the MQTT plugin still turns them into entities.

Their topic restrictions persist and apply before either radio program starts. Private
control payloads and radio credentials are never stored in the retained database. Changing
a reservation atomically clears retained values under both its old and new filters;
failed changes preserve the existing restrictions. Wills are checked against the current
restrictions when the connection ends, including wills registered before a topic was reserved.

**Anonymous devices.** Some devices can't send a user name and password. Turn on **Devices
without a password** for them; anything on your network can then read MQTT messages and send
commands to your devices.

## Your own broker instead

Turn the built-in one off (or leave it on and unused), and set your broker's address in the
plugins' **Broker address**. Everything works as before.
