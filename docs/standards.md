# Home automation standards: coverage map

Which ecosystems and protocols Runewatt should speak, how each one is (or will
be) covered by a Runewatt plugin, and what the plugin contract still lacks.
Status as of 2026-11-29.

The strategy has three layers, cheapest first:

1. **Hub standards that many brands already speak**: Matter, HomeKit, MQTT
   discovery, SmartThings. One plugin each covers hundreds of products, so
   these came first.
2. **Protocol bridges where a mature open-source stack exists**: Zigbee
   (Zigbee2MQTT), Z-Wave (Z-Wave JS), Matter commissioning and Thread (the
   OHF Matter Server). Existing plugins can talk to an external bridge. New Matter
   integration work targets a Rust controller compiled into a Wasm plugin, with
   permission-controlled host I/O; do not bundle Node.js or a native controller runtime.
3. **Native vendor protocols**, only where no standard reaches the device or
   the standard path loses features (JVC, Caséta LEAP, Samsung TV, Sonos...).

## Implemented

| Standard | Plugin | How | Tests |
|---|---|---|---|
| **Matter** (Wi-Fi, Ethernet, Thread) | `matter` | WebSocket client for the Open Home Foundation Matter Server (matter.js, CSA-certified; the archived python-matter-server has the same API). Commissioning with the manual or QR code, multi-admin with Apple/Google Home, bridges (Hue, Aqara, DIRIGERA, SwitchBot ...) | 5 |
| **HomeKit** (HAP over IP) | `homekit` | Native controller in the plugin: mDNS `_hap._tcp`, pair-setup (SRP-6a 3072/SHA-512, Ed25519), pair-verify (X25519), ChaCha20-Poly1305 sessions, live events. The controller key lives in the host keystore. No Apple hub needed | 11 |
| **MQTT + Home Assistant discovery** | `mqtt` | MQTT 3.1.1 client following `homeassistant/.../config` announcements: sensor, binary_sensor, switch, light (default + JSON schema), cover, lock, fan, climate, button, with availability | 6 |
| **SmartThings** | `samsung-smartthings` | Cloud REST with OAuth (rotating refresh tokens): TVs, appliances, locks, sensors, anything on a SmartThings hub (including its Zigbee/Z-Wave/Matter devices) | 4 |
| **ESPHome native API** | `esphome` | TCP 6053, protobuf frames, plaintext or Noise_NNpsk0 encryption (checked against the `snow` crate); mDNS discovery; all common entity types; ratgdo garage controllers | 10 |
| **Bluetooth LE (BTHome v2)** | `esphome`, `bthome` | Raw advertisements from ESPHome Bluetooth proxies, decoded as BTHome v2: sensors, binary sensors, button events; duplicates across proxies dropped. `bthome` hears them on the host's own adapter (`runewatt:ble`), encrypted ones included | (in the 10) |
| **Z-Wave** | `zwave-js` | WebSocket client for Z-Wave JS Server (port 3000): node values, `node.set_value`, S2 inclusion with the DSK PIN, central-scene events | 6 |
| **HomeKit bridge** (Runewatt *in* Apple Home) | `homekit-bridge` | HAP accessory server on a host-owned listener with a host-made mDNS announcement: setup code / QR pairing, encrypted sessions, live events; HomeKit writes become Runewatt service calls, so Siri and Home-app scenes control any exposed entity | 6 (+ 4 listener safety tests) |

What those plugins already reach:

| Through | Devices |
|---|---|
| `matter` | Most new devices since 2023: Eve, Nanoleaf, Aqara, IKEA, Meross, TP-Link Tapo/Kasa, Yale, Google Nest Thermostat, plus every Matter bridge |
| `homekit` | ecobee (local, no cloud), Lutron Caséta, Hue, Eve, Aqara, Nanoleaf, VOCOlinc, Meross, Netatmo, many locks and sensors, any Homebridge or HOOBS instance (and the thousands of community plugins behind it) |
| `mqtt` | **Zigbee** (Zigbee2MQTT), **Z-Wave** (Z-Wave JS UI gateway), **ESPHome** (`mqtt:`), Shelly, Tasmota (`SetOption19 1`), **ratgdo** MQTT firmware, OpenMQTTGateway (BLE sensors, 433 MHz, IR), rtl_433, Frigate, Valetudo, Teslamate |
| `samsung-smartthings` | Samsung appliances and TVs, SmartThings-hub Zigbee/Z-Wave devices |
| `esphome` | Every ESPHome device (sensors, relays, LED strips, air quality, mmWave presence), **ratgdo**, Bluetooth proxies and the BTHome, Xiaomi, Qingping, Govee and Inkbird sensors they hear (Shelly BLU, PVVX-flashed and stock Xiaomi thermometers, Govee thermometers, b-parasite ...) |
| `zwave-js` | Any Z-Wave Plus device on a Zooz, Aeotec or other controller run by Z-Wave JS: switches, dimmers, locks, thermostats, garage doors, sensors, scene controllers |

