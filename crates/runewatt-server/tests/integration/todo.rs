use runewatt_core::{Context, EntityId, Runewatt, ServiceCall, ServiceError, ServiceHandler, SetStateOptions};
use runewatt_server::entity_services::EntityServiceRouter;
use serde_json::{Value, json};
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

fn answer(items: Value, calls: Arc<AtomicUsize>) -> ServiceHandler {
    Arc::new(move |call: ServiceCall| {
        let items = items.clone();
        let calls = calls.clone();
        Box::pin(async move {
            calls.fetch_add(1, Ordering::SeqCst);
            assert_eq!(call.data["entity_id"], json!(call.targets()));
            assert!(!call.data.contains_key("area_id"));
            if call.service != "get_items" {
                return Ok(None);
            }
            Ok(Some(Value::Object(call.targets().iter().map(|id| (id.to_string(), json!({"items":items}))).collect())))
        })
    })
}
async fn call(h: &Runewatt, service: &str, ids: &[&str], data: Value) -> Result<Option<Value>, ServiceError> {
    h.services
        .call(
            "todo",
            service,
            data.as_object().unwrap().clone(),
            Some(json!({"entity_id":ids}).as_object().unwrap().clone()),
            Context::new(),
            service == "get_items",
        )
        .await
}

#[tokio::test]
async fn todo_reads_merge_providers_filter_status_and_keep_distinct_uids() {
    let h = Runewatt::new_in_memory();
    let router = EntityServiceRouter::new(h.clone());
    let calls = Arc::new(AtomicUsize::new(0));
    let items = json!([{"uid":"one","summary":"Same name","status":"needs_action"},{"uid":"two","summary":"Same name","status":"completed","due":"2026-01-01T09:00:00-05:00"}]);
    for (id, owner) in [("todo.work", "a"), ("todo.home", "a"), ("todo.shop", "b")] {
        router.claim(EntityId::new(id).unwrap(), owner, answer(items.clone(), calls.clone()));
    }
    let result = call(&h, "get_items", &["todo.work", "todo.home", "todo.shop"], json!({})).await.unwrap().unwrap();
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    assert_eq!(result.as_object().unwrap().len(), 3);
    assert_eq!(result["todo.work"]["items"].as_array().unwrap().len(), 1);
    let result =
        call(&h, "get_items", &["todo.work"], json!({"status":["needs_action","completed"]})).await.unwrap().unwrap();
    assert_eq!(result["todo.work"]["items"].as_array().unwrap().len(), 2);
    assert_eq!(result["todo.work"]["items"][1]["due"], "2026-01-01T14:00:00+00:00");
    assert_eq!(h.services.as_json()["todo"]["get_items"]["response"]["optional"], false);
}

