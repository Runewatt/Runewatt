//! The MCP endpoint (`POST /api/mcp`): JSON-RPC parsing, session handling and `read_api` / `run_api` / `call_api`
//! dispatch, driven in-process through the real router. A limited token is used half the
//! time, so scope checks are exercised too. A 500 means an unhandled error path: a finding.
#![no_main]
#[path = "api_common.rs"]
mod api_common;

use axum::body::Body;
use axum::extract::connect_info::MockConnectInfo;
use http_body_util::BodyExt;
use libfuzzer_sys::fuzz_target;
use std::net::SocketAddr;
use tower::ServiceExt;

fuzz_target!(|data: &[u8]| {
    let api = api_common::api();
    let Some((&mode, body)) = data.split_first() else { return };
    let token = if mode & 1 == 0 { &api.owner_token } else { &api.limited_token };
    let accept = if mode & 2 == 0 { "application/json, text/event-stream" } else { "application/json" };
    let router = api.router.clone().layer(MockConnectInfo(SocketAddr::from(([127, 0, 0, 1], 40000))));
    let mut req = axum::http::Request::post("/api/mcp")
        .header("authorization", format!("Bearer {token}"))
        .header("content-type", "application/json")
        .header("accept", accept);
    if mode & 4 != 0 {
        req = req.header("mcp-session-id", "00000000000000000000000000000000");
    }
    let req = req.body(Body::from(body.to_vec())).unwrap();
    let status = api.rt.block_on(async move {
        let resp = tokio::time::timeout(std::time::Duration::from_secs(5), router.oneshot(req))
            .await
            .expect("MCP request took more than 5 s")
            .unwrap();
        let status = resp.status();
        let _ = resp.into_body().collect().await;
        status
    });
    assert_ne!(
        status,
        axum::http::StatusCode::INTERNAL_SERVER_ERROR,
        "MCP returned 500 for: {:?}",
        String::from_utf8_lossy(body)
    );
});
