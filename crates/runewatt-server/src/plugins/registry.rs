//! Server-owned registry credentials. Tokens never appear in API responses or backups.
use super::replies::{RegistryAccount, reply};
use runewatt_api::ext::WsError;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{collections::BTreeMap, path::Path};

pub const AUTH_FILE: &str = "registry-auth.json";

#[derive(Serialize, Deserialize)]
pub struct Credential {
    pub username: String,
    pub token: String,
}

pub fn host(value: &str) -> Result<String, WsError> {
    let value = value.trim().to_ascii_lowercase();
    if value.is_empty()
        || value.len() > 253
        || value.contains(['/', '@', '?', '#', '\\'])
        || value.chars().any(char::is_whitespace)
    {
        return Err(WsError::invalid("Use a registry host such as ghcr.io, without a URL or path"));
    }
    let url = url::Url::parse(&format!("https://{value}")).map_err(|_| WsError::invalid("Invalid registry host"))?;
    if url.host_str().is_none() || !url.username().is_empty() || url.password().is_some() {
        return Err(WsError::invalid("Invalid registry host"));
    }
    Ok(value)
}

pub fn load(dir: &Path) -> Result<BTreeMap<String, Credential>, WsError> {
    match std::fs::read(dir.join(AUTH_FILE)) {
        Ok(bytes) => serde_json::from_slice(&bytes)
            .map_err(|_| WsError::new("registry_auth", "Could not read registry credentials")),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(BTreeMap::new()),
        Err(_) => Err(WsError::new("registry_auth", "Could not read registry credentials")),
    }
}

pub fn list(dir: &Path) -> Result<Value, WsError> {
    let saved = load(dir)?.into_iter().map(|(registry, c)| RegistryAccount { registry, username: c.username });
    Ok(reply(saved.collect::<Vec<_>>()))
}

pub fn save(dir: &Path, registry: &str, credential: Option<Credential>) -> Result<Value, WsError> {
    let registry = host(registry)?;
    let mut all = load(dir)?;
    if let Some(c) = credential {
        if c.username.is_empty()
            || c.username.len() > 128
            || c.username.contains(':')
            || c.username.chars().any(char::is_control)
            || c.token.is_empty()
            || c.token.len() > 4096
            || c.token.chars().any(char::is_control)
        {
            return Err(WsError::invalid("A valid username and token are required"));
        }
        if all.len() >= 20 && !all.contains_key(&registry) {
            return Err(WsError::invalid("At most 20 registries can be saved"));
        }
        all.insert(registry, c);
    } else {
        all.remove(&registry);
    }
    let bytes =
        serde_json::to_vec(&all).map_err(|_| WsError::new("registry_auth", "Could not encode registry credentials"))?;
    super::write_private(&dir.join(AUTH_FILE), &bytes)
        .map_err(|_| WsError::new("registry_auth", "Could not save registry credentials"))?;
    list(dir)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn credentials_survive_restart_but_are_never_returned() {
        let dir = tempfile::tempdir().unwrap();
        let response =
            save(dir.path(), "GHCR.IO", Some(Credential { username: "alice".into(), token: "private-secret".into() }))
                .unwrap();
        assert_eq!(response, json!([{"registry":"ghcr.io","username":"alice"}]));
        assert_eq!(load(dir.path()).unwrap()["ghcr.io"].token, "private-secret");
        assert_eq!(save(dir.path(), "ghcr.io", None).unwrap(), json!([]));
        assert!(load(dir.path()).unwrap().is_empty());
    }
    #[test]
    fn rejects_urls_and_malformed_store() {
        for value in ["", "https://ghcr.io", "ghcr.io/owner", "user@ghcr.io", "ghcr.io?x", "ghcr.io\\x"] {
            assert!(host(value).is_err(), "{value}");
        }
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(AUTH_FILE), "broken").unwrap();
        assert!(load(dir.path()).is_err());
        assert!(save(dir.path(), "ghcr.io", None).is_err());
    }
}
