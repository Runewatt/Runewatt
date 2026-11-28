# Runewatt v0.3.0 — independent security review (v0.4 security pass)

Reviewer: independent; had not seen the code before this review. Scope: everything added in v0.3
(scoped tokens, entity filtering, OpenAPI, MCP, dashboards, dashboard themes, theme packs, web UI
changes). Earlier findings in `docs/reviews/` were not re-audited unless v0.3 touched them.
Runewatt's source tree was not modified. All proofs are in `review3/`.

## GATE VERDICT: **PASS**: no Critical or High findings open

The core of v0.3 holds up well. Default-deny is real on both transports (REST router built from
`RouteSpec`s plus `enforce`, WS `CommandTable`). `call_api` goes back through the same
enforcement layer with the same bearer. Minting can't escalate scope, expiry, admin or "never".
The `get_states` / `subscribe_entities` / history / registry / `find_entities` / dashboard
filters are consistent, and the theme compiler emits nothing but validated hex, numbers and
fixed font stacks under a strict CSP.

There are **5 Medium** and **9 Low** findings. Each Medium is a gap between what a scope or
safeguard promises and what it actually allows.

| # | Sev | Finding | Proof |
|---|---|---|---|
| M1 | Medium | `call_service` events leak unreadable targets and service data (e.g. unlock codes) when the call targets by `area_id`/`device_id` | `call_service_event_leaks_unreadable_targets_via_area_id` |
| M2 | Medium | `plugins:read` (labelled "low risk", callable over REST and MCP) returns every plugin's full config, including `format: password` fields | `plugins_read_sees_config_and_plugins_manage_grants_beyond_own_scopes` |
| M3 | Medium | `plugins:manage` grants plugins capabilities the token doesn't hold. The "never beyond your own scopes" rule has a side door | same test |
| M4 | Medium | Dashboard actions: the `data` object can carry `area_id`/`device_id`, which widens the call past the declared and confirmed targets. The sensitive-service denylist also misses equivalent services. Together: a stored-action confused deputy | `v03_dashboards.rs` (3 tests) |
| M5 | Medium | MCP accepts unbounded JSON-RPC batches. 93 KiB of request produced a 157 MiB response, held in memory (about 1.7 GiB per 1 MiB request) | `mcp_batch_amplification`, `mcp_batch_amplification_large_house` |
| L1 | Low | MCP audit log injection: newlines in `operation_id` go into the `runewatt::audit` line unescaped | `mcp_audit_log_injection` |
| L2 | Low | Revoking a token doesn't revoke the tokens it minted, and records have no parent link | `revoking_a_token_does_not_revoke_tokens_it_minted` |
| L3 | Low | A `dashboards:write` token without `states:read:*` can't `save`, but can `delete` the owner's dashboards and overwrite user themes. `import` stores themes before it refuses the dashboard | `limited_dashboard_writer_can_delete_…` |
| L4 | Low | Every `themes/list` / `templates/list` / `asset` / `themes/save` call re-reads, re-parses and re-verifies every theme pack from disk (about 80× the cost of a ping with two small packs) | `theme_list_reverifies_packs_on_every_call` |
| L5 | Low | The Rust and TS validators disagree: U+FEFF titles and names, `16.0`/`8e0` integers, colours with a trailing BOM | `v03_diff.rs` + `ts/run.mjs` |
| L6 | Low | Area registry is unfiltered for every `states:read` token. Area and device targets act as a membership oracle | review |
| L7 | Low | `ButtonRowCard` trusts the stored `confirm` flag. There is no client-side `isSensitiveService` check as a second line of defence | review |
| L8 | Low | MCP session table: any `mcp` token can churn it (1024 cap, evicts the oldest quarter, `initialize` allowed inside batches) | review |
| L9 | Low | Image pipeline: `resize()` intermediates aren't covered by `image::Limits` (about 125 MB f32 buffer for a 4096² input) | review |

---

## Medium

### M1. `call_service` events leak unreadable targets and their data

`crates/runewatt-api/src/ws.rs:730` (`event_visible`)

`event_visible` hides an event only if `data.entity_id` or `data.service_data.entity_id` names an
unreadable entity. A `call_service` whose targets come through `area_id` / `device_id` (both are
first-class target keys, `service.rs:132`) carries no `entity_id`, so the event goes to every
subscriber. That includes tokens that can't read any of the targets.

**Scenario.** A token holds `states:read:light.*` and `events:subscribe:call_service`, for
example an agent that watches light activity. The owner runs "unlock everything in the porch
area" with `{code: 4711}`. The token receives
`{"domain":"lock","service":"unlock","service_data":{"code":"4711","area_id":"living_room"}}`.
`docs/api.md` promises unreadable entities are "dropped from event streams (including … `call_service`
events that name it)".

