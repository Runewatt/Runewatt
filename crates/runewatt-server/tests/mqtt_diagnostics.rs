use runewatt_api::{auth::TokenKind, scope::ScopeSet};
use runewatt_server::{ServerOptions, plugins::PluginOptions};
use serde_json::{Value, json};

#[tokio::test]
async fn mqtt_discovery_inspection_is_exact_bounded_and_admin_only() {
    let dir = tempfile::tempdir().unwrap();
    let server = runewatt_server::start(ServerOptions {
        config_dir: dir.path().into(),
        bind: "127.0.0.1:0".parse().unwrap(),
        demo: false,
        plugins: PluginOptions { enabled: false, ..Default::default() },
        mqtt: runewatt_server::mqtt_broker::MqttOptions { port: 0, ..Default::default() },
        ..Default::default()
    })
    .await
    .unwrap();
    let client = reqwest::Client::new();
    let url = format!("http://{}/api/runewatt/mqtt/discovery", server.local_addr);
    let topic_url = |topic: &str| {
        let mut url = reqwest::Url::parse(&url).unwrap();
        url.query_pairs_mut().append_pair("topic", topic);
        url
    };
    let admin = server.initial_token.as_deref().unwrap();
    let user = server.auth.verify(admin).unwrap().user.id;
    let (info, reader) = server
        .auth
        .create_token_with(
            &user,
            "MQTT reader",
            &ScopeSet::parse_all(&["states:read:*", "plugins:read", "config:read"]).unwrap(),
            TokenKind::User,
            None,
        )
        .unwrap();
    let topic = "homeassistant/light/nodeID_8/rgb_dimmer/config";
    let payload = r#"{"name":"RGB dimmer","value_template":"{{ value_json.value }}"}"#;
    server.mqtt.publish(topic, payload.as_bytes(), true);
    assert_eq!(client.get(topic_url(topic)).send().await.unwrap().status(), 401);
    let denied = client.get(topic_url(topic)).bearer_auth(&reader).send().await.unwrap();
    assert_eq!(denied.status(), 401);
    assert!(denied.text().await.unwrap().contains("lacks the admin scope"));
    server.auth.revoke(&info.id).unwrap();
    assert_eq!(client.get(topic_url(topic)).bearer_auth(&reader).send().await.unwrap().status(), 401);
    let response = client.get(topic_url(topic)).bearer_auth(admin).send().await.unwrap();
    assert_eq!(response.status(), 200);
    assert_eq!(response.headers()["cache-control"], "no-store");
    assert_eq!(response.json::<Value>().await.unwrap(), json!({"topic":topic,"payload":payload}));
    for invalid in ["homeassistant/#", "homeassistant/+/config", "device/state", "x/config", "a//config", "a/\n/config"]
    {
        assert_eq!(
            client.get(topic_url(invalid)).bearer_auth(admin).send().await.unwrap().status(),
            400,
            "{invalid:?}"
        );
    }
    let long = format!("a/{}/config", "x".repeat(1024));
    assert_eq!(client.get(topic_url(&long)).bearer_auth(admin).send().await.unwrap().status(), 400);
    assert_eq!(client.get(&url).bearer_auth(admin).send().await.unwrap().status(), 400);
    for (topic, payload, expected) in [
        ("custom/sensor/missing/config", None, 404),
        ("custom/sensor/large/config", Some(vec![b'x'; 65_537]), 413),
        ("custom/sensor/binary/config", Some(vec![0xff]), 422),
        ("custom/sensor/invalid/config", Some(b"{not JSON".to_vec()), 200),
        ("custom/sensor/limit/config", Some(vec![b'x'; 65_536]), 200),
    ] {
        if let Some(payload) = &payload {
            server.mqtt.publish(topic, payload, true);
        }
        let response = client.get(topic_url(topic)).bearer_auth(admin).send().await.unwrap();
        assert_eq!(response.status(), expected, "{topic}");
        if expected == 200 {
            assert_eq!(
                response.json::<Value>().await.unwrap()["payload"],
                String::from_utf8(payload.unwrap()).unwrap()
            );
        }
    }
    server.mqtt.reserve("private", &["private/#"], &[]).unwrap();
    server.mqtt.publish("private/sensor/config", b"secret", true);
    assert_eq!(client.get(topic_url("private/sensor/config")).bearer_auth(admin).send().await.unwrap().status(), 404);
    assert_eq!(server.mqtt.retained(topic).unwrap(), payload.as_bytes(), "inspection must not change retained data");
    server.shutdown().await.unwrap();
}
