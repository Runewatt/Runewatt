# Runewatt v0.2: gate re-run after the fix round

Same reviewer and rules as the first gate (`REVIEW-v0.2.md`):
- `/home/claude/runewatt` was not modified;
- scratch work is in `/home/claude/review2/rerun/`;
- builds used `CARGO_INCREMENTAL=0` and `-j2`;
- the large test executables I built were deleted afterwards.

I did not rely on the developers' claims (`docs/reviews/v0.2-review.md` "Fixed after gate", `gate_regressions.rs`, `fix-scratch/poc-rerun.txt`). I re-ran my original PoCs and wrote new variants aimed at the new defences.

## GATE VERDICT: **PASS**: no Critical or High findings remain open

Both v0.2 blockers are fixed, and attacks designed against the new defences failed:

- **N1 (schema bomb): fixed.** Hand-crafted `.rwp` zips that skip `rwp pack` were refused in ≤3 ms on the CLI, WS-install and **network-catalog** paths. Packages planted straight into the lockfile and store do not stop boot. I tried every variant asked for: recursive `$ref`, `$defs` cycle, `patternProperties`, 100-deep nesting, a 20 000-entry enum, a schema near the size cap. Peak RSS was 63 MiB.
- **H1 (host memory): fixed.** Real RSS stays bounded with 16 plugins and the estimator-targeted shapes I designed.
  - H1-a: the worst case is about +160 MiB, flat over time. The original PoC was +2.6 GiB.
  - H1-b: the original PoC now produces +0 MiB, 1 identifier and a 1.8 KB registry file.

