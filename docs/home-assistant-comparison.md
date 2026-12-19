# Runewatt compared with Home Assistant

Where Runewatt stands against Home Assistant, area by area, as of 2026-12-06. "Runewatt" means the
current v0.5.x patch release (CHANGELOG.md); "Home Assistant" means its 2026.12 release. Four
rounds of independent security review have run (v0.1, v0.2, v0.3 and the v0.4 gate,
docs/reviews/); what came after the last one is **not yet independently reviewed**. "Against
fakes" means tested against simulated devices in the plugin harness, not real hardware.

In short: Runewatt matches Home Assistant on the core API, history, accounts and backups, and goes
further on security and on what AI agents may do. It's far behind on integrations (about 40
device plugins against more than 2,000) and on proof with real devices. Counting the services
each needs for a whole house narrows the gap on running it, but Home Assistant OS still installs
those in one click.

**Legend:** ✅ comparable to HA · 🟡 partly there · ❌ not built · ➕ Runewatt goes further than HA

## At a glance

| Area | | Summary |
|---|---|---|
| HA API compatibility | 🟡 | The core REST and WebSocket APIs match closely enough that HA clients work, including registry editing and the helper commands. `render_template`, `/api/template`, `execute_script` and `subscribe_trigger` work, and so does HA's login flow. Most of the HA frontend's other config commands are missing. |
| Security and sandboxing | ➕ | Wasm plugins with consented capability grants, scoped tokens, four rounds of independent review. HA integrations, and code installed from its Marketplace (new in 2026.11), run unsandboxed inside the server. |
| AI agents (MCP, OpenAPI) | ➕ | Every route declared once, with scopes. MCP agents can read, change and debug automations within a token's scopes; risky changes come back as a preview to confirm. HA's MCP server and Assist API act with the user's full rights. |
| Automations | 🟡 | HA syntax, most triggers, conditions and actions, plus dry runs, replay over history and least-privilege scopes (➕). There are no blueprints or `mqtt` triggers. |
| Scripts, scenes, helpers | 🟡 | Helpers: `input_boolean`, `input_number`, `input_select`, `input_text`, `input_datetime`, `input_button`, `counter`, `timer` and `schedule`, template sensors, groups and alarms, made on the web app's Helpers page or over HA's WebSocket commands. Scripts, with HA's syntax and services, on the web app's Scripts page or over the API. Scenes, with HA's syntax and services, on the web app's Scenes page or over the API. |
| Dashboards | 🟡 | 24 card types with themes, tap actions and visibility rules, including a map drawn without tiles, calendars, a home climate card, mood tiles and sandboxed JavaScript code cards (a preview, off until turned on). A to-do list card for shared lists. No energy cards or picture-elements (energy has its own page). |
| Cameras | 🟡 | Live RTSP video (WebRTC, then a WebSocket stream, then snapshots), a generic RTSP plugin and an ONVIF plugin (PTZ, presets, events). No audio, recording, MJPEG or HLS. **Not yet tried with a physical camera.** |
| Integrations | ❌ | About 90 official plugins (devices, services, notifications and backup destinations), most tried only against fakes. HA has more than 2,000, and added 38 in 2026.11 and 15 in 2026.12. Zigbee, Z-Wave and Matter go through bridges: Zigbee2MQTT and Z-Wave JS UI (which Runewatt can run for you) and the Matter Server. |
| History | ✅ | State history and the activity log on disk (10 days by default), and long-term statistics kept for good (docs/statistics.md). |
| Energy | 🟡 | An Energy page with grid, solar, battery, gas, water, devices and cost, using HA's energy settings (docs/energy.md). Fixed prices only, no forecasts. |
| Users and login | ✅ | Accounts for everyone, admins and members, HA's login flow, passkeys (docs/accounts.md). |
| Mobile apps, push, location | 🟡 | Home Assistant's phone apps register, report sensors and location, and get notifications; people follow their phones (docs/mobile-app.md, docs/people.md). |
| Voice (Assist) | 🟡 | Built (docs/voice.md): a local conversation agent, with HA's `conversation.process`, `POST /api/conversation/process`, WebSocket commands and `conversation` trigger; Wyoming speech services, pipelines (`assist_pipeline/*`), `tts.speak`, Wyoming voice satellites with timers, and push-to-talk in the web app, independently reviewed (docs/reviews/v0.4-review-voice.md). English only. An optional language model you run yourself (such as Ollama) handles sentences the templates don't match, within the same limits as speaking. Siri through the HomeKit bridge is untested on a real iPhone. |
| Notifications | 🟡 | `notify` to the installed web app and Home Assistant's phone apps (docs/notifications.md), and persistent notifications in the app, kept across restarts. |
| Backups | ✅ | Daily, encrypted, copied off-site to S3-compatible storage or WebDAV, or through plugins to Dropbox, OneDrive, Google Drive or SFTP, restored from the web app (docs/backups.md). |
| Translation | 🟡 | The web app in 21 languages. Plugins translate their own text into the reader's language and share a 24-language dictionary of common phrases (docs/localization.md). HA has many more community languages. |
| Accessibility | 🟡 | Every page is checked with axe on each build; screen-reader names, focus on navigation, charts as text and tables, arrow keys in groups, forced-colors support (docs/ui.md). Not yet tried by screen-reader users. |
| Remote access | ✅ | Even, by design: no Runewatt-run relay or subscription (HA offers Home Assistant Link at $65 a year, or your own tunnel): an https address through Tailscale, Cloudflare Tunnel or Pangolin, with the installed web app (docs/remote-access.md). No TLS in the server itself. |
| Install and updates | 🟡 | A container image (amd64, arm64) and release tarballs with a systemd unit (docs/docker.md, docs/systemd.md). Runewatt updates itself on Linux, nightly or with Update now, and goes back by itself if a release doesn't stay up. No OS image or apps; HA OS has both. |
| Migrating from HA | 🟡 | Bridge mode mirrors a running HA's entities, devices and rooms, and forwards control back. HA automations paste in. Each UI can point at the other server. The importer (Settings → Home Assistant in the web app) brings areas, devices, entities and helpers over from `.storage`, and automations (turned off), scripts and scenes from their YAML files, or all of it from a running HA; not history. |

