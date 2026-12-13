use runewatt_harness::{fakes::xtool::Cutter, *};
use std::time::Duration;
const HOST: &str = "192.168.1.80";
const KEY: &str = "xtool_666978747572652d31";

fn start(cutter: &Cutter) -> Harness {
    let mut host = Harness::new("xtool")
        .config(json!({"host":HOST}))
        .net(FakeNet::new().http(HOST, cutter.clone()).tcp_with(HOST, 28900, cutter.factory()).tcp_with(
            HOST,
            8081,
            cutter.legacy_factory(),
        ))
        .build()
        .unwrap();
    host.init().unwrap();
    host
}
fn state(host: &Harness, name: &str) -> String {
    let domain = if matches!(
        name,
        "running"
            | "lid"
            | "drawer"
            | "lid_locked"
            | "safety_key"
            | "water_pump"
            | "water_level_ok"
            | "cooling_fan"
            | "exhaust_fan"
    ) {
        "binary_sensor"
    } else {
        "sensor"
    };
    let unique = if name == "connection" { name.into() } else { format!("{KEY}_{name}") };
    host.state(&host.find(domain, &unique)).state.clone()
}
fn finished(host: &Harness) -> usize {
    host.host().fired.iter().filter(|(name, _)| name == "xtool_job_finished").count()
}
fn advance(host: &mut Harness, seconds: u64) {
    host.advance(Duration::from_secs(seconds)).unwrap();
    assert!(host.timer_errors.is_empty(), "{:?}", host.timer_errors);
}

#[test]
fn xtool_legacy_identity_groups_every_entity_and_reads_progress_units() {
    let cutter = Cutter::new(true);
    let host = start(&cutter);
    assert_eq!(state(&host, "connection"), "connected");
    assert_eq!(state(&host, "status"), "idle");
    assert_eq!(state(&host, "running"), "off");
    assert_eq!(state(&host, "progress"), "25");
    assert_eq!(state(&host, "elapsed"), "30");
    assert_eq!(state(&host, "cpu_temperature"), "42");
    assert_eq!(state(&host, "lid"), "off");
    for record in host.host().entities.values() {
        assert_eq!(record.device_identifiers, vec![KEY]);
    }
    assert_eq!(cutter.state().connections, 0, "working REST cutter must not be probed over V2");
}

#[test]
fn xtool_v2_pairs_binary_requests_and_keeps_session_token_out_of_entities() {
    let cutter = Cutter::new(false);
    cutter.state().fragment = true;
    cutter.state().nested_id = true;
    let mut host = start(&cutter);
    assert_eq!(state(&host, "connection"), "connected");
    assert_eq!(state(&host, "cpu_temperature"), "42", "V2 millidegrees must be shown as degrees Celsius");
    advance(&mut host, 7);
    let state = cutter.state();
    assert_eq!(state.requests[0]["data"]["userID"], "mk-guest");
    assert!(state.requests.iter().any(|r| r["url"] == "/v1/user/ping" && r["transactionId"] == 65510));
    assert!(state.requests.iter().any(|r| r["url"] == "/v1/device/runningStatus"));
    for request in &state.requests {
        assert_eq!(request["method"], "GET");
        if request["url"] != "/v1/user/parity" {
            assert_eq!(request["sessionToken"], "fixture-session");
        }
    }
    for record in host.host().entities.values() {
        assert!(!record.attributes.to_string().contains("fixture-session"));
        assert!(!record.attributes.to_string().contains("fixture-permanent"));
    }
}

#[test]
fn xtool_button_confirmation_is_explicit_for_both_pending_response_formats() {
    for success_code in [false, true] {
        let cutter = Cutter::new(false);
        cutter.state().require_pair = true;
        cutter.state().wait_with_success_code = success_code;
        let mut host = start(&cutter);
        assert_eq!(state(&host, "connection"), "needs_pairing");
        assert!(
            host.attr(&host.find("sensor", "connection"), "error")
                .as_str()
                .is_some_and(|text| text.contains("Pair cutter"))
        );
        let requests = cutter.state().requests.len();
        advance(&mut host, 4);
        assert_eq!(cutter.state().requests.len(), requests, "no automatic pairing retries");
        host.call("xtool.pair", &[], json!({})).unwrap();
        advance(&mut host, 2);
        assert_eq!(state(&host, "connection"), "needs_pairing");
        cutter.state().confirmed = true;
        advance(&mut host, 1);
        assert_eq!(state(&host, "connection"), "connected");
        assert_eq!(state(&host, "status"), "idle");
    }
}

#[test]
fn xtool_pairing_denial_and_expiry_do_not_register_machine_entities() {
    let cutter = Cutter::new(false);
    cutter.state().denied = true;
    let mut host = start(&cutter);
    assert_eq!(state(&host, "connection"), "needs_pairing");
    assert_eq!(host.host().entities.len(), 1);
    cutter.state().denied = false;
    cutter.state().require_pair = true;
    host.call("xtool.pair", &[], json!({})).unwrap();
    advance(&mut host, 61);
    assert_eq!(state(&host, "connection"), "needs_pairing");
    let count = cutter.state().requests.len();
    advance(&mut host, 10);
    assert_eq!(cutter.state().requests.len(), count);
}

#[test]
fn xtool_busy_client_retries_without_claiming_connected() {
    let cutter = Cutter::new(false);
    cutter.state().busy = true;
    let mut host = start(&cutter);
    assert_eq!(state(&host, "connection"), "unavailable");
    cutter.state().busy = false;
    advance(&mut host, 30);
    assert_eq!(state(&host, "connection"), "connected");
}