**Proof.** The test passes and prints the event with the code.

**Fix.** For `call_service` events, resolve targets the same way the call does: run
`runewatt.services.resolve_targets(domain, service_data)` once when the event is fired, keep the
resolved ids next to the event, and require every one of them to be readable. Fail closed if
`area_id`, `device_id`, `floor_id` or `label_id` is present and can't be resolved. Also consider
stripping `SECRET_KEYS` (`code`, …) from `call_service` payloads for anyone without `admin`.

### M2. `plugins:read` discloses plugin configuration, secrets included

`crates/runewatt-server/src/plugins/mod.rs:800` (`installed_json`: `v["config"] = …`), reached by
WS `runewatt/plugins/list` and REST `GET /api/runewatt/plugins`, which MCP `call_api` can call.

Before v0.3 this listing was admin-only. It now needs `plugins:read`, which the catalog calls
"See plugins: installed plugins, their status and permissions" with risk **low**. The config
schema has a `password` format (`config_schema.rs:42`) for exactly the API keys and broker
passwords integrations hold.

**Proof.** A `plugins:read`-only token gets the thermostat's full config over REST.

**Fix.** Send `config` only to `plugins:manage` (or admin). Otherwise replace every value whose
schema property is `format: password` (or `writeOnly`) with a "set" marker.

### M3. `plugins:manage` grants plugins capabilities beyond the token's own scopes

`crates/runewatt-server/src/plugins/mod.rs:1172-1187` (`install`, `set_grants`, `set_config`)

A token holding nothing but `plugins:manage` can install any catalog package and approve any
capability it requests (`entities:read:*`, `services:call:*`, `events:subscribe:*`,
`network:http`). It can also `set_grants` on installed plugins and `set_config` them, for
example pointing a bridge plugin at an attacker-chosen host. That is admin-equivalent through a
plugin. It contradicts the contract's central rule ("a token can never mint scopes it doesn't
hold"), and the rule is only enforced for tokens.

**Proof.** A `plugins:manage`-only token (whose own `get_states` is refused) grants the
thermostat `entities:read:sensor.*` and `events:subscribe:state_changed` (the latter is High risk).

**Fix.** Either make plugin installs, grants and config admin-only, as in v0.2, or require that
the token's scopes cover each approved capability:
- `entities:read:X` needs `states:read:X`;
- `services:call:D` needs `services:call:D`;
- `events:*` needs the matching scope;
- `network:http` and config changes need admin.

At the least, describe `plugins:manage` as "equivalent to admin" in the catalog.

### M4. Dashboard actions: target smuggling through `data`, and an incomplete sensitive list

- `crates/runewatt-pkg/src/dashboard.rs:228-252`: `action.data` accepts any `[a-z0-9_]` key, so
  `area_id` and `device_id` pass (and `floor_id` / `label_id` are accepted, then fail at call time).
- The WS server merges `service_data` and `target` (`service.rs:248`), so the call reaches every
  enabled entity in that area or device. The target check states "actions must name the entities
  they act on (no 'all', areas or devices)", but it covers `target` only.
- The confirmation sheet (`ConfirmActionSheet.vue`) lists only `target.entity_id`, never `data`.
  `filter_for` / `card_entities` (`dashboards.rs`) also look only at `target`, and theme-pack
  consent shows only service names.
- `SENSITIVE_SERVICES` (`dashboard.rs:27`, mirrored in `model.ts:19`) is a denylist that misses
  `cover.set_cover_position`, `valve.set_valve_position`, `button.press`, `switch.*` and so on.
  A button can open the garage door with one tap and no confirmation.

**Stored-action confused deputy.** A token with `dashboards:write` and `states:read:*` holds no
`services:call` scope. It saves a dashboard with a button labelled "Kitchen light" that calls:
- `cover.set_cover_position {position:100}` on `cover.garage_door`, which needs no confirmation; or
- `lock.unlock` with `confirm:true` on `lock.front_door` plus `data.area_id: "garage"`. The sheet
  says "This calls lock.unlock on Front door", but the call also unlocks the garage.

The admin taps the button, and the call runs with the admin's token.

**Proof.** `action_data_can_smuggle_area_and_device_targets` and
`sensitive_denylist_misses_equivalents` (the validator accepts both), and
`merged_data_area_id_widens_resolved_targets`: `{entity_id:[lock.front_door]} + data.area_id`
resolves to `[lock.front_door, lock.side_door]`.

**Fix.**
- Reject the `TARGET_KEYS` (`entity_id`, `device_id`, `area_id`, `floor_id`, `label_id`) inside
  `action.data`, in both Rust and TS.