## Running a whole house

For a house with Zigbee (through Zigbee2MQTT), Z-Wave, Matter, local voice and remote access,
Runewatt needs 3 extra services plus a tunnel; Home Assistant needs 6 plus Link or a tunnel. On
Home Assistant OS those 6 are one-click apps. On Home Assistant Container, and with Runewatt, you
set each one up yourself.

| Needed for | Home Assistant OS | Home Assistant Container | Runewatt |
|---|---|---|---|
| MQTT broker | Mosquitto app | Mosquitto container | Built in |
| Zigbee | ZHA built in, or the Zigbee2MQTT app | ZHA built in, or a Zigbee2MQTT container | Zigbee2MQTT, downloaded and run by Runewatt |
| Z-Wave | Z-Wave JS app | Z-Wave JS UI container; no out-of-the-box support | Z-Wave JS UI, run by Runewatt |
| Matter | Matter Server app | Matter Server container | Matter Server container |
| Thread | OpenThread Border Router app | No out-of-the-box support | A border router you run |
| Local voice | Whisper and Piper apps, or Link's cloud voice | Whisper and Piper containers, or Link | Whisper and Piper (Wyoming) containers |
| Remote access | Link ($65/year) or a tunnel app | Link or your own tunnel | Your own tunnel; no paid option |
| Cameras | go2rtc built in; Frigate app for recording | go2rtc built in; Frigate container | Relay built in; recording through a Frigate you run, with the Frigate plugin |
| Off-site backups | Built in | Built in | Built in |
| Community add-ons | Marketplace built in (untested, unaudited, runs inside the server) | Same | Signed plugins in the sandbox; no public catalog yet |

