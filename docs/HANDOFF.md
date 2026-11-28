
## Distribution workstream (v0.2) → server wiring requests

Owner of these requests: distribution (runewatt-pkg). All APIs below are in `runewatt_pkg` and tested there.
Nothing here edits the server; the hardening/integration owner wires it.

### 1. Must-do (closes v0.1 review findings)

- **M3 re-consent: use plan/commit everywhere the server installs.** Replace
  `install_bytes` / `install_from_index` in `crates/runewatt-server/src/plugins/mod.rs` (WS
  `runewatt/plugins/install`, CLI `plugin install`) with:
  ```rust
  let plan = installer.plan(bytes, Some(source), Some((&index, &id, version_entry)))?; // or None for files
  // plan.kind: Fresh | Upgrade{from} | Downgrade{from} | Reinstall | Replace
  // plan.consent_diff: Option<ConsentDiff> (serde; show it in the UI, see `summary()`, `max_risk()`)
  installer.commit(plan, CommitOptions { approval: Approval::Grants(user_grants) /* or KeepExisting */, allow_downgrade: false })?;
  ```
  Map the new errors in `pkg_err`: `Error::NeedsConsent { id, diff }` → WS error with `diff` as data
  (e.g. code `not_allowed`, `translation_placeholders` / extra field); `Error::Downgrade`, `Error::Revoked`,
  `Error::IndexStale`, `Error::Fetch`, `Error::Provenance`. Consider a WS command
  `runewatt/plugins/plan {ref}` that returns `{kind, manifest, consent_diff, tier, provenance}` before install.
- **L6 trust add:** replace the hand-written file write in `cli_trust_add` with
  `TrustStore::write_key(trust_dir, &key, allow_wildcard)` (derives file name from recomputed key id,
  refuses `*` scopes unless an explicit `--allow-wildcard`). `TrustStore::load_dir` now fails closed if any key's
  id doesn't match its public key.
- **L4 badges:** stop showing `manifest.authors[0]` / `manifest.repository` as publisher. Use
  `TrustTier::assess(&verification, provenance.as_ref(), listed_in_signed_index)` and `tier.label(..)`.
  "Verified build" is only `TrustTier::Verified` (needs a `ProvenanceInfo`). ed25519 = "Signed by <key name>".
  Recompute from the *current* trust store at list time rather than `LockEntry.signed_by`.
- **L5:** already enforced inside `install_from_index` / `plan(.., Some((index, id, v)))`. Don't bypass with
  `install_bytes(.., Some(v), ..)` for index installs.
- **H2 / M2 data:** `Manifest.entity_domains`, `Manifest::allows_entity_domain`, `Manifest::sensitive_entity_domains`,
  `Manifest::allows_own_event(event)` (own-domain events, never core), `runewatt_pkg::is_core_event`,
  `manifest::{RESERVED_DOMAINS, KNOWN_ENTITY_DOMAINS, SENSITIVE_ENTITY_DOMAINS}`, `Capability::risk()` →
  `Risk::{Low, Review, High}` (`events:subscribe:state_changed` and `call_service` are High). The examples'
  `plugins/dist/*.rwp` are stale (no `entity_domains`) → rerun `plugins/build.sh` (still compatible:
  legacy `rwp index <pkgs> -o` form kept; `keygen` now requires `--scope`, which build.sh passes).

### 2. Network catalog (new)

- Fetch: `runewatt_pkg::net::NetFetcher::new(NetConfig { file_base, .. })?` then
  `fetcher.fetch(&source).await` (async; https + OCI-by-digest + file). Don't use `BlockingFetcher` inside tokio.
  `NetFetcher` installs the ring rustls provider if none is installed.
- Index refresh (every few hours + on demand):
  ```rust
  let cache = IndexCache::new(config_dir.join("plugins/index-cache"), "community");
  let fetched = async { Ok::<_, String>((fetcher.fetch_https(URL, 16<<20).await.map_err(|e| e.to_string())?,
                                         fetcher.fetch_https(&format!("{URL}.sig"), 1<<16).await.ok())) }.await;
  let out = cache.refresh(fetched, &index_trust, unix_now(), IndexPolicy::STRICT)?; // out.fresh / out.fallback_reason
  let revoked = installer.apply_revocations(&out.index.index)?; // then stop/unload those plugins
  ```
  Index trust = a TrustStore dir with keys scoped `index:<name>` (separate from plugin keys is cleaner).
  Surface `IndexStale` in the UI as "stale catalog". Keep the existing local `--plugin-index` path for dev
  using `IndexPolicy::DEV`.
