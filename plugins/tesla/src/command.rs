//! The commands this plugin sends, in both forms the Fleet API takes: a signed vehicle
//! command protocol message (`signed_command`), or the older plain REST command for cars that
//! don't need signing. Message layouts follow vehicle-command's `vcsec.proto` and
//! `car_server.proto`.
use crate::pb::{self, Msg, Val};
use crate::signer::{DOMAIN_INFOTAINMENT, DOMAIN_VCSEC};
use runewatt_plugin_sdk::{Value, json};

#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum Command {
    Lock,
    Unlock,
    ClimateOn,
    ClimateOff,
    /// Cabin temperature for both sides, in °C.
    SetTemp(f32),
    ChargeStart,
    ChargeStop,
    ChargeLimit(i32),
    ChargingAmps(i32),
    Honk,
    Flash,
    ChargePortOpen,
    /// The rear trunk: opens it, or closes a powered one.
    Trunk,
    Frunk,
    Sentry(bool),
}

/// `Action { vehicleAction: VehicleAction { <field>: <inner> } }`.
fn vehicle_action(field: u32, inner: Msg) -> Vec<u8> {
    Msg::new().msg(2, Msg::new().msg(field, inner)).done()
}

/// `ClosureMoveRequest` field for a closure, set to `MOVE`.
fn closure(field: u32) -> Vec<u8> {
    Msg::new().msg(4, Msg::new().uint(field, 1)).done()
}

impl Command {
    /// What it does, for status text.
    pub fn label(self) -> &'static str {
        match self {
            Command::Lock => "lock",
            Command::Unlock => "unlock",
            Command::ClimateOn => "turn the climate on",
            Command::ClimateOff => "turn the climate off",
            Command::SetTemp(_) => "set the cabin temperature",
            Command::ChargeStart => "start charging",
            Command::ChargeStop => "stop charging",
            Command::ChargeLimit(_) => "set the charge limit",
            Command::ChargingAmps(_) => "set the charging current",
            Command::Honk => "honk",
            Command::Flash => "flash the lights",
            Command::ChargePortOpen => "open the charge port",
            Command::Trunk => "move the trunk",
            Command::Frunk => "open the frunk",
            Command::Sentry(true) => "turn Sentry Mode on",
            Command::Sentry(false) => "turn Sentry Mode off",
        }
    }

    /// Doing it twice does something twice (a second honk honks again): never retried.
    pub fn repeats(self) -> bool {
        matches!(self, Command::Honk | Command::Flash | Command::Trunk)
    }

    /// Which part of the car carries it out: VCSEC (locks and closures) or infotainment.
    pub fn domain(self) -> u8 {
        match self {
            Command::Lock | Command::Unlock | Command::Trunk | Command::Frunk => DOMAIN_VCSEC,
            _ => DOMAIN_INFOTAINMENT,
        }
    }

    /// The protocol message: a VCSEC `UnsignedMessage` or a car server `Action`.
    pub fn payload(self) -> Vec<u8> {
        let void = Msg::new;
        match self {
            // RKEAction: UNLOCK 0, LOCK 1.
            Command::Lock => Msg::new().uint(2, 1).done(),
            Command::Unlock => Msg::new().uint(2, 0).done(),
            Command::Trunk => closure(5),
            Command::Frunk => closure(6),
            Command::ClimateOn => vehicle_action(10, Msg::new().bool(1, true)),
            Command::ClimateOff => vehicle_action(10, Msg::new().bool(1, false)),
            // HvacTemperatureAdjustmentAction: level TEMP_MAX (as the reference client sends),
            // driver and passenger °C.
            Command::SetTemp(c) => {
                vehicle_action(14, Msg::new().msg(5, Msg::new().msg(3, void())).float(6, c).float(7, c))
            }
            Command::ChargeStart => vehicle_action(6, Msg::new().msg(2, void())),
            Command::ChargeStop => vehicle_action(6, Msg::new().msg(5, void())),
            Command::ChargeLimit(p) => vehicle_action(5, Msg::new().int32(1, p)),
            Command::ChargingAmps(a) => vehicle_action(43, Msg::new().int32(1, a)),
            Command::Flash => vehicle_action(26, void()),
            Command::Honk => vehicle_action(27, void()),
            Command::Sentry(on) => vehicle_action(30, Msg::new().bool(1, on)),
            Command::ChargePortOpen => vehicle_action(62, void()),
        }
    }

    /// The REST command for cars that take unsigned commands: its name and body.
    pub fn rest(self) -> (&'static str, Value) {
        match self {
            Command::Lock => ("door_lock", json!({})),
            Command::Unlock => ("door_unlock", json!({})),
            Command::ClimateOn => ("auto_conditioning_start", json!({})),
            Command::ClimateOff => ("auto_conditioning_stop", json!({})),
            Command::SetTemp(c) => ("set_temps", json!({ "driver_temp": c, "passenger_temp": c })),
            Command::ChargeStart => ("charge_start", json!({})),
            Command::ChargeStop => ("charge_stop", json!({})),
            Command::ChargeLimit(p) => ("set_charge_limit", json!({ "percent": p })),
            Command::ChargingAmps(a) => ("set_charging_amps", json!({ "charging_amps": a })),
            Command::Honk => ("honk_horn", json!({})),
            Command::Flash => ("flash_lights", json!({})),
            Command::ChargePortOpen => ("charge_port_door_open", json!({})),
            Command::Trunk => ("actuate_trunk", json!({ "which_trunk": "rear" })),
            Command::Frunk => ("actuate_trunk", json!({ "which_trunk": "front" })),
            Command::Sentry(on) => ("set_sentry_mode", json!({ "on": on })),
        }
    }
}