With nothing extra running, a lone Runewatt container already covers MQTT, Zigbee2MQTT, Z-Wave,
cameras and off-site backups. A lone Home Assistant Container covers Zigbee through ZHA, cameras
and backups, but not Z-Wave, Matter or Thread. Choosing ZHA over Zigbee2MQTT brings Home
Assistant's whole-house count from 6 to 4. Memory and CPU use haven't been measured against Home
Assistant.

## Area by area

### HA API compatibility

| Feature | HA | Runewatt |
|---|---|---|
| State model, events, services, target expansion | ✅ | ✅ The state JSON matches, including `last_reported` and ULID contexts; `entity_id`, `device_id`, `area_id` and `all` targets. |
| REST: states, services (with `return_response`), events, config | ✅ | ✅ |
| WebSocket: auth, `subscribe_events`, compressed `subscribe_entities`, registries list/get, history | ✅ | ✅ |
| `render_template`, `/api/template` | ✅ Admins only | ✅ With `states:read`, reading only what the token may (docs/api.md#templates) |
| `subscribe_trigger`, `execute_script` | ✅ Admins only | ✅ When the token holds the scopes the triggers or actions need (docs/api.md#running-actions-and-following-triggers). No script responses. |
| `/api/calendars` | ✅ | ✅ With `states:read` for each calendar; the web app reads several at once over WebSocket (docs/calendars.md). |
| `/api/logbook` | ✅ | ❌ |
| `/api/error_log` | ✅ | ✅ Admins only, the recent log kept in memory with secrets removed (docs/api.md#server-log). Settings › Logs shows it live. |
| `/api/camera_proxy` | ✅ | ✅ The same route, with a 5-minute token bound to the camera and the caller. |
| Registry update commands (rename an entity, create an area) | ✅ | ✅ Floors, labels, areas, devices and entities, also from the web app (docs/api.md#registries). Entities a plugin provides keep their id. |
| Floors and labels | ✅ | ✅ The same commands; `floor_id` and `label_id` targets work in service calls, automations, scripts and scenes. Templates have the area, floor, label and device functions (`area_entities`, `floor_areas`, `label_entities`, `device_attr`, …), showing a limited token only what it may know about. |
| Config entries | ✅ | ❌ |
| HA frontend commands (`config/*`, `lovelace/*`, `frontend/*`) | ✅ | Out of scope on purpose. Runewatt has its own web app. |

### Security, tokens and agents

| Feature | HA | Runewatt |
|---|---|---|
| Integration isolation | None (Python in-process) | ➕ Signed wasm plugins. No files, sockets or environment unless granted. Fuel, memory and time limits. LAN rules block SSRF and router pages. |
| Plugin permissions | None (all or nothing) | ➕ Each capability states a reason and needs the user's consent. Sensitive domains are flagged. Upgrades show a diff of what changed. |
| Tokens | Long-lived, with all of the user's rights | ➕ Scoped `runewatt_` tokens (per domain or entity, read or write). They can expire, record when they were last used, and revoking one closes its sessions. |
| Activity log (who changed what, including agents and automations) | Logbook "changed by" | ✅ Kept with history; shown in the entity view and the logbook card. |
| OpenAPI document | ❌ | ➕ Generated from the route declarations. |
| MCP for AI agents | Assist API (LLM integrations) | ➕ Five tools, limited by the token's scopes. Reads and changes are separate tools. |
| Independent security reviews | Community and bug bounty | ➕ v0.1, v0.2, v0.3 and the v0.4 gate reviewed, each finding fixed with a regression test or accepted with a written reason (docs/reviews/). |
| Out-of-process plugins, OS confinement | n/a | ➕ An opt-in plugin process on Linux with seccomp, Landlock and a cgroup memory cap (docs/process-isolation.md). Experimental, off by default. |

### Automations

| Feature | HA | Runewatt |
|---|---|---|
| Triggers | state, numeric_state, time, time_pattern, sun, event, template, webhook, zone, calendar, device, mqtt, tag, geo_location, homeassistant, conversation, persistent_notification… | 🟡 state, numeric_state, time, time_pattern, sun, event, template, webhook, zone, calendar (sees only the current event), device, tag, conversation, persistent_notification, plus Runewatt's `mode`. Unsupported ones are reported when you save. |
| Conditions | All of the above kinds | ✅ state, numeric_state, time, sun, trigger, template, zone, device, and/or/not, plus mode. |
| Actions | Everything, including scripts and helpers | 🟡 Service calls (scripts included), delay, waits, variables, choose, if, repeat, event, scene, device, parallel, stop. |
| Run modes | single, restart, queued, parallel | ✅ |
| Templates | Full Jinja | 🟡 A sandboxed subset with limits; state reads are scope-checked. |
| Traces | The last 5 runs of each automation by default, kept across restarts | ➕ On disk, kept by age and size, with paging. |
| Testing | Run actions by hand | ➕ Dry runs with pretend states, and replay over up to 7 days of real history. |
| Versions and safety | ❌ | ➕ The last 20 versions. A broken edit becomes a pending version and the working one stays live. "Needs attention" when an entity disappears. Each automation runs with the least scopes it needs. |
| Blueprints | ✅ | ❌ |
| Editor | Visual and YAML | ✅ Sentence cards, JSON and YAML; a YAML mistake shows its line and column and blocks saving. |

### Scripts, scenes, helpers, people

| Feature | HA | Runewatt |
|---|---|---|
| Scripts | ✅ | 🟡 HA's syntax (`sequence`, `fields`, `variables`, modes), `script.<id>` (waits) and `script.turn_on`/`turn_off`/`toggle`/`reload`, on while running, least-privilege scopes like automations (docs/scripts.md), and a Scripts page with a step editor. No `response_variable` yet. |
| Scenes (capture and apply, editor) | ✅ | 🟡 Saved scenes in HA's syntax, `scene.turn_on`/`apply`/`create` (with snapshots)/`delete`/`reload`, capture, least-privilege checks, and a Scenes page to activate and edit them (docs/scenes.md). Plugins' own scenes work through `scene.turn_on` too. |
| Helpers (input_boolean, input_number, input_select, input_text, input_datetime, timer, counter, schedule, template sensors, groups, alarms) | ✅ | 🟡 `input_boolean`, `input_number`, `input_select`, `input_text`, `input_datetime`, `input_button`, `counter`, `timer` and `schedule`, with HA's services, events, storage and WebSocket commands, template sensors (value or on/off), groups of lights, switches, fans, binary sensors and sensors, alarms that watch the home's own sensors (docs/alarm.md), and a Helpers page in the web app that makes, changes and deletes them (docs/helpers.md). No lock, cover or media player groups. |
| People and device trackers | ✅ | ✅ Every account gets a person; trackers from the phone apps or plugins (docs/people.md). |
| Zones | ✅ | ✅ `zone.home` from Settings, other zones in Settings › Zones (name, icon, coordinates, radius, passive) with `zone/list`, `zone/create`, `zone/update` and `zone/delete`. The editor sketches zones without map tiles. |
| Sun | ✅ `sun.sun`, location set during onboarding | ✅ `sun.sun` with the same attributes, worked out locally. The location is set in Settings → Home (from the browser if you like), with a reminder until it is. |

### Dashboards

| Feature | HA | Runewatt |
|---|---|---|
| Card types | About 40 built in, plus thousands of custom cards | 🟡 22: tile, toggle, slider, gauge, chart, list, buttons, text, image/camera, glance, button, room, weather, note, logbook, statistic, alarm panel, clock, map, calendar, coming up, code. |
| Tap/hold actions, visibility rules, badges, sections | ✅ | ✅ More-info, toggle, navigate, call; state, numeric, screen and time conditions. Badges and section visibility are edited as JSON only. |
| Themes | YAML themes | ➕ Built-in themes, theme packs as signed plugins, per-dashboard themes, a contrast check (4.5:1). |
| Custom cards (JS) | ✅ Run with the page's full rights | 🟡 Sandboxed code cards that see only the entities they're given (docs/code-cards.md). A preview, off until turned on in Settings. |
| Map | ✅ On map tiles, with history trails | 🟡 Zones to scale with people and trackers, drawn without tiles so no map service sees where anyone is. No streets, no trails. |
| Calendar | ✅ | ✅ Month, week, day and list views, plus a coming-up card for a wall screen: now and next, the week ahead and the big things further out. |
| To-do, energy, picture-elements, iframe | ✅ | 🟡 A to-do list card for shared lists. No energy, picture-elements or iframe cards: some were left out on purpose, others have no card yet. |
| Tried against a live server | n/a | 🟡 The new cards were tried in demo mode only. The weather card subscribes with `weather/subscribe_forecast`, as Home Assistant's does: forecast attributes, or `weather.get_forecasts` when the entity has none. |

### Cameras

What was built: see docs/cameras.md.

| Feature | HA | Runewatt |
|---|---|---|
| Live video in the browser | ✅ WebRTC through go2rtc (built in), with HLS as a fallback | ✅ WebRTC from the server itself (no go2rtc), a WebSocket stream decoded with WebCodecs (works through proxies), snapshots. Played in Chromium against the test camera. |
| One connection per camera, shared by viewers | ✅ go2rtc | ✅ |
| Credentials kept from the browser | ✅ | ✅ The plugin gives the login to the core only. Stream URLs carry a 5-minute token bound to one camera and the caller. |
| Which addresses an integration may reach | Anything | ➕ Checked against the plugin's own `lan:` grants. |
| Generic RTSP camera | ✅ Generic Camera | ✅ The `rtsp-camera` plugin. **Not yet tried with a physical camera.** |
| Snapshots, `/api/camera_proxy` | ✅ | ✅ JPEG/PNG/WebP up to 8 MiB, Basic or Digest auth, no SVG. |
| Dashboard card: still or live | ✅ picture-entity, `camera_view: auto/live` | ✅ The Image card with `camera_view: auto/live`. A live player in the entity drawer. |
| Codecs | H.264, H.265, MJPEG | 🟡 H.264 and H.265 (H.265 only in browsers that decode it). No MJPEG cameras. |
| HLS for browsers without WebRTC | ✅ | ❌ Snapshots instead. |
| Audio, two-way talk | ✅ Some integrations | ❌ |
| Recording, `camera.record`, `camera.snapshot`, `play_stream` | ✅ | ❌ |
| ONVIF (discovery, PTZ, events) | ✅ | ✅ The `onvif` plugin: cameras found by WS-Discovery or typed in, streams, PTZ, presets and events (motion, people, tamper as sensors). **Not yet tried with a physical camera.** |
| NVR and vendor integrations (Frigate, UniFi Protect, Reolink, Ring, Nest…) | ✅ Core and custom integrations | 🟡 Frigate (cameras, objects in view per camera and zone) and Reolink (detection, lights, siren, PTZ) plugins; any other camera with an RTSP URL works through `rtsp-camera`, without its events. |
| `rtsps://`, rotating `access_token` in `entity_picture` | ✅ | ❌ |

### Integrations and protocols

| Feature | HA | Runewatt |
|---|---|---|
| Number of integrations | More than 2,000 core integrations, plus HACS and the Marketplace | 40 plugins: JVC projector, iAqualink, Sonos, Yamaha MusicCast, Denon HEOS, SofaBaton X2, Awair, Shelly, Modbus TCP (and SunSpec, and RTU through gateways), BACnet, Nanoleaf, Xiaomi, Qingping, Govee and Inkbird Bluetooth sensors, ecobee, Samsung TV, LG webOS, Sony BRAVIA, Roku, SmartThings, Tuya (local), PowerView, Lutron Caséta, Hue, WiZ, LIFX, Govee, Yeelight, WLED, KNX, BTHome, SwitchBot, MQTT (and Zigbee2MQTT), ESPHome (and ratgdo; BTHome, Xiaomi, Qingping, Govee and Inkbird sensors via proxies), HomeKit controller, HomeKit bridge, Matter, Z-Wave, RTSP camera, ONVIF cameras; Alexa and UniFi are scaffolds. **Most are tested only against fakes.** |
| Zigbee, Z-Wave, Matter | Native ZHA, Z-Wave JS add-on, Matter Server add-on | 🟡 Only through Zigbee2MQTT, Z-Wave JS and the Matter Server. For a stick plugged into its own machine, Runewatt runs Zigbee2MQTT or Z-Wave JS UI itself (docs/radios.md). |
| UDP devices (LIFX, WiZ, Govee, KNX) | ✅ | ✅ Plugins can use UDP (`runewatt:udp`), multicast included. WiZ, LIFX, Govee and KNX (tunneling; not IP Secure or routing yet) have plugins. |
| Bluetooth | ✅ | 🟡 Plugins can scan and connect over Bluetooth LE (`runewatt:ble`) on a Linux host with BlueZ; no pairing yet. BTHome sensors (encrypted ones too) and SwitchBot devices have plugins on it; BTHome, Xiaomi, Qingping, Govee, Inkbird, ThermoBeacon and SensorPush sensors also work through ESPHome proxies. |
| USB/serial | ✅ | 🟡 Plugins can use serial ports (`runewatt:serial`), USB serial adapters included, on Linux and Windows hosts; no plugins use it yet, and other USB devices (HID) have no capability. Zigbee and Z-Wave sticks work through Zigbee2MQTT and Z-Wave JS, run by Runewatt. |
| Cloud callbacks (OAuth redirects, webhooks from the internet) | ✅ Nabu Casa or your own URL | 🟡 No relay, by design. Webhooks from the internet work at a public https address from Cloudflare Tunnel or Pangolin (docs/remote-access.md); Tailscale keeps the server private to your own devices. |
| Writing integrations | Python, in-process | ➕ Rust to wasm, sandboxed and signed, tested in a deterministic harness. Rust is the only SDK. |
| Integration store | HACS and the Marketplace (unsigned, unaudited) | ➕ Signed packages, signed index, revocation, Sigstore provenance. 🟡 No public catalog is published, and the publishing workflow has never run on GitHub. |

### History, logbook and energy

| Feature | HA | Runewatt |
|---|---|---|
| State history | ✅ SQLite/MariaDB/PostgreSQL, 10 days by default | ✅ SQLite on disk, purged by age and size (10 days and 1 GiB by default). |
| Long-term statistics | ✅ | ✅ Five-minute and hourly mean/min/max and sums, with HA's `recorder/statistics_during_period` (docs/statistics.md). The History page falls back to them past state history; the statistic card still computes from state history. |
| History page | ✅ | ✅ Entities, areas or devices over a preset or custom window, lines by unit and state timelines, drag to zoom, in the address for sharing (docs/ui.md). The entity view shows 24 hours, 7 or 30 days, with statistics past state history, and links there. |
| Logbook | ✅ | ✅ A Logbook page and card, with what caused each change from the activity log, live while the window reaches now, and the compatible `logbook/get_events` and `logbook/event_stream` commands (docs/api.md). No `/api/logbook` REST endpoint, and no entries for automation runs or script starts of their own. |
| Energy dashboard | ✅ | 🟡 Grid, solar, battery, gas, water, devices and cost by hour, day or month, with HA's `energy/*` commands (docs/energy.md). No price sensors, forecasts or carbon share. |

### Users, apps, voice and notifications

| Feature | HA | Runewatt |
|---|---|---|
| Login, OAuth2, refresh tokens | ✅ | ✅ HA's login flow, passkeys too (docs/accounts.md). |
| Several people with their own accounts | ✅ | ✅ Admins and members (docs/accounts.md). |
| Companion apps (iOS, Android), location, sensors, push | ✅ | 🟡 Registration, sensors, location, widgets and notifications (docs/mobile-app.md). No encryption, camera or Assist. |
| Voice (Assist, wake word, local STT/TTS) | ✅ | 🟡 A local agent, Wyoming speech services and satellites (wake words heard on the satellite), timers, push-to-talk and HA's voice API (docs/voice.md). English only, an optional language model you run yourself for sentences the templates don't match, no wake word on the server. |
| Notifications (`notify`, persistent) | ✅ | 🟡 `notify.runewatt` sends Web Push to the installed web app (docs/notifications.md); `notify.mobile_app_<phone>` to the phone apps. `persistent_notification.*` shows notifications in the app until dismissed. |

### Running it

| Feature | HA | Runewatt |
|---|---|---|
| Install | HA OS, container, supervised, core | 🟡 Container image for amd64 and arm64 (docs/docker.md), and release tarballs with a systemd unit (docs/systemd.md). No OS image. |
| Apps, formerly add-ons (Z-Wave JS, Mosquitto, Frigate…) | ✅ Supervisor, HA OS only | 🟡 An MQTT broker is built in (docs/mqtt-broker.md), and Zigbee2MQTT and Z-Wave JS UI are run for you (docs/radios.md); run the rest yourself. |
| Updates | ✅ One click | ✅ Automatic on Linux, nightly at an hour you pick or with Update now, checked as Runewatt's own and rolled back if it doesn't stay up (Settings › Server › Updates). |
| Backups | ✅ Scheduled, encrypted; local, network, Google Drive, OneDrive, Link (5 GB) | ✅ Daily, encrypted, copied to S3-compatible storage or WebDAV, or through plugins to Dropbox, OneDrive, Google Drive or SFTP, restored from the web app or an off-site copy (docs/backups.md). |
| Settings in the UI | ✅ Mostly | ✅ Nearly every option, searchable, saved in `.storage`. Not yet checked in a browser against a live server. |
| Resource use | Python; a Pi 4 or better recommended | ➕ Expected to be lighter (Rust, one process). Not measured against HA. |

### Migrating from HA

| Feature | HA | Runewatt |
|---|---|---|
| Paste HA automations | n/a | ✅ HA syntax and older spellings parse; unsupported features are flagged. |
| Use HA clients with Runewatt, or Runewatt's UI with HA | n/a | ✅ |
| Run beside HA in bridge mode | n/a | 🟡 Entities, devices and rooms mirrored, control and chosen HA actions forwarded (docs/ha-bridge.md). Tested against Runewatt's own HA protocol, not a real HA yet. No camera video or non-state events. |
| Import HA's registries, history and dashboards | n/a | 🟡 Areas, devices, entities, helpers, automations, scripts and scenes, from HA's config folder or a running HA (docs/migrating-from-home-assistant.md). History, statistics and dashboards aren't imported. |

## What would close the biggest gaps

In order of how often a household would notice them:

1. **Real-device testing** of the existing plugins, cameras included, starting with the owner's own devices.
2. **Integration breadth:** robot vacuums, solar and batteries beyond Fronius, smart locks by brand, cars, Nest and Ring, exposing devices to Google Home, and a published plugin catalog.
3. **Voice languages:** more conversation languages.
4. **Cameras phase 2:** audio, two-way talk and MJPEG cameras (the Frigate plugin covers recording and events).
5. **A floor plan card.**
6. **Native Matter and Thread, and native Zigbee:** plugins on the serial capability, which no plugin uses yet.