#[test]
fn xtool_completion_is_deduplicated_and_outage_is_not_completion() {
    for legacy in [true, false] {
        let cutter = Cutter::new(legacy);
        cutter.mode("P_WORKING", "job-1");
        let mut host = start(&cutter);
        assert_eq!(state(&host, "running"), "on");
        cutter.mode("P_WORK_DONE", "job-1");
        if !legacy {
            cutter.state().pushes.push(json!({"url":"/work/result","data":{"module":"WORK_RESULT","type":"WORK_FINISHED","info":{"result":"success","taskId":"job-1"}}}));
        }
        advance(&mut host, 5);
        assert_eq!(finished(&host), 1);
        advance(&mut host, 5);
        assert_eq!(finished(&host), 1);
        cutter.mode("P_WORKING", "job-2");
        advance(&mut host, 5);
        cutter.state().offline = true;
        advance(&mut host, 5);
        assert_eq!(state(&host, "running"), "unavailable");
        assert_eq!(finished(&host), 1);
        cutter.state().offline = false;
        cutter.mode("P_WORK_DONE", "job-2");
        advance(&mut host, 30);
        assert_eq!(state(&host, "connection"), "connected");
        assert_eq!(finished(&host), 1, "a result first seen after reconnect is only a baseline");
    }
}

#[test]
fn xtool_unknown_and_malformed_status_never_emit_completion() {
    let cutter = Cutter::new(true);
    cutter.mode("P_WORKING", "job-1");
    let mut host = start(&cutter);
    cutter.mode("FUTURE_MODE", "job-1");
    advance(&mut host, 5);
    assert_eq!(state(&host, "running"), "unknown");
    cutter.state().status = json!({});
    advance(&mut host, 5);
    assert_eq!(state(&host, "status"), "unavailable");
    assert_eq!(finished(&host), 0);
}

#[test]
fn xtool_wrong_response_ids_and_oversized_frames_fail_connection() {
    for failure in 0..3 {
        let cutter = Cutter::new(false);
        match failure {
            0 => cutter.state().wrong_id = true,
            1 => cutter.state().oversized = true,
            _ => cutter.state().fragment_overflow = true,
        }
        let host = start(&cutter);
        assert_eq!(state(&host, "connection"), "unavailable");
        assert_eq!(finished(&host), 0);
    }
}

#[test]
fn xtool_unsupported_identity_is_not_registered_as_a_cutter() {
    let cutter = Cutter::new(true);
    cutter.state().info = json!({"deviceName":"unknown","sn":"fixture-1"});
    let host = start(&cutter);
    assert_ne!(state(&host, "connection"), "connected");
    assert_eq!(host.host().entities.len(), 1);
}

#[test]
fn xtool_reconnect_reuses_saved_permanent_token() {
    let cutter = Cutter::new(false);
    let mut host = start(&cutter);
    cutter.state().require_pair = true;
    host.call("xtool.test_connection", &[], json!({})).unwrap();
    assert_eq!(state(&host, "connection"), "connected");
    let state = cutter.state();
    let parity = state.requests.iter().filter(|r| r["url"] == "/v1/user/parity").collect::<Vec<_>>();
    assert_eq!(parity.len(), 2);
    assert_eq!(parity[1]["data"]["token"], "fixture-permanent");
}

#[test]
fn xtool_failed_job_push_cannot_emit_success() {
    let cutter = Cutter::new(false);
    cutter.mode("P_WORKING", "job-1");
    let mut host = start(&cutter);
    cutter.state().pushes.push(json!({"url":"/work/result","data":{"module":"WORK_RESULT","type":"WORK_FINISHED","info":{"result":"failed","taskId":"job-1"}}}));
    advance(&mut host, 1);
    assert_eq!(state(&host, "status"), "error");
    assert_eq!(finished(&host), 0);
}

#[test]
fn xtool_missing_optional_reports_become_unknown() {
    let cutter = Cutter::new(true);
    let mut host = start(&cutter);
    cutter.state().status = json!({"curMode":{"mode":"P_IDLE"}});
    cutter.state().progress = json!({"total":0,"value":0});
    cutter.state().gap = json!({});
    advance(&mut host, 5);
    for name in ["cpu_temperature", "progress", "elapsed", "lid"] {
        assert_eq!(state(&host, name), "unknown");
    }
}

#[test]
fn xtool_restart_preserves_device_ids_pairing_and_completion_deduplication() {
    let cutter = Cutter::new(false);
    cutter.mode("P_WORKING", "job-1");
    let mut host = start(&cutter);
    advance(&mut host, 10);
    let ids = host.entity_ids();
    cutter.state().pushes.push(json!({"url":"/work/result","data":{"module":"WORK_RESULT","type":"WORK_FINISHED","info":{"result":"success","taskId":"job-1"}}}));
    advance(&mut host, 1);
    assert_eq!(finished(&host), 1);
    cutter.state().require_pair = true;
    host.restart().unwrap();
    advance(&mut host, 10);
    assert_eq!(host.entity_ids(), ids);
    assert_eq!(state(&host, "connection"), "connected");
    cutter.state().pushes.push(json!({"url":"/work/result","data":{"module":"WORK_RESULT","type":"WORK_FINISHED","info":{"result":"success","taskId":"job-1"}}}));
    advance(&mut host, 1);
    assert_eq!(finished(&host), 0, "the new host must not replay the already delivered completion");
}

#[test]
fn xtool_v2_finished_mode_waits_for_success_result_and_ignores_old_job_results() {
    let cutter = Cutter::new(false);
    cutter.mode("P_WORKING", "job-1");
    let mut host = start(&cutter);
    cutter.mode("P_WORK_DONE", "job-1");
    advance(&mut host, 5);
    assert_eq!(finished(&host), 0);
    cutter.state().pushes.push(json!({"url":"/work/result","data":{"module":"WORK_RESULT","type":"WORK_FINISHED","info":{"result":"success","taskId":"old-job"}}}));
    advance(&mut host, 1);
    assert_eq!(finished(&host), 0);
    cutter.state().pushes.push(json!({"url":"/work/result","data":{"module":"WORK_RESULT","type":"WORK_FINISHED","info":{"result":"failed","taskId":"job-1"}}}));
    advance(&mut host, 1);
    assert_eq!(finished(&host), 0);
    assert_eq!(state(&host, "status"), "error");
}

