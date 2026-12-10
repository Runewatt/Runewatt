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
and password. Messages go out at QoS 0: subscriptions are granted QoS 0, and QoS 1 and 2
publishes are acknowledged as the protocol asks. That's what discovery and device control use
on a home network.

Not there: MQTT 5 (clients are told to use 3.1.1), TLS, sessions that outlive their connection
(`clean session` off is accepted but nothing is kept for the client while it's away), and
access rules you set yourself. A client that falls more than 10,000 messages (or 16 MiB) behind misses the
newest ones; retained messages are kept up to 64 MiB in all, in memory, so devices announce
themselves again after Runewatt restarts (Zigbee2MQTT, ESPHome, Shelly and Tasmota all do).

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

**Anonymous devices.** Some devices can't send a user name and password. Turn on **Devices
without a password** for them; anything on your network can then read MQTT messages and send
commands to your devices.

## Your own broker instead

Turn the built-in one off (or leave it on and unused), and set your broker's address in the
plugins' **Broker address**. Everything works as before.
