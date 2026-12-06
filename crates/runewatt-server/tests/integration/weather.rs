//! `weather/subscribe_forecast` end to end: forecasts from a weather entity's attributes, from
//! `weather.get_forecasts` when the entity carries none, and the errors in between.

use futures::{SinkExt, StreamExt};
use runewatt_core::{Attributes, EntityId, ServiceDescription, SetStateOptions, SupportsResponse};
use runewatt_server::{Server, ServerOptions};
use serde_json::{Value, json};
use std::time::Duration;
use tokio_tungstenite::tungstenite::Message;

type Ws = tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

async fn start(dir: &tempfile::TempDir) -> Server {
    runewatt_server::start(ServerOptions {
        config_dir: dir.path().to_path_buf(),
        bind: "127.0.0.1:0".parse().unwrap(),
        demo: false,
        plugins: runewatt_server::plugins::PluginOptions { enabled: false, ..Default::default() },
        ..Default::default()
    })
    .await
    .unwrap()
}

async fn recv(ws: &mut Ws) -> Value {
    loop {
        let msg = tokio::time::timeout(Duration::from_secs(5), ws.next()).await.expect("timeout").unwrap().unwrap();
        if let Message::Text(t) = msg {
            return serde_json::from_str(&t).unwrap();
        }
    }
}

async fn send(ws: &mut Ws, v: Value) {
    ws.send(Message::Text(v.to_string().into())).await.unwrap();
}

async fn connect(server: &Server) -> Ws {
    let token = server.initial_token.clone().unwrap();
    let (mut ws, _) =
        tokio_tungstenite::connect_async(format!("ws://{}/api/websocket", server.local_addr)).await.unwrap();
    assert_eq!(recv(&mut ws).await["type"], "auth_required");
    send(&mut ws, json!({"type": "auth", "access_token": token})).await;
    assert_eq!(recv(&mut ws).await["type"], "auth_ok");
    ws
}

fn set(server: &Server, entity_id: &str, state: &str, attrs: Value) {
    let a: Attributes = serde_json::from_value(attrs).unwrap();
    server.runewatt.states.set(EntityId::new(entity_id).unwrap(), state, a, SetStateOptions::default()).unwrap();
}

fn day(t: f64) -> Value {
    json!({"datetime": "2026-12-07T12:00:00+00:00", "condition": "sunny", "temperature": t})
}

#[tokio::test]
async fn forecasts_from_attributes_follow_the_entity() {
    let dir = tempfile::tempdir().unwrap();
    let server = start(&dir).await;
    set(&server, "weather.home", "sunny", json!({"temperature": 3, "forecast": [day(4.0)]}));
    let mut ws = connect(&server).await;

    send(
        &mut ws,
        json!({"id": 1, "type": "weather/subscribe_forecast", "entity_id": "weather.home", "forecast_type": "daily"}),
    )
    .await;
    assert_eq!(recv(&mut ws).await, json!({"id": 1, "type": "result", "success": true, "result": null}));
    let first = recv(&mut ws).await;
    assert_eq!(first["event"], json!({"type": "daily", "forecast": [day(4.0)]}), "{first}");

    // Only the temperature now changes: no new forecast is sent. Then the forecast does.
    set(&server, "weather.home", "sunny", json!({"temperature": 5, "forecast": [day(4.0)]}));
    set(&server, "weather.home", "cloudy", json!({"temperature": 5, "forecast": [day(6.0)]}));
    let next = recv(&mut ws).await;
    assert_eq!(next["id"], 1);
    assert_eq!(next["event"]["forecast"], json!([day(6.0)]), "{next}");

    // No hourly forecast here, and no get_forecasts to ask.
    send(
        &mut ws,
        json!({"id": 2, "type": "weather/subscribe_forecast", "entity_id": "weather.home", "forecast_type": "hourly"}),
    )
    .await;
    assert_eq!(recv(&mut ws).await["error"]["code"], "not_supported");

    send(
        &mut ws,
        json!({"id": 3, "type": "weather/subscribe_forecast", "entity_id": "weather.nope", "forecast_type": "daily"}),
    )
    .await;
    assert_eq!(recv(&mut ws).await["error"]["code"], "not_found");
    send(
        &mut ws,
        json!({"id": 4, "type": "weather/subscribe_forecast", "entity_id": "weather.home", "forecast_type": "weekly"}),
    )
    .await;
    assert_eq!(recv(&mut ws).await["error"]["code"], "invalid_format");
}

#[tokio::test]
async fn forecasts_from_get_forecasts() {
    let dir = tempfile::tempdir().unwrap();
    let server = start(&dir).await;
    set(&server, "weather.away", "rainy", json!({"temperature": 11}));
    let desc = ServiceDescription { supports_response: SupportsResponse::Only, ..Default::default() };
    let rw = server.runewatt.clone();
    server
        .runewatt
        .services
        .register_fn("weather", "get_forecasts", desc, move |call| {
            let rw = rw.clone();
            async move {
                assert_eq!(call.data["type"], "hourly");
                let t =
                    rw.states.get_str("weather.away").map_or(0.0, |s| s.attributes["temperature"].as_f64().unwrap());
                Ok(Some(json!({"weather.away": {"forecast": [day(t + 1.0)]}})))
            }
        })
        .unwrap();
    let mut ws = connect(&server).await;

    send(
        &mut ws,
        json!({"id": 1, "type": "weather/subscribe_forecast", "entity_id": "weather.away", "forecast_type": "hourly"}),
    )
    .await;
    assert_eq!(recv(&mut ws).await["success"], true);
    assert_eq!(recv(&mut ws).await["event"], json!({"type": "hourly", "forecast": [day(12.0)]}));

    set(&server, "weather.away", "rainy", json!({"temperature": 13}));
    let next = recv(&mut ws).await;
    assert_eq!(next["event"]["forecast"], json!([day(14.0)]), "{next}");
}
