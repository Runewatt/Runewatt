use runewatt_harness::fakes::modbus::Server;
use runewatt_harness::*;
use std::time::Duration;

const INVERTER: &str = "192.168.1.150";
const HEAT_PUMP: &str = "192.168.1.151";

fn started(net: FakeNet, config: Value) -> Harness {
    let mut h = Harness::new("modbus").config(config).net(net).build().unwrap();
    h.init().unwrap();
    h
}

fn logged(h: &Harness, text: &str) -> bool {
    h.host().logs.iter().any(|(_, m)| m.contains(text))
}

/// A heat pump with a register map, behind a gateway that also reaches a room unit (3).
fn heat_pump() -> Server {
    let s = Server::new();
    s.holding(1, 100, &[455]); // flow temperature, tenths
    s.input(1, 30, &[0x4e20, 0x0001]); // energy, low word first: 85536 Wh
    s.discrete(1, 5, false); // defrosting
    s.coil(1, 1, false); // circulation pump
    s.holding(1, 200, &[0]); // mode: 0 off, 2 heating
    s.holding(1, 300, &[40]); // setpoint, halves of a degree
    s.input(3, 7, &[215]); // room temperature, tenths
    s
}

/// The heat pump's registers at `addr`, as the settings form saves them.
fn map(addr: &str) -> Value {
    json!([
        {"entity": "sensor", "name": "Flow temperature", "address": addr, "register": 100, "data_type": "int16",
         "scale": 0.1, "unit_of_measurement": "°C", "device_class": "temperature", "state_class": "measurement"},
        {"entity": "sensor", "name": "Energy", "address": addr, "table": "input", "register": 30, "data_type": "uint32",
         "low_word_first": true, "scale": 0.001, "unit_of_measurement": "kWh", "device_class": "energy",
         "state_class": "total_increasing"},
        {"entity": "binary_sensor", "name": "Defrosting", "address": addr, "table": "discrete", "register": 5},
        {"entity": "switch", "name": "Circulation pump", "address": addr, "table": "coil", "register": 1},
        // Every field the form fills in by itself, as it saves them.
        {"entity": "switch", "name": "Heating", "address": addr, "unit_id": 1, "table": "holding", "register": 200,
         "data_type": "uint16", "low_word_first": false, "scale": 1, "offset": 0, "on_value": 2, "off_value": 0},
        {"entity": "number", "name": "Setpoint", "address": addr, "register": 300, "scale": 0.5, "min": 10, "max": 30,
         "unit_of_measurement": "°C"},
        {"entity": "sensor", "name": "Room temperature", "address": addr, "unit_id": 3, "table": "input", "register": 7,
         "data_type": "int16", "scale": 0.1, "unit_of_measurement": "°C"},
    ])
}

/// One register at `addr` in `table`, otherwise as the defaults have it.
fn reg(entity: &str, name: &str, addr: &str, unit: u8, table: &str, register: u16) -> Value {
    json!({"entity": entity, "name": name, "address": addr, "unit_id": unit, "table": table, "register": register})
}

/// The same registers as settings from 0.1 have them: one line each.
const OLDER_MAP: &[&str] = &[
    "sensor | Flow temperature | 192.168.1.151 | holding 100 | int16 scale=0.1 unit=°C class=temperature state_class=measurement",
    "sensor | Energy | 192.168.1.151 | input 30 | uint32 little scale=0.001 unit=kWh class=energy state_class=total_increasing",
    "binary_sensor | Defrosting | 192.168.1.151 | discrete 5",
    "switch | Circulation pump | 192.168.1.151 | coil 1",
    "switch | Heating | 192.168.1.151 | holding 200 | on=2 off=0",
    "number | Setpoint | 192.168.1.151 | holding 0x12c | scale=0.5 min=10 max=30 unit=°C",
    "",
    "sensor | Room temperature | 192.168.1.151/3 | input 7 | int16 scale=0.1 unit=°C",
];

