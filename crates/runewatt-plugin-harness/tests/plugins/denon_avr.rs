use runewatt_harness::fakes::denon::Receiver;
use runewatt_harness::*;
use std::time::Duration;

const HOST: &str = "192.168.1.40";

fn harness(r: &Receiver) -> Harness {
    Harness::new("denon-avr")
        .config(json!({ "hosts": [HOST] }))
        .net(FakeNet::new().tcp(HOST, 23, r.factory()))
        .build()
        .unwrap()
}

#[test]
fn reads_a_receiver_with_named_inputs_and_zone_2() {
    let r = Receiver::avr_x();
    let mut h = harness(&r);
    h.init().unwrap();
    let main = h.find("media_player", "denonavr-192_168_1_40");
    let z2 = h.find("media_player", "denonavr-192_168_1_40-zone2");
    assert_eq!(main, "media_player.living_room");
    assert_eq!(h.state(&main).state, "on");
    assert_eq!(h.attr(&main, "volume_level"), json!(0.455));
    assert_eq!(h.attr(&main, "is_volume_muted"), json!(false));
    assert_eq!(h.attr(&main, "source"), json!("Cable box"));
    assert_eq!(h.attr(&main, "sound_mode"), json!("DOLBY ATMOS"));
    // Named inputs, without the one marked unused, sorted by code.
    assert_eq!(h.attr(&main, "source_list"), json!(["Bluetooth", "PlayStation", "Cable box", "Tuner"]));
    assert_eq!(h.state(&z2).state, "off");
    assert!(!h.host().entities.values().any(|e| e.unique_id.ends_with("-zone3")), "no zone 3 on this receiver");
    // One connection per poll, let go in between.
    let before = r.state().connections;
    h.advance(Duration::from_secs(10)).unwrap();
    assert!(h.timer_errors.is_empty(), "{:?}", h.timer_errors);
    assert_eq!(r.state().connections, before + 1);
}

#[test]
fn controls_the_main_zone() {
    let r = Receiver::avr_x();
    let mut h = harness(&r);
    h.init().unwrap();
    let main = h.find("media_player", "denonavr-192_168_1_40");
    h.call("media_player.volume_set", &[&main], json!({ "volume_level": 0.505 })).unwrap();
    h.call("media_player.volume_mute", &[&main], json!({ "is_volume_muted": true })).unwrap();
    h.call("media_player.select_source", &[&main], json!({ "source": "PlayStation" })).unwrap();
    h.call("media_player.select_sound_mode", &[&main], json!({ "sound_mode": "movie" })).unwrap();
    h.call("media_player.volume_up", &[&main], json!({})).unwrap();
    assert_eq!(r.state().ops, vec!["MV505", "MUON", "SIGAME", "MSMOVIE", "MVUP"]);
    assert_eq!(h.attr(&main, "volume_level"), json!(0.51));
    assert_eq!(h.attr(&main, "is_volume_muted"), json!(true));
    assert_eq!(h.attr(&main, "source"), json!("PlayStation"));
    assert_eq!(h.attr(&main, "sound_mode"), json!("DOLBY SURROUND"), "shows what the receiver picked");
    h.call("media_player.turn_off", &[&main], json!({})).unwrap();
    assert_eq!(h.state(&main).state, "off");
    let bad = h.call("media_player.select_source", &[&main], json!({ "source": "VCR" }));
    assert!(bad.unwrap_err().contains("unknown source"));
}

#[test]
fn controls_zone_2_and_sends_raw_commands() {
    let r = Receiver::avr_x();
    let mut h = harness(&r);
    h.init().unwrap();
    let z2 = h.find("media_player", "denonavr-192_168_1_40-zone2");
    h.call("media_player.turn_on", &[&z2], json!({})).unwrap();
    h.call("media_player.select_source", &[&z2], json!({ "source": "Bluetooth" })).unwrap();
    h.call("media_player.volume_set", &[&z2], json!({ "volume_level": 0.25 })).unwrap();
    assert_eq!(r.state().ops, vec!["Z2ON", "Z2BT", "Z225"]);
    assert_eq!(h.state(&z2).state, "on");
    assert_eq!(h.attr(&z2, "source"), json!("Bluetooth"));
    assert_eq!(h.attr(&z2, "volume_level"), json!(0.25));
    assert!(h.call("media_player.select_sound_mode", &[&z2], json!({ "sound_mode": "STEREO" })).is_err());

    let out = h.call("denonavr.send_command", &[], json!({ "command": "CV?" })).unwrap().unwrap();
    assert_eq!(out["response"], json!(["CVFL 50", "CVFR 50", "CVEND"]));
    assert!(h.call("denonavr.send_command", &[], json!({ "command": "MV50\rZMOFF" })).is_err());
}

#[test]
fn older_receiver_and_one_that_stops_answering() {
    let r = Receiver::classic();
    let mut h = harness(&r);
    h.init().unwrap();
    let main = h.find("media_player", "denonavr-192_168_1_40");
    assert_eq!(main, "media_player.av_receiver");
    assert_eq!(h.state(&main).state, "off");
    assert_eq!(h.attr(&main, "source_list").as_array().unwrap().len(), 14, "the common inputs");
    h.call("media_player.turn_on", &[&main], json!({})).unwrap();
    h.advance(Duration::from_secs(10)).unwrap();
    assert_eq!(h.state(&main).state, "on");
    assert_eq!(h.attr(&main, "source"), json!("DVD"));
    assert_eq!(h.attr(&main, "volume_level"), json!(0.4));

    h.host_mut().lan.net = Box::new(FakeNet::new());
    for _ in 0..3 {
        h.advance(Duration::from_secs(10)).unwrap();
    }
    assert_eq!(h.state(&main).state, "unavailable");
}