- Classify sensitivity by **domain** (`lock`, `alarm_control_panel`, `cover`, `valve`, `siren`,
  `camera`, `button`, plus anything whose target is in those domains) rather than by service
  name. Or require confirmation for every action that comes from a dashboard the current user
  didn't author.
- Show `data` on the confirmation sheet.
- Optionally run dashboard actions with the narrower of the viewer's and the author's scopes.

### M5. MCP batch amplification (memory and CPU DoS by any `mcp` token)

`crates/runewatt-api/src/mcp.rs:155` (`Value::Array(batch)`)

A batch has no limit on the number of entries. All results are built into one `Vec` and
serialized once at the end. Each `call_api` result is capped at 128 KiB, but it is stored twice
(the `content[0].text` string and `structuredContent`). Each call also rebuilds the whole router
and re-enters it.

**Proof.** With 1,500 entities, a 93 KiB request (800 × `get_states`) produced a **157 MiB**
response after 50 s of CPU (1,723×). At that ratio a 1 MiB request comes to about 1.7 GiB, and
several concurrent requests will OOM a Raspberry Pi. A token with only `mcp` and
`states:read:*` is enough. Repeating `initialize` inside a batch also churns the session table (L8).

**Fix.** Reject batches: JSON-RPC batching was removed from MCP in 2025-06-18, which is the
default protocol here. If batches stay, cap them at about 16 entries and cap the total output.
Put `structuredContent` and `content` within one budget, build the `call_api` router once in
`AppState`, and add a per-token concurrency or rate limit on `/api/mcp`.

## Low

- **L1. MCP audit log injection.** `mcp.rs:302` logs `operation = %op` with the agent's
  `operation_id` unvalidated. tracing-subscriber 0.3.23 escapes ANSI but not `\n`, so a single
  call writes a forged line, for example `… INFO runewatt::audit: token created actor=Owner token=tok_FAKE
  scopes=admin`. Proved by the test. Fix: log only operation_ids that exist (or `{:?}`-escape),
  log fields with `?` (Debug), or use a JSON formatter for `runewatt::audit`.
- **L2. No revocation cascade.** `auth.rs:469`. A stolen `tokens:manage` token can mint
  children (up to the parent's expiry). Revoking the stolen token leaves them working, and
  `TokenRecord` has no `parent_id`, so the owner can't find them except through audit logs.
  Fix: store `parent_id` and revoke descendants (or offer to). Show "created by token X" in the UI.
- **L3. Dashboard write asymmetry.** `dashboards.rs:274`, `:304`, `:379`. `save` requires
  `states:read:*` "so a filtered view can't overwrite the owner's dashboard". `delete`,
  `themes/save` and `themes/delete` don't, and `import` persists the themes before
  `save()` refuses. Fix: apply the same rule to `delete` and to themes used by dashboards, and
  validate and authorize everything in `import` before writing anything.
- **L4. Theme packs re-verified on every call.** `plugins/mod.rs:440` (`theme_packages`), called
  from `refresh_packs` (`dashboards.rs:134`) on each themes, templates, asset or theme-save
  request. Each call loads the trust store, reads every pack, sniffs image headers and verifies
  the signature. It costs about 4.5 ms per call with two small packs, and scales with pack size,
  for a low-risk `dashboards:read` token. Fix: cache by lockfile mtime and installed digests,
  and invalidate on install or uninstall.
- **L5. Rust and TS validators disagree** (6 of 38 differential cases):
  - The server accepts a title or name of `"﻿"`, which JS `trim()` strips and Rust doesn't.
    The owner then can't re-save it from the UI.
  - The UI accepts `16.0` / `8e0` integers and colours with a trailing BOM, which the server
    rejects.

  Impact is limited to save failures or a view falling back, because both sides emit only
  normalized hex. Fix: use one whitespace definition (ASCII only, or explicitly treat U+FEFF as
  whitespace), and in Rust accept an integral `f64` for ints or make TS require `Number.isSafeInteger`
  on parsed text.
- **L6. Area names are unfiltered; area and device targets act as oracles.**
  `ws.rs:770` returns every area to any `states:read` token. In `check_service_call`, an
  `area_id` target that contains an unreadable entity answers `unauthorized`, while an empty area
  succeeds, so a token learns which rooms hold devices it can't see. Accepted by design (it's
  documented), but worth listing. Fix: filter areas to those with readable entities, unless the
  token has `registry:read`.
- **L7.** `web/src/dashboards/cards/ButtonRowCard.vue:18` confirms only if `a.confirm`. The server
  enforces this at save, but the UI should also require confirmation when
  `isSensitiveService(a.service)` (and, after M4, by domain).
