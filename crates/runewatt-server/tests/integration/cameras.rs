//! Cameras end to end against a real server: the `runewatt/camera/*` commands, the WebSocket
//! stream, snapshots, signed tokens, scopes and revocation. The camera is the tiny RTSP server
//! in tests/support, owned by a built-in test integration.

use crate::support;

use futures::future::BoxFuture;
use futures::{SinkExt, StreamExt};
use runewatt_core::{Attributes, EntityId, ServiceCall, ServiceError, ServiceHandler, SetStateOptions};
use runewatt_server::camera::CameraOptions;
use runewatt_server::{Server, ServerOptions};
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::Duration;
use support::rtsp_server;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio_tungstenite::tungstenite::Message;

type Ws = tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

const JPEG: &[u8] = b"\xff\xd8\xff\xe0 pretend jpeg \xff\xd9";

async fn start(dir: &tempfile::TempDir, cameras: CameraOptions) -> Server {
    runewatt_server::start(ServerOptions {
        config_dir: dir.path().to_path_buf(),
        bind: "127.0.0.1:0".parse().unwrap(),
        demo: false,
        plugins: runewatt_server::plugins::PluginOptions { enabled: false, ..Default::default() },
        cameras,
        ..Default::default()
    })
    .await
    .unwrap()
}

/// A camera entity owned by a built-in "test" integration that answers `stream_source`.
fn add_camera(server: &Server, entity_id: &str, answer: Value) {
    let id = EntityId::new(entity_id).unwrap();
    let mut a = Attributes::new();
    a.insert("friendly_name".into(), json!("Porch"));
    server.runewatt.states.set(id.clone(), "idle", a, SetStateOptions::default()).unwrap();
    let handler: ServiceHandler =
        Arc::new(move |call: ServiceCall| -> BoxFuture<'static, Result<Option<Value>, ServiceError>> {
            let answer = answer.clone();
            Box::pin(async move {
                assert_eq!(call.service, "stream_source");
                Ok(Some(answer))
            })
        });
    server.entity_router().claim(id, "test", handler);
}

/// A snapshot server: `/snap.jpg` (Basic admin:s3cret) and `/drawing.svg`.
async fn snapshot_server() -> std::net::SocketAddr {
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = l.local_addr().unwrap();
    tokio::spawn(async move {
        while let Ok((mut s, _)) = l.accept().await {
            tokio::spawn(async move {
                let mut buf = vec![0u8; 4096];
                let n = s.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]).to_string();
                let authed = req.contains("Authorization: Basic YWRtaW46czNjcmV0")
                    || req.contains("authorization: Basic YWRtaW46czNjcmV0");
                let (status, ctype, body): (&str, &str, &[u8]) = if req.starts_with("GET /drawing.svg") {
                    ("200 OK", "image/svg+xml", b"<svg/>")
                } else if !authed {
                    ("401 Unauthorized", "text/plain", b"no")
                } else {
                    ("200 OK", "image/jpeg", JPEG)
                };
                let auth = if status.starts_with("401") { "WWW-Authenticate: Basic realm=\"cam\"\r\n" } else { "" };
                let head = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: {ctype}\r\n{auth}Content-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = s.write_all(head.as_bytes()).await;
                let _ = s.write_all(body).await;
            });
        }
    });
    addr
}

async fn recv(ws: &mut Ws) -> Value {
    loop {
        match tokio::time::timeout(Duration::from_secs(5), ws.next()).await.expect("a message") {
            Some(Ok(Message::Text(t))) => return serde_json::from_str(&t).unwrap(),
            Some(Ok(Message::Close(_)) | Err(_)) | None => return json!({"type": "__closed"}),
            _ => continue,
        }
    }
}

async fn connect(server: &Server, token: &str) -> Ws {
    let (mut ws, _) =
        tokio_tungstenite::connect_async(format!("ws://{}/api/websocket", server.local_addr)).await.unwrap();
    assert_eq!(recv(&mut ws).await["type"], "auth_required");
    ws.send(Message::Text(json!({"type": "auth", "access_token": token}).to_string().into())).await.unwrap();
    assert_eq!(recv(&mut ws).await["type"], "auth_ok");
    ws
}