#[test]
fn xtool_permission_denial_does_not_fall_back_to_another_protocol() {
    let cutter = Cutter::new(false);
    let mut host = Harness::new("xtool")
        .config(json!({"host":HOST}))
        .revoke("lan:http:{config.host}")
        .net(FakeNet::new().http(HOST, cutter.clone()).tcp_with(HOST, 28900, cutter.factory()))
        .build()
        .unwrap();
    host.init().unwrap();
    assert_ne!(state(&host, "connection"), "connected");
    assert_eq!(cutter.state().connections, 0);
}

#[test]
fn xtool_repairing_marks_old_measurements_unavailable() {
    let cutter = Cutter::new(false);
    let mut host = start(&cutter);
    cutter.state().require_pair = true;
    host.call("xtool.pair", &[], json!({})).unwrap();
    assert_eq!(state(&host, "connection"), "needs_pairing");
    assert_eq!(state(&host, "running"), "unavailable");
    assert_eq!(state(&host, "cpu_temperature"), "unavailable");
}

#[test]
fn xtool_host_change_does_not_send_old_pairing_token_to_new_host() {
    let first = Cutter::new(false);
    let second = Cutter::new(false);
    let other = "192.168.1.81";
    let mut host = Harness::new("xtool")
        .config(json!({"host":HOST}))
        .net(
            FakeNet::new()
                .http(HOST, first.clone())
                .tcp_with(HOST, 28900, first.factory())
                .http(other, second.clone())
                .tcp_with(other, 28900, second.factory()),
        )
        .build()
        .unwrap();
    host.init().unwrap();
    host.reconfigure(json!({"host":other})).unwrap();
    assert_eq!(state(&host, "connection"), "connected");
    assert_eq!(second.state().requests[0]["data"]["token"], "");
}

fn legacy_mode(cutter: &Cutter, mode: &str, submode: &str, task: Option<&str>) {
    let mut info = json!({"mode":mode,"subMode":submode});
    if let Some(task) = task {
        info["taskId"] = json!(task);
    }
    cutter.state().status = json!({"curMode":info,"cpuTemp":42});
    cutter.state().legacy_pushes.push(json!({"module":"STATUS_CONTROLLER","type":"MODE_CHANGE","info":info}));
}

#[test]
fn xtool_legacy_binary_and_text_pushes_update_before_poll_and_keep_temperature() {
    for text in [false, true] {
        let cutter = Cutter::new(true);
        cutter.state().legacy_text = text;
        cutter.state().fragment = true;
        let mut host = start(&cutter);
        let reads = cutter.state().requests.iter().filter(|r| r["url"] == "/device/runningStatus").count();
        legacy_mode(&cutter, "Work", "working", Some("live-job"));
        cutter.state().legacy_pushes.push(json!({"module":"GAP","type":"OPEN","info":""}));
        cutter.state().legacy_pushes.push(json!({"module":"DRAWER","type":"OPEN","info":""}));
        advance(&mut host, 1);
        assert_eq!(state(&host, "status"), "running");
        assert_eq!(state(&host, "running"), "on");
        assert_eq!(state(&host, "lid"), "on");
        assert_eq!(state(&host, "drawer"), "on");
        assert_eq!(state(&host, "cpu_temperature"), "42");
        assert_eq!(
            cutter.state().requests.iter().filter(|r| r["url"] == "/device/runningStatus").count(),
            reads,
            "pushes must not force a job-status poll"
        );
        legacy_mode(&cutter, "Work", "workPause", None);
        advance(&mut host, 1);
        assert_eq!(state(&host, "status"), "paused");
        assert_eq!(state(&host, "job"), "live-job");
        legacy_mode(&cutter, "P_WORK_DONE", "", None);
        advance(&mut host, 1);
        assert_eq!(state(&host, "status"), "finished");
        assert_eq!(finished(&host), 1);
        assert!(cutter.state().legacy_pings >= 2);
    }
}

#[test]
fn xtool_legacy_stop_during_poll_suppresses_finish_and_next_job_recovers() {
    let cutter = Cutter::new(true);
    cutter.mode("P_WORKING", "job-1");
    let mut host = start(&cutter);
    cutter.mode("P_WORK_DONE", "job-1");
    cutter.state().during_status = vec![
        json!({"module":"STATUS_CONTROLLER","type":"WORK_STOPED","info":""}),
        json!({"module":"STATUS_CONTROLLER","type":"MODE_CHANGE","info":{"mode":"P_FINISH","taskId":"job-1"}}),
    ];
    advance(&mut host, 5);
    assert_eq!(state(&host, "status"), "cancelled");
    assert_eq!(finished(&host), 0);
    advance(&mut host, 5);
    assert_eq!(state(&host, "status"), "cancelled");
    assert_eq!(finished(&host), 0);
    cutter.state().legacy_pushes.push(json!({"module":"STATUS_CONTROLLER","type":"WORK_PREPARED","info":""}));
    legacy_mode(&cutter, "Work", "working", Some("job-2"));
    advance(&mut host, 1);
    legacy_mode(&cutter, "P_FINISH", "", Some("job-2"));
    advance(&mut host, 1);
    assert_eq!(finished(&host), 1);
}

#[test]
fn xtool_legacy_silence_falls_back_to_polling_then_reconnects_without_replaying_completion() {
    let cutter = Cutter::new(true);
    cutter.mode("P_WORKING", "job-1");
    let mut host = start(&cutter);
    cutter.state().legacy_silent = true;
    advance(&mut host, 11);
    assert_eq!(state(&host, "connection"), "connected");
    assert_eq!(host.attr(&host.find("sensor", "connection"), "updates"), json!("polling"));
    cutter.mode("P_FINISH", "job-1");
    advance(&mut host, 5);
    assert_eq!(finished(&host), 0, "the gap could have hidden a cancellation");
    cutter.state().legacy_silent = false;
    advance(&mut host, 25);
    assert_eq!(cutter.state().legacy_connections, 2);
    assert_eq!(host.attr(&host.find("sensor", "connection"), "updates"), json!("live"));
    assert_eq!(finished(&host), 0);
}

