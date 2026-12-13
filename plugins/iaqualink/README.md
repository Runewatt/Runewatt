# Jandy iAqualink

Jandy/Zodiac iAqua pool and spa controllers through the owner cloud: temperatures, pumps, heaters with set points, and auxiliary circuits. Package `runewatt.iaqualink` requires explicit `network:http` permission; normal setup never adds a grant.

## Setup and named systems

Enter your account email and password in Settings and save. Test connection signs in and discovers system names. The System picker shows supported iAqua controllers, with the reported model when supplied (otherwise the reported `iaqua` type). Choosing a name fills the serial field in the draft; **Save** applies it. The text field remains available for a manually entered serial. Multiple supported systems require a saved selection; the plugin never guesses the first one. A single supported system can connect automatically.

An invalid, missing or unsupported selected serial leaves setup actionable and sends no system/control requests. eXO, i2d, heat-pump-only and robot types are not controlled by this plugin. The connection status publishes at most 64 suggestions, capped at 8 KiB. Its choices come only from successful bounded account inventory responses. Names, model labels and errors exclude configured passwords and current tokens/session credentials.

Saved tokens are private and bound to the configured account credentials. Account or password changes discard old authorization and choices; legacy unbound caches require one fresh login. Refresh rejection permits one full login; transient refresh failures preserve tokens and back off instead. A repeated authorization refusal stops automatic retries until Settings change or Test connection is chosen. Network failures retain the plugin/setup service, invalidate live readings and retry with bounded backoff. Device-offline reports also make readings unavailable.

The password stays in protected configuration; a blank field does not erase an existing saved secret. Never share private plugin storage, which contains renewable authorization.

## Controls and identity

Existing serial-based entity IDs and `iaqualink:<serial>` device grouping are preserved. A successfully selected new system reconciles old system entities through the inventory extension. Outages and offline restarts preserve existing registry identities, unavailable until a successful refresh.

iAqua on/off calls are toggles. Controls first read current system state, validate all targets against the selected system, and only toggle when the reported value differs. Unknown/offline states and stale targets cannot issue toggles. Temperature changes preserve the companion heater's reported set point; unknown companion values prevent the request. Failed calls are not automatically retried. Setup and system discovery never send control commands.

## Protocol provenance and limits

The login/refresh, signed inventory and iAqua session protocol were checked against [flz/iaqualink-py](https://github.com/flz/iaqualink-py/tree/565b93d019077007a88bca57f5b2a253332be929), commit `565b93d019077007a88bca57f5b2a253332be929`, on 2026-12-12. Reviewed `client.py`, `system.py` and `systems/iaqua/system.py`: inventory identifies systems by `serial_number`, `name` and `device_type`; refresh fallback applies to authorization refusals, while service/rate-limit failures propagate. This is an unofficial owner API, not a manufacturer-supported integration contract.

This remains an iAqua functional prototype. Additional hardware families, newer pump/light/salt-water capabilities, push updates and physical pool validation are separate work. Fixture coverage does not establish household compatibility.

## Verification

- Wasm protocol tests: `cargo test -p runewatt-plugin-harness --test plugins iaqualink:: -- --test-threads=1`.
- Real-server setup smoke: `cargo test -p runewatt-server --test plugins_e2e iaqualink_setup_named_choices_preserve_secrets_require_save_and_preserve_grants -- --exact`.

The server smoke runs the packaged plugin with its required network grant but no email, preventing cloud calls, and explicitly injects fixture choices into its real owned status entity to test the shared observation bridge, redaction and explicit configuration save with unchanged grants. The separate Wasm cloud fixture covers denied network permission and verifies actual login/discovery emissions, system selection, controls, token refresh, outage recovery, restart and account isolation. No live account or physical pool has been used for these checks.