async fn call(ws: &mut Ws, id: u64, mut msg: Value) -> Value {
    msg["id"] = json!(id);
    ws.send(Message::Text(msg.to_string().into())).await.unwrap();
    loop {
        let m = recv(ws).await;
        if m["id"] == id && m["type"] == "result" {
            return m;
        }
    }
}

fn owner(server: &Server) -> String {
    server.initial_token.clone().unwrap()
}

async fn mint(server: &Server, scopes: &[&str]) -> (String, String) {
    let mut ws = connect(server, &owner(server)).await;
    let r = call(&mut ws, 1, json!({"type": "runewatt/tokens/create", "name": "viewer", "scopes": scopes})).await;
    assert_eq!(r["success"], true, "{r}");
    (r["result"]["token"].as_str().unwrap().to_owned(), r["result"]["record"]["id"].as_str().unwrap().to_owned())
}

/// Open the WebSocket stream; Err(status) if refused.
async fn open_stream(server: &Server, path: &str) -> Result<Ws, u16> {
    match tokio_tungstenite::connect_async(format!("ws://{}{path}", server.local_addr)).await {
        Ok((ws, _)) => Ok(ws),
        Err(tokio_tungstenite::tungstenite::Error::Http(r)) => Err(r.status().as_u16()),
        Err(e) => panic!("{e}"),
    }
}

/// The first `params` message and the first frame.
async fn first_frame(ws: &mut Ws) -> (Value, Vec<u8>) {
    let mut params = Value::Null;
    loop {
        match tokio::time::timeout(Duration::from_secs(10), ws.next()).await.expect("video").unwrap().unwrap() {
            Message::Text(t) => {
                let v: Value = serde_json::from_str(&t).unwrap();
                if v["type"] == "params" {
                    params = v;
                }
            }
            Message::Binary(b) => return (params, b.to_vec()),
            Message::Close(_) => panic!("closed"),
            _ => {}
        }
    }
}

fn get(server: &Server, path: &str) -> reqwest::RequestBuilder {
    reqwest::Client::new().get(format!("http://{}{path}", server.local_addr))
}