fn mapped(unit: u8, table: &str, address: u16) -> String {
    format!("192_168_1_151-{unit}-{table}-{address}")
}

#[test]
fn reads_a_sunspec_inverter_and_its_meter() {
    let srv = Server::fronius(1);
    let net = FakeNet::new().tcp_with(INVERTER, 502, srv.factory());
    let h = started(net, json!({ "hosts": [INVERTER] }));

    let power = h.find("sensor", "fronius_34119102-103-power");
    assert_eq!(power, "sensor.fronius_symo_10_0_3_m_ac_power");
    assert_eq!(h.state(&power).state, "3210");
    assert_eq!(h.attr(&power, "unit_of_measurement"), json!("W"));
    assert_eq!(h.attr(&power, "device_class"), json!("power"));
    let inv = |k: &str| h.state(&h.find("sensor", &format!("fronius_34119102-103-{k}"))).state.clone();
    assert_eq!(inv("energy"), "12345.678");
    assert_eq!(inv("current"), "12.34");
    assert_eq!(inv("voltage"), "230.1");
    assert_eq!(inv("frequency"), "50");
    assert_eq!(inv("dc_power"), "3300");
    assert_eq!(inv("dc_voltage"), "380");
    assert_eq!(inv("dc_current"), "8.5");
    assert_eq!(inv("temperature"), "45.2");
    assert_eq!(inv("state"), "producing");
    let energy = h.find("sensor", "fronius_34119102-103-energy");
    assert_eq!(h.attr(&energy, "state_class"), json!("total_increasing"));

    // Its battery (basic storage, 124) belongs to the same device.
    let battery = h.find("sensor", "fronius_34119102-124-battery");
    assert_eq!(battery, "sensor.fronius_symo_10_0_3_m_battery");
    assert_eq!(h.state(&battery).state, "76.5");
    assert_eq!(h.attr(&battery, "device_class"), json!("battery"));
    let store = |k: &str| h.state(&h.find("sensor", &format!("fronius_34119102-124-{k}"))).state.clone();
    assert_eq!(store("battery_voltage"), "51.24");
    assert_eq!(store("max_charge_power"), "5000");
    assert_eq!(store("reserve"), "10");
    assert_eq!(store("stored_charge"), "unknown");
    assert_eq!(store("state"), "charging");

    // The meter after it in the chain is a device of its own; negative power is export.
    let meter = |k: &str| h.state(&h.find("sensor", &format!("fronius_m1-203-{k}"))).state.clone();
    assert_eq!(meter("power"), "-1500");
    assert_eq!(meter("energy_exported"), "2000");
    assert_eq!(meter("energy_imported"), "5000");
    assert_eq!(meter("voltage"), "230");
    assert_eq!(meter("current"), "5.2");

    // Nothing was written, and one connection served it all.
    assert!(srv.state().writes.is_empty());
    assert_eq!(srv.state().connections, 1);
}

