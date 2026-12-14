//! Calendar action routing and REST permissions against real service registries and HTTP.
use runewatt_api::{auth::TokenKind, scope::ScopeSet};
use runewatt_core::{Context, EntityId, Runewatt, ServiceCall, ServiceError, ServiceHandler, SetStateOptions};
use runewatt_server::{ServerOptions, entity_services::EntityServiceRouter};
use serde_json::{Value, json};
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};
use std::time::Duration;

fn data() -> serde_json::Map<String, Value> {
    json!({"start_date_time":"2026-03-01T00:00:00Z","duration":{"days":3}}).as_object().unwrap().clone()
}

async fn read(h: &Runewatt, ids: &[&str]) -> Result<Option<Value>, ServiceError> {
    h.services
        .call(
            "calendar",
            "get_events",
            data(),
            Some(json!({"entity_id":ids}).as_object().unwrap().clone()),
            Context::new(),
            true,
        )
        .await
}

fn answer(events: Value, calls: Arc<AtomicUsize>) -> ServiceHandler {
    Arc::new(move |call: ServiceCall| {
        calls.fetch_add(1, Ordering::SeqCst);
        let events = events.clone();
        Box::pin(async move {
            assert!(call.data.get("duration").is_none());
            assert!(call.data["start_date_time"].as_str().unwrap().ends_with("+00:00"));
            assert_eq!(call.data["entity_id"], json!(call.targets()));
            let mut result = serde_json::Map::new();
            for id in call.targets() {
                result.insert(id.to_string(), json!({"events":events}));
            }
            Ok(Some(Value::Object(result)))
        })
    })
}

#[tokio::test]
async fn calendar_merges_owners_and_keeps_distinct_events() {
    let h = Runewatt::new_in_memory();
    let router = EntityServiceRouter::new(h.clone());
    let calls = Arc::new(AtomicUsize::new(0));
    let events = json!([
        {"summary":"Meeting","start":"2026-03-02T09:00:00-05:00","end":"2026-03-02T10:00:00-05:00","uid":"a"},
        {"summary":"Meeting","start":"2026-03-02T09:00:00-05:00","end":"2026-03-02T10:00:00-05:00","uid":"b"}
    ]);
    for (id, owner) in [("calendar.one", "a"), ("calendar.two", "a"), ("calendar.three", "b")] {
        router.claim(EntityId::new(id).unwrap(), owner, answer(events.clone(), calls.clone()));
    }
    let response = read(&h, &["calendar.one", "calendar.two", "calendar.three"]).await.unwrap().unwrap();
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    assert_eq!(response.as_object().unwrap().len(), 3);
    assert_eq!(response["calendar.three"]["events"].as_array().unwrap().len(), 2);
    assert_eq!(response["calendar.one"]["events"][0]["start"], "2026-03-02T14:00:00+00:00");
    assert_eq!(h.services.as_json()["calendar"]["get_events"]["response"]["optional"], false);
}

#[tokio::test]
async fn calendar_all_day_bounds_use_each_calendar_timezone() {
    let h = Runewatt::new_in_memory();
    h.config.write().time_zone = "UTC".into();
    let router = EntityServiceRouter::new(h.clone());
    let calls = Arc::new(AtomicUsize::new(0));
    for (id, zone) in [("calendar.ny", "America/New_York"), ("calendar.tokyo", "Asia/Tokyo")] {
        let id = EntityId::new(id).unwrap();
        h.states
            .set(id.clone(), "off", json!({"time_zone":zone}).as_object().unwrap().clone(), SetStateOptions::default())
            .unwrap();
        router.claim(
            id,
            zone,
            answer(json!([{"summary":"Day","start":"2026-03-08","end":"2026-03-09"}]), calls.clone()),
        );
    }
    let result = h
        .services
        .call(
            "calendar",
            "get_events",
            json!({"start_date_time":"2026-03-09T02:00:00Z","duration":{"hours":1}}).as_object().unwrap().clone(),
            Some(json!({"entity_id":["calendar.ny","calendar.tokyo"]}).as_object().unwrap().clone()),
            Context::new(),
            true,
        )
        .await
        .unwrap()
        .unwrap();
    assert_eq!(result["calendar.ny"]["events"].as_array().unwrap().len(), 1);
    assert!(result["calendar.tokyo"]["events"].as_array().unwrap().is_empty());
}

