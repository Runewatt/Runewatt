# Sub-Zero / Wolf / Cove monitoring

This source-only integration is withheld from the catalog pending real account and household-model validation. It implements ordinary Owner's App email/password sign-in, optional SMS verification, renewable authorization, appliance selection and read-only polling. Fixtures exercise the protocol; they are not evidence that a particular household appliance works.

## Setup

1. Pair a supported connected appliance in the [Sub-Zero Group Owner's App](https://www.subzero-wolf.com/owners/connected-appliances). Cloud pairing and an existing owner account are prerequisites.
2. Save the account email and password in plugin Settings. Choose **Start sign-in**.
3. If requested, choose **Send SMS code**. Save the received code in **Verification code**, then choose **Verify code**. The session expires five minutes after sign-in begins and permits at most three verification attempts. Restarting preserves an unexpired challenge. SMS is never sent automatically.
4. Protected fields are masked by the host. Saved protected fields remain in configuration; submitting blanks does not erase them. The password is used only for an explicit Start sign-in action. Tokens and short-lived challenge cookies are stored in private plugin storage. Do not export or share that storage. Neither credentials nor raw cloud errors enter entity state or logs.
5. Device IDs appear in connection status. Leave Device IDs empty for all returned appliances or select specific IDs. Polling is at least once per minute; errors use bounded backoff. Test connection respects that backoff.

CAPTCHA stops sign-in with instructions to complete account verification in the official app. It is never bypassed. Persistent CAPTCHA, federated accounts, phone enrollment, alternate phone selection and additional challenge types are unsupported. The setup UI currently uses saved protected fields and separate actions; it has no dedicated inline phone/code form or automatic clearing of saved secrets.

## Monitoring contract

Only reported fields are registered. Appliance IDs group their sensor entities. The direct-method endpoint is constrained to `{"pload":{"cmd":"get"},"req_id":"<generated UUID>"}`. There are no appliance-control services or arbitrary payload inputs.

- Wolf E/M ovens and connected ranges: cavity power, mode, door, at-temperature and timer flags, target temperature, current temperature while on, and a valid active probe temperature. Known upstream unsupported secondary-probe fields are excluded. Cook/timer flags are current snapshots, not guaranteed events.
- Cove: reported cycle, status and door.
- Refrigeration: reported refrigerator/freezer/wine display and target temperatures and doors.
- Reported service-required and Wi-Fi signal diagnostics.

Temperature fields use the pinned protocol's Fahrenheit wire convention; the account display preference does not convert the payload. Zero/one oven/probe readings are treated as sentinels. Real Celsius-configured models remain unverified. Fields missing or invalid in a successful snapshot become unknown; stale oven temperature is hidden when power is off. HTTP errors, rejected or incomplete snapshots, and a shared backoff make known readings unavailable. A refresh refusal clears authorization and requires a new sign-in; transient outages retain renewable credentials. Unknown cycle/mode enums are not guessed.

SignalR push, Firebase notifications, BLE pairing/control, ventilation/ice-maker mappings, timezone-free timers/countdowns, guaranteed preheat/completion notifications, and all appliance controls are not implemented. Device selection and inventory reconciliation are implemented for successful inventory polls; cached entities are restored unavailable until a fresh reading arrives.

## Protocol provenance

The manufacturer publishes [connected-appliance setup guidance](https://www.subzero-wolf.com/assistance/answers/multi-brand/setup-connected-appliance-for-pairing), but no supported public consumer control API was found. Its published product API PDF describes product catalog data, not owner telemetry.

This implementation follows the maintained unofficial [orienw/ha-subzero](https://github.com/orienw/ha-subzero/tree/e5bd0a7f759034ebc22946432b7d9dd90b9555b4) owner-app protocol, pinned at commit `e5bd0a7f759034ebc22946432b7d9dd90b9555b4`. Reviewed files: `auth.py`, `api.py`, `app_config.py`, `const.py` under `custom_components/subzero`. The public mobile client identifier and APIM subscription constant are copied from that revision; they are application identifiers, not an owner's credentials. Upstream MIT notice is retained in `NOTICE` and packaged in `pkg/licenses/ha-subzero-MIT.txt`. Additional protocol context: [kedube/ha-subzero PROTOCOL.md](https://github.com/kedube/ha-subzero/blob/main/PROTOCOL.md), consulted 2026-12-12. The service may change without notice.

The B2C flow uses PKCE, state and nonce, follows at most ten redirects on the pinned login origin, and only exchanges tokens at the pinned token endpoint. Cookies are bounded and never sent to the owner API or token endpoint. Identity-token claims are parsed as metadata from that HTTPS response, not accepted as user-supplied authentication or used in place of server authorization.

## Verification

Build: `cargo build --manifest-path plugins/Cargo.toml -p subzero --target wasm32-wasip2 --release`.

Harness: `cargo test -p runewatt-plugin-harness --test plugins subzero:: -- --test-threads=1`.

Tests model pinned cloud response shapes and assert no control commands on sign-in, refresh, failure or reconnect. Owner authentication, SMS delivery, Celsius configuration, concrete Wolf/Sub-Zero/Cove models and production-host operation have not yet been verified against real accounts/devices. Keep catalog admission blocked until that validation and unsupported challenge limitations are reviewed.