/// Read the car's (decrypted) answer to a command: `Ok` when it carried it out.
pub fn outcome(domain: u8, plain: &[u8]) -> Result<(), String> {
    let f = pb::fields(plain).ok_or("the car's answer didn't parse")?;
    if domain == DOMAIN_VCSEC {
        // FromVCSECMessage: nothing (done), commandStatus 4, nominalError 46.
        if pb::get(&f, 46).is_some() {
            return Err("the car refused it".into());
        }
        if let Some(st) = pb::get(&f, 4).and_then(Val::bytes) {
            let st = pb::fields(st).ok_or("the car's answer didn't parse")?;
            match pb::get(&st, 1).and_then(Val::int).unwrap_or(0) {
                0 => {}
                1 => return Err("the car was busy".into()),
                _ => return Err("the car refused it".into()),
            }
        }
        return Ok(());
    }
    // Response { actionStatus { result (0 OK, 1 ERROR), result_reason { plain_text } } }.
    let Some(status) = pb::get(&f, 1).and_then(Val::bytes) else { return Ok(()) };
    let st = pb::fields(status).ok_or("the car's answer didn't parse")?;
    if pb::get(&st, 1).and_then(Val::int).unwrap_or(0) == 0 {
        return Ok(());
    }
    let reason = pb::get(&st, 2)
        .and_then(Val::bytes)
        .and_then(pb::fields)
        .and_then(|r| pb::get(&r, 1).and_then(Val::bytes).map(|b| String::from_utf8_lossy(b).into_owned()))
        .unwrap_or_default();
    Err(if reason.is_empty() { "the car refused it".into() } else { format!("the car said: {}", clip(&reason, 120)) })
}

pub fn clip(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(b: &[u8]) -> String {
        b.iter().map(|x| format!("{x:02x}")).collect()
    }

    #[test]
    fn encodes_the_commands_as_the_reference_client_does() {
        assert_eq!(hex(&Command::Lock.payload()), "1001");
        assert_eq!(hex(&Command::Unlock.payload()), "1000");
        assert_eq!(hex(&Command::Trunk.payload()), "22022801");
        assert_eq!(hex(&Command::Frunk.payload()), "22023001");
        assert_eq!(hex(&Command::ClimateOn.payload()), "120452020801");
        assert_eq!(hex(&Command::ClimateOff.payload()), "120452020800");
        assert_eq!(hex(&Command::ChargeStart.payload()), "120432021200");
        assert_eq!(hex(&Command::ChargeStop.payload()), "120432022a00");
        assert_eq!(hex(&Command::ChargeLimit(80).payload()), "12042a020850");
        assert_eq!(hex(&Command::ChargingAmps(16).payload()), "1205da02020810");
        assert_eq!(hex(&Command::Flash.payload()), "1203d20100");
        assert_eq!(hex(&Command::Honk.payload()), "1203da0100");
        assert_eq!(hex(&Command::ChargePortOpen.payload()), "1203f20300");
        assert_eq!(hex(&Command::Sentry(true).payload()), "1205f201020801");
        // 21.5 °C is 0x41ac0000, little-endian on the wire.
        assert_eq!(hex(&Command::SetTemp(21.5).payload()), "1210720e2a021a00350000ac413d0000ac41");
        assert_eq!(Command::Lock.domain(), DOMAIN_VCSEC);
        assert_eq!(Command::Honk.domain(), DOMAIN_INFOTAINMENT);
    }

    #[test]
    fn names_the_rest_commands() {
        assert_eq!(Command::SetTemp(20.0).rest(), ("set_temps", json!({"driver_temp": 20.0, "passenger_temp": 20.0})));
        assert_eq!(Command::Frunk.rest().1["which_trunk"], "front");
        assert_eq!(Command::ChargingAmps(12).rest(), ("set_charging_amps", json!({"charging_amps": 12})));
    }

    #[test]
    fn reads_the_answers() {
        assert!(outcome(DOMAIN_VCSEC, &[]).is_ok());
        assert!(outcome(DOMAIN_VCSEC, &Msg::new().msg(4, Msg::new().uint(1, 0)).done()).is_ok());
        assert!(outcome(DOMAIN_VCSEC, &Msg::new().msg(4, Msg::new().uint(1, 2)).done()).is_err());
        assert!(outcome(DOMAIN_VCSEC, &Msg::new().msg(46, Msg::new().uint(1, 1)).done()).is_err());
        assert!(outcome(DOMAIN_INFOTAINMENT, &Msg::new().msg(1, Msg::new().uint(1, 0)).done()).is_ok());
        assert!(outcome(DOMAIN_INFOTAINMENT, &[]).is_ok());
        let refused = Msg::new().msg(1, Msg::new().uint(1, 1).msg(2, Msg::new().bytes(1, b"is_charging"))).done();
        assert_eq!(outcome(DOMAIN_INFOTAINMENT, &refused), Err("the car said: is_charging".into()));
        assert!(outcome(DOMAIN_INFOTAINMENT, &[0x0a, 0x05]).is_err());
    }
}
