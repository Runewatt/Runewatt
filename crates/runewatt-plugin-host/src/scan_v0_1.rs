//! Optional hosts the server's own network scan matched to the calling plugin's manifest.
use crate::runtime::PluginState;

wasmtime::component::bindgen!({
    path: ["../../wit/scan/v0.1.0"],
    world: "runewatt:scan/imports",
    imports: { default: async },
});

pub(crate) use self::Imports as World;

impl runewatt::scan::matches::Host for PluginState {
    async fn hosts(&mut self) -> Result<Vec<runewatt::scan::matches::MatchedHost>, String> {
        let found = self.link.scan_matches().await.map_err(|e| e.to_string())?;
        Ok(found
            .into_iter()
            .map(|m| runewatt::scan::matches::MatchedHost {
                address: m.address,
                name: m.name,
                hostname: m.hostname,
                maker: m.maker,
                model: m.model,
                via: m.via,
            })
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use crate::host_call::{HostCall, HostReply};
    use crate::lan_ops::{LanOp, LanReply};
    use crate::policy::{Grants, HostPolicy};
    use crate::runtime::{HostSide, Shared, TokenBucket};
    use crate::testing::MemoryBridge;
    use runewatt_lan::fake::{Req, Resp};
    use runewatt_lan::{FakeNet, HttpRequest, LanConfig, LanSession, ScanMatch, TlsOptions, Trust};
    use serde_json::json;
    use std::sync::{Arc, Mutex};

    const ID: &str = "test.tv";
    const TV: &str = "192.168.0.169";

    fn tv() -> ScanMatch {
        ScanMatch {
            address: TV.into(),
            hostname: Some("Samsung.local".into()),
            maker: Some("Samsung".into()),
            via: "host".into(),
            ..Default::default()
        }
    }

    /// A plugin declaring `runewatt:scan` with `lan:http:{discovered}`, and `lan:discover:hosts`
    /// approved or not.
    fn host(granted: bool, bridge: Arc<MemoryBridge>) -> Arc<HostSide> {
        let manifest = serde_json::from_value(json!({
            "manifest_version": 1, "id": ID, "name": "TV", "version": "1.0.0", "api": "0.2.0",
            "domains": ["tv"], "extensions": ["runewatt:lan@0.1.0", "runewatt:scan@0.1.0"],
            "capabilities": [
                {"capability": "lan:http:{discovered}", "reason": "Talk to the TV"},
                {"capability": "lan:discover:hosts", "reason": "Find TVs"},
            ]
        }))
        .unwrap();
        let mut approved = vec!["lan:http:{discovered}".to_string()];
        if granted {
            approved.push("lan:discover:hosts".into());
        }
        let policy = Arc::new(HostPolicy::default());
        let grants = Grants::from_manifest(&manifest, &approved, &policy);
        let net = FakeNet::new().http(TV, |_r: &Req| Resp::text(200, "tv"));
        let session = LanSession::new(LanConfig::new(ID, grants.lan(), json!({})), Box::new(net));
        let shared = Shared {
            id: ID.into(),
            grants,
            policy,
            bridge,
            config_json: Mutex::new("{}".into()),
            owned: Mutex::default(),
            mailbox: tokio::sync::mpsc::channel(8).0,
            next_timer: 1.into(),
            stats: Default::default(),
            state_bytes: Mutex::default(),
            global_state_bytes: Default::default(),
            write_bucket: Mutex::new(TokenBucket::new(10., 10.)),
            event_bucket: Mutex::new(TokenBucket::new(10., 10.)),
            log_bucket: Mutex::new(TokenBucket::new(10., 10.)),
            logs_dropped: Default::default(),
            inflight: Default::default(),
            consecutive_timeouts: Default::default(),
            latency_ewma_ms: Default::default(),
            abort: Default::default(),
            lan: Some(Arc::new(Mutex::new(session))),
            udp6_owner: Default::default(),
            catalog: Default::default(),
            smtp: Default::default(),
        };
        Arc::new(HostSide::new(Arc::new(shared)))
    }

    async fn fetch_tv(host: &HostSide) -> HostReply {
        let request = HttpRequest { method: "GET".into(), url: format!("http://{TV}/"), ..Default::default() };
        let tls =
            TlsOptions { trust: Trust::PublicRoots, server_name: None, verify_hostname: true, client_identity: None };
        host.handle(HostCall::Lan(LanOp::HttpFetch { request, tls })).await
    }

    /// The server's match for this plugin comes back, and its address is `{discovered}`.
    #[tokio::test]
    async fn matched_hosts_join_discovered() {
        let bridge = MemoryBridge::new();
        bridge.set_scan_matches(ID, vec![tv(), ScanMatch { address: "1.1.1.1".into(), ..tv() }]);
        bridge.set_scan_matches("other.plugin", vec![ScanMatch { address: "192.168.0.50".into(), ..tv() }]);
        let host = host(true, bridge.clone());
        assert!(matches!(fetch_tv(&host).await, HostReply::Error(_)), "not discovered yet");
        let got = host.handle(HostCall::ScanMatches).await;
        assert_eq!(got, HostReply::Lan(LanReply::ScanMatches(vec![tv()])), "public addresses are dropped");
        match fetch_tv(&host).await {
            HostReply::Lan(LanReply::Http(r)) => assert_eq!(r.status, 200),
            other => panic!("{other:?}"),
        }
        assert_eq!(bridge.scan_reads(), 1);
    }

    /// Without `lan:discover:hosts` the call is refused before the server is asked.
    #[tokio::test]
    async fn refused_without_the_grant() {
        let bridge = MemoryBridge::new();
        bridge.set_scan_matches(ID, vec![tv()]);
        let host = host(false, bridge.clone());
        assert!(matches!(host.handle(HostCall::ScanMatches).await, HostReply::Error(_)));
        assert_eq!(bridge.scan_reads(), 0);
        assert!(matches!(fetch_tv(&host).await, HostReply::Error(_)));
    }
}
