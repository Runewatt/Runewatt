# LG ThinQ laundry

Read-only monitoring through LG's official ThinQ Connect API. Supports the reported
profiles for washers, dryers, WashTower washer/dryer sections and WashCombo main/mini
units. Other appliance types are ignored. Household model verification remains
outstanding; synthetic protocol tests do not establish compatibility with every model.

## Setup

1. Add the appliances to the LG ThinQ phone app.
2. Sign in with the same account at [LG's personal access token page](https://connect-pat.lgthinq.com/tokens).
   Create a token with **Permission to view all devices** and **Permission to view all
   device statuses**. Appliance control, event subscriptions and energy permissions
   are not used by this monitor.
3. Paste the token in the protected **Personal access token** setting and enter your
   ThinQ account's two-letter **Account country**. The matching Americas, Europe or
   Asia/Pacific server is selected from LG's country mapping.
4. Save and use **Test connection**. The connected laundry list gives appliance
   names, model names and IDs. Readings appear over the next few seconds. Leave
   **Device IDs** empty for all supported laundry devices, or select specific IDs.

No developer account, borrowed client secret or vendor password is required.
The per-install client ID is generated locally and survives restarts. LG's public
application identifier from its official SDK is sent separately from your private
token. Token or country changes discard cached account metadata and issue a new
client ID. The token is held in protected plugin configuration, never entity
attributes, messages or plugin storage. Logs do not include cloud response bodies.

An expired/revoked token, missing scope, unsupported account country or unaccepted
terms produces a Setup message and stops automatic retries. Correct Settings, or
fix consent on LG's website and use **Test connection** after the retry delay.
Missing network permission also produces Setup status without crashing startup.

## Readings and automations

The model profile determines which properties are readable. Each physical API
device has one stable group; MAIN/MINI and washer/dryer sections have separate
entity IDs and labels within it. The monitor publishes cycle state, operation,
laundry mode, remaining/total time, delayed-start/stop durations, cycle count and
reported error only when their respective profiles define them. Writable-only
properties are excluded. Model-provided enum values appear in `options`.

Time values are durations in minutes. Both hour and minute components must be
reported: `0` hours and `59` minutes becomes 59 minutes, and explicit zero remains
zero. Missing/invalid values become unknown; unsupported values are not guessed.
No completion timestamp is manufactured from the countdown. Error data absent
from a report is unknown, not an assertion that every error has cleared.

Automations can notify on explicit cycle-state transitions. Select the appliance's
actual profile states: for a model reporting `running` and `end`, require
**from running to end**. Do not use a zero countdown, off, unknown or unavailable
as successful completion. A first snapshot or recovery from unavailable is not
a running-to-end transition. Polling can miss brief states; no dedicated completion
event or claim of guaranteed cycle delivery is made.

The normal interval is 60 seconds per device, configurable up to one hour. Work is
paced to one HTTP read per timer turn. The device list and profiles refresh every
15 minutes and after **Test connection**. A changed list removes old readings from
live monitoring; deselected/removed devices become unavailable. An explicit
device-offline response affects only that device. Cloud failures and throttling
make all monitored readings unavailable while requests back off. Retry deadlines
survive restart; the test button cannot bypass them. Requests have a 10-second
timeout, responses a 1 MiB limit, cached profiles a 16 KiB limit, and monitoring
is bounded to 24 laundry devices to stay within entity/storage quotas.

## Verification and remaining work

The Wasm harness uses a synthetic ThinQ server with the official SDK's list,
profile, state, header and error-envelope shapes. Tests exercise regional routing,
profile permissions, device grouping, multi-section machines, literal zero,
invalid values, token/permission errors, rate limits, restart persistence,
unavailable/recovery and production automation-engine state transitions.

```sh
cargo test -p runewatt-plugin-harness --test plugins lg_thinq:: --locked
```

ThinQ push notifications and status events are **not connected** in this slice.
LG delivers those through an AWS IoT connection using registered client
certificates and subscriptions; implementing that lifecycle, permissions and
recovery remains separate work. Appliance controls and historical energy data
are also outside this monitor. Confirm whether the household washer/dryer are
actually registered in LG ThinQ or Samsung SmartThings before claiming them tested.

## Protocol sources

- [LG ThinQ Connect SDK, revision bfeb37f](https://github.com/thinq-connect/pythinqconnect/tree/bfeb37f75ae001c231dbcde771e4152b30f82346)
  (LG Electronics, Apache-2.0): `thinq_api.py`, `const.py`, `country.py`,
  `devices/washer.py`, `dryer.py`, `washtower.py`, `washcombo.py` and
  `integration/homeassistant/api.py`. The common API identifier and country routing
  data come from this public SDK; this plugin is an independent Rust implementation.
  The adapted routing source preserves LG's copyright and identifies the Rust
  conversion. [Attribution](pkg/licenses/LG-THINQ-NOTICE.txt) and the full
  [Apache-2.0 license](pkg/licenses/Apache-2.0.txt) ship in the plugin package.
  Runewatt's original implementation remains MIT-0; the combined package identifies
  both licenses.
- [Home Assistant setup instructions](https://www.home-assistant.io/integrations/lg_thinq/)
  and [configuration flow](https://github.com/home-assistant/core/blob/dev/homeassistant/components/lg_thinq/config_flow.py),
  reviewed December 12, 2026: user PAT, country selection and locally generated client ID.
- [Documented zero-hour regression](https://github.com/home-assistant/core/issues/159194)
  informs the duration regression test. Fixtures contain synthetic appliance
  identifiers and data; none are captures from the household.
