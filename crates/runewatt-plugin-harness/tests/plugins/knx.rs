use runewatt_harness::fakes::knx::{Gateway, PORT, Val, dpt9};
use runewatt_harness::*;
use std::time::Duration;

const GW: &str = "192.168.1.30";

fn entities() -> Value {
    json!([
        {"type": "light", "name": "Kitchen", "group_address": "1/0/1", "state_address": "1/0/2",
         "brightness_address": "1/0/3", "brightness_state_address": "1/0/4"},
        {"type": "switch", "name": "Fan", "group_address": "1/1/1", "state_address": "1/1/2"},
        {"type": "binary_sensor", "name": "Window", "group_address": "2/0/1", "device_class": "window", "invert": true},
        {"type": "sensor", "name": "Living room", "group_address": "3/0/1", "value_type": "temperature"},
        {"type": "cover", "name": "Blind", "group_address": "4/0/1", "stop_address": "4/0/2",
         "position_address": "4/0/3", "position_state_address": "4/0/4"},
        // As the settings form saves an entry: every switch, and the choices it starts with.
        {"type": "switch", "name": "Porch", "group_address": "1/2/1", "invert": false, "value_type": "float"},
    ])
}

/// The same entities as settings from 0.1 have them: one line each.
fn older_lines() -> Value {
    json!([
        "light | Kitchen | 1/0/1 | state=1/0/2 | brightness=1/0/3 | brightness_state=1/0/4",
        "switch | Fan | 1/1/1 | state=1/1/2",
        "binary_sensor | Window | 2/0/1 | class=window | invert=true",
        "sensor | Living room | 3/0/1 | type=temperature",
        "cover | Blind | 4/0/1 | stop=4/0/2 | position=4/0/3 | position_state=4/0/4",
        "switch | Porch | 1/2/1",
    ])
}

/// A bus where the actuators report on their state addresses.
fn gateway() -> Gateway {
    let g = Gateway::new();
    g.set("1/0/2", Val::Small(1))
        .set("1/0/4", Val::Bytes(vec![128]))
        .set("1/1/2", Val::Small(0))
        .set("2/0/1", Val::Small(1))
        .set("3/0/1", dpt9(21.5))
        .set("4/0/4", Val::Bytes(vec![255]))
        .link("1/0/1", "1/0/2")
        .link("1/0/3", "1/0/4")
        .link("1/1/1", "1/1/2")
        .link("4/0/3", "4/0/4");
    g
}

fn started(g: &Gateway) -> (Harness, FakeUdp) {
    started_with(g, json!({ "host": GW, "entity_list": entities() }))
}

fn started_with(g: &Gateway, config: Value) -> (Harness, FakeUdp) {
    let net = FakeNet::new().udp(GW, PORT, g.device());
    let udp = net.udp_handle();
    let mut h = Harness::new("knx").config(config).net(net).build().unwrap();
    h.init().unwrap();
    (h, udp)
}

/// Every entity's id, unique id, state, unit, class, features and attributes.
/// An entity as the tests compare it.
type Shown = (String, String, String, Option<String>, Option<String>, u32, Value);

fn shown(h: &Harness) -> Vec<Shown> {
    let mut ids = h.entity_ids();
    ids.sort();
    ids.into_iter()
        .map(|id| {
            let s = h.state(&id);
            let (class, unit) = (s.device_class.clone(), s.unit.clone());
            (id.clone(), s.unique_id.clone(), s.state.clone(), unit, class, s.supported_features, s.attributes.clone())
        })
        .collect()
}

