//! Shared harness for the API targets: one in-memory Runewatt with a few entities and services,
//! the full router (REST, WebSocket, MCP), an owner token and a limited token.

use runewatt_api::auth::{AuthStore, MintRequest};
use runewatt_api::{ApiOptions, AppState};
use runewatt_core::{Runewatt, entity_id::EntityId, service::ServiceDescription, state_machine::SetStateOptions};
use serde_json::json;
use std::net::SocketAddr;
use std::sync::{Arc, OnceLock};

pub struct Api {
    pub rt: tokio::runtime::Runtime,
    pub router: axum::Router,
    pub addr: SocketAddr,
    pub owner_token: String,
    pub limited_token: String,
}

/// Any panic anywhere (including inside a tokio task, which tokio would otherwise swallow)
/// aborts the process so libFuzzer records it.
fn abort_on_panic() {
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        default(info);
        std::process::abort();
    }));
}

pub fn api() -> &'static Api {
    static API: OnceLock<Api> = OnceLock::new();
    API.get_or_init(|| {
        abort_on_panic();
        let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().unwrap();
        let runewatt = Runewatt::new_in_memory();
        for (id, state, attrs) in [
            ("light.kitchen", "on", json!({"brightness": 128, "friendly_name": "Kitchen"})),
            ("lock.front_door", "locked", json!({"friendly_name": "Front door"})),
            ("sensor.temperature", "21.5", json!({"unit_of_measurement": "°C"})),
            ("switch.fan", "off", json!({})),
        ] {
            let attrs = attrs.as_object().unwrap().clone();
            runewatt.states.set(EntityId::new(id).unwrap(), state, attrs, SetStateOptions::default()).unwrap();
        }
        for (domain, service) in [("light", "turn_on"), ("light", "turn_off"), ("lock", "unlock"), ("switch", "toggle")]
        {
            let h = runewatt.clone();
            let d = domain.to_string();
            let s = service.to_string();
            runewatt
                .services
                .register_fn(domain, service, ServiceDescription::default(), move |call| {
                    let h = h.clone();
                    let (d, s) = (d.clone(), s.clone());
                    async move {
                        for id in call.targets() {
                            let new = if s == "turn_off" || s == "unlock" { "off" } else { "on" };
                            let _ = h.states.set(
                                id.clone(),
                                new,
                                Default::default(),
                                SetStateOptions { force_update: false, context: Some(call.context.clone()) },
                            );
                        }
                        let _ = d;
                        Ok(None)
                    }
                })
                .unwrap();
        }
        let auth = Arc::new(AuthStore::load(None).unwrap());
        let owner_token = auth.ensure_owner().unwrap().unwrap();
        let owner = auth.verify(&owner_token).unwrap();
        let (_, limited_token) = auth
            .mint(
                &owner,
                MintRequest {
                    name: "fuzz limited".into(),
                    scopes: vec![
                        "states:read:light.*".into(),
                        "services:call:light".into(),
                        "mcp".into(),
                        "config:read".into(),
                    ],
                    expiry: runewatt_api::auth::Expiry::Days(30.0),
                    kind: runewatt_api::auth::TokenKind::Mcp,
                    pin: None,
                },
            )
            .unwrap();
        let state = AppState::new(runewatt, auth);
        let router = runewatt_api::router(state, &ApiOptions::default());
        let listener = rt.block_on(tokio::net::TcpListener::bind("127.0.0.1:0")).unwrap();
        let addr = listener.local_addr().unwrap();
        let app = router.clone().into_make_service_with_connect_info::<SocketAddr>();
        // As the real server does (see runewatt-server's `serve`): no Nagle delay.
        let listener = axum::serve::ListenerExt::tap_io(listener, |tcp| {
            let _ = tcp.set_nodelay(true);
        });
        rt.spawn(async move { axum::serve(listener, app).await.unwrap() });
        Api { rt, router, addr, owner_token, limited_token }
    })
}
