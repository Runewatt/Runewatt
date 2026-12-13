# SmartThings

SmartThings OAuth integration for supported main-component lights, TVs,
thermostats, locks and sensors, plus read-only washer, dryer, dishwasher and oven
monitoring. Package ID: `runewatt.samsung_smartthings`.

## Appliance monitoring

Standard `washerOperatingState`, `dryerOperatingState`, `dishwasherOperatingState`
and `ovenOperatingState` capabilities produce a sensor for each supported appliance
component. Main-component entity IDs remain unchanged. Named compartments have
stable escaped IDs; all components and meter sensors share the physical device.
Reported device model information is included when present.

The sensor preserves SmartThings' machine and job vocabulary, including the oven's
`ready`/`running`/`paused` states and `ovenJobState`. Attributes include reported
supported states, mode, door and temperature when the component advertises the
corresponding capability. Dishwasher and oven progress accepts integers 0–100.
Oven operation time is exposed as reported; its unit is not assumed.

Completion times must contain a complete date, time and timezone; they normalize
to UTC. Time-only values never acquire today's date. Completion time is a device
estimate, not proof that a cycle finished. Stopping, pausing, passing that time,
reconnecting or restarting never emits a completion event. Job-state attributes
retain explicit `finish` (washer/dishwasher) or `finished` (dryer/oven) reports.
Polling can miss brief phases; this integration does not promise cycle-completion
notifications. Model-specific `samsungce.*` cycle names, remaining time and laundry
progress are not implemented without a reviewed contract and model fixture.

Each physical device is fetched once per poll, then its components are updated.
Appliance health must be `ONLINE`; offline, unhealthy, failed status/authentication
and missing components become unavailable, including associated meters. Valid
subsequent responses restore them. Missing/invalid fields clear their previous
values. Cloud health indicates connectivity, not the age of every device reading;
reported machine/job timestamps remain visible when provided. Old readings are
not persisted locally.

## Connection and limitations

Normal Setup now provides sign-in and connection testing:

1. Register your own [SmartThings API Access App](https://developer.smartthings.com/docs/service-integrations/app-setup), with `r:devices:*`, `x:devices:*` and `r:locations:*` scopes. SmartThings' current registration documentation lists a paid Developer or Business plan and a public HTTPS callback among its prerequisites; existing app credentials may have different account arrangements.
2. Save the client ID, secret and an exact registered redirect URL that you control. There is no third-party callback default. Runewatt accepts HTTPS or loopback HTTP; SmartThings must also accept the address in your app registration.
3. Choose **Start sign-in**, open the SmartThings link, sign in and approve access.
4. Copy the complete redirected browser address into the protected **Callback URL** setting, save, then choose **Finish sign-in** within ten minutes. The redirect page need not load for copying its address. Runewatt checks the redirect address, random state, expiry and duplicate query parameters before exchanging the code. A denial never exchanges a code. The consumed saved callback is ignored; replace it for your next sign-in.
5. **Test connection** refreshes the complete device inventory and monitoring without granting network access or controlling appliances.
6. In Settings, choose one or more names in **Devices**, or enter device IDs manually, then **Save**. An empty list monitors all supported devices granted during SmartThings authorization. Observing choices or calling Test connection does not change selection. Missing/unsupported selected IDs produce an actionable setup status; other explicitly selected valid devices keep monitoring. The picker lists at most 64 supported devices within 8 KiB, with model/manufacturer descriptions when reported.

The [official OAuth endpoints](https://developer.smartthings.com/docs/service-integrations/oauth) are `/oauth/authorize` and `/oauth/token`; device API paths retain `/v1`. Tokens rotate atomically in plugin-private storage, bound to the configured client and redirect, with the installed-app ID retained when reported. Changing credentials invalidates them. Expired/rejected refresh credentials stop requests until new authorization; rejected imported refresh tokens are remembered across restarts. HTTP errors are classified before parsing JSON, and response bodies and credentials are never included in errors or logs. Token rate limits and transient outages use bounded retry delays.

**Advanced compatibility:** `smartthings.authorize` still returns a URL, and `smartthings.finish {"code":"…"}` still exchanges a code for existing scripts. That advanced service deliberately requires the caller to validate its own callback and state. The normal Setup panel uses `smartthings.complete_sign_in`, which always validates the full saved callback. Older installations relying on the omitted redirect's `httpbin.org` default must save their own registered redirect before a new sign-in. Legacy stored tokens without a binding are refreshed against the configured client before their access token is used; successful renewal adds the binding. A stale configured refresh token cannot override a successfully rotated saved token.

Failed startup/live inventory and partial entity registration retry with backoff. A full validated paginated snapshot is required before pruning any entities. Failed registration removes only newly created incomplete entities and preserves existing registry identities, unavailable until recovery. HTTP 429 pauses requests for a bounded Retry-After interval (60 seconds when absent). Inventory pagination stays on the SmartThings API host and is bounded.

Inventory refreshes on connection/restart, on the first scheduled poll after five minutes, when selection is saved, and on Test connection. Existing main/component IDs remain stable across label/model/capability changes when their entity domain remains the same. Newly supported components and meters are added; removed devices/components/meters and deselected devices are reconciled from the registry. Offline health retains the selected device and marks its readings unavailable. Malformed, duplicate, colliding or failed paginated inventories never prune working identities. A complete empty inventory is valid. Choices reflect the last complete account snapshot and clear on credential changes or rejected authorization; configured secrets, tokens and callback code/state are redacted from names and descriptions.

This remains a polling integration; automatic callback capture and webhook push are unfinished. Changes can take five minutes plus the configured poll interval to appear. A missing device cannot be assumed physically removed: it may have lost app consent. Additional appliance controls are not advertised.

## Verification

`cargo test -p runewatt-plugin-harness --test plugins smartthings::` runs deterministic
OAuth, control-regression, named-component, state/timing, outage, revoked-auth,
rate-limit, restart, named selection, live inventory/capability reconciliation, malformed snapshots and partial registration fixtures. The packaged-server smoke
`smartthings_setup_handoff_validates_callback_and_preserves_secrets` exercises the
normal Setup API, protected settings and rejected callbacks with the package's
existing required HTTP grant. The additional packaged smoke
`smartthings_setup_named_device_choices_require_saved_selection_and_preserve_secrets`
uses explicitly injected fixture observations on the real owned connection entity to
verify named array choices, secret filtering and saved selection through the shared
setup bridge. It does not make cloud requests; actual provider discovery/reconciliation
is exercised by the Wasm fixture. These fixtures are not captured household devices.
The household washer/dryer brand, exact models, capabilities and live account behavior
still need verification; compatibility with every Samsung appliance is not claimed.

Contracts reviewed on 2026-12-12:
[production capabilities](https://developer.smartthings.com/docs/devices/capabilities/capabilities-reference),
[components and status](https://developer.smartthings.com/docs/service-integrations/query-and-list-devices),
[device health](https://developer.smartthings.com/docs/devices/health).
OAuth references: [authorization flow](https://developer.smartthings.com/docs/service-integrations/oauth) and
[single-use refresh tokens](https://developer.smartthings.com/docs/service-integrations/token-management).
