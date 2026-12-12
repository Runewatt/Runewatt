use serde_json::{Value, json};
use xtool_protocol::{Error, rpc, status, wire};

// Produced by the independent ha-xtool encoder at the revision in README.md.
// Synthetic response, not a recording from a physical cutter.
const REFERENCE: &str = "babe00007604d35384937b2274797065223a22726573706f6e7365222c22636f6465223a302c227472616e73616374696f6e4964223a312c2264617461223a7b226375724d6f6465223a7b226d6f6465223a22576f726b222c227375624d6f6465223a22776f726b696e67222c227461736b4964223a226a6f622d31227d7d7d";

fn unhex(s: &str) -> Vec<u8> {
    s.as_bytes()
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap())
        .collect()
}

fn header_crc(bytes: &mut [u8]) {
    let crc = wire::crc16(&bytes[..8]).to_be_bytes();
    bytes[8..10].copy_from_slice(&crc);
}

#[test]
fn independent_crc_and_frame_vectors() {
    assert_eq!(wire::crc16(b"123456789"), 0xbb3d);
    assert_eq!(wire::encode(&json!({})).unwrap(), unhex("babe00000204d1e260497b7d"));
    let batch = wire::Decoder::default().feed(&unhex(REFERENCE)).unwrap();
    assert_eq!(batch.discarded_bytes, 0);
    assert_eq!(
        batch.messages,
        vec![json!({"type":"response", "code":0,
        "transactionId":1, "data":{"curMode":{"mode":"Work", "subMode":"working", "taskId":"job-1"}}})]
    );
}

#[test]
fn every_fragment_boundary_and_coalesced_frames() {
    let bytes = unhex(REFERENCE);
    for split in 0..=bytes.len() {
        let mut decoder = wire::Decoder::default();
        let mut messages = decoder.feed(&bytes[..split]).unwrap().messages;
        messages.extend(decoder.feed(&bytes[split..]).unwrap().messages);
        assert_eq!(messages.len(), 1, "split {split}");
        assert_eq!(messages[0]["transactionId"], 1);
    }
    let mut decoder = wire::Decoder::default();
    let messages: Vec<_> = bytes.iter().flat_map(|byte| decoder.feed(&[*byte]).unwrap().messages).collect();
    assert_eq!(messages.len(), 1);
    assert_eq!(decoder.feed(&bytes.repeat(2)).unwrap().messages.len(), 2);
}

#[test]
fn corrupt_header_length_and_payload_resynchronize() {
    let good = unhex(REFERENCE);
    for index in [0, 2, 3, 6, 8, 15] {
        let mut bad = good.clone();
        bad[index] ^= 0xff;
        bad.extend_from_slice(&good);
        let batch = wire::Decoder::default().feed(&bad).unwrap();
        assert_eq!(batch.messages.len(), 1, "corruption at {index}");
        assert_eq!(batch.discarded_bytes, good.len());
    }
}

#[test]
fn disabled_payload_crc_still_requires_header_crc() {
    let mut bytes = unhex(REFERENCE);
    bytes[5] |= 0x80;
    bytes[6] ^= 0xff;
    header_crc(&mut bytes);
    assert_eq!(wire::Decoder::default().feed(&bytes).unwrap().messages.len(), 1);
    bytes[8] ^= 0xff;
    assert!(wire::Decoder::default().feed(&bytes).unwrap().messages.is_empty());
}

#[test]
fn other_channels_are_not_json_instructions() {
    let mut bytes = unhex(REFERENCE);
    bytes[5] = 1;
    header_crc(&mut bytes);
    bytes.extend_from_slice(&unhex(REFERENCE));
    assert_eq!(wire::Decoder::default().feed(&bytes).unwrap().messages.len(), 1);
}