- **L8. MCP sessions.** `mcp.rs:50`: 1024 global sessions, oldest quarter evicted. Any `mcp`
  token can evict other agents' sessions. Fix: per-token cap.
- **L9. Image pipeline.** `theme_pack.rs:120`: the `resize` Triangle filter allocates an f32
  intermediate of width × new height (about 125 MB for 4096 × 4096) that `Limits::max_alloc`
  doesn't cover. Images are decoded in sequence and only by installed (signed) packs. Fix:
  `thumbnail()` / `fast_image_resize`, or a lower `MAX_IMAGE_DIM`.

## Checked and found sound (no finding)

- **Tokens**
  - Format, 256-bit entropy, stored as SHA-256 only, file mode 0600, 512-byte cap.
  - `covers()` is exact for trailing-only globs (`light*` doesn't cover `lightning.x`).
  - `mint` refuses broader scopes, admin from a non-admin, "never" from a non-admin, and any
    child that would outlive its parent.
  - `principal_of` strips `admin` for non-admin users.
  - `hth_` legacy tokens map to admin only for admin users.
  - `auth/long_lived_access_token` copies scopes, caps at 365 days, and needs `tokens:manage`.
  - Revocation closes WS sessions immediately; expiry and CLI changes take at most 10 s.
  - MCP re-authenticates on every call.
- **Default deny**
  - REST: undeclared routes give 403; unknown paths go to the authenticated catch-all;
    HEAD maps to GET.
  - WS: undeclared commands give `unknown_command`, and dispatch uses the declaring extension's index.
- **Entity filtering**
  - `get_states`, `subscribe_entities`, `state_changed` / `state_reported`, history (WS and
    REST), entity registry list/get/list_for_display, devices, `changed_states`, MCP
    `find_entities`, dashboards (`filter_for`).
  - Direct reads of unreadable entities return the same 404 as a missing entity, and explicit
    targets are refused by `can_read_entity` whether they exist or not, so there is no
    existence oracle.
  - Targets are resolved by the same function, on the same merged data, as the real call.
- **MCP**
  - `call_api` builds paths from the declared template and percent-encodes them; there is no
    dot-segment normalization, and enforcement is per route anyway.
  - Hidden and `not_for_agents` routes (`/api/mcp`, `/api/websocket`, `openapi.json`,
    catch-alls) are not callable.
  - Notifications are never executed.
  - Sessions are bound to their token.
  - Parse errors are handled; the 1 MiB request cap is enforced before parsing.
- **OpenAPI**: requires a token, documents only declared non-hidden routes, and exposes nothing
  internal beyond the version string.
- **Dashboards**
  - Storage caps: 256 KiB each, 50 dashboards, 100 themes, 8 themes per import.
  - Theme refs are validated.
  - Stored files are re-validated on load.
  - The value-text subset has no expression evaluation and is rendered as text.
  - Pack templates list their actions at consent.
- **Themes and web**
  - No `v-html`, `innerHTML` or `eval` in `web/src`.
  - Every style binding goes through CSSOM (no declaration breakout), and `compileTheme`
    re-normalizes and gates every value (`safeValue`).
  - `url()` is only `blob:` for images Runewatt re-encoded; asset blobs are typed only as
    png/jpeg.
  - Sheets are teleported to `<body>` and pinned to the app theme.
  - CSP is unchanged and strict (`script-src 'self'`, `connect-src 'self'`, `img-src 'self'
    data: blob:`).
  - No new unauthenticated endpoint.
  - The image card takes only same-origin, `blob:` or `data:image` sources.
  - The token is still kept in localStorage, which was accepted in v0.1 L8.
- **Image pipeline**: magic sniff matched to the extension; SVG and XML refused; 4096 px header
  check before decoding; `max_alloc` 96 MiB (which rejects 16-bit RGBA at 4096²); full decode
  and re-encode removes polyglot payloads, EXIF and extra animation frames; CMYK and 16-bit
  images are converted; output is capped at 3 MiB.

## Artifacts

- `review3/poc/`: a scratch crate with path dependencies on the Runewatt crates. Build with
  `CARGO_TARGET_DIR=/home/claude/runewatt/target cargo test -- --nocapture`. Every test asserts the
  vulnerable behaviour, so a pass means the finding reproduced; flip the assertions once fixed.
  - `tests/v03_review.rs`: M1, M5, L1, L2, L3
  - `tests/v03_plugins.rs`: M2, M3, L4
  - `tests/v03_dashboards.rs`: M4
  - `tests/v03_diff.rs`: L5, with `review3/ts/` (`entry.ts` is bundled with esbuild, then
    `node run.mjs` writes `ts_results.json`)
- `review3/poc-output.txt`: output of the full run (12 tests, all pass, so all findings reproduced).