#[test]
fn maps_registers_and_writes_them() {
    let srv = heat_pump();
    let net = FakeNet::new().tcp_with(HEAT_PUMP, 502, srv.factory());
    let mut h = started(net, json!({ "hosts": [HEAT_PUMP], "register_list": map(HEAT_PUMP) }));

    let flow = h.find("sensor", &mapped(1, "holding", 100));
    assert_eq!(flow, "sensor.modbus_192_168_1_151_flow_temperature");
    assert_eq!(h.state(&flow).state, "45.5");
    assert_eq!(h.attr(&flow, "unit_of_measurement"), json!("°C"));
    assert_eq!(h.state(&h.find("sensor", &mapped(1, "input", 30))).state, "85.536");
    assert_eq!(h.state(&h.find("binary_sensor", &mapped(1, "discrete", 5))).state, "off");
    let room = h.find("sensor", &mapped(3, "input", 7));
    assert_eq!(room, "sensor.modbus_192_168_1_151_unit_3_room_temperature");
    assert_eq!(h.state(&room).state, "21.5");

    let pump = h.find("switch", &mapped(1, "coil", 1));
    assert_eq!(h.state(&pump).state, "off");
    h.call("switch.turn_on", &[&pump], json!({})).unwrap();
    assert_eq!(h.state(&pump).state, "on");
    assert_eq!(srv.state().writes.last(), Some(&(1, 5, 1, vec![0xff00])));

    // A switch on a holding register writes its own on and off values.
    let heating = h.find("switch", &mapped(1, "holding", 200));
    h.call("switch.turn_on", &[&heating], json!({})).unwrap();
    assert_eq!(h.state(&heating).state, "on");
    assert_eq!(srv.state().writes.last(), Some(&(1, 6, 200, vec![2])));
    h.call("switch.toggle", &[&heating], json!({})).unwrap();
    assert_eq!(h.state(&heating).state, "off");
    assert_eq!(srv.state().writes.last(), Some(&(1, 6, 200, vec![0])));

    let setpoint = h.find("number", &mapped(1, "holding", 300));
    assert_eq!(h.state(&setpoint).state, "20");
    assert_eq!(h.attr(&setpoint, "min"), json!(10.0));
    assert_eq!(h.attr(&setpoint, "max"), json!(30.0));
    assert_eq!(h.attr(&setpoint, "step"), json!(0.5));
    h.call("number.set_value", &[&setpoint], json!({ "value": 22.5 })).unwrap();
    assert_eq!(h.state(&setpoint).state, "22.5");
    assert_eq!(srv.state().writes.last(), Some(&(1, 6, 300, vec![45])));
    let n = srv.state().writes.len();
    let err = h.call("number.set_value", &[&setpoint], json!({ "value": 40 })).unwrap_err();
    assert!(err.contains("outside 10 to 30"), "{err}");
    assert_eq!(srv.state().writes.len(), n);

    // The device changes on its own: the next poll shows it.
    srv.discrete(1, 5, true);
    srv.holding(1, 100, &[(-25i16) as u16]);
    h.advance(Duration::from_secs(15)).unwrap();
    assert_eq!(h.state(&h.find("binary_sensor", &mapped(1, "discrete", 5))).state, "on");
    assert_eq!(h.state(&flow).state, "-2.5");
}

#[test]
fn reaches_rs485_devices_through_an_rtu_gateway() {
    const GATEWAY: &str = "192.168.1.152";
    let srv = heat_pump();
    let net = FakeNet::new().tcp_with(GATEWAY, 8899, srv.rtu_factory());
    let mut h = started(net, json!({ "rtu_gateways": [GATEWAY], "register_list": map(GATEWAY), "sunspec": false }));
    let at = |unit: u8, table: &str, address: u16| format!("192_168_1_152-{unit}-{table}-{address}");

    assert_eq!(h.state(&h.find("sensor", &at(1, "holding", 100))).state, "45.5");
    assert_eq!(h.state(&h.find("sensor", &at(1, "input", 30))).state, "85.536");
    assert_eq!(h.state(&h.find("sensor", &at(3, "input", 7))).state, "21.5");
    let pump = h.find("switch", &at(1, "coil", 1));
    h.call("switch.turn_on", &[&pump], json!({})).unwrap();
    assert_eq!(srv.state().writes.last(), Some(&(1, 5, 1, vec![0xff00])));
    let setpoint = h.find("number", &at(1, "holding", 300));
    h.call("number.set_value", &[&setpoint], json!({ "value": 22.5 })).unwrap();
    assert_eq!(srv.state().writes.last(), Some(&(1, 6, 300, vec![45])));
    assert_eq!(srv.state().connections, 1);

    // A device that drops off the bus goes quiet (RTU has no "not there" answer): its
    // entities go unavailable, and the gateway's other device carries on.
    srv.state().units.remove(&3);
    for _ in 0..3 {
        h.advance(Duration::from_secs(15)).unwrap();
    }
    assert_eq!(h.state(&h.find("sensor", &at(3, "input", 7))).state, "unavailable");
    assert_eq!(h.state(&h.find("sensor", &at(1, "holding", 100))).state, "45.5");

    let fail = |config: Value| {
        let mut h = Harness::new("modbus").config(config).net(FakeNet::new()).build().unwrap();
        h.init().unwrap_err()
    };
    let e = fail(json!({ "hosts": [GATEWAY], "rtu_gateways": [GATEWAY] }));
    assert!(e.contains("both a device address and an RTU gateway"), "{e}");
}