#[tokio::test]
async fn calendar_refuses_missing_malformed_foreign_and_partial_answers() {
    let h = Runewatt::new_in_memory();
    let router = EntityServiceRouter::with_deadline(h.clone(), Duration::from_millis(20));
    let calls = Arc::new(AtomicUsize::new(0));
    router.claim(EntityId::new("calendar.good").unwrap(), "good", answer(json!([]), calls.clone()));
    assert!(read(&h, &["calendar.good", "calendar.unowned"]).await.is_err());
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    assert!(read(&h, &[]).await.is_err());
    let invalid = [
        None,
        Some(json!({"calendar.bad":{"events":[]},"calendar.secret":{"events":[]}})),
        Some(json!({"calendar.secret":{"events":[]}})),
        Some(json!({"calendar.bad":{"events":[{"summary":"bad","start":"no","end":"no"}]}})),
        Some(json!({"calendar.bad":{"events":{}}})),
    ];
    for value in invalid {
        router.claim(
            EntityId::new("calendar.bad").unwrap(),
            "bad",
            Arc::new(move |_| {
                let value = value.clone();
                Box::pin(async move { Ok(value) })
            }),
        );
        assert!(read(&h, &["calendar.good", "calendar.bad"]).await.is_err());
    }
    router.claim(
        EntityId::new("calendar.bad").unwrap(),
        "bad",
        Arc::new(|_| Box::pin(async { Err(ServiceError::Failed("private-token-and-event".into())) })),
    );
    let error = read(&h, &["calendar.good", "calendar.bad"]).await.unwrap_err().to_string();
    assert!(!error.contains("private-token"));
    router.claim(EntityId::new("calendar.bad").unwrap(), "bad", Arc::new(|_| Box::pin(std::future::pending())));
    assert!(read(&h, &["calendar.good", "calendar.bad"]).await.is_err());
}