#[test]
fn xtool_legacy_push_permission_is_optional_and_not_retried_automatically() {
    let cutter = Cutter::new(true);
    let mut host = Harness::new("xtool")
        .config(json!({"host":HOST}))
        .revoke("lan:tcp:{config.host}:8081")
        .net(FakeNet::new().http(HOST, cutter.clone()).tcp_with(HOST, 8081, cutter.legacy_factory()))
        .build()
        .unwrap();
    host.init().unwrap();
    assert_eq!(state(&host, "connection"), "connected");
    assert_eq!(host.attr(&host.find("sensor", "connection"), "updates"), json!("polling"));
    advance(&mut host, 35);
    assert_eq!(cutter.state().legacy_connections, 0);
    assert_eq!(state(&host, "connection"), "connected");
}

#[test]
fn xtool_legacy_corrupt_push_does_not_trap_or_finish_job() {
    let cutter = Cutter::new(true);
    cutter.mode("P_WORKING", "job-1");
    let mut host = start(&cutter);
    cutter.state().legacy_corrupt = true;
    advance(&mut host, 1);
    assert_eq!(state(&host, "connection"), "connected");
    assert_eq!(state(&host, "running"), "on");
    assert_eq!(finished(&host), 0);
    assert_eq!(host.attr(&host.find("sensor", "connection"), "updates"), json!("polling"));
}

fn reported_peripherals(cutter: &Cutter) {
    cutter.state().peripherals.extend([
        ("drawer".into(), json!({"state":"on"})),
        ("digital_lock".into(), json!({"state":"on"})),
        ("machine_lock".into(), json!({"state":"on"})),
        ("water_pump".into(), json!({"state":"off"})),
        ("water_line".into(), json!({"state":"off"})),
        ("water_tmp".into(), json!({"temp":0,"value":30})),
        ("water_flow".into(), json!({"flow":0,"value":5})),
        ("cooling_fan".into(), json!({"state":"on"})),
        ("smoking_fan".into(), json!({"state":"off"})),
    ]);
}
fn peripheral_reads(cutter: &Cutter, kind: &str) -> usize {
    cutter
        .state()
        .requests
        .iter()
        .filter(|r| {
            r["url"] == format!("/peripheral/{kind}")
                || (r["url"] == "/v1/peripheral/param" && r["params"]["type"] == kind)
        })
        .count()
}

#[test]
fn xtool_peripherals_are_grouped_reported_measurements_on_both_protocols() {
    for legacy in [true, false] {
        let cutter = Cutter::new(legacy);
        reported_peripherals(&cutter);
        let mut host = start(&cutter);
        assert!(!host.entity_ids().iter().any(|id| id.ends_with("water_flow")));
        advance(&mut host, 12);
        for (key, expected) in
            [("drawer", "on"), ("water_pump", "off"), ("water_temperature", "0"), ("water_flow", "0")]
        {
            assert_eq!(state(&host, key), expected, "legacy={legacy} {key}");
        }
        if legacy {
            assert_eq!(state(&host, "lid_locked"), "on");
            assert_eq!(state(&host, "cooling_fan"), "on");
            assert_eq!(state(&host, "exhaust_fan"), "off");
            assert!(
                cutter
                    .state()
                    .requests
                    .iter()
                    .filter(|r| r["url"] == "/peripheral/water_tmp")
                    .all(|r| r["query"] == json!([["action", "get"]]))
            );
        } else {
            assert_eq!(state(&host, "safety_key"), "on");
            assert_eq!(state(&host, "water_level_ok"), "off");
            assert!(
                cutter
                    .state()
                    .requests
                    .iter()
                    .filter(|r| r["url"] == "/v1/peripheral/param")
                    .all(|r| r["method"] == "GET" && r["data"] == json!({}))
            );
        }
        for (key, unit) in [("water_temperature", "°C"), ("water_flow", "L/min")] {
            let id = host.find("sensor", &format!("{KEY}_{key}"));
            assert_eq!(host.host().entities[&id].unit.as_deref(), Some(unit));
            assert_eq!(host.attr(&id, "state_class"), "measurement");
        }
        assert!(host.host().entities.values().all(|entity| entity.device_identifiers == vec![KEY]));
        assert_eq!(finished(&host), 0);
    }
}

#[test]
fn xtool_missing_or_invalid_peripherals_do_not_invent_entities_or_leave_stale_values() {
    for legacy in [true, false] {
        let cutter = Cutter::new(legacy);
        cutter.state().peripherals.insert("water_tmp".into(), json!({"temp":true}));
        let mut host = start(&cutter);
        advance(&mut host, 12);
        assert!(!host.entity_ids().iter().any(|id| id.ends_with("water_temperature")));
        cutter.state().peripherals.insert("water_tmp".into(), json!({"temperature":22.5}));
        advance(&mut host, 45);
        assert_eq!(state(&host, "water_temperature"), "22.5");
        cutter.state().peripherals.insert("water_tmp".into(), json!({}));
        advance(&mut host, 45);
        assert_eq!(state(&host, "water_temperature"), "unknown");
        cutter.state().peripheral_codes.insert("water_tmp".into(), 500);
        advance(&mut host, 45);
        assert_eq!(state(&host, "water_temperature"), "unavailable");
        assert_eq!(state(&host, "connection"), "connected");
        cutter.state().peripheral_codes.remove("water_tmp");
        cutter.state().peripherals.insert("water_tmp".into(), json!({"temperature":23}));
        advance(&mut host, 45);
        assert_eq!(state(&host, "water_temperature"), "23");
    }
}

