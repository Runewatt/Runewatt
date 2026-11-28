//! The Home Assistant WebSocket protocol on a real socket: auth phase, id rules, every
//! command's params (including `subscribe_entities`, `call_service` targets, registries and
//! the `runewatt/*` extensions), batched arrays and malformed frames.
//!
//! Input: frames separated by 0x1e. Mode byte: bit 0 = send frames before authenticating
//! (fuzz the auth phase), bit 1 = use the limited token. After the frames a `ping` with a
//! fresh id must still be answered (or the server must have closed the socket on purpose);
//! a server that stops answering within 5 s is a finding, as is any panic.
#![no_main]
#[path = "api_common.rs"]
mod api_common;

use futures_util::{SinkExt, StreamExt};
use libfuzzer_sys::fuzz_target;
use serde_json::{Value, json};
use std::time::Duration;
use tokio_tungstenite::tungstenite::Message;

type Ws = tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

async fn connect(addr: std::net::SocketAddr) -> Ws {
    // disable_nagle: otherwise every small frame waits on a delayed ACK (~40 ms per input).
    let (ws, _) =
        tokio_tungstenite::connect_async_with_config(format!("ws://{addr}/api/websocket"), None, true).await.unwrap();
    ws
}

async fn recv_json(ws: &mut Ws) -> Option<Value> {
    loop {
        match tokio::time::timeout(Duration::from_secs(5), ws.next()).await {
            Err(_) => panic!("server sent nothing for 5 s"),
            Ok(None) | Ok(Some(Err(_))) => return None,
            Ok(Some(Ok(Message::Text(t)))) => return serde_json::from_str(&t).ok().or(Some(Value::Null)),
            Ok(Some(Ok(Message::Close(_)))) => return None,
            Ok(Some(Ok(_))) => continue,
        }
    }
}

fuzz_target!(|data: &[u8]| {
    let api = api_common::api();
    let Some((&mode, rest)) = data.split_first() else { return };
    let token = if mode & 2 == 0 { api.owner_token.clone() } else { api.limited_token.clone() };
    let frames: Vec<Vec<u8>> = rest.split(|b| *b == 0x1e).take(16).map(<[u8]>::to_vec).collect();
    api.rt.block_on(async move {
        let mut ws = connect(api.addr).await;
        let Some(first) = recv_json(&mut ws).await else { panic!("no auth_required") };
        assert_eq!(first["type"], "auth_required");
        let pre_auth = mode & 1 != 0;
        if !pre_auth {
            ws.send(Message::Text(json!({"type": "auth", "access_token": token}).to_string().into())).await.unwrap();
            let ok = recv_json(&mut ws).await.expect("auth reply");
            assert_eq!(ok["type"], "auth_ok", "{ok}");
        }
        for f in frames {
            let msg = match String::from_utf8(f) {
                Ok(s) => Message::Text(s.into()),
                Err(e) => Message::Binary(e.into_bytes().into()),
            };
            if ws.send(msg).await.is_err() {
                return; // server closed the socket (bad auth / format): allowed
            }
        }
        if pre_auth {
            // Drain until the server closes or answers; it must not hang.
            while recv_json(&mut ws).await.is_some() {}
            return;
        }
        // Liveness: a ping with an id larger than anything the fuzzer can have used.
        let id = u64::MAX / 2;
        if ws.send(Message::Text(json!({"id": id, "type": "ping"}).to_string().into())).await.is_err() {
            return;
        }
        loop {
            let Some(v) = recv_json(&mut ws).await else { return };
            let items = if let Value::Array(a) = v { a } else { vec![v] };
            if items.iter().any(|m| m["id"] == json!(id)) {
                return;
            }
        }
    });
});