- Provenance at install/list time, when the index entry has `provenance: Some(policy)`:
  `runewatt_pkg::provenance::verify_package(&pkg, Some(&package_sha256), external_bundle, &policy)` →
  `ProvenanceInfo {repository, commit, workflow, git_ref, log_index, integrated_time, runner_environment, run_url}`.
  Verified once at install; store in the lockfile or recompute (it's offline and fast).
- `Installer::set_enabled(id, true)` now refuses revoked entries (`Error::Revoked`).

---

## Status after the v0.2 hardening workstream (server wiring)

| Request | Status | Where |
|---|---|---|
| M3: plan/commit on every install path, `NeedsConsent` → WS error | **Done**. WS `install` (+ `accept_changes`), new WS `plan`, CLI `plugin install` (`--accept-changes`; no grant flags = `KeepExisting`). `pkg_err` maps `NeedsConsent` (`needs_consent`), `Revoked`, `Downgrade`, `IndexStale`, `Fetch`, `Provenance`. The UI shows the diff before re-installing. | `crates/runewatt-server/src/plugins/mod.rs`, `main.rs`, `web/src/stores/plugins.ts` |
| L6: `TrustStore::write_key` in `trust add` | **Done**. `--allow-wildcard-scope`; separate `trust add --index` for catalog keys (only `index:<name>` scopes, stored in `plugins/index-trust/`). | `cli_trust_add_with`, `cli_trust_add_index` |
| L4: `TrustTier` labels, recomputed from the current trust store | **Done** (server + UI + demo data). | `registry_json`, `ProvenanceBlock.vue` |
| H2/M2 data (`entity_domains`, `is_core_event`, reserved domains, `Capability::risk`) | **Done**. Enforced in plugin-host (`compat.rs`, `policy.rs`) and the bridge; risk sent to the UI. Example manifests declare `entity_domains`; `plugins/dist` rebuilt. | |
| NetFetcher + IndexCache refresh + `apply_revocations` | **Done, minimal**. `--plugin-catalog-url/--plugin-catalog-name` (`PluginOptions::remote_index`). Refresh at start and every 6 h, plus WS `refresh_catalog`; `catalog_status` drives the UI's stale banner. Revoked plugins are stopped and stay disabled. Network search results come from catalog metadata (`listing_only`); inspect/plan/install download through `NetFetcher` (OCI by digest, https). | `PluginSystem::refresh_catalog` |
| `provenance::verify_package` for pinned entries → "Verified build" | **Done, minimal**. Verified at inspect and install when the catalog entry pins a `ProvenancePolicy` (bundle embedded or from `attestation`); a failure blocks install. The result is stored per package digest in `plugins/provenance/<id>.json`; "Verified build" also needs the catalog to be signed. Not yet exercised against a real Sigstore bundle in tests (needs a fixture bundle). | `PluginSystem::provenance`, `save_provenance` |

Test: `review_regressions::network_catalog_install_and_revocation` covers a signed catalog
over loopback, an OCI pull by digest, a tampered catalog falling back to the last good copy, and
a revocation stopping the plugin and blocking re-enable.

## v0.3 scope API (tokens workstream → everyone adding REST routes or WS commands)

Owner: v0.3 tokens/OpenAPI/MCP workstream. Code: `crates/runewatt-api/src/{scope.rs, ext.rs, routes.rs}`.
**Default deny:** a WS command or REST route that isn't declared is refused (`unknown_command` / 403).

### WebSocket commands (`runewatt_api::ext::WsExtension`)

`WsExtension` now has a **required** method `commands()`; the dispatcher checks the caller's
scopes against the declared `Need` *before* calling your `command()` / `subscribe()`, and the
declarations are published in `/api/openapi.json` → `x-runewatt-websocket`.

```rust
use runewatt_api::ext::{WsCommandSpec, WsExtension, WsRequest, WsFuture, WsError};
use runewatt_api::scope::Need;

impl WsExtension for DashboardsExt {
    fn commands(&self) -> Vec<WsCommandSpec> {
        vec![
            WsCommandSpec::new("runewatt/dashboards/list", Need::DashboardsRead, "List dashboards")
                .result(json!({"type": "array", "items": {"$ref": "#/components/schemas/Dashboard"}})),
            WsCommandSpec::new("runewatt/dashboards/save", Need::DashboardsWrite, "Create or update a dashboard")
                .params(json!({"type": "object", "required": ["dashboard"], "properties": {"dashboard": {"type": "object"}}})),
            WsCommandSpec::new("runewatt/dashboards/subscribe", Need::DashboardsRead, "Dashboard change events").subscription(),
        ]
    }
    fn command(&self, ty: &str, req: WsRequest) -> Option<WsFuture> { /* as before */ }
}
```

- Don't re-check `req.is_admin` for access control any more — the declared `Need` was checked.
  Use `req.scopes` (an `Arc<ScopeSet>`) for **entity-level filtering**:
  `req.scopes.can_read_entity("light.kitchen")`, `req.scopes.reads_all_entities()`,
  `req.scopes.can_call(domain, service)`. A dashboard that references an unreadable entity
  must not reveal that entity's state/name through your commands.
- Never use a param named `id` (it's the HA message id).
- Needs available: `Public` (no token; don't use), `Authenticated`, `StatesRead`, `ServicesCall`,
  `EventsSubscribe`, `EventsFire`, `HistoryRead`, `RegistryRead`, `RegistryWrite`, `ConfigRead`,
  `PluginsRead`, `PluginsManage`, `DashboardsRead`, `DashboardsWrite`, `AutomationsRead`,
  `AutomationsWrite`, `TokensManage`, `Mcp`, `Admin`.

### REST routes (`runewatt_api::routes::RouteSpec`)

Extra REST routes are passed to `runewatt_api::router_with(state, &opts, extra_routes)`; each is a
`RouteSpec` (method, path, operationId, tag/area, summary, `Need`, params, body/response schema,
handler factory). The router is built *from* these specs, an enforcement layer authenticates and
checks the `Need` before your handler runs, and the same specs generate `/api/openapi.json` and
the MCP tools — so a route is never undocumented and agents can call it via MCP `call_api`.

```rust
use runewatt_api::routes::{RouteSpec, Param};
use runewatt_api::{Authed, AppState};

RouteSpec::get("/api/runewatt/dashboards", "list_dashboards", "dashboards", Need::DashboardsRead,
               "List dashboards", move || axum::routing::get(list_handler))
    .response(json!({"type": "array", "items": {"$ref": "#/components/schemas/Dashboard"}}))
// handler: async fn list_handler(Authed(p): Authed, State(s): State<AppState>) -> Response
//   p.scopes: ScopeSet for entity filtering
```

Tags (areas) in use: `states`, `services`, `events`, `config`, `history`, `registries`, `plugins`,
`dashboards`, `tokens`, `meta`. Schemas you reference with `$ref` can be added via
`RouteSpec::schema("Dashboard", json!({...}))` (merged into `components.schemas`).

## v0.3 dashboards workstream → tokens workstream / integrator

- `crates/runewatt-server/src/lib.rs` registers `dashboards::DashboardsExt` right after the plugins
  extension (one line, commented "Dashboards, dashboard themes and theme packs"). It was lost once
  to a concurrent rewrite of that block; please keep it when editing `start()`.
- All `runewatt/dashboards/*` commands are declared with `Need::DashboardsRead` / `DashboardsWrite`
  (see `DashboardsExt::commands`). Entity filtering uses `req.scopes.can_read_entity` /
  `reads_all_entities` (cards referencing unreadable entities are dropped; saving needs
  `states:read:*` so a filtered view can't overwrite the owner's dashboard).
- `PluginSystem` (plugins/mod.rs) learned about theme packs (`kind: "theme"`): they install through
  the same plan/commit + signature path, are never loaded into wasmtime, list with
  `kind: "theme"`, `status: "active"`, `category: "theme"` and a `theme_pack` summary, and are read
  by the dashboards module through `PluginSystem::theme_packages()`.
- No REST routes for dashboards yet (WS only). If the MCP layer should expose dashboards to agents,
  they'd need `RouteSpec`s — left for the integrator.

## v0.4 review-fix workstream → fuzz workstream

- I edited `crates/runewatt-pkg/src/dashboard.rs` (action validation: `TARGET_KEYS` refused inside
  `action.data`, `SENSITIVE_DOMAINS` / `SAFE_SERVICES` / `is_sensitive_action`) and
  `crates/runewatt-pkg/src/dashboard_theme.rs` (L5: Rust/TS agreement on U+FEFF and integral floats).
  If your fuzzing finds a panic in these files, rebase your fix on my version (no structural changes).