#[test]
fn xtool_unsupported_peripherals_are_retried_only_after_reconnect() {
    for legacy in [true, false] {
        let cutter = Cutter::new(legacy);
        cutter.state().peripheral_codes.insert("water_tmp".into(), -3);
        let mut host = start(&cutter);
        advance(&mut host, 90);
        assert_eq!(peripheral_reads(&cutter, "water_tmp"), 1);
        assert!(!host.entity_ids().iter().any(|id| id.ends_with("water_temperature")));
        cutter.state().peripheral_codes.remove("water_tmp");
        cutter.state().peripherals.insert("water_tmp".into(), json!({"value":21}));
        host.call("xtool.test_connection", &[], json!({})).unwrap();
        advance(&mut host, 12);
        assert_eq!(state(&host, "water_temperature"), "21");
        assert_eq!(peripheral_reads(&cutter, "water_tmp"), 2);
    }
}

#[test]
fn xtool_peripheral_authentication_failure_requires_pairing_and_invalidates_measurements() {
    for legacy in [true, false] {
        let cutter = Cutter::new(legacy);
        reported_peripherals(&cutter);
        let mut host = start(&cutter);
        advance(&mut host, 12);
        cutter.state().peripheral_codes.insert("water_tmp".into(), 401);
        advance(&mut host, 45);
        assert_eq!(state(&host, "connection"), "needs_pairing");
        for name in ["running", "water_temperature", "water_flow", "drawer"] {
            assert_eq!(state(&host, name), "unavailable");
        }
        assert_eq!(finished(&host), 0);
    }
}

#[test]
fn xtool_peripheral_reads_are_spread_out_and_newer_pushes_override_the_reply() {
    for legacy in [true, false] {
        let cutter = Cutter::new(legacy);
        reported_peripherals(&cutter);
        let mut host = start(&cutter);
        let module = if legacy { "DRAWER" } else { "GAP" };
        let message = json!({"module":module,"type":"OPEN"});
        cutter.state().peripherals.insert("drawer".into(), json!({"state":"off"}));
        cutter.state().during_peripheral =
            vec![if legacy { message } else { json!({"url":"/gap/status","data":message}) }];
        for turn in 0..12 {
            let before = cutter
                .state()
                .requests
                .iter()
                .filter(|r| r["url"].as_str().is_some_and(|url| url.contains("/peripheral/")))
                .count();
            advance(&mut host, 1);
            let after = cutter
                .state()
                .requests
                .iter()
                .filter(|r| r["url"].as_str().is_some_and(|url| url.contains("/peripheral/")))
                .count();
            assert!(after - before <= 1, "one optional read per timer turn");
            if turn == 0 {
                assert_eq!(state(&host, if legacy { "drawer" } else { "lid" }), "on");
            }
        }
        let count = peripheral_reads(&cutter, "water_tmp");
        advance(&mut host, 15);
        assert_eq!(peripheral_reads(&cutter, "water_tmp"), count, "completed sweeps rest before polling again");
    }
}

#[test]
fn xtool_v2_peripheral_pushes_update_immediately_without_coercing_unknown_to_off() {
    let cutter = Cutter::new(false);
    reported_peripherals(&cutter);
    let mut host = start(&cutter);
    advance(&mut host, 12);
    let reads = peripheral_reads(&cutter, "water_tmp");
    cutter.state().pushes.extend([
        json!({"url":"/peripheral/water_tmp","data":{"info":{"temp":0,"value":30}}}),
        json!({"url":"/peripheral/water_pump","data":{"info":"on"}}),
    ]);
    advance(&mut host, 1);
    assert_eq!(state(&host, "water_temperature"), "0");
    assert_eq!(state(&host, "water_pump"), "on");
    cutter.state().pushes.push(json!({"url":"/peripheral/water_pump","data":{"info":"unknown"}}));
    advance(&mut host, 1);
    assert_eq!(state(&host, "water_pump"), "on");
    assert_eq!(peripheral_reads(&cutter, "water_tmp"), reads);
}

#[test]
fn xtool_active_alarm_snapshot_requires_explicit_data_to_clear() {
    for legacy in [true, false] {
        let cutter = Cutter::new(legacy);
        cutter.state().status["curAlarmInfo"] =
            json!({"alarm":[{"module":"WATER_FLOW","type":"VALUE_LOW","level":"warning"}]});
        let mut host = start(&cutter);
        assert_eq!(state(&host, "reported_alarms"), "1");
        let id = host.find("sensor", &format!("{KEY}_reported_alarms"));
        assert_eq!(host.attr(&id, "alarms")[0]["message"], "Cooling water flow low");
        assert!(
            !host.host().fired.iter().any(|(name, _)| name == "xtool_alarm"),
            "initial snapshots must not replay warning events"
        );
        cutter.state().status["curAlarmInfo"] = json!({"alarm":null});
        advance(&mut host, 5);
        assert_eq!(state(&host, "reported_alarms"), "unknown");
        cutter.state().status.as_object_mut().unwrap().remove("curAlarmInfo");
        advance(&mut host, 5);
        assert_eq!(state(&host, "reported_alarms"), "unknown");
        cutter.state().status["curAlarmInfo"] = json!({"alarm":[]});
        advance(&mut host, 5);
        assert_eq!(state(&host, "reported_alarms"), "0");
        assert_eq!(finished(&host), 0);
    }
}

