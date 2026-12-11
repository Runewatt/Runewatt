# MQTT (with device discovery)

Devices that announce themselves over MQTT using the Home Assistant discovery convention: Zigbee (Zigbee2MQTT), Z-Wave (Z-Wave JS UI), ESPHome, Shelly, Tasmota (HA mode), OpenMQTTGateway (BLE/433 MHz), rtl_433, Frigate and more.

- Package id: `runewatt.mqtt`
- Domain: `mqtt_client` (was `mqtt` in the prototype; `mqtt` is a reserved domain)
- Needs the `runewatt:lan@0.1.0` extension (see [docs/plugins.md](../../docs/plugins.md#lan-access-runewattlan))

## Notes

- **Coverage and automation examples:** [MQTT coverage](../../docs/mqtt-coverage.md).
- **Added in v0.7.11:** discovered remotes have a device registry entry and one event entity
  listing their actions. The automation editor's **A discovered button action** picker saves
  native device triggers; waits and repeated presses work too. Updating the plugin adds the
  `event` entity domain. Existing Event automations remain supported.
- **Added in v0.7.6:** native MQTT triggers and waits subscribe automatically from enabled
  automations/scripts. The plugin update needs its new automation-topic event permission.
- **Added in v0.7.5:** online/offline status announcements and broker-held last wills.
  The default topic is `homeassistant/status`; use a separate topic when Home Assistant
  shares the broker, or leave the status topic empty to disable announcements.
- **Added in v0.7.4:** multi-component device discovery, child-device context, shared
  settings and migration from/to individual discovery topics. Invalid envelopes keep
  the prior configuration and explain the rejection in the plugin log.
- **Added in v0.7.2:** number/select/text controls, discovered button/remote events and
  optional topic filters for message events. Both event types work with the automation
  editor's Event trigger; native MQTT triggers are also available from v0.7.6.
- **status**: functional prototype
- **protocol**: MQTT 3.1.1 (CONNECT/SUBSCRIBE/PUBLISH/PINGREQ; QoS 0 out, QoS 0/1 in). Discovery: <prefix>/<component>/[<node>/]<object>/config, retained JSON with HA's abbreviations (~, stat_t, cmd_t, val_tpl, avty, dev ...). Components: sensor, binary_sensor, switch, light (default and json schema), cover, lock, fan, climate, button, number, select, text, device_automation.
- **templates**: a small Jinja subset: {{ value }}, {{ value_json.a.b }}, {{ value_json['a b'] }}, filters float/int/round(n)/lower/upper/default(x)/string. Anything else ({% if %} ...) leaves the entity 'unknown' with one warning.
- **covers**: Zigbee (Zigbee2MQTT, homeassistant: true), Z-Wave (Z-Wave JS UI gateway with HA discovery), ESPHome (mqtt: component), Shelly (with HA discovery firmware/scripts), Tasmota (SetOption19 1), OpenMQTTGateway (BLE sensors, 433 MHz), rtl_433 (with its HA discovery script), Frigate, Valetudo, Teslamate ...
- **broker**: Runewatt's own by default (`runewatt`, no login: docs/mqtt-broker.md), or your broker's address.
- **contract**: works today over runewatt:lan tcp. A host-provided runewatt:mqtt (shared broker connection, messages as events) would be better once several plugins use MQTT.
- **reference**: home-assistant.io/integrations/mqtt (discovery and abbreviations); mqtt.org MQTT 3.1.1 spec

## Testing

Deterministic tests against fake devices: `cargo test -p runewatt-plugin-harness --test plugins mqtt::`