#[tokio::test]
async fn watching_a_camera_with_signed_tokens_and_scopes() {
    let dir = tempfile::tempdir().unwrap();
    let server = start(&dir, CameraOptions::default()).await;
    let cam = rtsp_server::start(Some(("admin", "s3cret"))).await;
    let snap = snapshot_server().await;
    add_camera(
        &server,
        "camera.porch",
        json!({"stream_url": cam.url(), "snapshot_url": format!("http://{snap}/snap.jpg"), "username": "admin", "password": "s3cret"}),
    );
    add_camera(&server, "camera.garage", json!({"stream_url": cam.url(), "username": "admin", "password": "s3cret"}));

    let mut ws = connect(&server, &owner(&server)).await;
    let r = call(&mut ws, 1, json!({"type": "runewatt/camera/stream", "entity_id": "camera.porch"})).await;
    assert_eq!(r["success"], true, "{r}");
    let s = &r["result"];
    assert_eq!(s["webrtc"], true);
    let text = s.to_string();
    assert!(
        !text.contains("s3cret") && !text.contains("rtsp://"),
        "the camera's address and password stay on the server: {text}"
    );
    let stream_path = s["stream_path"].as_str().unwrap().to_owned();
    let snapshot_path = s["snapshot_path"].as_str().unwrap().to_owned();
    let token = s["token"].as_str().unwrap().to_owned();

    // The stream: params, then a key frame in Annex B.
    let mut video = open_stream(&server, &stream_path).await.expect("stream opens");
    let (params, frame) = first_frame(&mut video).await;
    assert_eq!(params["codec"].as_str().unwrap().to_ascii_lowercase(), "avc1.42c01e", "{params}");
    assert_eq!((params["width"].as_u64(), params["height"].as_u64()), (Some(160), Some(120)));
    assert_eq!(frame[0] & 1, 1, "the first frame is a key frame");
    assert_eq!(&frame[9..13], &[0, 0, 0, 1], "Annex B after the 9-byte header");

    // A second viewer shares the camera connection.
    let mut video2 = open_stream(&server, &stream_path).await.unwrap();
    let (_, frame2) = first_frame(&mut video2).await;
    assert_eq!(frame2[0] & 1, 1);
    assert_eq!(cam.plays(), 1, "one camera connection for two viewers");
    let r = call(&mut ws, 2, json!({"type": "runewatt/camera/stream", "entity_id": "camera.porch"})).await;
    assert_eq!(r["result"]["status"]["state"], "live", "{r}");

    // Tokens are bound to their camera, and required.
    assert_eq!(
        open_stream(&server, &format!("/api/runewatt/camera/camera.garage/stream?token={token}")).await.err(),
        Some(401)
    );
    assert_eq!(open_stream(&server, "/api/runewatt/camera/camera.porch/stream").await.err(), Some(401));
    assert_eq!(
        open_stream(&server, "/api/runewatt/camera/camera.porch/stream?token=forged.token").await.err(),
        Some(401)
    );

    // Snapshots: with the camera token, or a bearer token that may read the camera.
    let resp = get(&server, &snapshot_path).send().await.unwrap();
    assert_eq!(resp.status(), 200);
    assert_eq!(resp.headers()["content-type"], "image/jpeg");
    assert_eq!(resp.headers()["x-content-type-options"], "nosniff");
    assert_eq!(resp.bytes().await.unwrap().as_ref(), JPEG);
    let resp = get(&server, "/api/camera_proxy/camera.porch").bearer_auth(owner(&server)).send().await.unwrap();
    assert_eq!(resp.status(), 200);
    assert_eq!(get(&server, "/api/camera_proxy/camera.porch").send().await.unwrap().status(), 401);
    assert_eq!(
        get(&server, &format!("/api/camera_proxy/camera.garage?token={token}")).send().await.unwrap().status(),
        401
    );
    let resp = get(&server, "/api/camera_proxy/camera.garage").bearer_auth(owner(&server)).send().await.unwrap();
    assert_eq!(resp.status(), 404, "the garage has no snapshot address");

    // A token that can't read cameras sees none.
    let (lights, _) = mint(&server, &["states:read:light.*"]).await;
    let mut lw = connect(&server, &lights).await;
    let r = call(&mut lw, 1, json!({"type": "runewatt/camera/stream", "entity_id": "camera.porch"})).await;
    assert_eq!(r["success"], false);
    assert_eq!(r["error"]["code"], "not_found", "{r}");
    let r =
        call(&mut lw, 2, json!({"type": "runewatt/camera/webrtc", "entity_id": "camera.porch", "offer": "v=0"})).await;
    assert_eq!(r["error"]["code"], "not_found", "{r}");
    assert_eq!(get(&server, "/api/camera_proxy/camera.porch").bearer_auth(&lights).send().await.unwrap().status(), 401);
    let r = call(&mut ws, 3, json!({"type": "runewatt/camera/stream", "entity_id": "camera.nowhere"})).await;
    assert_eq!(r["error"]["code"], "not_found");

    drop(video);
    drop(video2);
    server.shutdown().await.unwrap();
}

