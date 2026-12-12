//! Admin-only setup on the current, verified package, with unchanged network grants.
use super::*;

/// Only browser authorization URLs belong in this handoff, never bearer credentials.
fn authorization_url(value: &Value) -> Option<String> {
    let text = value.as_str()?;
    if text.len() > 4096 || text.chars().any(char::is_control) {
        return None;
    }
    let url = url::Url::parse(text).ok()?;
    if url.scheme() != "https"
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
        || url.query_pairs().any(|(key, _)| {
            matches!(
                key.to_ascii_lowercase().as_str(),
                "access_token" | "refresh_token" | "id_token" | "client_secret" | "password" | "code" | "token"
            )
        })
    {
        return None;
    }
    Some(url.to_string())
}

fn summary(runtime: &str, observation: Option<Value>) -> Value {
    if runtime != "running" {
        return json!({"state": if runtime == "starting" {"installed"} else {"unavailable"}, "runtime":runtime});
    }
    let Some(observation) = observation else { return json!({"state":"installed","runtime":runtime}) };
    let state = observation["state"]
        .as_str()
        .filter(|s| matches!(*s, "connected" | "needs_setup" | "needs_pairing" | "unavailable"))
        .unwrap_or("installed");
    let mut result = json!({"state":state,"runtime":runtime,"detail":observation["error"].as_str()});
    if state == "needs_pairing"
        && let Some(url) = authorization_url(&observation["authorization_url"])
    {
        result["authorization_url"] = json!(url);
    }
    result
}

fn redact(text: &str, manifest: &Manifest, config: &Value) -> String {
    let mut text = text.to_owned();
    for field in secret_fields(manifest) {
        let values: Vec<_> = match config.get(&field) {
            Some(Value::String(s)) => vec![s.as_str()],
            Some(Value::Array(a)) => a.iter().filter_map(Value::as_str).collect(),
            _ => vec![],
        };
        for secret in values.into_iter().filter(|s| !s.is_empty()) {
            text = text.replace(secret, "[redacted]");
        }
    }
    text.chars().filter(|c| !c.is_control()).take(2000).collect()
}

/// Suggestions fill a draft setting; they never change config or grant access.
fn config_choices(runtime: &str, observation: Option<&Value>, manifest: &Manifest, config: &Value) -> Value {
    let mut result = Map::new();
    if runtime != "running" {
        return Value::Object(result);
    }
    let Some(choices) = observation.and_then(|o| o.get("config_choices")).and_then(Value::as_object) else {
        return Value::Object(result);
    };
    let Some(properties) = manifest.config_schema.as_ref().and_then(|s| s.get("properties")).and_then(Value::as_object)
    else {
        return Value::Object(result);
    };
    let secrets = secret_fields(manifest);
    let mut bytes = 0;
    for (key, raw) in choices.iter().take(12) {
        let Some(schema) = properties.get(key) else { continue };
        if secrets.contains(key)
            || schema["readOnly"] == true
            || schema.get("enum").is_some()
            || schema.get("const").is_some()
        {
            continue;
        }
        let scalar = if schema["type"] == "array" { &schema["items"] } else { schema };
        if scalar["type"] != "string" || scalar["format"] == "password" {
            continue;
        }
        let Some(options) = raw.as_array() else { continue };
        let mut seen = std::collections::HashSet::new();
        let mut accepted = Vec::new();
        for option in options.iter().take(64) {
            let Some(value) = option["value"]
                .as_str()
                .filter(|s| !s.trim().is_empty() && s.len() <= 512 && !s.chars().any(char::is_control))
            else {
                continue;
            };
            if redact(value, manifest, config) != value || !seen.insert(value) {
                continue;
            }
            let Some(label) = option["label"].as_str().filter(|s| !s.trim().is_empty() && s.len() <= 640) else {
                continue;
            };
            let label: String = redact(label, manifest, config).chars().take(160).collect();
            let description: String = option["description"]
                .as_str()
                .filter(|s| s.len() <= 1120)
                .map(|s| redact(s, manifest, config).chars().take(280).collect())
                .unwrap_or_default();
            let mut item = json!({"value":value,"label":label});
            if !description.is_empty() {
                item["description"] = json!(description);
            }
            bytes += item.to_string().len() + key.len();
            if bytes > 16 * 1024 {
                break;
            }
            accepted.push(item);
        }
        if !accepted.is_empty() {
            result.insert(key.clone(), Value::Array(accepted));
        }
    }
    Value::Object(result)
}