#[test]
fn opens_a_tunnel_and_reads_every_state() {
    let g = gateway();
    let (h, udp) = started(&g);
    let (to, port, first) = &udp.sent()[0];
    assert_eq!((to.to_string().as_str(), *port), (GW, PORT));
    assert_eq!(&first[..4], &[6, 0x10, 0x02, 0x05], "CONNECT_REQUEST first");
    assert_eq!(h.entity_ids().len(), 6);

    let light = h.find("light", "light_1_0_1");
    assert_eq!(h.state(&light).state, "on");
    assert_eq!(h.attr(&light, "brightness"), json!(128));
    assert_eq!(h.attr(&light, "supported_color_modes"), json!(["brightness"]));
    assert_eq!(h.state(&h.find("switch", "switch_1_1_1")).state, "off");
    // Inverted: 1 is closed.
    assert_eq!(h.state(&h.find("binary_sensor", "binary_sensor_2_0_1")).state, "off");
    let temp = h.find("sensor", "sensor_3_0_1");
    assert_eq!(h.state(&temp).state, "21.5");
    assert_eq!(h.state(&temp).unit.as_deref(), Some("°C"));
    // KNX's 100% (closed) is Home Assistant's 0.
    let blind = h.find("cover", "cover_4_0_1");
    assert_eq!(h.state(&blind).state, "closed");
    assert_eq!(h.attr(&blind, "current_position"), json!(0));
    // Nothing answers for the porch.
    assert_eq!(h.state(&h.find("switch", "switch_1_2_1")).state, "unknown");

    let s = g.state();
    assert_eq!(s.connects, 1);
    assert!(s.writes.is_empty(), "reads only");
    // Every request from the gateway was acknowledged, in order.
    assert!(!s.acked.is_empty());
    assert_eq!(s.acked, (1..=s.acked.len() as u8).collect::<Vec<_>>());
}

#[test]
fn commands_and_the_state_actuators_report() {
    let g = gateway();
    let (mut h, _udp) = started(&g);
    let light = h.find("light", "light_1_0_1");
    let fan = h.find("switch", "switch_1_1_1");
    let porch = h.find("switch", "switch_1_2_1");

    h.call("light.turn_off", &[&light], json!({})).unwrap();
    assert_eq!(g.written("1/0/1"), Some(Val::Small(0)));
    assert_eq!(h.state(&light).state, "off");

    h.call("light.turn_on", &[&light], json!({ "brightness_pct": 50 })).unwrap();
    assert_eq!(g.written("1/0/3"), Some(Val::Bytes(vec![128])));
    assert_eq!(h.state(&light).state, "on");
    assert_eq!(h.attr(&light, "brightness"), json!(128));

    h.call("switch.turn_on", &[&fan], json!({})).unwrap();
    assert_eq!(g.written("1/1/1"), Some(Val::Small(1)));
    assert_eq!(h.state(&fan).state, "on");
    h.call("switch.toggle", &[&fan], json!({})).unwrap();
    assert_eq!(g.written("1/1/1"), Some(Val::Small(0)));
    assert_eq!(h.state(&fan).state, "off");

    // No state address: it shows what it sent.
    h.call("switch.turn_on", &[&porch], json!({})).unwrap();
    assert_eq!(g.written("1/2/1"), Some(Val::Small(1)));
    assert_eq!(h.state(&porch).state, "on");
}

#[test]
fn telegrams_from_other_bus_devices() {
    let g = gateway();
    let (mut h, udp) = started(&g);
    let fan = h.find("switch", "switch_1_1_1");
    let light = h.find("light", "light_1_0_1");
    let acked = g.state().acked.len();

    // A wall switch on the fan's command address, an actuator's report, a window opening and a
    // new temperature.
    udp.stray(GW, PORT, &g.bus_write("1/1/1", Val::Small(1)));
    udp.stray(GW, PORT, &g.bus_write("1/0/2", Val::Small(0)));
    udp.stray(GW, PORT, &g.bus_write("2/0/1", Val::Small(0)));
    udp.stray(GW, PORT, &g.bus_write("3/0/1", dpt9(-3.2)));
    h.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(h.state(&fan).state, "on");
    assert_eq!(h.state(&light).state, "off");
    assert_eq!(h.state(&h.find("binary_sensor", "binary_sensor_2_0_1")).state, "on");
    assert_eq!(h.state(&h.find("sensor", "sensor_3_0_1")).state, "-3.2");
    assert_eq!(g.state().acked.len(), acked + 4);

    // Addresses no entity uses are acknowledged and passed over.
    udp.stray(GW, PORT, &g.bus_write("7/7/7", Val::Small(1)));
    h.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(g.state().acked.len(), acked + 5);
}

