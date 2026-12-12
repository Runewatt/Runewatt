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

Configure an OAuth-In app's client ID, secret and registered redirect URI. Call
`smartthings.authorize`, approve the returned URL, then call `smartthings.finish`
with its authorization code. Refresh tokens rotate and persist. Failed saved
credentials leave authorization services available for recovery. Failed startup inventory
and partial entity registration retry on the next poll; incomplete components are
removed and previously registered components become unavailable until recovery. HTTP 429 pauses
requests for a bounded Retry-After interval (60 seconds when absent). Inventory
pagination stays on the SmartThings API host and is bounded.

This remains a polling integration using the existing authorization services;
shared setup-panel adoption and webhook push are unfinished. Inventory is discovered
on connection/restart, and does not yet reconcile model/capability changes or removed
devices during a running session. Additional appliance controls are not advertised.

## Verification

`cargo test -p runewatt-plugin-harness --test plugins smartthings::` runs deterministic
OAuth, control-regression, named-component, state/timing, outage, revoked-auth,
rate-limit and restart fixtures. These fixtures are not captured household devices.
The household washer/dryer brand, exact models, capabilities and live account behavior
still need verification; compatibility with every Samsung appliance is not claimed.

Contracts reviewed on 2026-12-12:
[production capabilities](https://developer.smartthings.com/docs/devices/capabilities/capabilities-reference),
[components and status](https://developer.smartthings.com/docs/service-integrations/query-and-list-devices),
[device health](https://developer.smartthings.com/docs/devices/health).