impl PluginSystem {
    pub fn setup_status(&self, id: &str) -> Result<Value, WsError> {
        let entry = self.entry(id)?;
        let (_, pkg) = self.with_installer(|i| i.load(id)).map_err(pkg_err)?;
        let m = pkg.manifest();
        let setup = m.setup.as_ref().ok_or_else(|| WsError::invalid("This plugin has no shared setup flow"))?;
        let (runtime, last_error) = self.status_of(id, entry.enabled && entry.revoked.is_none());
        let observation =
            self.bridge.setup_observation(id, &setup.status_entity.domain, &setup.status_entity.unique_id);
        let config = self.config_for(m);
        let choices = config_choices(runtime, observation.as_ref(), m, &config);
        let mut result = summary(runtime, observation);
        if choices.as_object().is_some_and(|m| !m.is_empty()) {
            result["config_choices"] = choices;
        }
        if result["detail"].is_null()
            && let Some(error) = last_error
        {
            result["detail"] = json!(error);
        }
        if let Some(link) = result["authorization_url"].as_str() {
            // Secret fields may occur URL-encoded; never expose them through a sign-in link.
            let decoded = url::Url::parse(link)
                .ok()
                .map(|u| u.query_pairs().map(|(_, v)| v.into_owned()).collect::<Vec<_>>())
                .unwrap_or_default();
            let contains_secret = secret_fields(m).iter().any(|field| {
                config
                    .get(field)
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .is_some_and(|secret| link.contains(secret) || decoded.iter().any(|v| v.contains(secret)))
            });
            if contains_secret {
                result.as_object_mut().unwrap().remove("authorization_url");
            }
        }
        if entry.enabled
            && entry.revoked.is_none()
            && m.config_schema.as_ref().is_some_and(|s| {
                runewatt_pkg::config_schema::fields(s).iter().any(|f| {
                    f.required
                        && config.get(&f.name).is_none_or(|v| v.is_null() || v.as_str().is_some_and(str::is_empty))
                })
            })
        {
            result["state"] = json!("needs_setup");
        }
        if let Some(detail) = result["detail"].as_str() {
            result["detail"] = json!(redact(detail, m, &config));
        }
        Ok(result)
    }