#[test]
fn xtool_live_alarm_events_are_scoped_to_the_cutter_and_not_replayed_on_reconnect() {
    for legacy in [true, false] {
        let cutter = Cutter::new(legacy);
        let mut host = start(&cutter);
        let alarm = json!({"module":"CONTROLLER","type":"TMP_HIGH","info":"MASTER","level":"error"});
        if legacy {
            cutter.state().legacy_pushes.push(alarm);
        } else {
            cutter.state().pushes.push(json!({"url":"/temperature/alarm","data":alarm}));
        }
        advance(&mut host, 1);
        assert_eq!(state(&host, "last_alarm"), "temperature");
        let events: Vec<_> = host.host().fired.iter().filter(|(name, _)| name == "xtool_alarm").collect();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].1["serial_number"], "fixture-1");
        assert_eq!(events[0].1["detail"], "MASTER");
        assert_eq!(events[0].1["entity_id"], host.find("sensor", &format!("{KEY}_last_alarm")));
        assert_eq!(finished(&host), 0);
        host.call("xtool.test_connection", &[], json!({})).unwrap();
        advance(&mut host, 5);
        assert_eq!(state(&host, "last_alarm"), "unavailable");
        assert_eq!(host.host().fired.iter().filter(|(name, _)| name == "xtool_alarm").count(), 1);
    }
}

/// Replay the real Wasm monitor's outputs through the real automation engine. Only the
/// cutter transport and exhaust-fan service are fixtures; no completion events are invented.
#[test]
fn xtool_exhaust_automation_uses_running_state_and_confirmed_completion() {
    use runewatt_core::{Context, EntityId, Runewatt, ServiceDescription, SetStateOptions};
    use std::sync::Arc;
    for legacy in [true, false] {
        let cutter = Cutter::new(legacy);
        let mut host = start(&cutter);
        let status_id = host.find("sensor", &format!("{KEY}_status"));
        let mut steps = Vec::new();
        let mut capture = |host: &mut Harness, expected: Option<&'static str>| {
            let state = host.state(&status_id).clone();
            let events: Vec<_> = std::mem::take(&mut host.host_mut().fired)
                .into_iter()
                .filter(|(name, _)| name == "xtool_job_finished")
                .collect();
            steps.push((state, events, expected));
        };
        capture(&mut host, None);
        cutter.mode("P_WORKING", "lost-job");
        advance(&mut host, 5);
        capture(&mut host, Some("turn_on"));
        cutter.state().offline = true;
        advance(&mut host, 5);
        assert_eq!(state(&host, "status"), "unavailable");
        capture(&mut host, None);
        cutter.mode("P_FINISH", "lost-job");
        cutter.state().offline = false;
        advance(&mut host, 30);
        capture(&mut host, None);
        cutter.mode("P_WORKING", "cancelled-job");
        advance(&mut host, 5);
        capture(&mut host, Some("turn_on"));
        if legacy {
            cutter.state().legacy_pushes.push(json!({"module":"STATUS_CONTROLLER","type":"WORK_STOPED"}));
            legacy_mode(&cutter, "P_FINISH", "", Some("cancelled-job"));
        } else {
            cutter.mode("P_FINISH", "cancelled-job");
            cutter.state().pushes.push(json!({"url":"/work/result","data":{"module":"WORK_RESULT","type":"WORK_FINISHED","info":{"result":"failed","taskId":"cancelled-job"}}}));
        }
        advance(&mut host, 1);
        capture(&mut host, None);
        cutter.mode("P_WORKING", "completed-job");
        advance(&mut host, 5);
        capture(&mut host, Some("turn_on"));
        if legacy {
            legacy_mode(&cutter, "P_FINISH", "", Some("completed-job"));
        } else {
            cutter.mode("P_FINISH", "completed-job");
            cutter.state().pushes.push(json!({"url":"/work/result","data":{"module":"WORK_RESULT","type":"WORK_FINISHED","info":{"result":"success","taskId":"completed-job"}}}));
        }
        advance(&mut host, 1);
        capture(&mut host, Some("turn_off"));
        advance(&mut host, 10);
        capture(&mut host, None);

        let home = Runewatt::new_in_memory();
        let fan = EntityId::new("fan.exhaust").unwrap();
        home.states.set(fan.clone(), "off", Default::default(), SetStateOptions::default()).unwrap();
        for (service, state) in [("turn_on", "on"), ("turn_off", "off")] {
            let (states, bus) = (home.states.clone(), home.bus.clone());
            home.services
                .register_fn("fan", service, ServiceDescription::default(), move |call| {
                    let (states, bus) = (states.clone(), bus.clone());
                    async move {
                        assert_eq!(call.targets(), &[EntityId::new("fan.exhaust").unwrap()]);
                        states
                            .set(call.targets()[0].clone(), state, Default::default(), SetStateOptions::default())
                            .unwrap();
                        bus.fire("exhaust_called", json!({"service":call.service}), call.context);
                        Ok(None)
                    }
                })
                .unwrap();
        }
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        runtime.block_on(async {
            let engine = runewatt_automation::Engine::new(home.clone(), Arc::new(runewatt_automation::AllowAll));
            engine.start_manual_clock(chrono::Utc::now());
            for (id, trigger, action) in [
                ("exhaust_start", json!({"trigger":"state","entity_id":status_id,"to":"running"}), "fan.turn_on"),
                ("exhaust_finish", json!({"trigger":"event","event_type":"xtool_job_finished","event_data":{"serial_number":"fixture-1"}}), "fan.turn_off"),
            ] {
                let (automation, problems) = runewatt_automation::parse(&json!({"id":id,"triggers":[trigger],"actions":[{"action":action,"target":{"entity_id":"fan.exhaust"}}]}));
                assert!(problems.iter().all(|p| p.severity != runewatt_automation::Severity::Error), "{problems:?}");
                engine.set(automation.unwrap(), true);
            }
            let mut calls = home.bus.subscribe(Some("exhaust_called"));
            let mut expected_fan = "off";
            for (index, (state, events, expected)) in steps.into_iter().enumerate() {
                home.states.set(EntityId::new(&status_id).unwrap(), &state.state, state.attributes.as_object().unwrap().clone(), SetStateOptions::default()).unwrap();
                for (name, data) in events {
                    home.bus.fire(name, data, Context::new());
                }
                if let Some(expected) = expected {
                    let call = tokio::time::timeout(Duration::from_secs(5), calls.recv()).await
                        .unwrap_or_else(|_| panic!("legacy={legacy}, step={index}: expected {expected}")).unwrap();
                    assert_eq!(call.data["service"], expected);
                    expected_fan = if expected == "turn_on" { "on" } else { "off" };
                }
                assert!(tokio::time::timeout(Duration::from_millis(30), calls.recv()).await.is_err(), "legacy={legacy}, step={index}: unexpected fan action");
                assert_eq!(home.states.get(&fan).unwrap().state, expected_fan);
            }
        });
    }
}

