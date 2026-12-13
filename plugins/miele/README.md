# Miele

Read-only monitoring through Miele's official third-party cloud API. Appliances must already work in the Miele app. This implementation has deterministic fake-cloud tests; it has not been verified against the household dishwasher or a live Miele account.

## Setup

1. Generate your own client ID and secret at [Miele's developer portal](https://developer.miele.com/). Register a redirect URL you control. Do not use a third-party URL that would receive your authorization code.
2. In the plugin's Setup panel, enter the client ID, secret and exact registered redirect URL. HTTPS is required except for loopback HTTP. The URL must have no query, fragment or embedded credentials.
3. Choose **modern** authorization for a country supported by the [current provider](https://developer.miele.com/docs/authorization). Choose **legacy** where Miele still requires it, including the US at the time this was implemented (December 2026). Account country is selected on Miele's login page. The modern provider requests only `openid mcs_thirdparty_read`; legacy consent does not offer those granular scopes, but this plugin issues no appliance commands.
4. Save, choose **Start sign-in**, and open the **Sign in at …** link. Approve the account and appliances on Miele's site.
5. After redirection, copy the complete browser address into the password-protected **Callback URL** field. The redirect page does not have to load. Save and choose **Finish sign-in** within ten minutes. The protected saved callback is ignored after success; replace it when signing in again. Each handoff can be exchanged only once; start a new sign-in after an exchange fails.
6. The connected status lists appliance names and IDs. Leave **Device IDs** empty to monitor every approved appliance, or enter a subset. Missing selected devices produce a setup message; cloud-removed devices become unavailable.

These controls work in normal plugin setup; Developer Tools are not required. Runewatt does not yet automatically capture OAuth callbacks, so copying the redirected address is intentional. Authorization state is random, expires after ten minutes and is checked with the registered redirect address. Tokens are persisted in plugin-private storage, refreshed and rotated automatically, and invalidated when the configured credentials/provider/redirect change. No account password, response bodies or tokens are logged.

## Monitoring and recovery

Each physical appliance groups its reported status, program, phase, remaining minutes, door, failure and information sensors under its stable Miele device ID. Unsupported/null fields and the API's `-32768` sentinel never become fabricated readings. A previously reported field that loses its value becomes unknown; disconnected status `255`, removed appliances and failed polls make readings unavailable. Restarted cached devices remain unavailable until a successful poll.

Live monitoring uses one authenticated `GET /v1/devices/all/events?language=en` SSE subscription. Partial `devices` reports update only the included appliances; absent devices remain until a full inventory reconciliation. `ping` and `actions` frames maintain the connection heartbeat without inventing sensor readings. Missing valid heartbeat traffic for 90 seconds, malformed data or disconnection closes the stream and attempts a fresh poll. Reconnection backs off from five seconds to five minutes. Tokens refresh before expiry and each replacement subscription starts with a fresh baseline.

Fallback polling uses `GET /v1/devices?language=en` every 60 seconds by default (configurable up to an hour). While live updates are connected, that timer reconciles the complete inventory after at least 15 minutes instead. A connection test also reconciles inventory and replaces the stream baseline. HTTP 429 and Miele's documented rate-limit response 503 honor numeric Retry-After with a conservative fallback; other failures use bounded exponential backoff. Repeated rejected live authorization after one refresh requires fresh sign-in. Remaining time is the appliance's estimate, not a locally synthesized countdown.

The host owns and bounds each HTTP response: opening takes at most five seconds for Miele, each callback reads at most four 8 KiB chunks with a one-millisecond idle wait, and the ordinary HTTP cumulative body limit applies. Reaching that limit deliberately reconnects. SSE frames are capped at 256 KiB. Reconfiguration, restart and revoked authorization close old responses; no `Last-Event-ID` is sent and historical completions are not replayed. The transport uses the existing exact HTTP destination permission and public-address/redirect restrictions, without enabling LAN access.

For completion notifications, use the **`miele_cycle_completed`** event, optionally filtered by `device_id`. It fires only after fresh reports establish a running cycle (`5`, in use) and then explicitly report `7` (program finished). Reported pauses (`6`) preserve an observed running cycle; failure, cancellation, disconnection and unknown states clear it. An initial paused snapshot does not infer an earlier run. Its data includes `device_id`, the status `entity_id`, `status_raw: 7` and `source: "Miele cloud"`. Initial snapshots, reconnect/restart recovery, duplicates, missing/unknown states and zero remaining time do not emit completion. A real automation-engine test consumes events emitted by the WASM plugin and checks exactly one notification for a reported cycle. A state trigger from `In use` to `Program finished` is also available, but the explicit event is independent of localized labels. Exact phase/program names remain the API's English localized values and may differ across appliances.

## Local protocol assessment

[Miele@LAN](https://github.com/tiehfood/ha-miele-at-lan) is a credible separate alternative, with local discovery, encrypted household pairing and model/firmware-dependent DOP2 data. Its documented cloud pairing preserves the Miele app's household key; alternative pairing requires careful handling of household membership. It is not the official third-party API implemented here. Adding it safely needs the dishwasher's model/network module/firmware, a verified pairing path, and local protocol fixtures. This plugin performs no local discovery, household re-pairing or control. Confirm the household dishwasher's connectivity before claiming physical support.

## References and validation

- [Authorization code flow and device-specific consent](https://developer.miele.com/docs/authorization2)
- [Generic model, unsupported/null fields and sentinel values](https://developer.miele.com/docs/general-concept)
- [Official API explorer](https://developer.miele.com/docs/swagger)
- [Rate limits, refresh guidance and eventing recommendations](https://developer.miele.com/docs/best-practices)
- [Official SSE eventing contract](https://developer.miele.com/docs/eventing)
- [Pinned pymiele 0.6.4 wire event names and endpoint](https://github.com/nordicopen/pymiele/blob/f7135b7c37bcaa9b9043ed86597bfb9033cd452c/pymiele/pymiele.py)
- Harness: `cargo test -p runewatt-plugin-harness --test plugins miele::`
- WASM: `cargo build --manifest-path plugins/Cargo.toml --target wasm32-wasip2 --release -p miele`

The tests cover both authorization providers, read-only scope, state/redirect/expiry/replay checks, token rotation and re-authentication, selected/grouped appliances, unsupported fields, rate limiting, outages, removal/recovery, fragmented and partial SSE reports, stale heartbeats, response limits, restart/reconfiguration isolation, and cycle-completion automation behavior. Catalog admission records implementation and protocol coverage; it is not a claim of live-account or household-device validation.