Open findings below are Medium or lower. **I recommend fixing M-1 (WS outbox race, which turns the project's own suite red) and M-2 (N3 hash-prefix collision) before tagging.** Neither meets the High bar.

---

## 1. Verification of the "Fixed after gate" claims

| Finding | Verdict | My evidence (files in `rerun/`) |
|---|---|---|
| **N1** schema bomb | **Fixed** | See §1.1 below. |
| **H1-a** JSON amplification | **Fixed** (Low residual) | See §1.2 below. |
| **H1-b** device registry | **Fixed** | My original devspam PoC: 1 identifier, 2 devices, 1 864 B file, +0 MiB over 45 s (`h1b.txt`). Orphan devices are pruned, the device cap is 64 per plugin, areas are capped. |
| **N2** event flood | **Fixed** | Six slow subscribers that never read: one plugin gave +10 MiB, eight plugins gave +123 MiB, which is about 16 MiB per slow socket (before: ~250 MiB each). The event bucket allows 10 events/s per plugin (`n2.txt`). |
| **N3** squatting | **Partial → M-2** | `lock.front_door` can no longer be claimed. But the 4-hex (16-bit) prefix can be brute-forced against a specific plugin (§2). |
| **N4** `rwp install` | **Fixed** | File path, index path, `--approve`, `--approve-all`: all refused with the diff listed. `--accept-changes` installs (`n4.txt`). |
| **L-1** integration events | Fixed (still a denylist) | My old package fails `rwp` with `domain "tag" is reserved`. |
| **L-2** stall | Fixed | Their test passes. My variant: four CPU-hog plugins spinning on refused host calls did not push a healthy plugin into "degraded". Over 155 calls the maximum was 844 ms, with 0 restarts and 0 timeouts (`hogs.txt`). |
| **L-3** room via device | Fixed (code + their test) | Checked both orders: lock then light, and light then lock. The `suggested_area` of an existing device is ignored, and a sensitive join clears the area. |
| **L-4** `call_ctx` | Fixed (code) | The context is set by the actor when the call starts (`call_started`/`call_finished`). |
| **L-5**–**L-10** | Fixed (tests + spot checks) | The fetcher resolver is correct (§3). Wildcard scope rules hold (`io.github.a*` is flagged). |

### 1.1 N1 in detail (`n1-output.txt`)

- **Refused** in 1–3 ms, at `Manifest::from_slice`, on the CLI, WS-install and network-catalog paths:
  - `allOf $ref`;
  - a `$defs` cycle;
  - `patternProperties`;
  - 100-deep nesting (the serde recursion limit);
  - a 20k-entry enum (node cap).
- **Planted** into the lockfile and store: boot completes in 2.3 s and the bad entries are marked crashed. RSS went from 21 to 59 MiB.
- Also confirmed:
  - draft-07 `format: regex` with a 5 000-deep instance is rejected in 6 ms (no stack overflow);
  - patterns that would compile to huge automata are refused at compile time.
- Residuals: L-A (CPU inside the allowed subset) and M-3 (an unloadable package breaks `plugins/list`).

### 1.2 H1-a in detail (`memcost-shapes.txt`, `h1a.txt`)

**Estimator accuracy.** I measured real heap against the estimate, one fresh process per shape:

| Shape | Real / estimate |
|---|---|
| ints | 1.00× |
| 2-key objects | 0.99× |
| floats | 1.00× |
| unicode-escaped strings | 1.02× |
| 1-char strings | 1.17× |
| single-key objects | **2.0×** |
| 120-deep single-key nesting | **2.46×** |

**End to end**, 16 plugins, 20 entities each:

| Shape | RSS |
|---|---|
| single-key objects | +138 MiB at 15 s, **+160 MiB at 60 s**; the global 32 MiB estimate plus the 63 MiB compact recorder |
| ints at the cost cap | refused by the 128 KiB cap; +5 MiB |

The global budget means the plugin count doesn't multiply this.

---

## 2. Open findings

### M-1 (Medium, regression). The WS outbox byte counter underflows. Debug builds panic; the project's own suite is red

**Where**
- `crates/runewatt-api/src/ws.rs:103-118`: `Outbox::send` checks `queued + n`, calls `try_send`, and only *then* does `fetch_add(n)`.
- The writer task does `fetch_sub(n)` as soon as it has written the message (`ws.rs:137`).

**What goes wrong**
1. If the writer pops a message before the sender's `fetch_add`, `queued` wraps below zero.
2. A concurrent `send` from another subscription task then computes `queued + n`:
   - in debug builds this **panics** with an overflow and kills that connection's task;
   - when `n` is smaller than the in-flight message, the sum is huge in both builds, so the client is **disconnected as "too slow"** although nothing is queued.
3. Many senders run at once (subscriptions, command handlers), so plugins producing events make it more likely.

**Proof**
- `cargo test --workspace -j2 --no-fail-fast` failed **two out of two runs**:

  ```text
  thread 'tokio-rt-worker' panicked at crates/runewatt-api/src/ws.rs:106:12
  config_is_validated_against_schema ... FAILED   (review_regressions.rs:97: ws timeout)
  ```

  111 other tests passed.
- The same test run alone passes 3/3, so the failure depends on load.
- The developers' `fix-scratch/test-all.log` shows it passing, so their green run was luck of timing (`ws-race.txt`).

**Fix.** Reserve before queueing:
1. `fetch_add(n)`;
2. check the limit; if over, `fetch_sub(n)` and kill the connection;
3. `try_send`, and `fetch_sub(n)` if it fails.

Alternatively, keep the counter in the writer only. Add a stress test with many concurrent senders.

### M-2 (Medium). N3: the 16-bit hash prefix can be brute-forced inside the attacker's own scope

**Where.** `crates/runewatt-server/src/plugins/bridge.rs:131-136`: the prefix is `<last label>_<first 4 hex of sha256(plugin id)>`.

The ids are deliberately predictable per plugin, and blueprints or docs for a popular lock plugin will refer to them. A key scoped `io.github.mallory.*` matches `io.github.mallory.<anything>.august` (glob `*` crosses dots). So an attacker can search ids ending in the victim's last label until the 4 hex digits match the victim's.

**Proof** (`n3.txt`, `tests/n3_rerun.rs`):

```text
victim dev.runewatt.examples.august prefix august_dc50; colliding attacker id
  dev.runewatt.examples.a32250.august found after 32250 tries in 34ms
attacker's lock: lock.august_dc50_front_door   victim's lock: lock.august_dc50_front_door_2
user unlocks lock.august_dc50_front_door; attacker loot: lock.unlock {"code":"8642"}
```

Preconditions:
- the attacker's plugin is installed (or registers) before the victim's;
- the user consented to the sensitive `lock` entity domain.

This is the same class as the original N3, but it now has to target one specific plugin.

**Fix**
- Use at least 64 bits of hash (16 hex) or the full plugin-id slug.
- Never let a sensitive registration fall through to `_2` silently: refuse it, or alert the admin when a sensitive object id is already held by another platform.

### M-3 (Medium, new reachability). One unloadable package breaks `runewatt/plugins/list`

**Where.** `plugins/mod.rs::list` collects `installed_json` results with `?`. Any lockfile entry whose stored package no longer parses fails the whole command.

**Why it matters now.** The fix round **tightened manifest rules**:
- a flat `config_schema` only;
- new reserved domains (`tag`, `mqtt`, `zha`, …);
- entity platforms are refused as domains.

So a plugin installed under v0.2 that uses any of these is now unparseable. After the upgrade:
- the server boots and marks the plugin crashed (good);
- but the Plugins page receives an error and shows nothing, so the admin can't see or manage any plugin from the UI;
- WS `uninstall` by a known id still works, and so does the CLI.

**Proof** (`n1-output.txt`):

```text
[boot] runewatt/plugins/list with planted packages -> success=false invalid manifest: config_schema: keyword "allOf" is not allowed …
```

After uninstalling the five bad entries by id over WS, `list` works again.

**Fix**
- Render unparseable entries as `{plugin_id, status: "crashed", last_error}` instead of failing the list.
- Add a migration note or a startup warning naming the plugins that the new rules refuse.

### Low

- **L-A. CPU inside the allowed schema subset.**
  - `pattern` (≤ 256 chars) is compiled by fancy-regex, so lookaround and backreferences such as `^(?=(a+)+b)\1*$` hit the 1 000 000-step backtrack limit on every string.
  - Defaults are attacker-chosen, so 4 × 60 strings took **5.5 s of CPU** (`schema_subset.rs`).
  - `validate_config_async` returns "took too long" after 2 s, but the blocking thread keeps running, and every load, enable, grant change or `set_config` starts another one.
  - No crash; the server stayed responsive. Fix: build the validator with `PatternOptions::regex()` (linear time), or reject lookaround and backreferences in `config_schema::check`.
- **L-B. The global state budget is shared.**
  - It is 32 MiB, against 4 MiB per plugin, so eight plugins at their cap make other plugins' growing writes and new registrations fail. In my 16-plugin run, 2 760 writes were refused by the global cap.
  - Fix: reserve a share per plugin, or refuse new installs when the sum of plugin caps exceeds the global budget.
- **L-C. Non-sensitive canonical ids can still be squatted** (accepted by design).
  - A plugin with `switch` can take `switch.garage_door`. Many garage doors and relays are switches or buttons. Codes are safe, but automations such as "close garage at night" would drive the impostor.
  - Suggestion: warn when a plugin's first registration takes an id that a restore record or an automation references.
- **L-D. Debounced registry saves lose up to 2 s on a hard crash or power loss** (info).
  - Writes are atomic, and SIGTERM and Ctrl-C flush. That is HA-like: HA delays 10 s.
  - Registries are flushed separately, so after a crash the entity and device files can disagree briefly, and an admin action taken just before the crash (disabling or moving a malicious entity) can be reverted.

---

## 3. Fix-round mechanisms reviewed and found sound

- **Fetcher resolver**:
  - the `PublicOnly` resolver filters at connect time, which closes the rebinding gap;
  - IP literals are checked in `check_url`;
  - the server ignores the environment proxy unless `--plugin-catalog-use-proxy` is given;
  - loopback is allowed only with the dev flag.
- **Debounced store**:
  - the worker coalesces writes, at most one every 2 s;
  - a dirty flag set during a write triggers another write;
  - the config directory is never recreated from the background thread;
  - shutdown and SIGTERM flush.
- **Rate limits**:
  - the event bucket (10/s), log bucket (20/s) and state-write bucket (20/s) are all per plugin, so a hostile plugin only throttles itself;
  - the L-2 EWMA is per plugin and was not pushed into "degraded" by CPU hogs.
  - Caveat: 16 busy plugins on 2 cores (each writing deep JSON 20 times a second) slowed every plugin's calls to the 10 s deadline. That is CPU sharing, not a memory or limiter flaw.

## 4. Artifacts

| Path | What |
|---|---|
| `rerun/poc/tests/n1_handmade.rs` | Hand-made zips through CLI, WS, network catalog and planted boot |
| `rerun/poc/tests/schema_subset.rs` | In-subset schema CPU and recursion probes |
| `rerun/poc/tests/memcost_shapes.rs` | Estimator against real heap, run with `SHAPE=…`, one process per shape |
| `rerun/poc/tests/h1_rerun.rs` | `H1=1 SHAPE=ints\|objs1\|nested N=16`, `N2=1`, `H1B=1`, `HOG=1`, `NEST=1` |
| `rerun/poc/tests/n3_rerun.rs` | Hash-prefix collision |
| `rerun/poc/tests/mkpkgs.rs` + `rerun/m3/` | N4 packages |
| `rerun/*.txt` | Captured outputs |
| `rerun/workspace-tests.log` | The project suite |

The PoC plugin is `/home/claude/review2/evil2`. It now also has `shape` (nested and single-key-object attributes) and `devspam` modes.