#[tokio::test]
async fn calendar_validates_range_before_contacting_providers_and_handles_dst() {
    let h = Runewatt::new_in_memory();
    h.config.write().time_zone = "America/New_York".into();
    let router = EntityServiceRouter::new(h.clone());
    let calls = Arc::new(AtomicUsize::new(0));
    router.claim(EntityId::new("calendar.home").unwrap(), "home", answer(json!([]), calls.clone()));
    for start in ["2026-03-08T02:30:00", "2026-11-01T01:30:00", "bad"] {
        let data = json!({"entity_id":"calendar.home","start_date_time":start,"duration":{"hours":1}});
        assert!(
            h.services
                .call("calendar", "get_events", data.as_object().unwrap().clone(), None, Context::new(), true)
                .await
                .is_err()
        );
    }
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    let data =
        json!({"entity_id":"calendar.home","start_date_time":"2026-11-01T01:30:00-04:00","duration":{"hours":1}});
    h.services
        .call("calendar", "get_events", data.as_object().unwrap().clone(), None, Context::new(), true)
        .await
        .unwrap();
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn calendar_response_limits_fail_instead_of_truncating() {
    let h = Runewatt::new_in_memory();
    let router = EntityServiceRouter::new(h.clone());
    let event = json!({"summary":"Meeting","start":"2026-03-02T12:00:00Z","end":"2026-03-02T13:00:00Z"});
    let calls = Arc::new(AtomicUsize::new(0));
    for id in ["calendar.one", "calendar.two"] {
        router.claim(EntityId::new(id).unwrap(), id, answer(json!(vec![event.clone(); 5001]), calls.clone()));
    }
    assert!(read(&h, &["calendar.one", "calendar.two"]).await.unwrap_err().to_string().contains("10000"));
    let mut large = event;
    large["description"] = json!("x".repeat(60_000));
    router.claim(EntityId::new("calendar.one").unwrap(), "one", answer(json!(vec![large; 75]), calls.clone()));
    assert!(read(&h, &["calendar.one"]).await.unwrap_err().to_string().contains("4 MiB"));
}

#[tokio::test]
async fn calendar_rest_read_scope_filtering_errors_and_date_shapes() {
    let dir = tempfile::tempdir().unwrap();
    let server = runewatt_server::start(ServerOptions {
        config_dir: dir.path().into(),
        bind: "127.0.0.1:0".parse().unwrap(),
        demo: false,
        plugins: runewatt_server::plugins::PluginOptions { enabled: false, ..Default::default() },
        ..Default::default()
    })
    .await
    .unwrap();
    let calls = Arc::new(AtomicUsize::new(0));
    for id in ["calendar.home", "calendar.private"] {
        let id = EntityId::new(id).unwrap();
        server
            .runewatt
            .states
            .set(
                id.clone(),
                "off",
                json!({"friendly_name":"Home"}).as_object().unwrap().clone(),
                SetStateOptions::default(),
            )
            .unwrap();
        server.entity_router().claim(
            id,
            "fixture",
            answer(
                json!([
                    {"summary":"Holiday","start":"2026-03-02","end":"2026-03-03"},
                    {"summary":"Meeting","start":"2026-03-02T12:00:00Z","end":"2026-03-02T13:00:00Z"}
                ]),
                calls.clone(),
            ),
        );
    }
    let principal = server.auth.verify(server.initial_token.as_deref().unwrap()).unwrap();
    let (_, token) = server
        .auth
        .create_token_with(
            &principal.user.id,
            "Calendar reader",
            &ScopeSet::parse_all(&["states:read:calendar.home"]).unwrap(),
            TokenKind::User,
            None,
        )
        .unwrap();
    let client = reqwest::Client::new();
    let base = format!("http://{}", server.local_addr);
    let response = client.get(format!("{base}/api/calendars")).bearer_auth(&token).send().await.unwrap();
    assert_eq!(response.status(), 200);
    assert_eq!(response.json::<Value>().await.unwrap(), json!([{"entity_id":"calendar.home","name":"Home"}]));
    for entity in ["calendar.private", "calendar.missing", "light.home"] {
        assert_eq!(
            client.get(format!("{base}/api/calendars/{entity}")).bearer_auth(&token).send().await.unwrap().status(),
            404
        );
    }
    assert_eq!(
        client.get(format!("{base}/api/calendars/calendar.home")).bearer_auth(&token).send().await.unwrap().status(),
        400
    );
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    let url = format!("{base}/api/calendars/calendar.home?start=2026-03-02T00:00:00Z&end=2026-03-03T00:00:00Z");
    let response = client.get(&url).bearer_auth(&token).send().await.unwrap();
    assert_eq!(response.status(), 200);
    let events: Value = response.json().await.unwrap();
    assert_eq!(events[0]["start"], json!({"date":"2026-03-02"}));
    assert_eq!(events[0]["end"], json!({"date":"2026-03-03"}));
    assert_eq!(events[1]["start"], json!({"dateTime":"2026-03-02T12:00:00+00:00"}));
    // Read-only permission does not grant arbitrary service calls.
    assert_eq!(
        client
            .post(format!("{base}/api/services/calendar/get_events?return_response"))
            .bearer_auth(&token)
            .json(&json!({"entity_id":"calendar.home","duration":{"hours":1}}))
            .send()
            .await
            .unwrap()
            .status(),
        401
    );
    server.entity_router().release_owner("fixture");
    assert_eq!(client.get(&url).bearer_auth(&token).send().await.unwrap().status(), 503);
    assert_eq!(client.get(&url).send().await.unwrap().status(), 401);
    server.shutdown().await.unwrap();
}

#[tokio::test]
async fn calendar_websocket_reads_are_scoped_bounded_and_isolate_failures() {
    use futures::{SinkExt, StreamExt};
    use tokio_tungstenite::tungstenite::Message;
    type Ws = tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;
    async fn recv(ws: &mut Ws) -> Value {
        loop {
            let msg = tokio::time::timeout(Duration::from_secs(5), ws.next()).await.unwrap().unwrap().unwrap();
            if let Message::Text(t) = msg {
                return serde_json::from_str(&t).unwrap();
            }
        }
    }
    async fn send(ws: &mut Ws, value: Value) {
        ws.send(Message::Text(value.to_string().into())).await.unwrap();
    }
    let dir = tempfile::tempdir().unwrap();
    let server = runewatt_server::start(ServerOptions {
        config_dir: dir.path().into(),
        bind: "127.0.0.1:0".parse().unwrap(),
        demo: false,
        plugins: runewatt_server::plugins::PluginOptions { enabled: false, ..Default::default() },
        ..Default::default()
    })
    .await
    .unwrap();
    let calls = Arc::new(AtomicUsize::new(0));
    for (id, owner) in [("calendar.home", "fixture"), ("calendar.work", "work"), ("calendar.private", "fixture")] {
        let id = EntityId::new(id).unwrap();
        server.runewatt.states.set(id.clone(), "off", serde_json::Map::new(), SetStateOptions::default()).unwrap();
        server.entity_router().claim(
            id,
            owner,
            answer(json!([{"summary":"Trip","start":"2026-03-02","end":"2026-03-09"}]), calls.clone()),
        );
    }
    let principal = server.auth.verify(server.initial_token.as_deref().unwrap()).unwrap();
    let (_, token) = server
        .auth
        .create_token_with(
            &principal.user.id,
            "Calendar wall",
            &ScopeSet::parse_all(&["states:read:calendar.home", "states:read:calendar.work"]).unwrap(),
            TokenKind::User,
            None,
        )
        .unwrap();
    let (mut ws, _) =
        tokio_tungstenite::connect_async(format!("ws://{}/api/websocket", server.local_addr)).await.unwrap();
    recv(&mut ws).await;
    send(&mut ws, json!({"type":"auth","access_token":token})).await;
    assert_eq!(recv(&mut ws).await["type"], "auth_ok");
    let ask = |id: u64, ids: Value, start: &str, end: &str| json!({"id":id,"type":"runewatt/calendars/events","entity_ids":ids,"start":start,"end":end});
    send(&mut ws, ask(1, json!(["calendar.home", "calendar.private"]), "2026-03-01T00:00:00Z", "2026-03-08T00:00:00Z"))
        .await;
    assert_eq!(recv(&mut ws).await["error"]["code"], "not_found");
    send(&mut ws, ask(2, json!(["calendar.home"]), "2026-03-01T00:00:00Z", "2027-03-03T00:00:00Z")).await;
    assert_eq!(recv(&mut ws).await["error"]["code"], "invalid_format");
    send(&mut ws, ask(3, json!([]), "2026-03-01T00:00:00Z", "2026-03-08T00:00:00Z")).await;
    assert_eq!(recv(&mut ws).await["error"]["code"], "invalid_format");
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    // A six-month window for the coming-up card is within bounds.
    send(
        &mut ws,
        ask(4, json!(["calendar.home", "calendar.work"]), "2026-03-01T00:00:00-05:00", "2026-09-01T00:00:00-04:00"),
    )
    .await;
    let answer = recv(&mut ws).await;
    assert_eq!(answer["result"]["calendar.home"]["events"][0]["summary"], "Trip");
    assert_eq!(answer["result"]["calendar.work"]["events"][0]["end"], "2026-03-09");
    // One provider gone: its calendar is marked, the other still answers.
    server.entity_router().release_owner("work");
    send(&mut ws, ask(5, json!(["calendar.home", "calendar.work"]), "2026-03-01T00:00:00Z", "2026-03-08T00:00:00Z"))
        .await;
    let answer = recv(&mut ws).await;
    assert_eq!(answer["result"]["calendar.work"], json!({"error":"unavailable"}));
    assert_eq!(answer["result"]["calendar.home"]["events"].as_array().unwrap().len(), 1);
    server.shutdown().await.unwrap();
}
