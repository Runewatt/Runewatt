# Runewatt: ecosystem research (2026-11-25)

Scope: (1) wasmtime / component model / WASI status, (2) how plugins get found, trusted and distributed, (3) the Home Assistant API surface Runewatt has to keep, (4) prior art. Every non-obvious claim has a source link. Crate versions were checked live against the crates.io API on 2026-11-25.

---

## 1. Wasmtime and the component model today

### Versions and release cadence
- **Latest stable: wasmtime 51.0.0** (with `wasmtime-wasi` and `wasmtime-wasi-http` 51.0.0), released 2026-11-20 (crates.io API).
- **Cadence:** a new major version every month on the 20th. Every 12th release (numbers divisible by 12) is an LTS with 24 months of support. Other releases get 2 months. Security fixes go to every supported line. https://docs.wasmtime.dev/stability-release.html
- **Supported right now:** after the October 2026 Cranelift sandbox-escape CVEs (CVSS 9.9: CVE-2026-115889 on all architectures, CVE-2026-115893 on ARM64 only), only the 36, 48, 49 and 50 lines were supported. The 24.x LTS ended 2026-08-20 and got no fix. https://thehackernews.com/2026/10/two-critical-wasmtime-flaws-could-let.html
  - **Takeaway for Runewatt:** wasmtime is a library, so every embedder has to rebuild to pick up a fix. Runewatt should **track the LTS line** (48.x is the current LTS; 60 is next), or keep to the newest release with Dependabot/Renovate. Runewatt also needs a fast patch-release path of its own.
- 2026 has had a lot of advisories: Feb, Apr (found with LLM tooling), May (HIGH), Jun and Oct. https://bytecodealliance.org/articles/wasmtime-security-advisories, https://groups.google.com/a/bytecodealliance.org/g/sec-announce/c/eXaloSTXFYw
  - The sandbox is strong but not perfect. Defence in depth still matters: run as an unprivileged user, use seccomp/landlock on the server process, and keep a signed provenance trail for plugins.

