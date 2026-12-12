# MQTT compatibility fixtures

These are original synthetic discovery messages, built from the upstream protocol
generators reviewed on 2026-12-11. They are not captures from physical devices and
do not establish full ecosystem compatibility. Identifiers and readings are invented.

- [Zigbee2MQTT discovery generator](https://github.com/Koenkk/zigbee2mqtt/blob/11eb3b11ecf942e1668ffefa250dc039734e30c6/lib/extension/homeassistant.ts):
  presence-guarded sensor values, nested boolean contact conversion, cover position
  command variable, shared state topics and bridge availability.
- [ESPHome MQTT sensor](https://github.com/esphome/esphome/blob/9c4537d377774c31e51f643f61ef56c2657c8aa0/esphome/components/mqtt/mqtt_sensor.cpp)
  and [switch](https://github.com/esphome/esphome/blob/9c4537d377774c31e51f643f61ef56c2657c8aa0/esphome/components/mqtt/mqtt_switch.cpp):
  plain readings, discovery abbreviations, expiry, availability and relay commands.
- [Tasmota legacy HA discovery](https://github.com/arendst/Tasmota/blob/6e1905e04ffec8addf4f040363ab500d0af6d5d7/tasmota/tasmota_xdrv_driver/xdrv_12_home_assistant.ino):
  relay result JSON, nested power readings, attribute topics and case-sensitive LWT
  payloads. This is the legacy Home Assistant discovery mode, not Tasmota's newer
  native discovery protocol. It requires a firmware build with that mode enabled.

The harness checks states, attributes, commands, partial updates, reconnect replay and
removal. Separate template cases cover unsupported syntax, limits and diagnostics.
Advanced color/climate/event templates and force-update semantics remain incomplete;
the coverage guide lists those gaps. Existing tests also exercise Z-Wave JS UI and Shelly
discovery shapes. Live-device checks remain outstanding.