#[test]
fn reads_neighboring_registers_together() {
    let srv = Server::new();
    srv.holding(1, 0, &[10, 20, 30, 0x0001, 0x0002]);
    srv.holding(1, 20, &[7]);
    srv.coil(1, 0, true);
    srv.coil(1, 1, false);
    srv.coil(1, 2, true);
    // Unit 2 has nothing at registers 1 to 3 and refuses a range that includes them.
    srv.holding(2, 0, &[5]);
    srv.holding(2, 4, &[9]);
    let mut d = reg("sensor", "D", HEAT_PUMP, 1, "holding", 3);
    d["data_type"] = json!("uint32");
    let list = [
        reg("sensor", "A", HEAT_PUMP, 1, "holding", 0),
        reg("sensor", "B", HEAT_PUMP, 1, "holding", 1),
        reg("sensor", "C", HEAT_PUMP, 1, "holding", 2),
        d,
        reg("sensor", "E", HEAT_PUMP, 1, "holding", 20),
        reg("switch", "P0", HEAT_PUMP, 1, "coil", 0),
        reg("switch", "P1", HEAT_PUMP, 1, "coil", 1),
        reg("switch", "P2", HEAT_PUMP, 1, "coil", 2),
        reg("sensor", "F", HEAT_PUMP, 2, "holding", 0),
        reg("sensor", "G", HEAT_PUMP, 2, "holding", 4),
    ];
    let net = FakeNet::new().tcp_with(HEAT_PUMP, 502, srv.factory());
    let mut h = started(net, json!({ "hosts": [HEAT_PUMP], "register_list": list, "sunspec": false }));
    let value = |h: &Harness, unit: u8, table: &str, at: u16| {
        let domain = if table == "coil" { "switch" } else { "sensor" };
        h.state(&h.find(domain, &mapped(unit, table, at))).state.clone()
    };

    let show = |h: &Harness| {
        (
            [0, 1, 2, 3, 20].map(|a| value(h, 1, "holding", a)),
            [0, 1, 2].map(|a| value(h, 1, "coil", a)),
            [0, 4].map(|a| value(h, 2, "holding", a)),
        )
    };
    let want = (
        ["10", "20", "30", "65538", "7"].map(String::from),
        ["on", "off", "on"].map(String::from),
        ["5", "9"].map(String::from),
    );
    assert_eq!(show(&h), want);
    assert!(logged(&h, "reading these one at a time"), "{:?}", h.host().logs);

    // Each poll: registers 0 to 4 in one request, 20 alone, the coils in one, and unit 2's
    // two one at a time (it refused the range once, and isn't asked again).
    let before = srv.state().requests;
    h.advance(Duration::from_secs(15)).unwrap();
    assert_eq!(srv.state().requests - before, 5);
    srv.holding(1, 3, &[0, 3]);
    srv.coil(1, 1, true);
    h.advance(Duration::from_secs(15)).unwrap();
    assert_eq!(value(&h, 1, "holding", 3), "3");
    assert_eq!(value(&h, 1, "coil", 1), "on");
}