#[tokio::test]
async fn revoking_the_token_ends_its_streams() {
    let dir = tempfile::tempdir().unwrap();
    let server = start(&dir, CameraOptions::default()).await;
    let cam = rtsp_server::start(None).await;
    add_camera(&server, "camera.porch", json!({"stream_url": cam.url()}));
    let (token, token_id) = mint(&server, &["states:read:camera.*"]).await;
    let mut ws = connect(&server, &token).await;
    let r = call(&mut ws, 1, json!({"type": "runewatt/camera/stream", "entity_id": "camera.porch"})).await;
    let path = r["result"]["stream_path"].as_str().unwrap().to_owned();
    let mut video = open_stream(&server, &path).await.unwrap();
    first_frame(&mut video).await;

    let mut admin = connect(&server, &owner(&server)).await;
    let r = call(&mut admin, 1, json!({"type": "runewatt/tokens/revoke", "token_id": token_id})).await;
    assert_eq!(r["success"], true, "{r}");
    let closed = tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            match video.next().await {
                None | Some(Err(_) | Ok(Message::Close(_))) => break,
                _ => {}
            }
        }
    })
    .await;
    assert!(closed.is_ok(), "the stream ends when its token is revoked");
    assert_eq!(open_stream(&server, &path).await.err(), Some(401), "and its camera tokens stop working");
    server.shutdown().await.unwrap();
}

#[tokio::test]
async fn revoking_a_token_during_a_provider_snapshot_blocks_the_completed_frame() {
    for bearer in [false, true] {
        check_snapshot_revocation(bearer).await;
    }
}

async fn check_snapshot_revocation(bearer: bool) {
    use base64::{Engine, engine::general_purpose::STANDARD};
    let dir = tempfile::tempdir().unwrap();
    let server = start(&dir, CameraOptions::default()).await;
    let id: EntityId = "camera.still".parse().unwrap();
    server
        .runewatt
        .states
        .set(
            id.clone(),
            "idle",
            json!({"snapshot_only":true,"image_revision":"one"}).as_object().unwrap().clone(),
            Default::default(),
        )
        .unwrap();
    let entered = Arc::new(tokio::sync::Notify::new());
    let release = Arc::new(tokio::sync::Notify::new());
    let (started, go) = (entered.clone(), release.clone());
    let png = include_bytes!("../../../../web/public/icon-192.png");
    server.entity_router().claim(
        id,
        "test",
        Arc::new(move |call| {
            let (started, go) = (started.clone(), go.clone());
            Box::pin(async move {
                Ok(Some(match call.service.as_str() {
                    "stream_source" => json!({"snapshot_content":true}),
                    "content_source" => json!({"revision":"one","size":png.len(),"content_type":"image/png"}),
                    "content_chunk" => {
                        started.notify_one();
                        go.notified().await;
                        json!({"revision":"one","offset":0,"data":STANDARD.encode(png)})
                    }
                    _ => panic!("unexpected service"),
                }))
            })
        }),
    );
    let (token, token_id) = mint(&server, &["states:read:camera.still"]).await;
    let mut client = connect(&server, &token).await;
    let result = call(&mut client, 1, json!({"type":"runewatt/camera/stream","entity_id":"camera.still"})).await;
    assert_eq!(result["result"]["snapshot_only"], true);
    assert_eq!(result["result"]["webrtc"], false);
    let path = result["result"]["snapshot_path"].as_str().unwrap().to_owned();
    let request =
        if bearer { get(&server, "/api/camera_proxy/camera.still").bearer_auth(&token) } else { get(&server, &path) };
    let fetching = tokio::spawn(async move { request.send().await.unwrap() });
    tokio::time::timeout(Duration::from_secs(5), entered.notified()).await.unwrap();
    server.auth.revoke(&token_id).unwrap();
    release.notify_one();
    let response = fetching.await.unwrap();
    assert_eq!(response.status(), 401);
    assert!(!response.bytes().await.unwrap().starts_with(b"\x89PNG"));
    assert!(server.cameras.watch("camera.still").is_err());
    server.shutdown().await.unwrap();
}

