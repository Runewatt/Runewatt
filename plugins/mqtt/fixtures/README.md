# MQTT compatibility fixtures

`zwave-rgb-cct.json` is a synthetic Z-Wave JS UI discovery announcement shared by the
Wasm harness and production-broker tests. Its RGB/CCT templates come from
[Gateway.ts at 5cdea4259bd925ba84a09ceae69d13b8b0699ea7](https://github.com/zwave-js/zwave-js-ui/blob/5cdea4259bd925ba84a09ceae69d13b8b0699ea7/api/lib/Gateway.ts#L2833-L2862).
It uses deterministic topic names and identity, and QoS 2 to exercise acknowledged commands.
It is not a capture from the reported physical dimmer.

The tests cover shared RGB/white state, min/max mired endpoints, complementary warm/cold
white command channels, mode exclusion, availability and retained reconnects. Parser
fixtures additionally test precedence, short-circuiting, local-variable lifetime,
resource bounds and failed commands producing no publications.