    pub async fn setup_action(
        &self,
        id: &str,
        service: &str,
        context: runewatt_core::Context,
    ) -> Result<Value, WsError> {
        // Serialize with config changes, uninstall and grant revocation.
        let _guard = self.ops.lock().await;
        let entry = self.entry(id)?;
        if !entry.enabled || entry.revoked.is_some() || self.status_of(id, true).0 != "running" {
            return Err(WsError::invalid("Start the plugin before running setup"));
        }
        let (_, pkg) = self
            .with_installer(|i| {
                let pair = i.load(id)?;
                self.reverify(i, id, &pair.1)?;
                Ok(pair)
            })
            .map_err(pkg_err)?;
        let m = pkg.manifest();
        let setup = m.setup.as_ref().ok_or_else(|| WsError::invalid("This plugin has no shared setup flow"))?;
        if setup.test_service != service && !setup.actions.iter().any(|a| a.service == service) {
            return Err(WsError::invalid("This action is not declared for setup"));
        }
        let (domain, name) = service.split_once('.').ok_or_else(|| WsError::invalid("Invalid setup service"))?;
        if !m.domains.iter().any(|d| d == domain) || !self.bridge.owns_setup_service(id, domain, name) {
            return Err(WsError::invalid("The plugin has not registered this setup action"));
        }
        let call = runewatt_plugin_host::bridge::ServiceCall {
            domain: domain.into(),
            service: name.into(),
            data: json!({}),
            target_entity_ids: vec![],
            return_response: true,
            context: Some(bridge::to_ctx(&context)),
        };
        let action = self.manager.call_service(id, call).await;
        // Pairing responses may contain credentials. Never forward the service's payload.
        let mut status = self.setup_status(id)?;
        if let Err(e) = action {
            status["action_error"] = json!(redact(&e.to_string(), m, &self.config_for(m)));
        }
        Ok(status)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use runewatt_plugin_host::bridge::{EntityDescription, HostBridge, StateUpdate};

    #[tokio::test]
    async fn setup_resolves_owned_registry_identity_and_masks_credentials() {
        let _ = rustls::crypto::ring::default_provider().install_default();
        let rw = Runewatt::new_in_memory();
        let temp = tempfile::tempdir().unwrap();
        let bridge = CoreBridge::new(rw.clone(), EntityServiceRouter::new(rw), temp.path().into()).unwrap();
        for plugin in ["runewatt.hue", "other"] {
            bridge.set_policy(plugin, PluginPolicy { entity_domains: vec!["sensor".into()], ..Default::default() });
            let state = if plugin == "other" { "connected" } else { "needs_pairing" };
            let mut desc = EntityDescription::new("sensor", "connection");
            desc.name = Some("Connection".into());
            bridge
                .register_entity(plugin, desc, StateUpdate { state: state.into(), attributes: json!({}) })
                .await
                .unwrap();
        }
        assert_eq!(bridge.setup_observation("runewatt.hue", "sensor", "connection").unwrap()["state"], "needs_pairing");
        assert!(bridge.setup_observation("runewatt.hue", "light", "connection").is_none());
        assert!(bridge.setup_observation("missing", "sensor", "connection").is_none());
        let manifest =
            Manifest::from_slice(include_bytes!("../../../../plugins/hue/pkg/runewatt-plugin.json")).unwrap();
        assert_eq!(
            redact("Rejected private-key\nTry again", &manifest, &json!({"app_key":"private-key"})),
            "Rejected [redacted]Try again"
        );
    }
    #[test]
    fn runtime_and_explicit_observations_are_required_for_connected() {
        let connected = Some(json!({"state":"connected"}));
        assert_eq!(summary("running", connected.clone())["state"], "connected");
        for runtime in ["disabled", "stopped", "retrying", "crashed", "starting"] {
            assert_ne!(summary(runtime, connected.clone())["state"], "connected");
        }
        assert_eq!(summary("running", None)["state"], "installed");
        assert_eq!(summary("running", Some(json!({"state":"on"})))["state"], "installed");
        assert_eq!(summary("running", Some(json!({"state":"needs_pairing"})))["state"], "needs_pairing");
    }

    #[test]
    fn choices_only_offer_declared_nonsecret_editable_string_fields() {
        let mut manifest =
            Manifest::from_slice(include_bytes!("../../../../plugins/hue/pkg/runewatt-plugin.json")).unwrap();
        manifest.config_schema = Some(json!({"type":"object","properties":{
            "host":{"type":"string"}, "systems":{"type":"array","items":{"type":"string"}},
            "app_key":{"type":"string","format":"password"}, "keys":{"type":"array","items":{"type":"string","format":"password"}},
            "fixed":{"type":"string","enum":["one"]}, "read":{"type":"string","readOnly":true},
            "count":{"type":"integer"}
        }}));
        let good = json!({"value":"192.168.1.25","label":"Kitchen P2S","description":"Verified model and serial"});
        let observation = json!({"config_choices":{
            "host":[good.clone(),good.clone(),{"value":"private-key","label":"Do not expose"},
                {"value":"bad\naddress","label":"Bad"},{"value":3,"label":"Bad"}],
            "systems":[{"value":"serial-1","label":"Pool private-key"}],
            "app_key":[good.clone()],"keys":[good.clone()],"fixed":[good.clone()],
            "read":[good.clone()],"count":[good.clone()],"undeclared":[good.clone()]
        }});
        let result = config_choices("running", Some(&observation), &manifest, &json!({"app_key":"private-key"}));
        assert_eq!(result.as_object().unwrap().len(), 2);
        assert_eq!(result["host"], json!([good]));
        assert_eq!(result["systems"][0]["label"], "Pool [redacted]");
        for runtime in ["disabled", "stopped", "crashed", "retrying", "starting"] {
            assert_eq!(config_choices(runtime, Some(&observation), &manifest, &json!({})), json!({}));
        }
    }

    #[test]
    fn choices_are_bounded_and_ignore_malformed_values() {
        let manifest =
            Manifest::from_slice(include_bytes!("../../../../plugins/hue/pkg/runewatt-plugin.json")).unwrap();
        let options: Vec<_> = (0..200)
            .map(|i| json!({"value":format!("host-{i}"),"label":"x".repeat(160),"description":"y".repeat(280)}))
            .collect();
        let observation = json!({"config_choices":{"host":options}});
        let result = config_choices("running", Some(&observation), &manifest, &json!({}));
        assert!(result["host"].as_array().unwrap().len() < 64);
        assert!(result.to_string().len() <= 16 * 1024 + 32);
        for invalid in [Value::Null, json!([]), json!({"host":"bad"}), json!({"host":[{"value":"x","label":null}]})] {
            assert_eq!(
                config_choices("running", Some(&json!({"config_choices":invalid})), &manifest, &json!({})),
                json!({})
            );
        }
    }

    #[test]
    fn authorization_handoff_accepts_only_https_without_embedded_credentials() {
        let valid = json!("https://auth.example/authorize?client_id=public&state=random&scope=read");
        assert!(authorization_url(&valid).is_some());
        for bad in [
            "javascript:alert(1)",
            "http://auth.example/login",
            "https://user:password@auth.example/login",
            "https://auth.example/login#access_token=private",
            "https://auth.example/login?client_secret=private",
            "https://auth.example/login?%61ccess_token=private",
            "https://auth.example/login?code=private",
        ] {
            assert!(authorization_url(&json!(bad)).is_none(), "{bad}");
        }
        assert!(authorization_url(&json!(format!("https://auth.example/{}", "x".repeat(4096)))).is_none());
        let observation = json!({"state":"needs_pairing","authorization_url":valid});
        assert_eq!(summary("running", Some(observation.clone()))["authorization_url"], valid);
        assert!(summary("disabled", Some(observation))["authorization_url"].is_null());
        assert!(
            summary("running", Some(json!({"state":"connected","authorization_url":valid})))["authorization_url"]
                .is_null()
        );
    }
}