#[test]
fn reconnects_and_notices_outages() {
    let srv = heat_pump();
    let net = FakeNet::new().tcp_with(HEAT_PUMP, 502, srv.factory());
    let mut list = map(HEAT_PUMP).as_array().unwrap().clone();
    list.push(reg("sensor", "Missing", HEAT_PUMP, 4, "input", 1));
    let mut h = started(net, json!({ "hosts": [HEAT_PUMP], "register_list": list }));
    let flow = h.find("sensor", &mapped(1, "holding", 100));
    assert_eq!(srv.state().connections, 1);

    // The device closes the kept connection: the poll opens another and carries on.
    srv.state().hang_up = true;
    srv.holding(1, 100, &[460]);
    h.advance(Duration::from_secs(15)).unwrap();
    assert_eq!(h.state(&flow).state, "46");
    assert_eq!(srv.state().connections, 2);

    // A unit the gateway can't reach goes unavailable on its third miss; the others carry on.
    let missing = h.find("sensor", &mapped(4, "input", 1));
    assert_eq!(h.state(&missing).state, "unknown");
    h.advance(Duration::from_secs(15)).unwrap();
    assert_eq!(h.state(&flow).state, "46");
    assert_eq!(h.state(&missing).state, "unavailable");
    assert!(logged(&h, "no answer from the device behind the gateway"), "{:?}", h.host().logs);

    srv.state().offline = true;
    h.advance(Duration::from_secs(50)).unwrap();
    assert_eq!(h.state(&flow).state, "unavailable");
    assert_eq!(h.state(&h.find("switch", &mapped(1, "coil", 1))).state, "unavailable");
    srv.state().offline = false;
    h.advance(Duration::from_secs(15)).unwrap();
    assert_eq!(h.state(&flow).state, "46");
}

#[test]
fn explains_settings_it_cant_use() {
    let fail = |config: Value| {
        let mut h = Harness::new("modbus").config(config).net(FakeNet::new()).build().unwrap();
        h.init().unwrap_err()
    };
    assert!(fail(json!({ "hosts": [" "] })).contains("no device addresses are set"));
    let alarm = reg("switch", "Alarm", HEAT_PUMP, 1, "discrete", 3);
    let e = fail(json!({ "hosts": [HEAT_PUMP], "register_list": [map(HEAT_PUMP)[0].clone(), alarm] }));
    assert!(e.contains("register 2 (Alarm)") && e.contains("can't be written"), "{e}");
    let e = fail(
        json!({ "hosts": [HEAT_PUMP], "register_list": [reg("sensor", "Flow", "192.168.1.152", 1, "holding", 100)] }),
    );
    assert!(e.contains("register 1 (Flow)") && e.contains("isn't in the device addresses"), "{e}");
    // What the settings themselves rule out is refused before the plugin starts.
    for bad in [
        json!({"entity": "sensor", "name": "Flow", "address": HEAT_PUMP}),
        json!({"entity": "light", "name": "Flow", "address": HEAT_PUMP, "register": 1}),
        json!({"entity": "sensor", "name": "Flow", "address": HEAT_PUMP, "register": 1, "data_type": "int8"}),
        json!({"entity": "sensor", "name": "Flow", "address": HEAT_PUMP, "register": 1, "flavor": "red"}),
    ] {
        let built = Harness::new("modbus").config(json!({ "hosts": [HEAT_PUMP], "register_list": [bad] })).build();
        assert!(built.is_err(), "{bad}");
    }

    // Lines from 0.1 still say which line is wrong.
    let e = fail(json!({ "hosts": [HEAT_PUMP], "registers": ["sensor | Flow | 192.168.1.151 | holding"] }));
    assert!(e.contains("register line 1"), "{e}");
    let e = fail(json!({ "hosts": [HEAT_PUMP], "registers": ["", "switch | Alarm | 192.168.1.151 | discrete 3"] }));
    assert!(e.contains("register line 2") && e.contains("can't be written"), "{e}");
    let e = fail(json!({ "hosts": [HEAT_PUMP], "registers": ["sensor | Flow | 192.168.1.152 | holding 100"] }));
    assert!(e.contains("isn't in the device addresses"), "{e}");

    // A device with no SunSpec and no registers is left with a hint.
    let srv = Server::new();
    srv.holding(1, 7, &[1]);
    let h = started(FakeNet::new().tcp_with(HEAT_PUMP, 502, srv.factory()), json!({ "hosts": [HEAT_PUMP] }));
    assert!(h.entity_ids().is_empty());
    assert!(logged(&h, "no SunSpec device found"), "{:?}", h.host().logs);
}