#[test]
fn covers_move_stop_and_take_positions() {
    let g = gateway();
    let (mut h, _udp) = started(&g);
    let blind = h.find("cover", "cover_4_0_1");
    assert_eq!(h.state(&blind).supported_features, 15);

    h.call("cover.set_cover_position", &[&blind], json!({ "position": 25 })).unwrap();
    // 25% open is 75% closed.
    assert_eq!(g.written("4/0/3"), Some(Val::Bytes(vec![191])));
    assert_eq!(h.state(&blind).state, "open");
    assert_eq!(h.attr(&blind, "current_position"), json!(25));

    h.call("cover.open_cover", &[&blind], json!({})).unwrap();
    assert_eq!(g.written("4/0/1"), Some(Val::Small(0)));
    h.call("cover.close_cover", &[&blind], json!({})).unwrap();
    assert_eq!(g.written("4/0/1"), Some(Val::Small(1)));
    h.call("cover.stop_cover", &[&blind], json!({})).unwrap();
    assert_eq!(g.written("4/0/2"), Some(Val::Small(1)));
}

#[test]
fn a_lost_tunnel_is_opened_again() {
    let g = gateway();
    let (mut h, _udp) = started(&g);
    let fan = h.find("switch", "switch_1_1_1");

    // The gateway restarts and forgets the tunnel; the fan was switched on meanwhile.
    g.with(|s| s.channel = None);
    g.set("1/1/2", Val::Small(1));
    h.advance(Duration::from_secs(60)).unwrap();
    assert_eq!(g.state().connects, 2);
    assert_eq!(h.state(&fan).state, "on");

    // Gone altogether: everything is unavailable until it's back.
    g.with(|s| s.offline = true);
    let _ = h.advance(Duration::from_secs(60));
    assert_eq!(h.state(&fan).state, "unavailable");
    assert_eq!(h.state(&h.find("sensor", "sensor_3_0_1")).state, "unavailable");
    assert!(h.call("switch.turn_off", &[&fan], json!({})).is_err());
    g.with(|s| s.offline = false);
    let _ = h.advance(Duration::from_secs(60));
    assert_eq!(h.state(&fan).state, "on");
    assert_eq!(h.state(&h.find("sensor", "sensor_3_0_1")).state, "21.5");
    h.call("switch.turn_off", &[&fan], json!({})).unwrap();
    assert_eq!(h.state(&fan).state, "off");
}

#[test]
fn settings_from_0_1_still_work() {
    let (h, _udp) = started(&gateway());
    let want = shown(&h);
    assert_eq!(want.len(), 6);

    // Lines alone: the same entities, ids and states.
    let g = gateway();
    let (mut old, _udp) = started_with(&g, json!({ "host": GW, "entities": older_lines() }));
    assert_eq!(shown(&old), want);
    let fan = old.find("switch", "switch_1_1_1");
    old.call("switch.turn_on", &[&fan], json!({})).unwrap();
    assert_eq!(g.written("1/1/1"), Some(Val::Small(1)));
    assert_eq!(old.state(&fan).state, "on");

    // Lines and entries together: an entity in both is the entry's, once.
    let lines = older_lines();
    let mixed = json!({
        "host": GW,
        "entity_list": entities().as_array().unwrap()[..4].to_vec(),
        "entities": [lines[1].clone(), "sensor | Old name | 3/0/1 | type=humidity", lines[4].clone(), lines[5].clone()],
    });
    let (h, _udp) = started_with(&gateway(), mixed);
    assert_eq!(shown(&h), want);
    let logged = |t: &str| h.host().logs.iter().any(|(_, m)| m.contains(t));
    assert!(logged("entity line 1 (Fan) is also in the entity list"), "{:?}", h.host().logs);
    assert!(logged("entity line 2 (Old name) is also in the entity list"));
}

