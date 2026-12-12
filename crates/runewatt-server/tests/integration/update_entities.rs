use runewatt_core::{Context, EntityId, Runewatt, ServiceError};
use runewatt_server::entity_services::EntityServiceRouter;
use serde_json::json;
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};
#[tokio::test]
async fn update_targets_preflight_capabilities_and_report_partial_delivery() {
    let h = Runewatt::new_in_memory();
    let router = EntityServiceRouter::new(h.clone());
    let count = Arc::new(AtomicUsize::new(0));
    for (name, bits) in [("one", 5), ("two", 5), ("readonly", 4), ("orphan", 5)] {
        h.states.set(EntityId::new(format!("update.{name}")).unwrap(),"on",json!({"supported_features":bits,"installed_version":"1.0.0","latest_version":"1.1.0","in_progress":false}).as_object().unwrap().clone(),Default::default()).unwrap();
    }
    let good = count.clone();
    router.claim(
        "update.one".parse().unwrap(),
        "one",
        Arc::new(move |call| {
            good.fetch_add(1, Ordering::SeqCst);
            assert_eq!(call.data["entity_id"], json!(["update.one"]));
            Box::pin(async { Ok(None) })
        }),
    );
    for id in ["update.two", "update.readonly"] {
        router.claim(
            id.parse().unwrap(),
            id,
            Arc::new(|_| Box::pin(async { Err(ServiceError::Failed("lost acknowledgment".into())) })),
        );
    }
    let send = |ids: Vec<&'static str>, data: serde_json::Value| {
        h.services.call(
            "update",
            "install",
            data.as_object().unwrap().clone(),
            Some(json!({"entity_id":ids}).as_object().unwrap().clone()),
            Context::new(),
            false,
        )
    };
    for ids in [
        vec![],
        vec!["update.one", "update.readonly"],
        vec!["update.one", "update.orphan"],
        vec!["update.one", "light.other"],
    ] {
        assert!(send(ids, json!({})).await.is_err());
    }
    for data in [json!({"backup":true}), json!({"version":"2.0.0"}), json!({"version":3}), json!({"backup":"false"})] {
        assert!(send(vec!["update.one"], data).await.is_err());
    }
    assert_eq!(count.load(Ordering::SeqCst), 0);
    assert!(send(vec!["update.one", "update.two"], json!({})).await.is_err());
    assert_eq!(count.load(Ordering::SeqCst), 1);
    send(vec!["update.one"], json!({})).await.unwrap();
    assert_eq!(count.load(Ordering::SeqCst), 2);
    for (state, attrs) in [
        ("unavailable", json!({"supported_features":5})),
        ("on", json!({"supported_features":5,"in_progress":true})),
        ("off", json!({"supported_features":5})),
    ] {
        h.states
            .set("update.one".parse().unwrap(), state, attrs.as_object().unwrap().clone(), Default::default())
            .unwrap();
        assert!(send(vec!["update.one"], json!({})).await.is_err());
    }
    assert_eq!(count.load(Ordering::SeqCst), 2);
}