/// Every entity's id, unique id, state, unit, class and attributes.
/// An entity as the tests compare it.
type Shown = (String, String, String, Option<String>, Option<String>, Value);

fn shown(h: &Harness) -> Vec<Shown> {
    let mut ids = h.entity_ids();
    ids.sort();
    ids.into_iter()
        .map(|id| {
            let s = h.state(&id);
            (
                id.clone(),
                s.unique_id.clone(),
                s.state.clone(),
                s.unit.clone(),
                s.device_class.clone(),
                s.attributes.clone(),
            )
        })
        .collect()
}

#[test]
fn settings_from_0_1_still_work() {
    let net = FakeNet::new().tcp_with(HEAT_PUMP, 502, heat_pump().factory());
    let want = shown(&started(net, json!({ "hosts": [HEAT_PUMP], "register_list": map(HEAT_PUMP) })));
    assert_eq!(want.len(), 7);

    // Lines alone: the same entities, ids and states, and writes go where they did.
    let srv = heat_pump();
    let net = FakeNet::new().tcp_with(HEAT_PUMP, 502, srv.factory());
    let mut h = started(net, json!({ "hosts": [HEAT_PUMP], "registers": OLDER_MAP }));
    assert_eq!(shown(&h), want);
    let heating = h.find("switch", &mapped(1, "holding", 200));
    h.call("switch.turn_on", &[&heating], json!({})).unwrap();
    assert_eq!(srv.state().writes.last(), Some(&(1, 6, 200, vec![2])));
    let setpoint = h.find("number", &mapped(1, "holding", 300));
    h.call("number.set_value", &[&setpoint], json!({ "value": 22.5 })).unwrap();
    assert_eq!(srv.state().writes.last(), Some(&(1, 6, 300, vec![45])));

    // Lines and entries together: a register in both is the entry's, once.
    let net = FakeNet::new().tcp_with(HEAT_PUMP, 502, heat_pump().factory());
    let entries = map(HEAT_PUMP).as_array().unwrap()[..4].to_vec();
    let mut lines: Vec<&str> = OLDER_MAP[2..].to_vec();
    lines.insert(0, "sensor | Old flow | 192.168.1.151 | holding 100");
    let h = started(net, json!({ "hosts": [HEAT_PUMP], "register_list": entries, "registers": lines }));
    assert_eq!(shown(&h), want);
    assert!(logged(&h, "register line 1 (Old flow) is also in the register list"), "{:?}", h.host().logs);
    assert!(logged(&h, "register line 2 (Defrosting) is also in the register list"));
}

#[test]
fn reads_a_sunspec_battery_bank() {
    let srv = Server::battery_bank(1);
    let net = FakeNet::new().tcp_with(INVERTER, 502, srv.factory());
    let h = started(net, json!({ "hosts": [INVERTER] }));
    let bat = |k: &str| h.find("sensor", &format!("acme_energy_ps10_0042-802-{k}"));
    let charge = bat("battery");
    assert_eq!(charge, "sensor.acme_energy_powerstack_10_battery");
    assert_eq!(h.state(&charge).state, "64.5");
    assert_eq!(h.attr(&charge, "device_class"), json!("battery"));
    let v = |k: &str| h.state(&bat(k)).state.clone();
    assert_eq!(v("health"), "97");
    assert_eq!(v("battery_voltage"), "51.3");
    assert_eq!(v("battery_current"), "24.4");
    assert_eq!(v("battery_power"), "1250");
    assert_eq!(v("capacity"), "10.24");
    assert_eq!(h.attr(&bat("capacity"), "device_class"), json!("energy_storage"));
    assert_eq!(v("cycles"), "312");
    assert_eq!(v("cell_voltage_max"), "3.215");
    assert_eq!(v("cell_voltage_min"), "3.198");
    assert_eq!(v("state"), "discharging");
    assert_eq!(bat("state"), "sensor.acme_energy_powerstack_10_battery_status");
}
