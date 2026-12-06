> Superseded by the declarative implementation described in [plugin-ui.md](../plugin-ui.md).
> A later hostile-page test demonstrated WebRTC traffic bypassing CSP. Executable
> plugin pages were removed rather than relying on browser-specific restrictions.
> The historical checks below must not be read as a claim that arbitrary plugin
> JavaScript has complete network or resource isolation.

## Declarative replacement verification — 2026-12-03

Installed plugins now supply bounded component JSON, not browser programs. The host
renders text, confirmed actions/forms, and its reusable gallery. Legacy executable
fields fail package validation; the former frame endpoint returns HTTP 410.
Service authorization still runs on the server for every call, including plugin
state/digest, declared service, user scopes, and owned entity binding. The client
confirmation marker does not replace authorization.

Verified on this implementation:

- 103 package library tests, including executable-field rejection, definition bounds,
  action allowlists, and consent changes.
- Real-server signed-package integration covering disabled/stale interfaces, foreign
  actions, forged targets, invalid payloads, restricted users, and missing confirmation.
- 44 frontend regressions (16 focused interface/security tests plus dashboard tests),
  and the final production build/type check. The 16 focused tests were rerun after
  the final changes.
- Chromium: malicious HTML remained literal text; executable definitions were rejected;
  no plugin iframe or script was created. The demo gallery's desktop/mobile refresh,
  previews, upload, display, Art Mode, slideshow, and search flows passed.
- A 10,000-photo grid retained an 800,000px scroll extent from top to bottom while
  rendering only 12 cards at the bottom. Disabling an open interface removed it on
  the next heartbeat.

Limits: these are local automated and demo checks, not a physical Frame TV test.
Device work already dispatched cannot necessarily be undone when the page closes.
The component catalog intentionally does not support arbitrary plugin HTML, CSS,
JavaScript, URLs, or recursive layout. Future components need their own review.
Reload open clients when deploying this change; old executable packages must be
migrated before they can be installed or opened. Backend WASM/network permissions
and device protocol security remain separate boundaries.

## Historical iframe implementation

# Plugin interface security pass — 2026-12-03

Scope: signed UI packages, browser sandbox and message bridge, server authorization,
Samsung Frame transfer boundaries, and automatic async runtime selection.

## Changes from this pass

- Global plugin pages now reject entity bindings. Previously an owned entity could
  move a global page into the entity-read authorization branch instead of requiring
  plugin-read permission.
- Service data must be an object. Nulls, arrays and strings no longer silently
  become empty requests. Both browser bridge and server bound serialized data to
  48 KiB before dispatch.
- Static/demo HTML now includes `frame-src 'self'`. Production already restricted
  iframe navigation through its parent CSP; static hosting previously depended
  solely on the child policy, whose `connect-src` does not prohibit self-navigation.
- Cached UI packages must match the current lockfile digest. The cache now has a
  32 MiB file-byte budget as well as an entry limit, avoiding retention of sixteen
  arbitrarily large packages. Larger packages are verified without retention.
- Chunked job results must keep a consistent total and stay within a 32 KiB
  encoded chunk bound before decoding, in addition to the existing 3 MiB total,
  monotonic offsets, exact lengths and UTF-8 checks.

## Verification

- Real-server integration: signed UI delivery; restricted viewers; stale digest;
  foreign service; forged entity target; malformed/oversized payloads; disabled
  plugin; sandbox HTTP headers.
- Chromium: denied parent DOM/storage access, remote and API fetches, undeclared
  actions, and iframe navigation to an external server. Navigation tested against
  the bundled static HTML policy as well as a production-equivalent parent CSP.
- Gallery desktop/mobile: list, thumbnail previews, show artwork, Art Mode,
  upload, slideshow and search; no horizontal mobile overflow.
- Job reader: changed totals, oversized chunks, overlapping offsets, invalid UTF-8.
- Frame protocol: bounded thumbnail framing, unsafe transfer ports, reply matching.
  Reviewed owner checks, exact TV targeting, upload limits, expiry, fixed configured
  transfer host, and write-only image chunks.
- Async WASM fixtures: default execution, explicit embedder denial, concurrent
  calls, event streams and their grants, call-context separation, async LAN, and
  rejection of a stable component falsely declaring the async contract.
- Saved-settings regression: the retired false async toggle cannot disable the
  default runtime. The draft contract remains distinct from stable 0.1/0.2.

Reproduce Rust checks using `cargo test -p runewatt-server --test integration
api::plugin_ui_pins`, `cargo test -p runewatt-plugin-host --test sandbox
experimental_async`, and the settings unit test
`unknown_or_invalid_saved_settings_are_dropped`. Browser job regressions are in
`web/src/plugin-ui/job-security.test.ts` and `frame-client.test.ts`.

## Follow-up passes

Four further passes covered update consent, browser message lifecycle, server request
typing, and async/Frame resource handling:

- Page consent now includes device domains, required attributes and placements.
  Widening a page's reach without adding services previously escaped fresh review.
  Reordering equivalent declarations does not prompt again. Existing approvals
  without this binding information require a one-time review on update.
- Malformed entity/placement/digest/page/plugin fields are rejected explicitly,
  rather than allowing typed accessors to silently treat them as absent.
- Closing a frame clears outstanding request timers and rejects subsequent work.
  Failed structured-clone sends release their pending slots immediately. Tests
  also check foreign initialization and replacement-channel rejection.
- Job deadlines now cover the awaited poll itself, including a poll that never
  settles. Abort interrupts stalled polls. Results assemble into one bounded
  buffer, preventing per-fragment allocation amplification from tiny replies.
- Frame upload dates are validated before removing staged image bytes. Malformed
  upload metadata can no longer discard an otherwise valid staged upload.

Results: four package UI tests, eleven frontend UI/client tests, the expanded
real-server integration test, three Frame protocol tests, and sixteen host sandbox
tests passed (one benchmark intentionally ignored). The full host suite includes
malicious-plugin containment, denied capabilities, trust-tier isolation, async
context propagation, and tampered components. Chromium isolation/navigation and
gallery desktop/mobile checks were repeated successfully.

## Remaining limits

This is a targeted review, not an independent penetration test. Browser sandboxing
restricts access but does not guarantee renderer CPU/memory isolation against a
malicious script. Physical TV behavior remains untested. Samsung's existing photo
transport can use plaintext on the local network; this pass does not change that
protocol into an encrypted one. Async support is automatic, but the supported
`0.3.0-draft` contract is still a draft, not a newly frozen stable API.