#[tokio::test]
async fn bad_sources_viewer_limits_and_webrtc_signaling() {
    let dir = tempfile::tempdir().unwrap();
    let server = start(&dir, CameraOptions { max_viewers: 1, ..Default::default() }).await;
    let cam = rtsp_server::start(None).await;
    let snap = snapshot_server().await;
    add_camera(
        &server,
        "camera.porch",
        json!({"stream_url": cam.url(), "snapshot_url": format!("http://{snap}/drawing.svg")}),
    );
    add_camera(&server, "camera.web", json!({"stream_url": "http://example.com/live.m3u8"}));

    let mut ws = connect(&server, &owner(&server)).await;
    let r = call(&mut ws, 1, json!({"type": "runewatt/camera/stream", "entity_id": "camera.porch"})).await;
    let s = r["result"].clone();

    // An SVG "snapshot" could carry script; it's refused.
    let resp = get(&server, s["snapshot_path"].as_str().unwrap()).send().await.unwrap();
    assert_eq!(resp.status(), 502);
    assert!(resp.text().await.unwrap().contains("instead of a picture"));

    // One viewer allowed.
    let mut v1 = open_stream(&server, s["stream_path"].as_str().unwrap()).await.unwrap();
    first_frame(&mut v1).await;
    assert_eq!(open_stream(&server, s["stream_path"].as_str().unwrap()).await.err(), Some(429));

    // WebRTC signaling: a real offer gets an ICE-lite answer (media is tested in the unit tests).
    drop(v1);
    tokio::time::sleep(Duration::from_millis(100)).await;
    runewatt_webrtc_crypto::default_provider().install_process_default();
    let mut rtc = str0m::RtcConfig::new().build(std::time::Instant::now());
    let mut api = rtc.sdp_api();
    api.add_media(str0m::media::MediaKind::Video, str0m::media::Direction::RecvOnly, None, None, None);
    let (offer, _pending) = api.apply().unwrap();
    let r = call(
        &mut ws,
        2,
        json!({"type": "runewatt/camera/webrtc", "entity_id": "camera.porch", "offer": offer.to_sdp_string()}),
    )
    .await;
    assert_eq!(r["success"], true, "{r}");
    let answer = r["result"]["answer"].as_str().unwrap();
    assert!(answer.contains("a=ice-lite") && answer.contains("H264"), "{answer}");
    let r =
        call(&mut ws, 3, json!({"type": "runewatt/camera/webrtc", "entity_id": "camera.porch", "offer": "nonsense"}))
            .await;
    assert_eq!(r["success"], false);

    // A camera whose source isn't RTSP: the stream says why while it waits.
    let r = call(&mut ws, 4, json!({"type": "runewatt/camera/stream", "entity_id": "camera.web"})).await;
    let mut v = open_stream(&server, r["result"]["stream_path"].as_str().unwrap()).await.unwrap();
    let mut why = String::new();
    for _ in 0..4 {
        let m = recv(&mut v).await;
        if m["type"] == "status" && m["state"] == "retrying" {
            why = m["message"].as_str().unwrap_or("").to_owned();
            break;
        }
    }
    assert!(why.contains("only rtsp://"), "{why}");
    server.shutdown().await.unwrap();
}

/// For trying the web player in a real browser: serves web/dist on 127.0.0.1:8781 with
/// `camera.porch` (the test camera) and prints the owner token. Run with
/// `cargo test -p runewatt-server --test cameras manual_browser_session -- --ignored --nocapture`.
#[tokio::test]
#[ignore]
async fn manual_browser_session() {
    let dir = tempfile::tempdir().unwrap();
    let web = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../web/dist");
    let server = runewatt_server::start(ServerOptions {
        config_dir: dir.path().to_path_buf(),
        bind: "127.0.0.1:8781".parse().unwrap(),
        web_dir: Some(web),
        demo: false,
        plugins: runewatt_server::plugins::PluginOptions { enabled: false, ..Default::default() },
        ..Default::default()
    })
    .await
    .unwrap();
    let cam = rtsp_server::start(None).await;
    add_camera(&server, "camera.porch", json!({"stream_url": cam.url()}));
    println!("TOKEN {}", owner(&server));
    tokio::time::sleep(Duration::from_secs(900)).await;
}