#[tokio::test]
async fn todo_invalid_input_and_missing_owners_fail_before_writes() {
    let h = Runewatt::new_in_memory();
    h.config.write().time_zone = "America/New_York".into();
    let router = EntityServiceRouter::new(h.clone());
    let calls = Arc::new(AtomicUsize::new(0));
    router.claim(EntityId::new("todo.work").unwrap(), "a", answer(json!([]), calls.clone()));
    for (service, ids, data) in [
        ("add_item", vec!["todo.work", "todo.missing"], json!({"item":"Test"})),
        ("update_item", vec!["todo.work"], json!({"item":"uid"})),
        ("update_item", vec!["todo.work"], json!({"item":"uid","status":"completed","expected_revision":"v1"})),
        ("add_item", vec!["todo.work"], json!({"item":"Test","due_datetime":"2026-11-01T01:30:00"})),
        ("remove_item", vec![], json!({"item":"uid"})),
        ("get_items", vec!["todo.work"], json!({"status":"bogus"})),
        ("get_items", vec!["todo.work"], json!({"code":"private"})),
    ] {
        assert!(call(&h, service, &ids, data).await.is_err());
    }
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    h.states
        .set(
            EntityId::new("todo.work").unwrap(),
            "1",
            json!({"supports_revision":true}).as_object().unwrap().clone(),
            SetStateOptions::default(),
        )
        .unwrap();
    call(&h, "update_item", &["todo.work"], json!({"item":"uid","status":"completed","expected_revision":"v1"}))
        .await
        .unwrap();
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn todo_moves_go_only_to_one_list_that_can_reorder() {
    let h = Runewatt::new_in_memory();
    let router = EntityServiceRouter::new(h.clone());
    let calls = Arc::new(AtomicUsize::new(0));
    for (id, features) in [("todo.work", 1 | 2 | 4), ("todo.home", 1 | 2 | 4 | 8), ("todo.shop", 8)] {
        let attrs = json!({"supported_features": features}).as_object().unwrap().clone();
        h.states.set(EntityId::new(id).unwrap(), "0", attrs, SetStateOptions::default()).unwrap();
        router.claim(EntityId::new(id).unwrap(), "a", answer(json!([]), calls.clone()));
    }
    let moved = |ids: &'static [&'static str]| call(&h, "move_item", ids, json!({"item":"one"}));
    assert!(matches!(moved(&["todo.work"]).await, Err(ServiceError::Validation(_))), "no move feature");
    assert!(matches!(moved(&["todo.home", "todo.shop"]).await, Err(ServiceError::Validation(_))), "one list");
    let unknown = call(&h, "move_item", &["todo.home"], json!({"item":"one","status":"completed"})).await;
    assert!(matches!(unknown, Err(ServiceError::Validation(_))));
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    moved(&["todo.home"]).await.unwrap();
    call(&h, "move_item", &["todo.home"], json!({"item":"one","previous_uid":"two"})).await.unwrap();
    assert_eq!(calls.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn todo_failed_owner_cannot_be_hidden_by_a_successful_write() {
    let h = Runewatt::new_in_memory();
    let router = EntityServiceRouter::new(h.clone());
    let calls = Arc::new(AtomicUsize::new(0));
    router.claim(EntityId::new("todo.good").unwrap(), "a", answer(json!([]), calls.clone()));
    let failed = calls.clone();
    router.claim(
        EntityId::new("todo.bad").unwrap(),
        "b",
        Arc::new(move |_| {
            failed.fetch_add(1, Ordering::SeqCst);
            Box::pin(async { Err(ServiceError::Failed("remote-private-secret".into())) })
        }),
    );
    let error = call(&h, "add_item", &["todo.good", "todo.bad"], json!({"item":"Test"})).await.unwrap_err().to_string();
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    assert!(error.contains("some changes"));
    assert!(!error.contains("remote-private-secret"));
}

#[tokio::test]
async fn todo_reads_refuse_partial_foreign_duplicate_and_oversized_results() {
    let h = Runewatt::new_in_memory();
    let router = EntityServiceRouter::new(h.clone());
    let item = json!({"uid":"one","summary":"One","status":"needs_action"});
    for result in [
        None,
        Some(json!({})),
        Some(json!({"todo.foreign":{"items":[]}})),
        Some(json!({"todo.work":{"items":[item,item]}})),
        Some(json!({"todo.work":{"items":[{"uid":"one","summary":"Bad","status":"cancelled"}]}})),
        Some(json!({"todo.work":{"items":vec![item;10001]}})),
    ] {
        router.claim(
            EntityId::new("todo.work").unwrap(),
            "a",
            Arc::new(move |_| {
                let result = result.clone();
                Box::pin(async move { Ok(result) })
            }),
        );
        assert!(call(&h, "get_items", &["todo.work"], json!({})).await.is_err());
    }
    let huge: Vec<_> = (0..700)
        .map(|i| json!({"uid":i.to_string(),"summary":"x","status":"needs_action","description":"x".repeat(8192)}))
        .collect();
    router.claim(EntityId::new("todo.work").unwrap(), "a", answer(json!(huge), Arc::default()));
    assert!(call(&h, "get_items", &["todo.work"], json!({})).await.unwrap_err().to_string().contains("4 MiB"));
}

#[tokio::test]
async fn todo_websocket_reads_are_scoped_and_subscriptions_follow_item_revisions() {
    use futures::{SinkExt, StreamExt};
    use runewatt_api::{auth::TokenKind, scope::ScopeSet};
    use tokio_tungstenite::tungstenite::Message;
    type Ws = tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;
    async fn recv(ws: &mut Ws) -> Value {
        loop {
            let msg =
                tokio::time::timeout(std::time::Duration::from_secs(5), ws.next()).await.unwrap().unwrap().unwrap();
            if let Message::Text(t) = msg {
                return serde_json::from_str(&t).unwrap();
            }
        }
    }
    async fn send(ws: &mut Ws, value: Value) {
        ws.send(Message::Text(value.to_string().into())).await.unwrap();
    }
    let dir = tempfile::tempdir().unwrap();
    let server = runewatt_server::start(runewatt_server::ServerOptions {
        config_dir: dir.path().into(),
        bind: "127.0.0.1:0".parse().unwrap(),
        demo: false,
        plugins: runewatt_server::plugins::PluginOptions { enabled: false, ..Default::default() },
        ..Default::default()
    })
    .await
    .unwrap();
    let calls = Arc::new(AtomicUsize::new(0));
    let set = |id: &str, state: &str, revision: &str| {
        server
            .runewatt
            .states
            .set(
                EntityId::new(id).unwrap(),
                state,
                json!({"items_revision":revision}).as_object().unwrap().clone(),
                SetStateOptions::default(),
            )
            .unwrap()
    };
    for id in ["todo.work", "todo.private"] {
        set(id, "1", "one");
        server.entity_router().claim(EntityId::new(id).unwrap(),"fixture",answer(json!([{"uid":"one","summary":"Task","status":"needs_action"},{"uid":"two","summary":"Done","status":"completed"}]),calls.clone()));
    }
    let owner = server.auth.verify(server.initial_token.as_deref().unwrap()).unwrap();
    let (_, token) = server
        .auth
        .create_token_with(
            &owner.user.id,
            "Tasks read only",
            &ScopeSet::parse_all(&["states:read:todo.work"]).unwrap(),
            TokenKind::User,
            None,
        )
        .unwrap();
    let (mut ws, _) =
        tokio_tungstenite::connect_async(format!("ws://{}/api/websocket", server.local_addr)).await.unwrap();
    recv(&mut ws).await;
    send(&mut ws, json!({"type":"auth","access_token":token})).await;
    assert_eq!(recv(&mut ws).await["type"], "auth_ok");
    send(&mut ws, json!({"id":1,"type":"todo/item/list","entity_id":"todo.private"})).await;
    assert_eq!(recv(&mut ws).await["error"]["code"], "not_found");
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    send(&mut ws, json!({"id":2,"type":"todo/item/list","entity_id":"todo.work"})).await;
    assert_eq!(recv(&mut ws).await["result"]["items"].as_array().unwrap().len(), 2);
    send(&mut ws, json!({"id":3,"type":"todo/item/subscribe","entity_id":"todo.work"})).await;
    assert_eq!(recv(&mut ws).await["success"], true);
    assert_eq!(recv(&mut ws).await["event"]["items"].as_array().unwrap().len(), 2);
    set("todo.work", "1", "two");
    assert_eq!(recv(&mut ws).await["event"]["items"].as_array().unwrap().len(), 2);
    set("todo.work", "unavailable", "two");
    let failed = recv(&mut ws).await;
    assert!(failed["event"]["items"].is_null());
    assert_eq!(failed["event"]["error"], "unavailable");
    set("todo.work", "1", "three");
    assert_eq!(recv(&mut ws).await["event"]["items"].as_array().unwrap().len(), 2);
    send(&mut ws,json!({"id":4,"type":"call_service","domain":"todo","service":"remove_item","service_data":{"item":"one"},"target":{"entity_id":"todo.work"}})).await;
    assert_eq!(recv(&mut ws).await["error"]["code"], "unauthorized");
    send(&mut ws, json!({"id":5,"type":"todo/item/move","entity_id":"todo.work","uid":"one"})).await;
    assert_eq!(recv(&mut ws).await["error"]["code"], "unauthorized", "moving is a change, as any other");
    send(&mut ws, json!({"id":6,"type":"unsubscribe_events","subscription":3})).await;
    assert_eq!(recv(&mut ws).await["success"], true);
    set("todo.work", "unavailable", "four");
    send(&mut ws, json!({"id":7,"type":"todo/item/subscribe","entity_id":"todo.work"})).await;
    assert_eq!(recv(&mut ws).await["success"], true);
    assert_eq!(recv(&mut ws).await["event"]["error"], "unavailable");
    set("todo.work", "1", "five");
    assert_eq!(recv(&mut ws).await["event"]["items"].as_array().unwrap().len(), 2);
    server.shutdown().await.unwrap();
}