#[test]
fn a_full_gateway_and_bad_entity_lines() {
    let g = gateway();
    g.with(|s| s.full = true);
    let (h, _udp) = started(&g);
    assert_eq!(h.state(&h.find("switch", "switch_1_1_1")).state, "unavailable");
    assert!(h.host().logs.iter().any(|(_, m)| m.contains("no free tunnel")), "{:?}", h.host().logs);

    let mut h = Harness::new("knx")
        .config(json!({ "host": GW, "entities": ["switch | Fan | 1/1/1", "dimmer | Hall | 1/3/1"] }))
        .net(FakeNet::new().udp(GW, PORT, gateway().device()))
        .build()
        .unwrap();
    let err = h.init().unwrap_err();
    assert!(err.contains("entity line 2") && err.contains("dimmer"), "{err}");

    let mut h = Harness::new("knx")
        .config(json!({ "host": GW, "entity_list": [
            {"type": "switch", "name": "Fan", "group_address": "1/1/1"},
            {"type": "light", "name": "Hall", "group_address": "1/3/1", "brightness_address": "1/8/1"},
        ] }))
        .net(FakeNet::new().udp(GW, PORT, gateway().device()))
        .build()
        .unwrap();
    let err = h.init().unwrap_err();
    assert!(err.contains("entity 2 (Hall)") && err.contains("isn't a group address"), "{err}");

    // A type the list doesn't offer is refused with the settings.
    let refused = Harness::new("knx")
        .config(json!({ "host": GW, "entity_list": [{"type": "dimmer", "name": "Hall", "group_address": "1/3/1"}] }))
        .net(FakeNet::new())
        .build();
    assert!(refused.is_err());

    let mut h = Harness::new("knx")
        .config(json!({ "host": GW, "entities": ["light | Hall | 1/8/1"] }))
        .net(FakeNet::new())
        .build()
        .unwrap();
    assert!(h.init().unwrap_err().contains("isn't a group address"));
}

#[test]
fn finds_the_gateway_on_the_network() {
    let g = gateway();
    g.with(|s| s.name = "IP Interface 1".into());
    let coupler = Gateway::new();
    coupler.with(|s| {
        s.name = "Line coupler".into();
        s.ip = Some([192, 168, 1, 31]);
        s.no_tunneling = true;
    });
    let net = FakeNet::new().udp(GW, PORT, g.device()).udp("192.168.1.31", PORT, coupler.device());
    let udp = net.udp_handle();
    let mut h = Harness::new("knx").config(json!({ "entity_list": entities() })).net(net).build().unwrap();
    h.init().unwrap();

    let (to, port, _) = &udp.sent()[0];
    assert_eq!((to.to_string().as_str(), *port), ("224.0.23.12", PORT));
    // Both searches reached both, and the tunnel went to the one that offers it.
    assert_eq!(g.state().searches, 2);
    assert_eq!(coupler.state().searches, 2);
    assert_eq!(g.state().connects, 1);
    assert_eq!(coupler.state().connects, 0);
    let logged = |t: &str| h.host().logs.iter().any(|(_, m)| m.contains(t));
    assert!(logged("KNX gateway IP Interface 1 (1.1.250) at 192.168.1.30"), "{:?}", h.host().logs);
    assert!(logged("Line coupler (1.1.250) at 192.168.1.31 doesn't tunnel"));
    assert_eq!(h.state(&h.find("sensor", "sensor_3_0_1")).state, "21.5");
    let fan = h.find("switch", "switch_1_1_1");
    h.call("switch.turn_on", &[&fan], json!({})).unwrap();
    assert_eq!(h.state(&fan).state, "on");
}

#[test]
fn no_gateway_answers_the_search() {
    let mut h = Harness::new("knx").config(json!({ "entity_list": entities() })).net(FakeNet::new()).build().unwrap();
    h.init().unwrap();
    assert_eq!(h.state(&h.find("switch", "switch_1_1_1")).state, "unavailable");
    assert!(h.host().logs.iter().any(|(_, m)| m.contains("no KNX gateway answered the search")));
}
