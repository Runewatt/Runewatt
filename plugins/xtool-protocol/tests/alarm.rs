use serde_json::json;
use xtool_protocol::alarm;

#[test]
fn only_reported_alarm_lists_can_clear_the_active_count() {
    assert_eq!(alarm::snapshot(&json!({})).unwrap(), None);
    assert_eq!(alarm::snapshot(&json!({"curAlarmInfo":{"alarm":[]}})).unwrap(), Some(vec![]));
    for value in [json!(null), json!({}), json!(false), json!([{}]), json!([{"module":"X","type":""}])] {
        assert!(alarm::snapshot(&json!({"curAlarmInfo":{"alarm":value}})).is_err());
    }
    assert!(alarm::snapshot(&json!({"curAlarmInfo":{"alarm":vec![json!({"module":"X","type":"Y"});33]}})).is_err());
    let alarms = alarm::snapshot(&json!({"curAlarmInfo":{"alarm":[{"module":"WATER_FLOW","type":"VALUE_LOW"},{"module":"NEW_MODULE","type":"NEW_FAULT"}]}})).unwrap().unwrap();
    assert_eq!(alarms[0]["category"], "water_cooling");
    assert_eq!(alarms[1]["category"], "other");
    assert_eq!(alarms[1]["module"], "NEW_MODULE");
}

#[test]
fn warning_pushes_require_the_alarm_channel_and_bounded_fields() {
    let value = json!({"module":"CONTROLLER","type":"TMP_HIGH","info":"MASTER","level":"error"});
    let legacy = alarm::push("/legacy/alarm", &value).unwrap();
    assert_eq!(legacy["category"], "temperature");
    assert_eq!(legacy["detail"], "MASTER");
    assert!(alarm::push("/work/mode", &value).is_none());
    assert!(alarm::push("/legacy/alarm", &json!({"module":"GAP","type":"OPEN"})).is_none());
    assert!(alarm::push("/temperature/alarm", &json!({"module":"X","type":"bad\nvalue"})).is_none());
    assert!(alarm::push("/temperature/alarm", &json!({"module":"x".repeat(65),"type":"TMP_HIGH"})).is_none());
    let value = alarm::push("/fire/alarm", &json!({"module":"FIRE_RECOGNITION","type":"FIND_EXCEPTION","info":{"token":"not-a-diagnostic"},"sessionToken":"private"})).unwrap();
    assert_eq!(value["category"], "fire");
    assert_eq!(value["detail"], json!(null));
    assert!(!value.to_string().contains("token"));
}
