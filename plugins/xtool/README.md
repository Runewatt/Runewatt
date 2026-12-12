# xTool monitor

Local P2/P2S monitoring with manual-host setup. This package is withheld from the
normal catalog while discovery, accessory coverage and physical-machine
verification remain outstanding. It has no machine-control services.

The original firmware uses HTTP port 8080 and live WebSocket updates on port 8081.
Newer firmware uses binary instruction
messages over TLS WebSocket port 28900. Automatic setup tries the HTTP identity
endpoint first, then V2. A valid P2/P2S model and serial number are required before
registering the cutter. Other xTool models are not claimed to be supported.

## Setup and monitoring

Enter a local IP address or hostname, then choose **Test connection**. If the
cutter requests pairing, choose **Pair cutter**, then press its physical button
when prompted. The operation waits for up to 60 seconds without holding the
plugin's service handler open. If another client owns the connection, close
xTool Studio's connection and test again.

The plugin uses the protocol's `mk-guest` identity and remembers its permanent
pairing token in private plugin storage, scoped to the configured address. Session
tokens are kept only in memory. TLS uses the host's certificate pinning; a changed certificate is
refused. Tokens are not placed in entity attributes.

Status, running state, job ID, reported progress/elapsed time, controller
temperature and reported lid/baseplate state belong to one device identified by its
serial number. Original firmware sends live job, lid and baseplate updates; newer
firmware currently sends job and lid updates. Optional measurements
are registered only when reported and become unknown if subsequently missing.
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

## Verification

The plugin harness exercises the actual Wasm component and production LAN
permissions against independent synthetic HTTP/WebSocket/TLS-WebSocket device fixtures.
Twenty-three tests cover setup, pairing, fragmented binary/text pushes, heartbeat
loss, polling fallback, cancellation during a poll, reconnection and event deduplication.
The actual monitor's states and events are also replayed through the production
automation engine into a fake exhaust-fan service, checking that outages and
cancelled/failed jobs cannot trigger the completion action on either protocol.
Protocol reference and wire-vector provenance are documented in
[`../xtool-protocol/README.md`](../xtool-protocol/README.md).

```sh
cargo test -p runewatt-plugin-harness --test plugins xtool:: --locked
```

Still outstanding: verified UDP discovery, V2 accessory polling, richer reported
alarms/temperatures, and verification with the owner's real P2/P2S. Fixture success
does not establish compatibility with every firmware revision.
