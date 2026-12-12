use serde_json::json;
use xtool_protocol::{
    peripheral::{self, Kind, Reading},
    rpc,
};

#[test]
fn peripheral_requests_are_read_only_and_model_specific() {
    for kind in peripheral::V2 {
        let request = rpc::peripheral(*kind, 13, 42, Some("private-session")).unwrap();
        assert_eq!(request["method"], "GET");
        assert_eq!(request["url"], "/v1/peripheral/param");
        assert_eq!(request["params"]["type"], kind.v2_type().unwrap());
        assert_eq!(request["data"], json!({}));
        assert_eq!(request["transactionId"], 13);
        assert_eq!(request["sessionToken"], "private-session");
    }
    for kind in peripheral::LEGACY {
        assert!(kind.legacy_path().unwrap().starts_with("/peripheral/"));
    }
    assert_eq!(Kind::WaterTemperature.legacy_path(), Some("/peripheral/water_tmp?action=get"));
    assert_eq!(Kind::LidLock.legacy_path(), Some("/peripheral/digital_lock"));
    assert!(rpc::peripheral(Kind::LidLock, 2, 42, None).is_err());
    assert!(rpc::peripheral(Kind::CoolingFan, 2, 42, None).is_err());
    for id in [0, rpc::PING_ID, 65500, u16::MAX] {
        assert!(rpc::peripheral(Kind::Lid, id, 0, None).is_err());
    }
}

#[test]
fn binary_readings_require_explicit_on_or_off() {
    for value in
        [json!({}), json!({"state":"unknown"}), json!({"state":false}), json!({"state":0}), json!([]), json!(null)]
    {
        assert_eq!(peripheral::parse(Kind::Lid, &value), None);
    }
    assert_eq!(peripheral::parse(Kind::Lid, &json!({"state":"off","stateMCU":"on"})), Some(Reading::Binary(false)));
    assert_eq!(peripheral::parse(Kind::Lid, &json!({"stateMCU":"on"})), Some(Reading::Binary(true)));
    assert_eq!(peripheral::parse(Kind::WaterPump, &json!({"data":{"state":"ON"}})), Some(Reading::Binary(true)));
    assert_eq!(peripheral::parse(Kind::WaterLevel, &json!({"state":"invalid","stateMCU":"on"})), None);
}

#[test]
fn numeric_reports_preserve_zero_without_coercing_invalid_values() {
    for key in ["temp", "value", "temperature", "tmp"] {
        assert_eq!(peripheral::parse(Kind::WaterTemperature, &json!({key:0})), Some(Reading::Number(0.0)));
    }
    assert_eq!(peripheral::parse(Kind::WaterTemperature, &json!({"temp":0,"value":30})), Some(Reading::Number(0.0)));
    assert_eq!(peripheral::parse(Kind::WaterFlow, &json!({"flow":0,"value":4})), Some(Reading::Number(0.0)));
    assert_eq!(
        peripheral::parse(Kind::WaterTemperature, &json!({"data":{"temperature":"-2.5"}})),
        Some(Reading::Number(-2.5))
    );
    for raw in [json!(true), json!(false), json!("NaN"), json!("inf"), json!(-999), json!({}), json!(null)] {
        assert_eq!(peripheral::parse(Kind::WaterTemperature, &json!({"value":raw})), None);
    }
    assert_eq!(peripheral::parse(Kind::WaterFlow, &json!({"flow":-1})), None);
    assert_eq!(peripheral::parse(Kind::WaterTemperature, &json!({"temp":"broken","value":23})), None);
}

#[test]
fn live_reports_accept_explicit_booleans_and_preserve_zero() {
    assert_eq!(
        peripheral::pushed("/peripheral/water_pump", &json!({"info":false})),
        Some((Kind::WaterPump, Reading::Binary(false)))
    );
    assert_eq!(
        peripheral::pushed("/peripheral/drawer", &json!({"info":{"value":"on"}})),
        Some((Kind::Baseplate, Reading::Binary(true)))
    );
    assert_eq!(
        peripheral::pushed("/peripheral/water_tmp", &json!({"info":{"temp":0,"value":30}})),
        Some((Kind::WaterTemperature, Reading::Number(0.0)))
    );
    for info in [json!("unknown"), json!(0), json!({"state":"bad"}), json!(null)] {
        assert!(peripheral::pushed("/peripheral/water_pump", &json!({"info":info})).is_none());
    }
    assert!(peripheral::pushed("/peripheral/unknown", &json!({"info":"on"})).is_none());
}