### WASI 0.2 vs 0.3
- **WASI 0.3.0 was ratified on 2026-06-11.** It adds native async to the component model: `async func`, `stream<T>` and `future<T>`. `wasi:io` (pollables) is gone, and `wasi:http` is greatly simplified (`handle: async func(request) -> result<response, error-code>`). https://bytecodealliance.org/articles/WASI-0.3, https://wasi.dev/releases/wasi-p3
- **Wasmtime 46+ turns WASI 0.3 and component-model-async on by default.** Wasmtime still runs 0.2 components, so targeting 0.2 now does not rule out 0.3 later. https://component-model.bytecodealliance.org/design/migrating-to-p3.html, https://wasi.dev/releases
- Point releases continue every two months. 0.3.1 shipped 2026-08-06, and `wasip3` 0.10.0 tracks `wasi-0.3.2`. https://wasi.dev/releases, crates.io
- **Guest toolchain readiness is uneven** (https://wasi.dev/languages):

| Language | Toolchain | WASI level today |
|---|---|---|
| Rust | `wasm32-wasip2` (Tier 2, stable) + `wit-bindgen` 0.63; `wasm32-wasip3` is Tier 3/nightly; the `wasip3` crate provides 0.3 bindings | 0.2 stable, 0.3 via crate |
| JS/TS | jco + componentize-js (StarlingMonkey) | 0.2; 0.3 experimental |
| Python | componentize-py | 0.2 (async in progress) |
| Go | TinyGo `-target wasip2` / Bytecode Alliance go-modules; componentize-go demoed on 0.3 | 0.2 |
| C# | componentize-dotnet (pre-release) | 0.2 |
| C/C++ | wasi-sdk + `wasm-tools component new` | 0.2 |
| MoonBit | wit-bindgen backend | 0.2 |

  - **Takeaway:** if Runewatt wants plugin authors to be polyglot from day one, **the plugin world should be expressible in WASI 0.2 terms**: no `async func`/`stream`/`future` in the required interface. The host is async either way. Runewatt can offer an **opt-in `@0.3`-flavoured world later**, when Python, JS and Go guests support async. Alternatively, Runewatt can deliberately go Rust/JS-first on 0.3. That is a real trade-off and needs a decision.
- **Rust guest tooling:** `cargo-component` is being deprecated in favour of plain `cargo build --target wasm32-wasip2` plus the `wit-bindgen` macro (cargo-component 0.21.1 was last published 2025-03). https://component-model.bytecodealliance.org/language-support/building-a-simple-component/rust.html, https://github.com/bytecodealliance/wit-bindgen
- **Road to Component Model 1.0:** no dates. Planned items include a lazy ABI (opt-in in 0.3.x, default at 1.0), cooperative threads, optional imports, resource/function subtyping and a `map` type. P2 and P3 components will keep working through adapters. https://bytecodealliance.org/articles/the-road-to-component-model-1-0
  - Optional imports and subtyping are not available yet, and both matter for evolving a plugin API. See §4 (Zed) for how to cope.

### Host-side knobs that matter for Runewatt
- **CPU:** use `Config::epoch_interruption(true)` with a ticker thread that calls `engine.increment_epoch()`, plus a per-store `epoch_deadline_async_yield_and_update`. A misbehaving plugin then yields or traps without the cost of fuel metering (fuel is deterministic but slower). wasmCloud does it this way. https://docs.rs/crate/wasmcloud-runtime/latest/source/src/runtime.rs
- **Memory:** `StoreLimitsBuilder` / `ResourceLimiter` caps linear memory, tables and instances per store. https://docs.wasmtime.dev/api/wasmtime/trait.ResourceLimiter.html
- **Instantiation speed:** use the pooling allocator, `Linker::instantiate_pre` and AOT `Component::serialize` (cache compiled `.cwasm` by digest). https://docs.wasmtime.dev/examples-fast-instantiation.html
  - Runewatt runs dozens of long-lived plugin instances rather than per-request ones, so **on-demand allocation plus a compiled-artifact cache is enough**. Pooling is optional.
- **Outbound HTTP:** `wasmtime-wasi-http` lets the host intercept every outgoing request through `WasiHttpView::send_request`. That is the hook for enforcing a per-plugin **host allowlist**.
- **Upstream example:** wasmtime 39 added a documented plugin-system example. https://newreleases.io/project/github/bytecodealliance/wasmtime/release/v39.0.0
- **Store-per-plugin:** each plugin gets its own `Store<PluginState>` holding a capability set, a `ResourceTable`, and a `WasiCtx` with **no preopens, no env, no args, no inherited stdio** (logs go through a host interface).

---

## 2. Distribution and discovery (the "package manager" question)

### Options evaluated

| Option | Verdict | Why |
|---|---|---|
| **OCI registries (ghcr.io etc.)** | **Use for blob storage** | There is a CNCF Wasm OCI artifact layout: config `application/vnd.wasm.config.v0+json`, a single layer `application/wasm`, and a config holding `architecture: wasm`, `os: wasip2`, `layerDigests` and `component.{imports,exports,target}`. It is implemented by wkg, Spin, wasmCloud, containerd and componentize-dotnet. https://tag-runtime.cncf.io/wgs/wasm/deliverables/wasm-oci-artifact/ — ghcr.io is free for public packages, content-addressed, and supports attestations stored alongside the image (`push-to-registry`). Rust crates exist: `oci-client` 0.18, `oci-wasm` 0.6. |
| **wkg / wasm-pkg-tools** (0.16.2, Nov 2026) | **Reuse conventions, not necessarily the CLI** | It is OCI-first. Package names map to registries through `/.well-known/wasm-pkg/registry.json`. It has `wkg.lock` with digests. wasi.dev and bytecodealliance.org publish their WIT this way to ghcr. https://github.com/bytecodealliance/wasm-pkg-tools — Runewatt can publish its own WIT (`runewatt:plugin`) the same way so guest tooling fetches it with `wkg fetch`. |
| **warg / wa.dev** | **Avoid** | The warg protocol has been deprioritized "due to lack of engineering time". Packaging work moved to OCI. wa.dev is not a Bytecode Alliance project, and it is migrating away from warg. https://bytecodealliance.github.io/zulip-archive/stream/352111-warg/topic/still.20alive.3F.html, https://bytecodealliance.github.io/zulip-archive/stream/441851-SIG-Packaging/topic/Publishing.20to.20wa.2Edev.20expected.20package-docs.20version.200.html |
| **crates.io** | **Only for the SDK crate, never for plugin binaries** | The norm on crates.io is "source and only source". Shipping prebuilt artifacts is widely seen as a breach of that social contract (serde_derive precedent). https://internals.rust-lang.org/t/add-some-form-of-precompiled-artifact-support-to-cargo/22871/7 — It would also make plugins Rust-only. |
| **GitHub Releases** | **Good fallback mirror** | Immutable releases have been GA since 2025-10-28: tags and assets are locked, and every release automatically gets a signed release attestation (`gh release verify`). https://github.blog/changelog/2025-10-28-immutable-releases-are-now-generally-available/ — Caveat: release-attestation bundles reportedly lack tlog entries, which some verifiers need. https://github.com/orgs/community/discussions/178351 |
| **GitHub topic search** (`topic:runewatt-plugin`) | **For discovery only, server-side, never per-client** | The Search API allows 30 requests/min authenticated and 10/min unauthenticated, returns at most 1,000 results per query, and searches at most 4,000 repos. https://docs.github.com/en/rest/search/search — HACS shows what goes wrong when every client calls the GitHub API: unauthenticated requests get 60/hour, and fresh installs hit the limit on first start. https://hacs.xyz/faq/github_account/, https://community.home-assistant.io/t/github-rate-limit-error-hacs/229709?page=8 |
| **Curated git index repo** | **Use as the trust and metadata layer** | Proven by HACS (`hacs/default`, one JSON list per category; https://hacs.xyz/docs/publish/include), Zed (`zed-industries/extensions`: a submodule plus an `extensions.toml` entry, CI builds and publishes, one extension per PR; https://zed.dev/docs/extensions/publishing/publishing-guide) and Spin (`spin-plugins`: JSON manifests with a URL and sha256 per platform; https://github.com/spinframework/spin-plugins). |
| **Sigstore keyless + GitHub artifact attestations** | **Use for provenance** | `actions/attest-build-provenance@v3` binds the artifact digest to repo, commit, workflow and ref through a GitHub OIDC → Fulcio certificate, logged in Rekor. `gh attestation verify oci://… -R owner/repo` checks it, and `--bundle-from-oci` fetches the bundle from the registry. https://docs.github.com/en/actions/how-tos/secure-your-work/use-artifact-attestations/use-artifact-attestations, https://cli.github.com/manual/gh_attestation_verify — Rust verifiers include `sigstore-verify` 0.15.x (sigstore-rust, which supports bundle v0.3 and identity policies such as issuer `https://token.actions.githubusercontent.com` with a subject regex) and `sigstore` 0.15.1. https://docs.rs/crate/sigstore-verify, https://gitee.com/Sigstore/sigstore-rust |
| **TUF** | **Inherit, don't build** | Sigstore already distributes its trust root via TUF. A full TUF repo for the Runewatt index is overkill for v1. Signing the index itself (minisign/sigstore) plus pinning the trusted root inside the Runewatt binary gives most of the benefit. |

### Recommended design: "OCI for bytes, git index for trust, Sigstore for provenance"

**Author publishes** (target: zero manual steps after setup)
1. The repo contains `runewatt-plugin.toml` (manifest) and source, and has the GitHub topic `runewatt-plugin`.
2. Pushing tag `v1.2.3` triggers a reusable workflow, `runewatt/actions/publish-plugin@v1`, that:
   - builds the component (any language);
   - runs `runewatt-pkg validate`: checks the component's WIT world is a supported `runewatt:plugin@X.Y`, checks the manifest capabilities are a superset of what the component imports, and checks size limits;
   - packs a `.rwp`, a deterministic zip of `manifest.json`, `plugin.wasm`, `icons/`, `translations/` and `README.md` (or pushes the parts as an OCI artifact with a Runewatt-specific config media type plus the standard wasm layer);
   - `oras push`/`wkg oci push` to `ghcr.io/<owner>/<plugin>:<version>`;
   - runs `actions/attest-build-provenance` with `push-to-registry: true`.
3. To get listed, the author opens a PR to **`runewatt/index`** adding `plugins/<id>.toml` with the OCI repository, source repo, expected workflow path, category and maintainers. This happens once per plugin. Updates need no PR, because the index CI polls the registry.

**Index service** (a static site, rebuilt by a cron GitHub Action)
- For each listed plugin, it lists OCI tags, verifies each new version's attestation (repo plus workflow identity must match the index entry), extracts the manifest, and records the digest.
- It publishes **`index.json`** (signed, with an expiry timestamp to stop freeze/rollback attacks) to GitHub Pages or a CDN. Runewatt servers fetch one file, with ETag, every few hours. There are no per-user GitHub API calls, which avoids the HACS rate-limit failure mode.
- It runs a nightly **topic crawl** (`topic:runewatt-plugin`, kept within 30 req/min) to surface unlisted plugins as "community, unverified", so authors do not strictly need a PR.
- A **revocation list** in the same signed file lets the index yank compromised versions, and Runewatt disables them on the next refresh.

**User installs**
1. The UI browse page reads the cached `index.json` and shows trust tiers: *Verified* (listed, attestation matched), *Community* (crawled, attested but unreviewed), and *Sideloaded* (URL or file; big warning).
2. On **Install**, Runewatt shows a **capability consent screen** taken from the manifest ("wants: network → `api.example.com:443`; mDNS; local UDP 6053; 10 MB storage; create entities in `light`, `sensor`").
3. Runewatt pulls by **digest** (never by tag), re-verifies the digest and Sigstore bundle locally against a pinned trusted root, AOT-compiles and caches `.cwasm` by digest, then starts the plugin.
4. **Updates:** the index offers a new version. If its manifest asks for new capabilities, Runewatt asks again (like Android/Chrome extensions). Otherwise it auto-updates if the user opted in. Rollback is one click because old digests stay cached.

**Failure modes to design for:** ghcr outages (mirror to GitHub Release assets and allow offline `.rwp` sideload); index outage (keep the last good signed index until it expires, then show "stale catalog"); an author's repo compromised (attestation still proves the *workflow* built it, so pinning the workflow path in the index entry limits damage; add a revocation path); typosquatting (reviewed index IDs); air-gapped installs (`.rwp` file plus a detached bundle).

---

## 3. Home Assistant API surface to preserve

Docs moved: developer docs now redirect to `contributors.home-assistant.io`. HA core is at 2026.10.x dev (`MAJOR_VERSION 2026`, `MINOR_VERSION 10`). https://raw.githubusercontent.com/home-assistant/core/dev/homeassistant/const.py

### Data model
- **State object:** `{entity_id, state, attributes, last_changed, last_reported, last_updated, context:{id, parent_id, user_id}}`. https://contributors.home-assistant.io/core/internals/rest-api/
- **entity_id** is `<domain>.<object_id>`, with limits `MAX_LENGTH_STATE_ENTITY_ID=255`, `MAX_LENGTH_STATE_STATE=255`, `MAX_LENGTH_STATE_DOMAIN=64`, `MAX_LENGTH_EVENT_EVENT_TYPE=64`, `MAX_LENGTH_EVENT_CONTEXT_ID=36` (context ids are ULIDs). (const.py, as above)
- **Entity registry:** entities with a `unique_id` (unique per integration and platform) are registered. That gives a stable identity across restarts, user renames, area, labels, `disabled_by`, `device_id`, `config_entry_id` and `config_subentry_id`. https://developers.home-assistant.io/docs/core/integration-quality-scale/rules/entity-unique-id
- **Device registry (2026 changes):** each device now belongs to a **single config entry** (2026.8). There are new `config_entry_id` and `config_subentry_id` fields, and the old `config_entries` fields are deprecated, with removal in 2027.8. **Child devices** with `parent_device_id` arrived in 2026.9. New commands: `config/device_registry/remove`, `list_linked_devices`, `list_composite_splits`. https://contributors.home-assistant.io/blog/2026/08/19/device-registry-websocket-api-changes/ — **Runewatt should implement the new shape natively** and emit the deprecated fields only as derived compatibility values.
- **Area registry fields:** `id, name, aliases, floor_id, humidity_entity_id, icon, labels, picture` (and temperature_entity_id). https://developers.home-assistant.io/docs/area_registry_index — Floors and labels have their own registries.
- **Config entries and config flows:** these are the UI-driven setup wizards (data-entry flow with steps, forms, errors, `unique_id` dedup). Since 2025.3, creating an entry with a colliding unique_id is deprecated. https://developers.home-assistant.io/blog/2025/03/01/config-flow-unique-id/ — **This maps naturally onto a plugin export** (`config-flow.step(flow-id, user-input) -> flow-result`).
- "Services" were renamed **actions** in the UI, but the wire protocol still says `call_service` / `/api/services`.

### WebSocket API (`/api/websocket`): the most important compatibility surface
From https://contributors.home-assistant.io/core/internals/websocket-api/:
- **Auth:** server sends `auth_required{ha_version}` → client sends `auth{access_token}` → server sends `auth_ok{ha_version}` or `auth_invalid{message}` and closes.
- **Commands** carry an increasing integer `id`. Replies are `{id, type:"result", success, result}` or `{…, error:{code, message}}`. `ping` gets `pong`.
- **Error codes:** `invalid_format, not_found, not_allowed, not_supported, unauthorized, unknown_command, id_reuse, home_assistant_error, service_validation_error, template_error, timeout, unknown_error`, plus optional `translation_domain/key/placeholders`.
- **`supported_features{features:{coalesce_messages:1}}`** lets the server batch messages into JSON arrays.
- **Core commands:** `subscribe_events` (optional `event_type`; all events requires admin), `unsubscribe_events{subscription}`, **`subscribe_entities{entity_ids?}`**, `subscribe_trigger` (admin), `call_service{domain, service, service_data?, target?, return_response?}` (result includes `context` and optional `response`), `fire_event` (admin), `get_states`, `get_config`, `get_services`, `get_panels`, `validate_config`, `render_template`, `extract_from_target`, `get_services_for_target`, `entity/source`, `manifest/list|get`, `config/entity_registry/list|list_for_display|get|update|remove`, `config/device_registry/*`, `config/area_registry/list`, `auth/long_lived_access_token{client_name, lifespan}`.
- **Event message:** `{id, type:"event", event:{event_type, data:{entity_id, old_state, new_state}, origin, time_fired, context}}`.
- **`subscribe_entities` compressed format.** This is what the official frontend and most dashboards use: about 58× fewer messages than `subscribe_events` in one user's measurement. https://community.home-assistant.io/t/get-states-for-single-entity-via-websocket-api/237479
  - Keys: state `s`, attributes `a`, context `c`, last_changed `lc`, last_updated `lu` (float epoch seconds). Events: `a` = added `{entity_id: compressed}`, `c` = changed `{entity_id: {"+": {...}, "-": {"a": [removed attr keys]}}}`, `r` = removed `[entity_id]`.
  - Quirks: `lu` is omitted when equal to `lc`; in a diff, `c` is a bare id string if only the context id changed, otherwise a dict.
  - Sources: https://raw.githubusercontent.com/home-assistant/core/dev/homeassistant/components/websocket_api/messages.py and const.py.
  - **This needs byte-for-byte fidelity tests** against the `home-assistant-js-websocket` client.

### REST API (`/api/…`, `Authorization: Bearer <token>`)
`GET /api/`, `GET /api/config`, `GET /api/core/state`, `GET /api/components`, `GET|POST|DELETE /api/states[/<entity_id>]` (POST and DELETE are admin, and only set the state; they do not control the device), `GET /api/services`, `POST /api/services/<domain>/<service>[?return_response]`, `GET /api/events`, `POST /api/events/<type>` (admin), `GET /api/stream` (SSE, admin), `POST /api/template`, `GET /api/history/period/<ts>`, `GET /api/logbook/<ts>`, `GET /api/error_log`, `GET /api/camera_proxy/<id>`, `GET /api/calendars[/<id>]`, `POST /api/intent/handle`, `POST /api/conversation/process`. https://contributors.home-assistant.io/core/internals/rest-api/

### Auth and companion apps
- Auth is **OAuth2 with an IndieAuth flavour**. `client_id` is a URL, and `redirect_uri` must share its host or be declared via `<link rel="redirect_uri">` in the client page. Endpoints: `/auth/authorize`, `/auth/providers`, `/auth/login_flow` (data-entry flow: `{client_id, handler:["homeassistant",null], redirect_uri}` → steps → code), and `/auth/token` (`grant_type=authorization_code|refresh_token`, plus revoke). Long-lived tokens are created over the WS command above. https://developers.home-assistant.io/docs/auth_api, https://droso-hass.github.io/hass_doc/namespacehomeassistant_1_1components_1_1auth_1_1login__flow.html
- **Companion apps (iOS and Android) additionally need the `mobile_app` integration.** That means `POST /api/mobile_app/registrations` returning `webhook_id`, `secret` and `cloudhook_url`, a webhook endpoint `/api/webhook/<id>` (encrypted optionally with libsodium secretbox), sensor registration, location updates and push notifications. They also check `components` in `/api/config` to see that `mobile_app` is loaded. https://developers.home-assistant.io/docs/api/native-app-integration/setup
  - **Minimum surface for "the official app connects": auth flow + WS core + `mobile_app` registration/webhook + `get_panels`/frontend bits** (the app embeds the web frontend in a webview, so an unknown frontend will render whatever Runewatt serves at `/`).
- **Compatibility tiers to target:** (1) third-party dashboards and libraries (home-assistant-js-websocket, HA-compatible tablets, Node-RED's HA nodes, ESPHome-style clients) need WS core + REST + LLAT; (2) companion apps need tier 1 + OAuth flow + mobile_app; (3) the HA frontend itself is far bigger (hundreds of `config/*`, `frontend/*` and `lovelace/*` commands), so treat it as out of scope and build Runewatt's own UI.

### Why HA's plugin model hurts (the pitch)
- Custom integrations are **arbitrary Python loaded in-process with full access**. HA logs "custom integration … has not been tested by Home Assistant… might cause stability problems" for each one. https://github.com/hacs/integration/issues/4701, https://community.home-assistant.io/t/security-bulletin/268456/189
- **Real security incidents:** in January 2021, directory-traversal vulnerabilities in HACS, Dwains Dashboard, Font Awesome and other custom integrations could leak `secrets.yaml`. Core had to ship emergency mitigations (2021.1.3 and 2021.1.5). https://www.home-assistant.io/blog/2021/01/22/security-disclosure, https://www.home-assistant.io/blog/2021/01/23/security-disclosure2/
- **Upgrade breakage:** core changes such as stricter event-loop blocking detection routinely break custom integrations. https://community.home-assistant.io/t/htd-integration-broke/1023175 — HA's own HACS 2.0 announcement warns that HACS "can add custom code… which can cause issues". https://www.home-assistant.io/blog/2024/08/21/hacs-the-best-way-to-share-community-made-projects/
- **Distribution friction:** HACS depends on per-user GitHub API calls and rate limits, and requires a GitHub account. https://hacs.xyz/faq/github_account/
- Also well known, not separately sourced here: Python dependency pins conflict across integrations sharing one venv, and there is no capability model at all.
- **Runewatt's answer:** each plugin is a sandboxed component with a declared capability set, a versioned WIT contract (so a host upgrade cannot silently break a plugin built against an older supported WIT version), no shared dependency space, and signed provenance.

---

## 4. Prior art

- **Zed extensions (wasmtime + WIT).** Zed is the closest analogue and has the clearest versioning lesson. It keeps **one frozen WIT directory per API version** (`wit/since_v0.0.1 … since_v0.6.0`), runs `wasmtime::component::bindgen!` once per version, and has an `enum Extension { V060(..), V050(..), … }` that picks the linker by the extension's declared `wasm_api_version`. Older versions reuse newer host impls via bindgen's `with:` remapping. The registry is a git repo of submodules plus `extensions.toml`, and CI builds and publishes. https://zed.dev/blog/zed-decoded-extensions, https://git.secluded.site/zed/blob/v0.141.2/crates/extension/src/wasm_host/wit.rs
  - **Copy this pattern.** Wasmtime type-checks imports strictly and WIT lacks subtyping and optional imports before CM 1.0, so adding a variant case or a function is effectively a new version. Another project hit exactly this and treats WIT minor bumps as breaking for that reason. https://raw.githubusercontent.com/Yus314/kasane/master/docs/abi-versioning.md
- **Extism.** Plugins are core modules with host functions, plus a JSON manifest with `allowed_hosts`, `allowed_paths`, `memory` and `timeout_ms`. https://docs.rs/extism-manifest/1.12.0/src/extism_manifest/lib.rs.html — The manifest-declares, host-enforces capability style is good. One Extism user notes the component-model equivalent is better: **unauthorized imports simply aren't linked**, so the plugin fails to instantiate rather than failing at call time. https://docs.rs/uni-plugin-extism/2.5.0/uni_plugin_extism/struct.ExtismLoader.html — Runewatt should **link a capability's interface only if it was granted**, and stub everything else with trapping or `permission-denied` shims.
- **Envoy proxy-wasm.** This is a cautionary tale. It has a hand-rolled C-ABI, its ABI spec versions drifted and the links went dead, and it is still marked "experimental" years in. https://github.com/envoyproxy/envoy/issues/35420 — Use the component model and WIT, not a bespoke ABI.
- **Spin and wasmCloud.** Both distribute components as **OCI artifacts** on wasmtime. wasmCloud uses epoch interruption, pooling config and per-component memory limits. It also found that a host that "did too much" (NATS, lattice) became a burden, so 2.0 slims the core and makes capabilities pluggable. https://wasmcloud.website.cncfstack.com/community/2025-05-21-community-meeting/, https://docs.rs/crate/wasmcloud-runtime/latest/source/src/runtime.rs — Spin's plugin index is a JSON-manifest git repo with per-platform URL + sha256, and it got versioned-manifest naming (`name@1.4.0.json`) wrong at first. https://github.com/spinframework/spin/issues/3344
- **Lapce and Shopify Functions** were not researched in depth. Shopify Functions is known for strict fuel and instruction budgets on short-lived pure functions, which is relevant only if Runewatt adds per-event "automation script" plugins.

---

## Recommendations for Runewatt

1. **Runtime:** use wasmtime ≥ 51 and follow the LTS line (48 now, then 60) or latest-minus-one with automated bumps. Set epoch interruption plus `StoreLimits` per plugin, AOT-compile and cache by digest, use one `Store` per plugin instance, and give WASI no preopens, env or stdio.
2. **WIT strategy:** publish `runewatt:plugin@0.1.0` as a WIT package to ghcr via wkg conventions.
   - Keep the **required world 0.2-compatible** (sync exports, host-driven event loop through exported `on-event`/`on-timer` callbacks), so Rust, JS, Python, Go and C# authors can all build today.
   - Plan a `@0.2`/p3-async world later.
   - Adopt **Zed-style frozen per-version WIT plus multi-linker** from day one, and never edit a released WIT.
3. **Capabilities = linked interfaces:** split host functions into small interfaces (`entities`, `events`, `services`, `storage`, `http-client`, `tcp`/`udp` scoped by host and port, `mdns`, `serial`, `timers`, `log`). Link only what the manifest requests **and** the user approved. The HTTP allowlist is enforced in the `wasi:http` `send_request` hook.
4. **Package:** use `.rwp` (deterministic zip of manifest + component + assets) **and** the same content as an OCI artifact. Install by digest only.
5. **Discovery:** use a curated `runewatt/index` git repo plus registry polling plus a nightly topic crawl, emitting **one signed `index.json` (with expiry and a revocation list)** served from a CDN. Clients never call the GitHub API.
6. **Trust:** require GitHub (or any OIDC CI) **build-provenance attestations**. The index entry pins `repo + workflow path`. Runewatt verifies Sigstore bundles locally with `sigstore-verify`, and offers trust tiers (Verified, Community, Sideloaded) with capability-diff consent on update.
7. **HA compatibility priorities:**
   - **P0:** WS auth, `get_states`, `get_config`, `get_services`, `subscribe_events`, **`subscribe_entities` (exact compressed format)**, `call_service` (with target expansion and `return_response`), `fire_event`, ping, `coalesce_messages`, error codes; REST `/api/states|services|events|config`; long-lived tokens.
   - **P1:** OAuth/IndieAuth login flow, entity, device (2026.8+ shape), area, floor and label registry list/update commands, `render_template` (maybe a minijinja subset).
   - **P2:** `mobile_app` registration and webhooks for the companion apps.
   - Build a conformance test suite that replays recorded HA sessions.
8. **Pitch line:** "Every integration is a signed, sandboxed component with a permission prompt. Upgrading Runewatt can't break a plugin, and a plugin can't read your secrets."

### Surprises worth flagging
- WASI 0.3 is **already ratified** (June 2026) and on by default in wasmtime 46+. But Python, Go and C# guests are still 0.2-only, so an async-first WIT would shut out non-Rust/JS authors for now.
- **warg is effectively dead.** OCI won.
- Wasmtime had **multiple critical sandbox escapes in 2026** (CVSS 9.9 in October), and the LTS that many embedders pinned (24.x) got no fix. Patch velocity is a product requirement.
- HA's **device registry changed shape in 2026.8/2026.9** (single config entry per device, child devices), so clients built against older docs are already outdated.
- HA's developer docs moved to `contributors.home-assistant.io`.