#[test]
fn resource_limits_clear_decoder_for_reconnect() {
    let mut oversized = unhex(REFERENCE);
    oversized[2..5].copy_from_slice(&[1, 0, 1]);
    header_crc(&mut oversized);
    let mut decoder = wire::Decoder::default();
    assert_eq!(decoder.feed(&oversized).unwrap_err(), Error::TooLarge);
    assert_eq!(decoder.feed(&vec![0; 150_000]).unwrap_err(), Error::TooLarge);
    let tiny = wire::encode(&json!({})).unwrap();
    assert_eq!(decoder.feed(&tiny.repeat(129)).unwrap_err(), Error::TooManyFrames);
    assert_eq!(decoder.feed(&tiny).unwrap().messages, vec![json!({})]);
    assert_eq!(wire::encode(&json!({"x":"a".repeat(wire::MAX_PAYLOAD)})), Err(Error::TooLarge));
}

#[test]
fn invalid_json_and_nonobjects_fail_without_exposing_payload() {
    for payload in [b"[]".as_slice(), b"\xff\xff", b"{{"] {
        let mut frame = wire::encode(&json!({})).unwrap();
        frame[10..].copy_from_slice(payload);
        frame[6..8].copy_from_slice(&wire::crc16(payload).to_be_bytes());
        header_crc(&mut frame);
        let mut decoder = wire::Decoder::default();
        assert_eq!(decoder.feed(&frame).unwrap_err(), Error::InvalidJson);
        assert_eq!(decoder.feed(&unhex(REFERENCE)).unwrap().messages.len(), 1);
    }
    assert_eq!(wire::encode(&json!([])), Err(Error::InvalidJson));
}

#[test]
fn legacy_push_length_is_little_endian_and_keepalive_is_empty() {
    assert_eq!(wire::legacy_push(&[0; 10]).unwrap(), None);
    let value = json!({"module":"STATUS_CONTROLLER", "type":"MODE_CHANGE",
        "info":{"mode":"Work", "subMode":"working", "taskId":"job-1"}});
    let payload = serde_json::to_vec(&value).unwrap();
    let mut bytes = vec![0; 10];
    bytes[2..6].copy_from_slice(&(payload.len() as u32).to_le_bytes());
    bytes.extend(payload);
    assert_eq!(wire::legacy_push(&bytes).unwrap(), Some(value));
    bytes.pop();
    assert_eq!(wire::legacy_push(&bytes), Err(Error::InvalidResponse));
    assert_eq!(wire::legacy_push(&[0; 9]), Err(Error::InvalidResponse));
}

#[test]
fn read_requests_use_p2s_routes_and_top_level_session() {
    for (path, legacy) in [
        (rpc::ReadPath::MachineInfo, "/device/machineInfo"),
        (rpc::ReadPath::RunningStatus, "/device/runningStatus"),
        (rpc::ReadPath::Progress, "/processing/progress"),
    ] {
        assert_eq!(path.legacy(), legacy);
        let request = rpc::read(path, 42, 1234, Some("session-fixture")).unwrap();
        assert_eq!(request["url"], format!("/v1{legacy}"));
        assert_eq!(request["method"], "GET");
        assert_eq!(request["transactionId"], 42);
        assert_eq!(request["timestamp"], 1234);
        assert_eq!(request["sessionToken"], "session-fixture");
        assert_eq!(request["data"], json!({}));
    }
    assert_eq!(rpc::ping(0, None).unwrap()["transactionId"], rpc::PING_ID);
    for id in [0, 65500, rpc::PING_ID, u16::MAX] {
        assert_eq!(rpc::read(rpc::ReadPath::Progress, id, 0, None), Err(Error::InvalidRequest));
    }
    assert!(rpc::read(rpc::ReadPath::Progress, 65499, 0, None).is_ok());
    assert_eq!(rpc::ping(0, Some("")), Err(Error::InvalidRequest));
}