fn discovery_choices(h: &Harness) -> Value {
    h.state(&h.find("sensor", "connection")).attributes["config_choices"]["host"].clone()
}
fn legacy_announcement(data: &[u8]) -> Vec<Vec<u8>> {
    let request: Value = serde_json::from_slice(data).unwrap();
    assert_eq!(request["ip"], "192.168.1.2");
    assert!(request["port"].as_u64().unwrap() > 0);
    vec![json!({"requestId":request["requestId"],"ip":HOST,"name":"P2"}).to_string().into_bytes()]
}
#[test]
fn xtool_discovery_confirms_legacy_identity_deduplicates_and_never_selects_or_pairs() {
    let cutter = Cutter::new(true);
    let net = FakeNet::new().http(HOST, cutter.clone()).udp(HOST, 20000, legacy_announcement);
    let udp = net.udp_handle();
    let mut h = Harness::new("xtool").net(net).build().unwrap();
    h.init().unwrap();
    h.call("xtool.discover", &[], json!({})).unwrap();
    advance(&mut h, 6);
    let choices = discovery_choices(&h);
    assert_eq!(choices.as_array().unwrap().len(), 1);
    assert_eq!(choices[0]["value"], HOST);
    assert!(choices[0]["label"].as_str().unwrap().contains("fixture-1"));
    assert!(choices[0]["description"].as_str().unwrap().contains("confirmed"));
    assert_eq!(state(&h, "connection"), "needs_setup");
    assert_eq!(h.host().entities.len(), 1, "discovery does not create a machine or monitoring entities");
    assert_eq!(cutter.state().connections, 0);
    assert_eq!(udp.sent().len(), 5, "one bounded probe batch, reserved mDNS port excluded");
    assert!(udp.sent().iter().all(|(_, port, _)| *port != 5353));
    assert!(h.call("xtool.discover", &[], json!({})).is_err());
}
#[test]
fn xtool_discovery_rejects_redirect_wrong_nonce_malformed_and_unsupported_model() {
    let cutter = Cutter::new(true);
    cutter.state().info["deviceName"] = json!("unrelated printer");
    let net = FakeNet::new().http(HOST, cutter).udp(HOST, 20000, |data| {
        let r: Value = serde_json::from_slice(data).unwrap();
        vec![
            b"garbage".to_vec(),
            json!({"requestId":r["requestId"],"ip":"192.168.1.99"}).to_string().into_bytes(),
            json!({"requestId":0,"ip":HOST}).to_string().into_bytes(),
            json!({"requestId":r["requestId"],"ip":HOST}).to_string().into_bytes(),
        ]
    });
    let mut h = Harness::new("xtool").net(net).build().unwrap();
    h.init().unwrap();
    h.call("xtool.discover", &[], json!({})).unwrap();
    advance(&mut h, 6);
    assert!(discovery_choices(&h).as_array().unwrap().is_empty());
    assert_eq!(h.host().entities.len(), 1);
}
// Independent fixture CBC decoder/encoder; the parser's native suite also checks a NIST vector.
fn encrypted_announcement(data: &[u8], serial: &str) -> Vec<Vec<u8>> {
    use aes::{
        Aes256,
        cipher::{BlockDecrypt, BlockEncrypt, KeyInit, generic_array::GenericArray},
    };
    assert!(data.len() >= 32 && data.len().is_multiple_of(16));
    let decrypt = Aes256::new_from_slice(b"makeblockmakeblockmakeblock-2025").unwrap();
    let mut clear = Vec::new();
    for (i, bytes) in data[16..].as_chunks::<16>().0.iter().enumerate() {
        let mut block = GenericArray::clone_from_slice(bytes);
        decrypt.decrypt_block(&mut block);
        clear.extend(block.iter().zip(&data[i * 16..i * 16 + 16]).map(|(a, b)| a ^ b));
    }
    let pad = *clear.last().unwrap() as usize;
    assert!((1..=16).contains(&pad));
    clear.truncate(clear.len() - pad);
    let request: Value = serde_json::from_slice(&clear).unwrap();
    assert_eq!(request["method"], "request");
    assert_eq!(request["type"], "deviceFind");
    assert_eq!(request["data"]["key"], "makeblocsdbfjssjkkejqbcsdjfbqlla");
    let mut plain = json!({"method":"response","type":"deviceFind","data":{
        "requestId":request["data"]["requestId"],"deviceIp":HOST,"deviceSn":serial,"deviceName":"P2S"}})
    .to_string()
    .into_bytes();
    let pad = 16 - plain.len() % 16;
    plain.resize(plain.len() + pad, pad as u8);
    let encrypt = Aes256::new_from_slice(b"makeblocsdbfjssjkkejqbcsdjfbqlla").unwrap();
    let mut output = vec![19; 16];
    for bytes in plain.as_chunks::<16>().0 {
        let previous = &output[output.len() - 16..];
        let mut block = GenericArray::clone_from_slice(bytes);
        for (a, b) in block.iter_mut().zip(previous) {
            *a ^= *b;
        }
        encrypt.encrypt_block(&mut block);
        output.extend_from_slice(&block);
    }
    vec![output]
}
fn discovered_v2(cutter: &Cutter, serial: &'static str) -> Harness {
    let net = FakeNet::new().tcp_with(HOST, 28900, cutter.factory()).udp_multicast_replying_to(
        HOST,
        25353,
        "239.0.1.251",
        25353,
        move |d| encrypted_announcement(d, serial),
    );
    let mut h = Harness::new("xtool").net(net).build().unwrap();
    h.init().unwrap();
    h.call("xtool.discover", &[], json!({})).unwrap();
    advance(&mut h, 6);
    h
}
#[test]
fn xtool_v2_discovery_labels_unpaired_announcements_and_never_sends_authentication() {
    let cutter = Cutter::new(false);
    cutter.state().require_pair = true;
    let h = discovered_v2(&cutter, "fixture-1");
    let choices = discovery_choices(&h);
    assert_eq!(choices.as_array().unwrap().len(), 1);
    assert!(choices[0]["label"].as_str().unwrap().starts_with("Possible xTool"));
    assert!(choices[0]["description"].as_str().unwrap().contains("announcement only"));
    let s = cutter.state();
    assert_eq!(s.requests.len(), 1);
    assert_eq!(s.requests[0]["url"], "/v1/device/machineInfo");
    assert!(s.requests[0].get("sessionToken").is_none());
    assert!(!s.confirmed);
}
#[test]
fn xtool_v2_discovery_requires_the_live_serial_to_match_the_announcement() {
    for serial in ["fixture-1", "spoofed"] {
        let cutter = Cutter::new(false);
        cutter.state().public_identity = true;
        let h = discovered_v2(&cutter, serial);
        let choices = discovery_choices(&h);
        assert_eq!(choices.as_array().unwrap().len(), usize::from(serial == "fixture-1"));
        if serial == "fixture-1" {
            assert!(choices[0]["description"].as_str().unwrap().contains("confirmed"));
        }
        assert_eq!(h.host().entities.len(), 1);
    }
}
#[test]
fn xtool_discovery_denied_permissions_leave_manual_monitoring_working() {
    let cutter = Cutter::new(true);
    let mut h = Harness::new("xtool")
        .config(json!({"host":HOST}))
        .net(FakeNet::new().http(HOST, cutter.clone()).tcp_with(HOST, 8081, cutter.legacy_factory()))
        .revoke("lan:udp-broadcast:20000")
        .revoke("lan:udp-multicast:224.0.1.77:20000")
        .revoke("lan:udp-multicast:224.0.0.252:5354")
        .revoke("lan:udp-multicast:239.0.1.251:25353")
        .revoke("lan:udp-multicast:239.0.1.252:25354")
        .build()
        .unwrap();
    h.init().unwrap();
    assert_eq!(state(&h, "connection"), "connected");
    assert!(h.call("xtool.discover", &[], json!({})).is_err());
    advance(&mut h, 6);
    assert_eq!(state(&h, "connection"), "connected");
    assert_eq!(state(&h, "status"), "idle");
}
#[test]
fn xtool_discovery_offline_announcement_stays_unconfirmed_and_rescan_clears_stale_choices() {
    let online = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
    let flag = online.clone();
    let net = FakeNet::new().udp(HOST, 20000, move |d| {
        if flag.load(std::sync::atomic::Ordering::Relaxed) { legacy_announcement(d) } else { vec![] }
    });
    let mut h = Harness::new("xtool").net(net).build().unwrap();
    h.init().unwrap();
    h.call("xtool.discover", &[], json!({})).unwrap();
    advance(&mut h, 6);
    assert!(discovery_choices(&h)[0]["label"].as_str().unwrap().starts_with("Possible"));
    online.store(false, std::sync::atomic::Ordering::Relaxed);
    advance(&mut h, 60);
    h.call("xtool.discover", &[], json!({})).unwrap();
    advance(&mut h, 6);
    assert!(discovery_choices(&h).as_array().unwrap().is_empty());
    assert_eq!(h.host().entities.len(), 1);
}

