# compat-v0-1 (test fixture)

It proves that plugins built for the previous contract, `runewatt:plugin@0.1.0`, keep
loading (the N-1 rule in [docs/plugin-api.md](../../docs/plugin-api.md)). It is written
against raw wit-bindgen bindings for the frozen `wit/v0.1.0`, not the SDK, so SDK changes
can't quietly turn it into a 0.2 plugin.

- `sensor.compat_ticks` counts a 0.1 `set-interval` timer (100 ms).
- `compat_v0_1.echo` returns its data. `compat_v0_1.fail` returns a 0.1 string error
  ("compat fixture failed on purpose").

Tested by `previous_contract_still_runs` in `crates/runewatt-plugin-host/tests/sandbox.rs`.
Retire it together with 0.1, once 0.3 is current.
