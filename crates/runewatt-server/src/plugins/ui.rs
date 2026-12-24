//! Tokenless plugin UI bridge. Every request rechecks installation, package identity,
//! owned targets, the page's exact action list and the viewer's normal service scopes.
use super::replies::PluginPage;
use super::*;
use runewatt_core::Runewatt;
use runewatt_pkg::i18n::{self, Catalog};
use runewatt_pkg::plugin_ui::UiPage;
use std::collections::BTreeMap;

type Stamp = Vec<(PathBuf, Option<(std::time::SystemTime, u64)>)>;
struct Cache {
    stamp: Stamp,
    at: Instant,
    bytes: usize,
    packages: BTreeMap<String, Arc<Package>>,
}
pub struct PluginUi {
    sys: Arc<PluginSystem>,
    rw: Runewatt,
    cache: Mutex<Cache>,
    calls: tokio::sync::Semaphore,
    rate: Mutex<(Instant, f64)>,
}
impl PluginUi {
    pub fn new(sys: Arc<PluginSystem>, rw: Runewatt) -> Arc<Self> {
        Arc::new(Self {
            sys,
            rw,
            calls: tokio::sync::Semaphore::new(16),
            rate: Mutex::new((Instant::now(), 256.0)),
            cache: Mutex::new(Cache { stamp: vec![], at: Instant::now(), bytes: 0, packages: BTreeMap::new() }),
        })
    }
    fn package(&self, id: &str) -> Result<Arc<Package>, WsError> {
        let entry = self.sys.entry(id)?;
        if !entry.enabled || entry.revoked.is_some() {
            return Err(WsError::not_found("Plugin interface is disabled or removed"));
        }
        let stamp = self.sys.store_stamp();
        let mut cache = self.cache.lock();
        if cache.stamp != stamp || cache.at.elapsed() > Duration::from_secs(15) {
            cache.packages.clear();
            cache.bytes = 0;
            cache.stamp = stamp;
            cache.at = Instant::now();
        }
        if let Some(p) = cache.packages.get(id)
            && p.digest() == entry.manifest_digest
        {
            return Ok(p.clone());
        }
        let (_, pkg) = self
            .sys
            .with_installer(|i| {
                let (entry, pkg) = i.load(id)?;
                self.sys.reverify(i, id, &pkg)?;
                Ok((entry, pkg))
            })
            .map_err(pkg_err)?;
        let pkg = Arc::new(pkg);
        let bytes: usize = pkg.files().values().map(Vec::len).sum();
        const MAX_CACHE_BYTES: usize = 32 * 1024 * 1024;
        if bytes > MAX_CACHE_BYTES {
            return Ok(pkg);
        }
        if cache.packages.len() >= 16 || cache.bytes + bytes > MAX_CACHE_BYTES {
            cache.packages.clear();
            cache.bytes = 0;
        }
        cache.bytes += bytes;
        cache.packages.insert(id.into(), pkg.clone());
        Ok(pkg)
    }
    fn target(&self, req: &WsRequest, plugin: &str, page: &UiPage, entity: Option<&str>) -> Result<(), WsError> {
        if req.scopes.share().is_some() {
            return Err(WsError::unauthorized());
        }
        // A global page cannot evade PluginsRead by supplying an owned entity.
        if page.entity_domains.is_empty() && entity.is_some() {
            return Err(WsError::invalid("This is a global interface, not a device interface"));
        }
        match entity {
            Some(id) => {
                if !req.scopes.can_read_entity(id)
                    || !self.sys.bridge.entities_of(plugin).iter().any(|e| e.as_str() == id)
                {
                    return Err(WsError::unauthorized());
                }
                let state = self
                    .rw
                    .states
                    .get(&id.parse().map_err(|_| WsError::invalid("Invalid entity"))?)
                    .ok_or_else(|| WsError::not_found("Entity unavailable"))?;
                if !page.entity_domains.is_empty() && !page.entity_domains.iter().any(|d| state.entity_id.domain() == d)
                    || page
                        .requires_attribute
                        .as_ref()
                        .is_some_and(|key| state.attributes.get(key).and_then(Value::as_bool) != Some(true))
                {
                    return Err(WsError::not_found("This interface is not available for this device"));
                }
            }
            None if !page.entity_domains.is_empty() => {
                return Err(WsError::invalid("Choose a device for this interface"));
            }
            None if !req.scopes.satisfies(Need::PluginsRead) => return Err(WsError::unauthorized()),
            None => {}
        }
        Ok(())
    }
    /// The viewer's language (the web app sends its own), else the server's.
    fn language(&self, req: &WsRequest) -> String {
        req.str("language").and_then(i18n::normalize_language).unwrap_or_else(|| self.sys.bridge.language())
    }
    /// A page as the viewer reads it: title, labels and text from the plugin's translation
    /// files (docs/localization.md). Services, consent and checks use the manifest's page.
    fn summary(&self, pkg: &Package, cat: &Catalog, lang: &str, page: &UiPage, entity: Option<&str>) -> PluginPage {
        let m = pkg.manifest();
        PluginPage {
            page: i18n::localize_page(page, cat, lang),
            plugin_id: m.id.clone(),
            plugin_name: cat.text(lang, &["name"], Some(&m.name), &[]).unwrap_or_else(|| m.name.clone()),
            digest: pkg.digest().to_owned(),
            entity_id: entity.map(str::to_owned),
        }
    }
    fn list(&self, req: &WsRequest) -> Result<Value, WsError> {
        if req.scopes.share().is_some() {
            return Ok(json!([]));
        }
        #[allow(
            clippy::redundant_closure_for_method_calls,
            reason = "`Installer::lockfile` names one lifetime of `Installer`; the closure is general over it"
        )]
        let lock = self.sys.with_installer(|i| i.lockfile()).map_err(pkg_err)?;
        let lang = self.language(req);
        let mut pages = vec![];
        for id in lock.plugins.keys() {
            let Ok(pkg) = self.package(id) else { continue };
            let cat = Catalog::from_package(&pkg);
            for p in &pkg.manifest().ui_pages {
                if p.entity_domains.is_empty() {
                    if self.target(req, id, p, None).is_ok() {
                        pages.push(self.summary(&pkg, &cat, &lang, p, None));
                    }
                } else {
                    for entity in self.sys.bridge.entities_of(id) {
                        if self.target(req, id, p, Some(entity.as_str())).is_ok() {
                            pages.push(self.summary(&pkg, &cat, &lang, p, Some(entity.as_str())));
                        }
                    }
                }
            }
        }
        Ok(json!(pages))
    }
    async fn handle(&self, op: &str, req: WsRequest) -> Result<Value, WsError> {
        if op == "list" {
            return self.list(&req);
        }
        for key in ["plugin_id", "page_id", "placement", "digest", "language"] {
            if req.msg.get(key).is_some_and(|v| !v.is_string()) {
                return Err(WsError::invalid(format!("{key} must be a string")));
            }
        }
        if req.msg.get("entity_id").is_some_and(|v| !v.is_null() && !v.is_string()) {
            return Err(WsError::invalid("entity_id must be a string or null"));
        }
        let plugin = req.str("plugin_id").ok_or_else(|| WsError::invalid("plugin_id required"))?;
        let pkg = self.package(plugin)?;
        let page = pkg
            .manifest()
            .ui_pages
            .iter()
            .find(|p| Some(p.id.as_str()) == req.str("page_id"))
            .ok_or_else(|| WsError::not_found("Plugin page removed"))?;
        let entity = req.str("entity_id");
        self.target(&req, plugin, page, entity)?;
        let placement = req.str("placement").unwrap_or("page");
        if !page.placements.iter().any(|p| p == placement) {
            return Err(WsError::unauthorized());
        }
        if op != "open" && req.str("digest") != Some(pkg.digest()) {
            return Err(WsError::new("stale_interface", "Plugin updated. Reopen its interface."));
        }
        match op {
            "open" => {
                let cat = Catalog::from_package(&pkg);
                Ok(json!({"page": self.summary(&pkg, &cat, &self.language(&req), page, entity)}))
            }
            "entities" => {
                let states: Vec<_> = self
                    .sys
                    .bridge
                    .entities_of(plugin)
                    .into_iter()
                    .filter(|e| entity.is_none_or(|id| e.as_str() == id) && req.scopes.can_read_entity(e.as_str()))
                    .filter_map(|e| self.rw.states.get(&e).map(|s| json!(&*s)))
                    .collect();
                Ok(json!(states))
            }
            "call" => {
                if req.msg.get("confirmed").and_then(Value::as_bool) != Some(true) {
                    return Err(WsError::invalid("Interface actions require explicit interaction"));
                }

                let action = req.str("service").ok_or_else(|| WsError::invalid("service required"))?;
                if !page.services.iter().any(|s| s == action) {
                    return Err(WsError::unauthorized());
                }
                let (domain, service) = action.split_once('.').ok_or_else(|| WsError::invalid("Invalid service"))?;
                let data = match req.msg.get("data") {
                    None => Map::new(),
                    Some(Value::Object(data)) => data.clone(),
                    Some(_) => return Err(WsError::invalid("Service data must be an object")),
                };
                if serde_json::to_vec(&data).map_or(true, |d| d.len() > 48 * 1024)
                    || runewatt_core::service::TARGET_KEYS.iter().any(|k| data.contains_key(*k))
                {
                    return Err(WsError::invalid("Use the page's selected device; service data cannot change targets"));
                }
                if entity.is_none() && pkg.manifest().entity_domains.iter().any(|d| d == domain) {
                    return Err(WsError::invalid("A device target is required"));
                }
                let target = entity.map(|id| json!({"entity_id":id}).as_object().unwrap().clone());
                runewatt_api::rest::check_service_call(&self.rw, &req.scopes, domain, service, &data, target.as_ref())
                    .map_err(|_| WsError::unauthorized())?;
                {
                    let mut rate = self.rate.lock();
                    rate.1 = (rate.1 + rate.0.elapsed().as_secs_f64() * 64.0).min(256.0);
                    rate.0 = Instant::now();
                    if rate.1 < 1.0 {
                        return Err(WsError::new("busy", "Interface request rate exceeded"));
                    }
                    rate.1 -= 1.0;
                }
                let _permit =
                    self.calls.try_acquire().map_err(|_| WsError::new("busy", "Too many interface requests"))?;
                let response = self
                    .rw
                    .services
                    .description(domain, service)
                    .is_some_and(|d| d.supports_response != runewatt_core::service::SupportsResponse::None);
                let result = tokio::time::timeout(
                    Duration::from_secs(30),
                    self.rw.services.call(domain, service, data, target, req.context(), response),
                )
                .await
                .map_err(|_| WsError::new("timeout", "Interface action timed out"))?
                .map_err(|e| WsError::new("home_assistant_error", e.to_string()))?
                .unwrap_or(json!({}));
                if serde_json::to_vec(&result).map_or(true, |v| v.len() > 64 * 1024) {
                    return Err(WsError::invalid("Interface response exceeds 64 KiB; use chunked transfers"));
                }
                Ok(result)
            }
            _ => Err(WsError::not_found("Unknown plugin UI operation")),
        }
    }
}
pub struct UiExt(pub Arc<PluginUi>);
impl WsExtension for UiExt {
    fn commands(&self) -> Vec<WsCommandSpec> {
        ["list", "open", "entities", "call"]
            .into_iter()
            .map(|op| {
                WsCommandSpec::new(
                    format!("runewatt/plugin_ui/{op}"),
                    Need::Authenticated,
                    "Use an installed plugin interface, restricted to this viewer and the page's declared actions",
                )
            })
            .collect()
    }
    fn command(&self, ty: &str, req: WsRequest) -> Option<WsFuture> {
        let op = ty.strip_prefix("runewatt/plugin_ui/")?.to_owned();
        let ui = self.0.clone();
        Some(async move { ui.handle(&op, req).await }.boxed())
    }
}

/// Retire the old executable endpoint explicitly, including for cached clients.
pub fn routes() -> Vec<RouteSpec> {
    vec![
        RouteSpec::get(
            "/api/plugin_ui/frame",
            "plugin_ui_frame_retired",
            "plugins",
            Need::Public,
            "Executable plugin pages are no longer supported",
            || {
                axum::routing::get(|| async {
                    (axum::http::StatusCode::GONE, "Executable plugin pages are no longer supported. Reload Runewatt.")
                })
            },
        )
        .hidden()
        .not_for_agents(),
    ]
}
