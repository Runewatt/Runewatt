# xTool monitor

Local P2/P2S monitoring with discovery and manual-host setup. This package is
withheld from the normal catalog pending physical-machine verification.
It has no machine-control services.

The original firmware uses HTTP port 8080 and live WebSocket updates on port 8081.
Newer firmware uses binary instruction
messages over TLS WebSocket port 28900. Automatic setup tries the HTTP identity
endpoint first, then V2. A valid P2/P2S model and serial number are required before
registering the cutter. Other xTool models are not claimed to be supported.

## Setup and monitoring

Choose **Find cutters**, select an address suggestion in Settings and save, or
enter a local IP address or hostname. Then choose **Test connection**. If the
cutter requests pairing, choose **Pair cutter**, then press its physical button
when prompted. The operation waits for up to 60 seconds without holding the
plugin's service handler open. If another client owns the connection, close
xTool Studio's connection and test again.

Discovery sends one V1 broadcast/multicast and three V2 multicast probes, listens
for five seconds, and checks at most eight distinct addresses. Only a live P2/P2S
model and serial read earns a confirmed suggestion; a V2 serial must also match
its announcement. A correlated announcement whose identity cannot be read is
labelled **Possible xTool**, with an explicit announcement-only explanation.
Unsupported or conflicting live identity is rejected. Suggestions never save
settings, grant permissions, pair, or control a cutter. Discovery uses no saved
pairing token and sends no authentication handshake. Scans are limited to once
per minute; a new scan clears previous suggestions. Results expire after ten
minutes and setup asks for a rescan. Restarting or changing configuration also
clears them.

Discovery permissions are optional. Manual addresses keep working when they are
declined or when multicast cannot cross a container/VLAN boundary. V2 discovery
joins ports 5354, 25353 and 25354 through the additive UDP receiver extension;
reserved mDNS port 5353 is deliberately excluded. Receivers share the host's
four-socket and six-probes-per-minute limits, admit private-LAN replies only after
a matching probe, and close after the scan. The local LAN agent must support this
extension too. Fixed-port conflicts or a missing local IPv4 address require
manual-host setup. Shared AES discovery keys encode the protocol; they do not
authenticate a device or establish its physical identity.

The plugin uses the protocol's `mk-guest` identity and remembers its permanent
pairing token in private plugin storage, scoped to the configured address. Session
tokens are kept only in memory. TLS uses the host's certificate pinning; a changed certificate is
refused. Tokens are not placed in entity attributes.

Status, running state, job ID, reported progress/elapsed time, controller
temperature and reported peripheral state belong to one device identified by its
serial number. Optional measurements are registered only when reported and become
unknown if subsequently missing or invalid. A failed peripheral read makes that
measurement unavailable without discarding working job monitoring; authentication
or permission failures invalidate the connection.

| Reading | Original firmware | V2 firmware |
| --- | --- | --- |
| Lid and baseplate | Polling and live updates | Polling and live updates |
| Cooling-water temperature, flow and pump | Polling | Polling and live updates |
| Lid locked | Polling | Not inferred from the safety key |
| Safety key present and water level OK | Not inferred | Polling |
| Cooling and exhaust fans | Polling | Live updates when reported |

Peripheral sweeps read one item per timer turn, separately from job-status polling,
then wait at least 30 seconds before repeating. Firmware-rejected types are retried
only after reconnect or **Test connection**. Live updates take precedence over older
poll replies. All operations are reads; no peripheral settings are changed.

A communication failure makes the machine's entities unavailable; retries wait 30 seconds.
If only the legacy push channel fails or its optional permission is declined,
HTTP monitoring continues. The connection entity reports `updates: polling` and
the live-channel error; automatic retries stop on permission denial. Job-completion
events are suppressed while polling alone, because a cancellation may have been missed.

`xtool_job_finished` is emitted only for a job observed running or paused in the
current connection. Legacy firmware requires a matching finished-status
transition with the push channel connected and no reported cancellation;
V2 requires a matching explicit successful result. An unknown mode,
failed result, timeout, or completion first observed after reconnect does not
emit success. The last 64 completed task IDs are persisted to prevent replay on
restart. Automations may use this event for notifications, or the running/status
entities to control a separate exhaust fan. The monitor never starts, pauses,
cancels or uploads jobs and never changes machine settings.

An explicit `curAlarmInfo.alarm` list supplies the **Reported alarms** count and
bounded details. Only an explicit empty list means zero; missing or malformed
reports become unknown. Recognized live alarm channels update **Last reported
alarm** and emit `xtool_alarm`, including the cutter's serial number, category,
message, module/type and reported detail. This is the last observation, not an
assertion that an alarm remains active. Initial snapshots and reconnects do not
replay alarm events. Alarm observations never imply successful job completion.

## Verification

The plugin harness exercises the actual Wasm component and production LAN
permissions against independent synthetic HTTP/WebSocket/TLS-WebSocket device fixtures.
Tests cover setup, pairing, fragmented binary/text pushes, heartbeat
loss, polling fallback, cancellation during a poll, reconnection, peripherals,
alarm reports and event deduplication. Peripheral tests cover literal zero readings,
missing/invalid values, unsupported types, authorization loss, paced polling and
pushes arriving together or during a poll. V2 controller temperatures are converted
from millidegrees to Celsius. Discovery regressions cover both wire formats,
source/nonce correlation, identity mismatch, unpaired/offline reports, permission
denial, stale suggestions and the absence of silent selection or pairing.
Native protocol tests cover framing, request construction, bounded decoding and
AES-CBC against a NIST vector. LAN tests exercise multicast permission boundaries,
the response window, reserved ports, agent policy and shared resource budgets.
The actual monitor's states and events are also replayed through the production
automation engine into a fake exhaust-fan service, checking that outages and
cancelled/failed jobs cannot trigger the completion action on either protocol.
Protocol reference and wire-vector provenance are documented in
[`../xtool-protocol/README.md`](../xtool-protocol/README.md).

```sh
cargo test -p runewatt-plugin-harness --test plugins xtool:: --locked
```

Still outstanding: verification with the owner's real P2/P2S, including discovery
on its firmware and network. External paired-accessory M-code protocols and unrecognized alarm push
channels are not implemented. Fixture success does not establish compatibility
with every firmware revision.