#[test]
fn parity_and_button_poll_are_distinct_from_monitoring() {
    let request = rpc::parity(1, 1000, "runewatt-fixture", "America/New_York", "saved-token").unwrap();
    assert_eq!(request["url"], "/v1/user/parity");
    assert_eq!(request["data"]["token"], "saved-token");
    assert_eq!(request["data"]["userKey"], "bWFrZWJsb2NrLXh0b29s");
    assert_eq!(request["data"]["userID"], "runewatt-fixture");
    assert_eq!(rpc::pairing_status(2, 2000).unwrap()["url"], "/v1/user/auth-status");
    assert!(rpc::parity(1, 0, "", "UTC", "").is_err());
    assert!(rpc::pairing_status(rpc::PING_ID, 0).is_err());
}

#[test]
fn pairing_outcomes_preserve_credentials_only_on_success() {
    assert!(matches!(
        rpc::authorization(0, &json!({"authState":"WAITING_BUTTON_CONFIRM"})),
        Ok(rpc::Authorization::NeedsButton)
    ));
    assert!(matches!(
        rpc::authorization(0, &json!({"authState":"DENIED", "token":"must-not-save"})),
        Ok(rpc::Authorization::Denied)
    ));
    assert!(matches!(rpc::authorization(0, &json!({"authState":"FUTURE_STATE"})), Err(Error::InvalidResponse)));
    assert!(matches!(rpc::authorization(406, &Value::Null), Ok(rpc::Authorization::NeedsButton)));
    assert!(matches!(rpc::authorization(410, &json!({})), Ok(rpc::Authorization::Expired)));
    for code in [409, 503] {
        assert!(matches!(rpc::authorization(code, &json!({})), Ok(rpc::Authorization::Busy)));
    }
    assert!(matches!(rpc::authorization(401, &json!({})), Ok(rpc::Authorization::Rejected(401))));
    match rpc::authorization(0, &json!({"token":"permanent-fixture", "sessionToken":"session-fixture"})).unwrap() {
        rpc::Authorization::Accepted { permanent_token, session_token } => {
            assert_eq!(permanent_token.as_deref(), Some("permanent-fixture"));
            assert_eq!(session_token.as_deref(), Some("session-fixture"));
        }
        _ => panic!("expected acceptance"),
    }
    assert!(matches!(
        rpc::authorization(0, &json!({})),
        Ok(rpc::Authorization::Accepted { permanent_token: None, session_token: None })
    ));
    for data in [Value::Null, json!({"token":42}), json!({"sessionToken":"x".repeat(4097)})] {
        assert!(matches!(rpc::authorization(0, &data), Err(Error::InvalidResponse)));
    }
}

#[test]
fn response_ids_are_not_inferred_from_the_last_request() {
    for value in [
        json!({"type":"response", "code":0, "transactionId":12, "data":{}}),
        json!({"type":"response", "code":0, "data":{"transactionId":12}}),
    ] {
        assert!(matches!(rpc::incoming(value), Ok(rpc::Incoming::Response { id: 12, code: 0, .. })));
    }
    assert!(matches!(
        rpc::incoming(json!({"type":"response", "code":0, "transactionId":rpc::PING_ID, "data":{}})),
        Ok(rpc::Incoming::Response { id: rpc::PING_ID, .. })
    ));
    for value in [
        json!({"type":"response", "code":0, "data":{}}),
        json!({"type":"response", "code":0, "transactionId":0}),
        json!({"type":"response", "code":0, "transactionId":65536}),
        json!({"type":"response", "transactionId":1}),
        json!({"type":"response", "code":0, "transactionId":"bad", "data":{"transactionId":1}}),
    ] {
        assert!(matches!(rpc::incoming(value), Err(Error::InvalidResponse)));
    }
    assert!(matches!(
        rpc::incoming(json!({"url":"/work/mode", "data":{"mode":"P_WORKING"}})),
        Ok(rpc::Incoming::Push(_))
    ));
    assert!(rpc::incoming(json!({})).is_err());
}