#[test]
fn xtool_discovery_bounds_candidate_probes_and_does_not_create_devices_from_announcements() {
    let mut net = FakeNet::new();
    for last in 80..92 {
        let address = format!("192.168.1.{last}");
        let advertised = address.clone();
        net = net.udp(&address, 20000, move |data| {
            let request: Value = serde_json::from_slice(data).unwrap();
            vec![json!({"requestId":request["requestId"],"ip":advertised}).to_string().into_bytes()]
        });
    }
    let mut h = Harness::new("xtool").net(net).build().unwrap();
    h.init().unwrap();
    h.call("xtool.discover", &[], json!({})).unwrap();
    advance(&mut h, 12);
    assert_eq!(discovery_choices(&h).as_array().unwrap().len(), 8);
    assert_eq!(h.host().entities.len(), 1);
    assert!(h.host().fired.is_empty());
}

#[test]
fn xtool_discovery_results_expire_and_setup_detail_explains_rescanning() {
    let cutter = Cutter::new(true);
    let net = FakeNet::new().http(HOST, cutter).udp(HOST, 20000, legacy_announcement);
    let mut h = Harness::new("xtool").net(net).build().unwrap();
    h.init().unwrap();
    h.call("xtool.discover", &[], json!({})).unwrap();
    advance(&mut h, 6);
    assert_eq!(discovery_choices(&h).as_array().unwrap().len(), 1);
    let id = h.find("sensor", "connection");
    assert!(h.state(&id).attributes["error"].as_str().unwrap().contains("Choose a cutter"));
    advance(&mut h, 600);
    assert!(discovery_choices(&h).as_array().unwrap().is_empty());
    assert!(h.state(&id).attributes["discovery_candidates"].as_array().unwrap().is_empty());
    assert!(h.state(&id).attributes["error"].as_str().unwrap().contains("results expired"));
    h.call("xtool.discover", &[], json!({})).unwrap();
    advance(&mut h, 6);
    assert_eq!(discovery_choices(&h).as_array().unwrap().len(), 1);
}
