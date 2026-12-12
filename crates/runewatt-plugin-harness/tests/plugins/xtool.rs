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
    let domain = if matches!(name, "running" | "lid" | "drawer") { "binary_sensor" } else { "sensor" };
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
    let ids = host.entity_ids();
    cutter.state().pushes.push(json!({"url":"/work/result","data":{"module":"WORK_RESULT","type":"WORK_FINISHED","info":{"result":"success","taskId":"job-1"}}}));
    advance(&mut host, 1);
    assert_eq!(finished(&host), 1);
    cutter.state().require_pair = true;
    host.restart().unwrap();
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
        let reads = cutter.state().requests.len();
        legacy_mode(&cutter, "Work", "working", Some("live-job"));
        cutter.state().legacy_pushes.push(json!({"module":"GAP","type":"OPEN","info":""}));
        cutter.state().legacy_pushes.push(json!({"module":"DRAWER","type":"OPEN","info":""}));
        advance(&mut host, 1);
        assert_eq!(state(&host, "status"), "running");
        assert_eq!(state(&host, "running"), "on");
        assert_eq!(state(&host, "lid"), "on");
        assert_eq!(state(&host, "drawer"), "on");
        assert_eq!(state(&host, "cpu_temperature"), "42");
        assert_eq!(cutter.state().requests.len(), reads, "pushes must not force an HTTP poll");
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
