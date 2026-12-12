use runewatt_core::{Context, EntityId, Runewatt, ServiceError};
use runewatt_server::entity_services::EntityServiceRouter;
use serde_json::json;
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};
#[tokio::test]
async fn notify_targets_validate_before_dispatch_and_report_partial_delivery() {
    let h = Runewatt::new_in_memory();
    let router = EntityServiceRouter::new(h.clone());
    let count = Arc::new(AtomicUsize::new(0));
    let device = h
        .registries
        .devices
        .get_or_create(runewatt_core::registry::DeviceInfo {
            identifiers: vec![("test".into(), "mixed".into())],
            ..Default::default()
        })
        .unwrap();
    for (domain, object) in [("notify", "one"), ("light", "other")] {
        let registered = h
            .register_entity(runewatt_core::registry::EntityRegistration {
                domain: domain.into(),
                platform: "test".into(),
                unique_id: object.into(),
                suggested_object_id: Some(object.into()),
                device_id: Some(device.id.clone()),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(registered.entity_id.as_str(), format!("{domain}.{object}"));
    }
    for name in ["one", "two", "orphan"] {
        h.states
            .set(EntityId::new(format!("notify.{name}")).unwrap(), "unknown", Default::default(), Default::default())
            .unwrap();
    }
    let good = count.clone();
    router.claim(
        "notify.one".parse().unwrap(),
        "one",
        Arc::new(move |call| {
            good.fetch_add(1, Ordering::SeqCst);
            assert_eq!(call.data["entity_id"], json!(["notify.one"]));
            Box::pin(async { Ok(None) })
        }),
    );
    router.claim(
        "notify.two".parse().unwrap(),
        "two",
        Arc::new(|_| Box::pin(async { Err(ServiceError::Failed("lost acknowledgment".into())) })),
    );
    let send = |ids: Vec<&'static str>, data: serde_json::Value| {
        h.services.call(
            "notify",
            "send_message",
            data.as_object().unwrap().clone(),
            Some(json!({"entity_id":ids}).as_object().unwrap().clone()),
            Context::new(),
            false,
        )
    };
    for ids in [vec![], vec!["notify.one", "notify.orphan"], vec!["notify.one", "light.other"]] {
        assert!(send(ids, json!({"message":"hi"})).await.is_err());
    }
    for data in [json!({}), json!({"message":null}), json!({"message":"hi","title":3})] {
        assert!(send(vec!["notify.one"], data).await.is_err());
    }
    assert_eq!(count.load(Ordering::SeqCst), 0);
    assert!(send(vec!["notify.one", "notify.two"], json!({"message":"hi"})).await.is_err());
    assert_eq!(count.load(Ordering::SeqCst), 1);
    send(vec!["notify.one"], json!({"message":"hi"})).await.unwrap();
    assert_eq!(count.load(Ordering::SeqCst), 2);

    // Device/area expansion can include other domains; only notification entities receive it.
    h.services
        .call(
            "notify",
            "send_message",
            json!({"message":"device target"}).as_object().unwrap().clone(),
            Some(json!({"device_id":device.id}).as_object().unwrap().clone()),
            Context::new(),
            false,
        )
        .await
        .unwrap();
    assert_eq!(count.load(Ordering::SeqCst), 3);
}
