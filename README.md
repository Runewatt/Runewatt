<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/hero-dark.png">
  <img alt="Runewatt: home automation, sandboxed. Speaks Home Assistant's API and runs every integration as a signed WebAssembly plugin." src="docs/images/hero-light.png" width="100%">
</picture>

**English** · [Français](docs/i18n/README.fr.md)

[![CI](https://github.com/Runewatt/Runewatt/actions/workflows/ci.yml/badge.svg)](https://github.com/Runewatt/Runewatt/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/Runewatt/Runewatt)](https://github.com/Runewatt/Runewatt/releases/latest)
[![Docker](https://img.shields.io/badge/docker-ghcr.io%2Frunewatt%2Frunewatt-2496ED?logo=docker&logoColor=white)](docs/docker.md)
[![Discord](https://img.shields.io/badge/discord-join-5865F2?logo=discord&logoColor=white)](https://discord.gg/HcXPyC8MGC)
[![License: MIT-0](https://img.shields.io/badge/license-MIT--0-blue)](LICENSE)

[Quick start](#quick-start) · [Features](#what-you-get) · [Integrations](#integrations) · [Security](docs/security.md) · [Write a plugin](docs/plugins.md#author-workflow) · [Roadmap](STATUS.md)

</div>

---

Your smart home runs the locks on your doors, the cameras in your rooms and the alarm on your
house. Most home automation platforms let any integration you install do *anything*: read your
files, reach anywhere on your network, see every secret, and take down the whole system when it
crashes.

**Runewatt doesn't.** Every integration runs in its own WebAssembly sandbox with no files, no
network and no access to the rest of your home, except what you approved when you installed it.
And it speaks Home Assistant's API, so the dashboards, apps, libraries and Node-RED flows you
already use keep working.

## What you get

### 🛡️ Integrations that can only do what you allowed

<picture><source media="(prefers-color-scheme: dark)" srcset="docs/images/install-dark.png"><img align="right" width="34%" alt="The install sheet for a plugin, listing each permission it asks for with its risk and the reason it gives" src="docs/images/install-light.png"></picture>

Before a plugin is installed, you see exactly what it's asking for, in plain language: which
devices it can see, what it can control, which internet hosts it can reach, and why it says it
needs each one. High-risk requests are flagged. Locks, alarms and cameras are marked sensitive
and need your explicit OK.

Plugins are signed packages. Verified builds link straight to the source commit and the public
transparency log, so you know who built what you're running. An update that asks for *more*
access stops and asks you again.

<br clear="right">

### 🧯 One bad plugin can't take down your house

<picture><source media="(prefers-color-scheme: dark)" srcset="docs/images/plugins-dark.png"><img align="right" width="44%" alt="The plugins page: two plugins running with live CPU and memory, one crashed with a clear message and a restart button" src="docs/images/plugins-light.png"></picture>

A plugin that loops forever, leaks memory or crashes is stopped and restarted on its own.
Your lights, locks and automations carry on. Every plugin shows its live CPU and memory use
against a hard limit, and when something does go wrong, the message tells you what to do about
it.

<br clear="right">

### 🏠 Works with what you already have

Runewatt speaks Home Assistant's REST and WebSocket APIs, so existing dashboards, client
libraries and Node-RED connect to it as they are.

Already running Home Assistant? Turn on **bridge mode** and Runewatt mirrors your entire setup
and controls it through Home Assistant. Move over one room, one device or one automation at a
time, at your own pace ([how bridge mode works](docs/ha-bridge.md)). Or bring your areas,
devices, entities, helpers, automations, scripts and scenes over from **Settings → Home
Assistant** in the web app ([migrating](docs/migrating-from-home-assistant.md)).

### 🎨 A dashboard you'll actually want on the wall

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/images/overview-dark.png">
    <img alt="The Overview dashboard: the time, the weather, power use, rooms with their lights on, an alarm keypad, doors and locks, and recent activity" src="docs/images/overview-light.png" width="100%">
  </picture>
</p>

Lights that are on glow in their own color, and everything that's off stays quiet. The house
is summed up in a sentence ("4 lights are on in 3 rooms. The front door is locked."), and every
phrase in it does something when you tap it. Build your own dashboards with a drag-and-drop
editor, pick from 17 built-in themes (all WCAG AA), or install theme packs, which can change
how things look but can never run code. Works on a phone, a tablet on the wall, and a desktop.

### ⚡ Automations you can check before they run

<picture><source media="(prefers-color-scheme: dark)" srcset="docs/images/automation-dark.png"><img align="right" width="44%" alt="The automation editor: triggers, conditions and actions as plain sentences, with a check panel listing the permissions the automation will run with" src="docs/images/automation-light.png"></picture>

Automations read like sentences ("At sunset, turn on the porch light") and are checked as you
save them. Runewatt tells you about problems before they bite, works out the least access each
automation needs, and lets you try one against your home's current state, or replay it against
the last week of history, without touching a single device. Every run leaves a trace you can
step through. They use Home Assistant's own syntax, so yours carry over, and anything that
doesn't is pointed out, never silently dropped.

<br clear="right">

### 📹 Cameras and energy, built in

<picture><source media="(prefers-color-scheme: dark)" srcset="docs/images/energy-dark.png"><img align="right" width="44%" alt="The Energy page: a day's grid use, solar and return by the hour, and what each device used" src="docs/images/energy-light.png"></picture>

Live video from RTSP and ONVIF cameras plays in the browser over WebRTC, with the camera's own
H.264 or H.265 relayed untouched: no transcoding, no extra server, and one connection to the
camera however many people watch ([cameras](docs/cameras.md)). ONVIF cameras are found on the
network by themselves, and their motion, people and tamper alerts become sensors.

The **Energy** page shows what came from the grid and the sun, what went back, what each device
used, gas, water and cost, by the hour, day or month, with Home Assistant's own settings
([energy](docs/energy.md)). Solar inverters, batteries and meters that speak SunSpec show up
with no setup beyond their address.

<br clear="right">

### 📱 An app on your phone, no app store needed

<picture><source media="(prefers-color-scheme: dark)" srcset="docs/images/phone-dark.png"><img align="right" width="24%" alt="The Overview dashboard on a phone" src="docs/images/phone-light.png"></picture>

Put the web app on your phone's home screen and it's an app: no app store, no account with
anyone else, and notifications from your automations ([notifications](docs/notifications.md)).
Away from home, it reaches your house through Tailscale, Cloudflare Tunnel or Pangolin, with no
subscription and no relay run by anyone else ([remote access](docs/remote-access.md)). Home
Assistant's own phone apps work too ([phone apps](docs/mobile-app.md)).

<br clear="right">

### 🤖 Safe to hand to an AI agent

Give an AI assistant a token scoped to just the rooms and devices it should see, and connect it
over the built-in [MCP server](docs/api.md). Reading and changing are separate tools, so your
client can let an agent look around freely but ask you before it acts. Everything an agent does
is attributed to it in the activity log, and revoking its token cuts it off within seconds.

### 🧩 Write plugins in the language you like

Plugins are WebAssembly components built against a versioned, frozen contract, so a Runewatt
update can't silently break them. Write them in Rust, Go, JavaScript, Python, C# or C. In Rust,
a plugin is this small:

```rust
use runewatt_plugin_sdk::prelude::*;

struct Hello { sensor: Entity }

impl Plugin for Hello {
    fn init(_config: Config) -> Result<Self> {
        let sensor = Entity::register(EntityDescription::new("sensor", "greeting").name("Greeting"), "hello", json!({}))?;
        timers::every("refresh", Duration::from_secs(60))?;
        Ok(Hello { sensor })
    }
    fn on_timer(&mut self, _timer: &str) -> Result<()> {
        self.sensor.set("still here", json!({}))
    }
}

export_plugin!(Hello);
```

Publishing is a GitHub Action: after a one-time listing request, tagging a release is all it
takes to build, sign with build provenance and ship a new version ([the author's guide](docs/plugins.md#author-workflow), [publishing](docs/distribution.md)).

## Integrations

Plugins for these ship with Runewatt:

| | |
|---|---|
| **Lighting and shades** | Philips Hue, Lutron Caséta, Hunter Douglas PowerView, LIFX, WiZ, Govee, Yeelight, Nanoleaf, WLED, Shelly, Tuya |
| **Climate, air and energy** | ecobee, Jandy iAqualink, Awair, Samsung SmartThings, [Tesla cars](plugins/tesla/README.md), Enphase, SolarEdge and Tesla Powerwall solar and batteries, other inverters, batteries and meters over Modbus and SunSpec, [solar forecasts](plugins/forecast-solar/README.md) (Forecast.Solar) |
| **Calendars, tasks, weather and notifications** | [Calendars (iCal and CalDAV)](plugins/calendars/README.md), [CalDAV Tasks](plugins/caldav-todo/README.md), [Open-Meteo](plugins/open-meteo/README.md), Telegram, Discord (bot/webhook), Slack (bot/webhook), Matrix, ntfy |
| **Entertainment** | Sonos, Google Cast (Chromecast, Nest speakers, Cast TVs), Spotify (Spotify Connect), Apple TV, Subsonic music servers (Navidrome, Gonic, Airsonic-Advanced, Ampache), Samsung TV, LG webOS, Sony BRAVIA, Roku, Denon HEOS, Yamaha MusicCast, JVC projectors, SofaBaton X2 |
| **Cameras and security** | ONVIF and RTSP cameras, garage doors through ratgdo, Nuki smart locks and Openers, August and Yale Access locks, Schlage Encode locks |
| **Robot vacuums** | Roborock, iRobot Roomba and Braava |
| **Standards and hubs** | Matter / Thread, HomeKit accessories, Z-Wave (Z-Wave JS), Zigbee (Zigbee2MQTT), MQTT, ESPHome, KNX, BACnet |
| **Bluetooth** | BTHome, Xiaomi, Qingping, Govee, Inkbird, ThermoBeacon and SensorPush sensors, SwitchBot, on the server's own adapter or through ESPHome proxies |

Runewatt can also show up in **Apple Home** as a HomeKit bridge. See
[docs/integrations.md](docs/integrations.md) for the status of each one.

## Quick start

Runewatt runs anywhere Docker does, on amd64 and arm64. Save this as `compose.yaml`:

```yaml
# compose.yaml
services:
  runewatt:
    image: ghcr.io/runewatt/runewatt:latest
    container_name: runewatt
    restart: unless-stopped
    network_mode: host
    environment:
      - PUID=1000
      - PGID=1000
      - TZ=Europe/Amsterdam
      - RUNEWATT_BIND=0.0.0.0:9288  # the port (host networking ignores ports:)
    volumes:
      - ./config:/config
```

```sh
docker compose up -d
docker compose logs runewatt   # prints your owner access token on first start
```

Everything Runewatt keeps goes in `./config`, and the server runs as `PUID`:`PGID` (`id -u` and
`id -g` tell you yours), never as root. `TZ` is your home's time zone on first start, and
`RUNEWATT_BIND` the address and port it listens on.

Open <http://localhost:9288>, paste the owner token, and finish setting up your username and
password. **First steps** then guides you through your home settings, devices, rooms and backups.
Add the people you live with in **Settings → Accounts**. Go to **Plugins → Browse** to add your first integration ([Docker guide](docs/docker.md), [without Docker, as a systemd service](docs/systemd.md), [running on your network](docs/lan-deployment.md), [an https address with Tailscale, Cloudflare Tunnel or Pangolin](docs/remote-access.md)). Once it has an https address, put it on your phone's home screen from **Settings → This device**: it installs as an app, with no app store, and gets [notifications](docs/notifications.md) from your automations.

**Just want a look?** [Explore the demo house](https://runewatt.github.io/Runewatt/): the real
web app, fully interactive, running entirely in your browser with no server. It lives only
there: the app you install is for your own home.

## Built to be trusted

Security isn't a feature you add at the end, so Runewatt was built the other way around:

- **Independent reviews.** Each release so far has gone through an independent security
  review with working proof-of-concept attacks. Every finding is fixed and kept fixed by a
  regression test ([the reviews](docs/reviews/)).
- **Nothing by default.** Plugins start with no files, no environment, no network and no
  access to your home beyond their own devices. Everything else needs a stated reason and
  your approval.
- **Bounded everything.** CPU, memory, storage, events, history and network responses all have
  hard limits per plugin, so a misbehaving plugin can't exhaust your server.
- **A secure server.** It listens only on your own machine until you say otherwise, every API
  call needs a token, and tokens can be limited to exactly what they're for.

Read the full model in [docs/security.md](docs/security.md).

## Status

Runewatt is young and moving fast. **v0.4** is out: three independent security reviews of the
plugin system, accounts and the network edges, and the data services and radios, with every
finding fixed or accepted ([the gate](docs/reviews/v0.4-review.md)). Before that, v0.3 brought a
patch release for each new thing: a map card, NFC tags, sharing to your home from other apps,
the option to run plugins in a separate locked-down process on Linux (experimental), cameras over
WebRTC and ONVIF, building and energy standards (KNX, BACnet, Modbus and SunSpec), accounts with
passkeys, an installable app with notifications, backups you can restore from the web app and a
Home Assistant importer. Next up: code cards, dashboard cards you write yourself, run in a
sandbox. See [STATUS.md](STATUS.md) for what's done and what's next.

## Contributing

Building from source, the repository layout and the test suites are in
[docs/development.md](docs/development.md). Bug reports, plugins and pull requests are all
welcome.

## License

[MIT-0](LICENSE): use it for anything, no attribution required.
