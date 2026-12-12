//! Read-only inspection of one retained discovery announcement on the built-in broker.

use crate::mqtt_broker::Broker;
use axum::{Json, extract::Query, http::StatusCode, response::IntoResponse};
use runewatt_api::{Authed, rest::message, routes::RouteSpec, scope::Need};
use serde::Deserialize;
use serde_json::json;
use std::sync::Arc;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DiscoveryQuery {
    topic: String,
}

pub(crate) fn routes(broker: Arc<Broker>) -> Vec<RouteSpec> {
    vec![RouteSpec::get(
        "/api/runewatt/mqtt/discovery",
        "read_mqtt_discovery",
        "mqtt",
        Need::Admin,
        "Read one retained MQTT discovery announcement",
        move || {
            let broker = broker.clone();
            axum::routing::get(move |Authed(_): Authed, Query(query): Query<DiscoveryQuery>| {
                let broker = broker.clone();
                async move {
                    let topic = query.topic;
                    if topic.len() > 1024
                        || !topic.ends_with("/config")
                        || topic.split('/').count() < 3
                        || topic.split('/').any(str::is_empty)
                        || topic.chars().any(|c| c.is_control() || matches!(c, '+' | '#'))
                    {
                        return message(StatusCode::BAD_REQUEST, "Use one exact discovery topic ending in /config (no wildcards)");
                    }
                    match broker.retained_for_diagnostics(&topic, 65_536) {
                        Ok(Some(payload)) => match String::from_utf8(payload) {
                            Ok(payload) => (
                                [(axum::http::header::CACHE_CONTROL, "no-store")],
                                Json(json!({"topic": topic, "payload": payload})),
                            ).into_response(),
                            Err(_) => message(StatusCode::UNPROCESSABLE_ENTITY, "Discovery payload is not UTF-8"),
                        },
                        Ok(None) => message(StatusCode::NOT_FOUND, "No retained discovery announcement on the built-in broker"),
                        Err(_) => message(StatusCode::PAYLOAD_TOO_LARGE, "Discovery payload exceeds 64 KiB"),
                    }
                }
            })
        },
    )
    .query("topic", true, "Exact retained discovery topic, including its /config suffix", json!({"type":"string", "maxLength":1024}))
    .response(json!({"type":"object", "required":["topic","payload"], "properties":{"topic":{"type":"string"},"payload":{"type":"string"}}}))
    .describe("Admin-only, read-only diagnostic for the built-in MQTT broker. Returns the original UTF-8 payload, including malformed JSON, up to 64 KiB. Reserved namespaces are excluded. Does not connect to external brokers, publish messages, or disclose broker credentials.")]
}