#[test]
fn legacy_and_v2_job_states_preserve_unknown_and_errors() {
    use status::State::*;
    for (mode, submode, expected) in [
        ("Work", "working", Running),
        ("Work", "workPause", Paused),
        ("Work", "workReady", Ready),
        ("P_WORKING", "", Running),
        ("P_WORK_DONE", "", Finished),
        ("P_WORK", "", Idle),
        ("P_ERROR", "", Error),
        ("P_EMERGENCY_STOP", "", Error),
        ("Work", "new-firmware-mode", Unknown),
        ("", "", Unknown),
        ("unrecognized", "", Unknown),
    ] {
        let snapshot =
            status::snapshot(&json!({"curMode":{"mode":mode, "subMode":submode, "taskId":123}, "cpuTemp":42}));
        if mode.is_empty() {
            assert_eq!(snapshot, Err(xtool_protocol::Error::InvalidStatus));
        } else {
            let snapshot = snapshot.unwrap();
            assert_eq!(snapshot.state, expected);
            assert_eq!(snapshot.task_id.as_deref(), Some("123"));
            assert_eq!(snapshot.cpu_celsius, Some(42.0));
        }
    }
    assert!(status::snapshot(&json!({})).is_err());
    assert!(status::snapshot(&json!({"curMode":{"mode":"Work", "subMode":false}})).is_err());
}

#[test]
fn failed_rest_envelopes_cannot_be_read_as_successful_state() {
    let raw = json!({"curMode":{"mode":"P_IDLE"}});
    assert_eq!(status::rest_body(&raw).unwrap(), &raw);
    let wrapped = json!({"code":0, "data":raw});
    assert_eq!(status::rest_body(&wrapped).unwrap(), &raw);
    for value in [json!({"code":1, "data":raw}), json!({"code":"0", "data":raw}), json!({"code":0}), json!([])] {
        assert_eq!(status::rest_body(&value), Err(Error::InvalidResponse));
    }
}

#[test]
fn progress_denominator_is_not_remaining_time() {
    assert_eq!(
        status::p2_progress(&json!({"total":200, "value":50, "time":30})).unwrap(),
        status::Progress { percent: Some(25.0), elapsed_seconds: Some(30.0) }
    );
    for value in [
        json!({}),
        json!({"total":0,"value":1}),
        json!({"total":100,"value":101}),
        json!({"total":100,"value":-1}),
        json!({"total":"bad","value":10}),
    ] {
        assert_eq!(status::p2_progress(&value).unwrap().percent, None);
    }
    assert_eq!(status::p2_progress(&json!({"time":-1})).unwrap().elapsed_seconds, None);
    assert!(status::p2_progress(&Value::Null).is_err());
}

#[test]
fn v2_elapsed_aliases_preserve_zero_and_do_not_invent_percentage() {
    assert_eq!(
        status::v2_progress(&json!({"workingTime":0,"totalTime":90,"time":80})).unwrap(),
        status::Progress { percent: None, elapsed_seconds: Some(0.0) }
    );
    assert_eq!(status::v2_progress(&json!({"totalTime":90})).unwrap().elapsed_seconds, Some(90.0));
    assert_eq!(status::v2_progress(&json!({"workingTime":-1,"time":80})).unwrap().elapsed_seconds, Some(80.0));
}

#[test]
fn controller_temperature_uses_the_protocol_unit_and_preserves_zero() {
    let legacy = json!({"curMode":{"mode":"P_IDLE"},"cpuTemp":42.5});
    assert_eq!(status::snapshot(&legacy).unwrap().cpu_celsius, Some(42.5));
    let v2 = json!({"curMode":{"mode":"P_IDLE"},"cpuTemp":42500});
    assert_eq!(status::v2_snapshot(&v2).unwrap().cpu_celsius, Some(42.5));
    let zero = json!({"curMode":{"mode":"P_IDLE"},"cpuTemp":0});
    assert_eq!(status::v2_snapshot(&zero).unwrap().cpu_celsius, Some(0.0));
    assert_eq!(status::v2_snapshot(&json!({"curMode":{"mode":"P_IDLE"},"cpuTemp":"bad"})).unwrap().cpu_celsius, None);
}