### For your devices

| Device | Best path today | Why |
|---|---|---|
| ecobee | `homekit` (local) or `ecobee` (cloud) | HomeKit is local and push-based; the cloud plugin adds remote sensors' names, schedules and comfort settings |
| Lutron Caséta | `lutron` (LEAP) | LEAP has Pico button events and occupancy that HomeKit doesn't expose. `homekit` works as a fallback |
| Hue | `hue` | The native API has scenes, groups and gradients. `matter` or `homekit` also work |
| Zigbee | Zigbee2MQTT + `mqtt` | Mature stack with thousands of supported devices |
| MyQ | ratgdo + `esphome` (or ratgdo's MQTT firmware + `mqtt`) | Chamberlain blocks third-party cloud access |
| Samsung | `samsung-tv` (local) + `samsung-smartthings` (appliances) | |

## Next, by priority

| P | Standard | Plan | Contract needs |
|---|---|---|---|
| 1 | **More BLE formats** | Xiaomi MiBeacon, Qingping, Govee, Inkbird (iBBQ probes too), ThermoBeacon and SensorPush are done, on the host's adapter (`ble-sensors` plugin) and through ESPHome proxies (`esphome`, sharing the `ble-formats` crate). Xiaomi's older encryption is read too (Yeelight remotes and dimmers, as events). BTHome is read the same way on both, encrypted too. Not yet: active BLE connections through the proxy | none |
| 2 | **~~Shelly Gen2+ RPC~~** | Done: the `shelly` plugin (local JSON-RPC over HTTP, mDNS `_shelly._tcp`, power metering and inputs without MQTT setup), with changes and button presses pushed over its WebSocket notifications | none |
| 2 | **Google Cast** | Built: the `google-cast` plugin (TLS 8009, protobuf channel, mDNS `_googlecast._tcp`: media control and URL playback for Chromecasts, Nest speakers, TVs and groups). It trusts each device's certificate on first use for now, so a device stops answering after its first certificate change | a TLS trust mode for devices whose self-signed certificate changes every day or two (Cast devices do; trust on first use would refuse them after the first change). Adding a variant to the WIT `trust` type breaks plugins built against the current one, so it waits for the next `runewatt:lan` version |
| 2 | **~~Roku ECP~~, ~~LG webOS~~, ~~Sony Bravia~~, ~~Denon HEOS~~, ~~Yamaha MusicCast~~** | Small LAN HTTP/WebSocket/TCP plugins; all done (`roku`, `webos`, `bravia`, `heos` and `musiccast` plugins) | none |
| 2 | **~~Modbus TCP~~** | Done: the `modbus` plugin (SunSpec inverters, their batteries and meters by themselves; register maps for heat pumps, batteries and EV chargers as lines in its settings), and Modbus RTU devices through RS-485 to Ethernet or Wi-Fi gateways. RTU on a local serial port and bundled maps aren't yet | none (`runewatt:serial` for local RS-485 adapters) |
| 2 | **~~WLED~~, ~~Nanoleaf~~, ~~Yeelight~~** | HTTP JSON + mDNS; WLED and Nanoleaf are done (`wled` and `nanoleaf` plugins); Yeelight is TCP 55443 and done (`yeelight` plugin) | none |
| 2 | **~~Tuya local~~** | Done: the `tuya` plugin speaks 3.3, 3.4 and 3.5, finds devices by their broadcasts, and fetches the local keys and thing models once from the Tuya cloud, so data points become switches, numbers, selects and sensors with units, and lights, fans, covers and climate as single entities | none |
| 3 | **~~LIFX~~, ~~WiZ~~, ~~Govee LAN~~** | UDP request/response, broadcast and multicast. All three are done (`wiz`, `lifx`, `govee` plugins) | none (`runewatt:udp`) |
| 3 | **~~KNX~~** | KNXnet/IP tunneling on UDP 3671 is done (`knx` plugin), with the gateway found by a multicast search; KNX IP Secure (TCP) and routing mode aren't | none (`runewatt:udp`); multicast for routing mode |
| 3 | **~~ONVIF cameras~~** | Done: the `onvif` plugin finds cameras by WS-Discovery (or at typed-in addresses), finds each camera's streams, which the core plays, pans, tilts and goes to presets, and turns motion and other events into sensors | none |
| 3 | **~~BACnet/IP~~**, **DALI** gateways, **EnOcean** | BACnet/IP is done (`bacnet` plugin: devices found by Who-Is, MS/TP ones through routers, inputs as sensors and outputs as controls, changes pushed by COV subscriptions). DALI and EnOcean are commercial and niche; EnOcean is a USB stick | none for BACnet/IP; `runewatt:serial` for EnOcean |
| 3 | **Google Nest SDM**, **Alexa Smart Home** | Cloud APIs. Nest needs Google's one-time fee and a Pub/Sub topic; Alexa needs an inbound skill endpoint (`alexa` scaffold) | inbound **callbacks** |
| — | **Native Zigbee** | ZHA-style stack (EZSP/ZNP + ZCL + quirks). Network coordinators (SMLIGHT SLZB-06, port 6638) are reachable over `lan:tcp`, so it is possible without USB, but it's a large project | none for network coordinators; `runewatt:serial` for USB sticks |
| — | **Native Matter controller** | Run matter.js-equivalent logic in the plugin. Needs UDP, IPv6 link-local, mDNS advertise/browse of operational records and BLE for commissioning | several (below) |

## Contract gaps these standards expose

| Gap | Blocks | Proposal |
|---|---|---|
| ~~UDP~~ | LIFX, WiZ, Govee, KNX, Yeelight discovery | done: `runewatt:udp@0.1.0` with `lan:udp:<target>:<port>`, `lan:udp-broadcast:<port>`, `lan:udp-multicast:<group>:<port>` and `lan:udp-bind:<port>`. Joining multicast groups (WS-Discovery listeners, CoAP observe) and IPv6 (native Matter) still missing |
| Inbound listener | ~~HomeKit bridge~~ (done: `lan:listen`), Sonos GENA events | done for LAN clients; internet-facing endpoints (Alexa skill, webhooks) need a relay with its own consent |
| mDNS advertise | ~~HomeKit bridge~~ (done: `lan:advertise:mdns`), Matter devices hosted by Runewatt | done |
| ~~Bluetooth LE~~ | HAP-BLE, SwitchBot, BTHome, Matter commissioning | done: `runewatt:ble@0.1.0` with `ble:scan:service:<uuid>`, `ble:scan:manufacturer:<company>`, `ble:scan:name:<prefix>` and `ble:connect:{discovered}`/`{config.<key>}`, through BlueZ on Linux hosts. Pairing (bonded devices) and non-Linux hosts still missing; ESPHome Bluetooth proxies cover those |
| ~~Serial / USB~~ | Zigbee and Z-Wave sticks, EnOcean, Insteon PLM | done: `runewatt:serial@0.1.0` with `dev:serial:usb:<vid>:<pid>` and `dev:serial:{config.<key>}`, on Linux and Windows hosts. Runewatt's own Zigbee and Z-Wave sticks stay with Zigbee2MQTT / Z-Wave JS; USB devices that aren't serial ports (HID) still missing |
| IPv6 link-local | native Matter/Thread | allow `fe80::/10` with interface scoping in the target rules |
| Shared connections | several plugins on one MQTT broker | host `runewatt:mqtt` with subscriptions as events |
| ~~Media~~ | cameras, intercoms | done for cameras: plugins answer `camera.stream_source` and the core relays RTSP over WebRTC or a WebSocket stream ([cameras.md](cameras.md)). Audio and two-way talk still missing |

## Running the bridges next to Runewatt

| Bridge | Port | Network | Note |
|---|---|---|---|
| Matter Server (matterjs-server) | 5580 WebSocket | **host networking** (IPv6 link-local + mDNS) | no authentication; bind `--listen-address` to an address only Runewatt can reach |
| Z-Wave JS UI | 3000 WebSocket, or MQTT | bridge network | USB stick passed through, or a network controller. Or let Runewatt run Z-Wave JS UI ([radios.md](radios.md)) |
| Zigbee2MQTT | MQTT | bridge network | USB stick passed through, or a network coordinator on port 6638. Or let Runewatt run it ([radios.md](radios.md)) |
| Mosquitto | 1883 / 8883 | bridge network | one user per client; TLS if anything crosses VLANs. Runewatt has a broker built in ([mqtt-broker.md](mqtt-broker.md)) |

Each can run as a plain container beside Runewatt. [lan-deployment.md](lan-deployment.md) covers
reaching the devices themselves from a bridge-networked Runewatt.
