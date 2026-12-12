use runewatt_core::{Context, EntityId, Runewatt, ServiceError};
use runewatt_server::entity_services::EntityServiceRouter;
use serde_json::json;
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};
#[tokio::test]
async fn infrared_routes_bind_roles_single_reads_and_explicit_or_device_codes() {
    let h = Runewatt::new_in_memory();
    let router = EntityServiceRouter::new(h.clone());
    let count = Arc::new(AtomicUsize::new(0));
    let device = h
        .registries
        .devices
        .get_or_create(runewatt_core::registry::DeviceInfo {
            identifiers: vec![("test".into(), "ir".into())],
            ..Default::default()
        })
        .unwrap();
    for name in ["one", "receiver"] {
        let e = h
            .register_entity(runewatt_core::registry::EntityRegistration {
                domain: "infrared".into(),
                platform: "test".into(),
                unique_id: name.into(),
                suggested_object_id: Some(name.into()),
                device_id: Some(device.id.clone()),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(e.entity_id.as_str(), format!("infrared.{name}"));
    }
    for (name, role) in [("one", "emitter"), ("two", "emitter"), ("receiver", "receiver"), ("orphan", "emitter")] {
        h.states
            .set(
                EntityId::new(format!("infrared.{name}")).unwrap(),
                "unknown",
                json!({"device_class":role,"has_signal":true}).as_object().unwrap().clone(),
                Default::default(),
            )
            .unwrap();
    }
    let good = count.clone();
    router.claim(
        "infrared.one".parse().unwrap(),
        "one",
        Arc::new(move |c| {
            good.fetch_add(1, Ordering::SeqCst);
            assert_eq!(c.data["entity_id"], json!(["infrared.one"]));
            assert_eq!(c.data["code"], "NEC:4:8");
            Box::pin(async { Ok(None) })
        }),
    );
    router.claim(
        "infrared.two".parse().unwrap(),
        "two",
        Arc::new(|_| Box::pin(async { Err(ServiceError::Failed("lost ack".into())) })),
    );
    router.claim(
        "infrared.receiver".parse().unwrap(),
        "receiver",
        Arc::new(|c| {
            assert_eq!(c.service, "get_signal");
            Box::pin(async { Ok(Some(json!({"timings":[9000,-4500,562],"modulation":38000}))) })
        }),
    );
    let send = |ids: Vec<&'static str>| {
        h.services.call(
            "infrared",
            "send_command",
            json!({"code":"NEC:4:8"}).as_object().unwrap().clone(),
            Some(json!({"entity_id":ids}).as_object().unwrap().clone()),
            Context::new(),
            false,
        )
    };
    for ids in [vec![], vec!["infrared.one", "infrared.receiver"], vec!["infrared.one", "infrared.orphan"]] {
        assert!(send(ids).await.is_err());
    }
    assert_eq!(count.load(Ordering::SeqCst), 0);
    assert!(send(vec!["infrared.one", "infrared.two"]).await.is_err());
    assert_eq!(count.load(Ordering::SeqCst), 1);
    send(vec!["infrared.one"]).await.unwrap();
    assert_eq!(count.load(Ordering::SeqCst), 2);
    let got = h
        .services
        .call(
            "infrared",
            "get_signal",
            Default::default(),
            Some(json!({"entity_id":"infrared.receiver"}).as_object().unwrap().clone()),
            Context::new(),
            true,
        )
        .await
        .unwrap()
        .unwrap();
    assert_eq!(got["timings"], json!([9000, -4500, 562]));
    assert!(
        h.services
            .call(
                "infrared",
                "get_signal",
                Default::default(),
                Some(json!({"entity_id":["infrared.receiver","infrared.one"]}).as_object().unwrap().clone()),
                Context::new(),
                true
            )
            .await
            .is_err()
    );
    // The receiver prevents a mixed device target from sending anything.
    assert!(
        h.services
            .call(
                "infrared",
                "send_command",
                json!({"code":"NEC:4:8"}).as_object().unwrap().clone(),
                Some(json!({"device_id":device.id}).as_object().unwrap().clone()),
                Context::new(),
                false
            )
            .await
            .is_err()
    );
    h.registries.entities.remove(&"infrared.receiver".parse().unwrap()).unwrap();
    h.services
        .call(
            "infrared",
            "send_command",
            json!({"code":"NEC:4:8"}).as_object().unwrap().clone(),
            Some(json!({"device_id":device.id}).as_object().unwrap().clone()),
            Context::new(),
            false,
        )
        .await
        .unwrap();
    assert_eq!(count.load(Ordering::SeqCst), 3);
}
