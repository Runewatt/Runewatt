//! What the IQ Gateway's answers mean, as plain functions of the JSON and XML it sends.

use runewatt_plugin_sdk::Value;
use runewatt_plugin_sdk::util::xml_tag;

/// What `/info` says about the gateway.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Info {
    pub serial: String,
    /// The firmware, like `D7.6.175`.
    pub software: String,
    pub part: String,
    /// The firmware's major version: 7 and later want a token.
    pub major: u32,
}

/// `/info`'s XML: `<envoy_info><device><sn>…</sn><pn>…</pn><software>D7.6.175</software>…`.
pub fn info(xml: &str) -> Option<Info> {
    let device = xml_tag(xml, "device").unwrap_or(xml);
    let serial = xml_tag(device, "sn")?.trim().to_string();
    if serial.is_empty() {
        return None;
    }
    let software = xml_tag(device, "software").unwrap_or("").trim().to_string();
    let part = xml_tag(device, "pn").unwrap_or("").trim().to_string();
    let major = major(&software);
    Some(Info { serial, software, part, major })
}

/// `D7.6.175` → 7, `R3.9.36` → 3. Unknown is 0.
pub fn major(software: &str) -> u32 {
    let digits = software.trim_start_matches(|c: char| c.is_ascii_alphabetic());
    digits.split('.').next().and_then(|m| m.parse().ok()).unwrap_or(0)
}

/// A number, or nothing for `null` and anything that isn't one.
pub fn num(v: &Value) -> Option<f64> {
    v.as_f64().filter(|n| n.is_finite())
}

/// One current transformer (CT) the gateway reads: `/ivp/meters` joined with `/ivp/meters/readings`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Ct {
    /// W; positive when power flows the way the CT counts as delivered (from the grid for a
    /// net-consumption CT, from the panels for a production CT).
    pub power: f64,
    /// Wh delivered over its life.
    pub delivered: Option<f64>,
    /// Wh received over its life (sent back to the grid, for a net-consumption CT).
    pub received: Option<f64>,
}

/// The CTs by what they measure.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Cts {
    pub production: Option<Ct>,
    pub net: Option<Ct>,
    pub total: Option<Ct>,
    pub storage: Option<Ct>,
}

/// The meters that are on, as (eid, measurement type), from `/ivp/meters`.
pub fn meters(v: &Value) -> Vec<(u64, String)> {
    let Some(list) = v.as_array() else { return vec![] };
    list.iter()
        .filter(|m| m["state"].as_str().is_none_or(|s| s.eq_ignore_ascii_case("enabled")))
        .filter_map(|m| Some((m["eid"].as_u64()?, m["measurementType"].as_str()?.to_string())))
        .collect()
}

/// The CTs' readings from `/ivp/meters/readings`, for the meters `meters` found.
pub fn cts(meters: &[(u64, String)], readings: &Value) -> Cts {
    let mut out = Cts::default();
    let Some(list) = readings.as_array() else { return out };
    for r in list {
        let Some(eid) = r["eid"].as_u64() else { continue };
        let Some((_, kind)) = meters.iter().find(|(e, _)| *e == eid) else { continue };
        let Some(power) = num(&r["activePower"]) else { continue };
        let ct = Ct { power, delivered: num(&r["actEnergyDlvd"]), received: num(&r["actEnergyRcvd"]) };
        match kind.as_str() {
            "production" => out.production = Some(ct),
            "net-consumption" => out.net = Some(ct),
            "total-consumption" => out.total = Some(ct),
            "storage" => out.storage = Some(ct),
            _ => {}
        }
    }
    out
}

/// What `/production.json?details=1` says.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Production {
    /// The microinverters' sum: (W, Wh over their life).
    pub inverters: Option<(f64, Option<f64>)>,
    /// The production CT, when there is one: (W, Wh today, Wh over its life).
    pub metered: Option<(f64, Option<f64>, Option<f64>)>,
    /// What the home uses, from the consumption CTs: (W, Wh over its life).
    pub home: Option<(f64, Option<f64>)>,
    /// The grid, from the consumption CTs: W, positive while importing.
    pub net: Option<f64>,
    /// Older AC Batteries: (W positive while discharging, Wh stored, % full).
    pub acb: Option<(f64, Option<f64>, Option<f64>)>,
}

/// `/production.json?details=1`.
pub fn production(v: &Value) -> Production {
    let mut out = Production::default();
    let active = |e: &Value| e["activeCount"].as_u64().unwrap_or(0) > 0;
    for e in v["production"].as_array().into_iter().flatten() {
        match (e["type"].as_str(), e["measurementType"].as_str()) {
            (Some("inverters"), _) if active(e) => {
                if let Some(w) = num(&e["wNow"]) {
                    out.inverters = Some((w, num(&e["whLifetime"])));
                }
            }
            (Some("eim"), Some("production")) if active(e) => {
                if let Some(w) = num(&e["wNow"]) {
                    out.metered = Some((w, num(&e["whToday"]), num(&e["whLifetime"])));
                }
            }
            _ => {}
        }
    }
    for e in v["consumption"].as_array().into_iter().flatten() {
        if !active(e) || e["type"].as_str() != Some("eim") {
            continue;
        }
        match e["measurementType"].as_str() {
            Some("total-consumption") => {
                if let Some(w) = num(&e["wNow"]) {
                    out.home = Some((w, num(&e["whLifetime"])));
                }
            }
            Some("net-consumption") => out.net = num(&e["wNow"]),
            _ => {}
        }
    }
    for e in v["storage"].as_array().into_iter().flatten() {
        if e["type"].as_str() == Some("acb")
            && active(e)
            && let Some(w) = num(&e["wNow"])
        {
            out.acb = Some((w, num(&e["whNow"]), num(&e["percentFull"])));
        }
    }
    out
}

/// One microinverter from `/api/v1/production/inverters`.
#[derive(Debug, Clone, PartialEq)]
pub struct Micro {
    pub serial: String,
    pub watts: f64,
    pub max_watts: Option<f64>,
    /// Seconds since the epoch.
    pub last_report: Option<u64>,
}

pub fn micros(v: &Value) -> Vec<Micro> {
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(|m| {
            Some(Micro {
                serial: m["serialNumber"].as_str()?.trim().to_string(),
                watts: num(&m["lastReportWatts"])?,
                max_watts: num(&m["maxReportWatts"]),
                last_report: m["lastReportDate"].as_u64(),
            })
        })
        .filter(|m| !m.serial.is_empty())
        .collect()
}

/// `/api/v1/production`'s Wh today.
pub fn today(v: &Value) -> Option<f64> {
    num(&v["wattHoursToday"])
}

/// One IQ Battery, from `/ivp/ensemble/inventory` and `/ivp/ensemble/power`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Battery {
    pub serial: String,
    pub percent: Option<f64>,
    /// Wh it holds when full.
    pub capacity: Option<f64>,
    pub temperature: Option<f64>,
    /// W, positive while discharging.
    pub power: Option<f64>,
}

/// The IQ Batteries in `/ivp/ensemble/inventory` (the `ENCHARGE` group).
pub fn batteries(inventory: &Value) -> Vec<Battery> {
    let mut out = vec![];
    for group in inventory.as_array().into_iter().flatten() {
        if !group["type"].as_str().is_some_and(|t| t.eq_ignore_ascii_case("ENCHARGE")) {
            continue;
        }
        for d in group["devices"].as_array().into_iter().flatten() {
            let Some(serial) = d["serial_num"].as_str().map(str::trim).filter(|s| !s.is_empty()) else { continue };
            out.push(Battery {
                serial: serial.to_string(),
                percent: num(&d["percentFull"]),
                capacity: num(&d["encharge_capacity"]),
                temperature: num(&d["temperature"]),
                power: None,
            });
        }
    }
    out
}

/// Each battery's power from `/ivp/ensemble/power`, in W. The key really is `devices:`, colon
/// and all; a later firmware without the colon is read too.
pub fn battery_power(v: &Value, batteries: &mut [Battery]) {
    let list = v.get("devices:").or_else(|| v.get("devices"));
    for d in list.and_then(Value::as_array).into_iter().flatten() {
        let (Some(serial), Some(mw)) = (d["serial_num"].as_str(), num(&d["real_power_mw"])) else { continue };
        if let Some(b) = batteries.iter_mut().find(|b| b.serial == serial.trim()) {
            b.power = Some(mw / 1000.0);
        }
    }
}

/// The batteries together, from `/ivp/ensemble/secctrl`: (% charged, Wh available).
pub fn aggregate(secctrl: &Value) -> (Option<f64>, Option<f64>) {
    (num(&secctrl["ENC_agg_soc"]).or_else(|| num(&secctrl["agg_soc"])), num(&secctrl["ENC_agg_avail_energy"]))
}

/// The batteries' charge, weighted by their size, when the gateway doesn't give the total.
pub fn weighted_percent(batteries: &[Battery]) -> Option<f64> {
    let known: Vec<(f64, f64)> =
        batteries.iter().filter_map(|b| Some((b.percent?, b.capacity.filter(|c| *c > 0.0).unwrap_or(1.0)))).collect();
    let weight: f64 = known.iter().map(|(_, w)| w).sum();
    (weight > 0.0).then(|| known.iter().map(|(p, w)| p * w).sum::<f64>() / weight)
}

/// `YYYY-MM-DD` for seconds since the epoch.
pub fn date(secs: u64) -> String {
    let secs = secs as i64;
    let z = secs.div_euclid(86_400) + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + if m <= 2 { 1 } else { 0 };
    format!("{y:04}-{m:02}-{d:02}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use runewatt_plugin_sdk::json;

    #[test]
    fn reads_info() {
        let xml = "<?xml version='1.0' encoding='UTF-8'?><envoy_info><time>1700000000</time><device>\
            <sn>122302045678</sn><pn>800-00654-r08</pn><software>D7.6.175</software><euaid>4c8675</euaid>\
            <seqnum>0</seqnum><apiver>1</apiver><imeter>true</imeter></device></envoy_info>";
        let i = info(xml).unwrap();
        assert_eq!(i.serial, "122302045678");
        assert_eq!(i.software, "D7.6.175");
        assert_eq!(i.part, "800-00654-r08");
        assert_eq!(i.major, 7);
        assert_eq!(major("R3.9.36"), 3);
        assert_eq!(major(""), 0);
        assert_eq!(info("<html>nope</html>"), None);
    }

    #[test]
    fn reads_production() {
        let v = json!({
            "production": [
                { "type": "inverters", "activeCount": 10, "wNow": 2250, "whLifetime": 4471847 },
                { "type": "eim", "activeCount": 1, "measurementType": "production", "wNow": 2310.4, "whLifetime": 4552817.6, "whToday": 10240.0 }
            ],
            "consumption": [
                { "type": "eim", "activeCount": 1, "measurementType": "total-consumption", "wNow": 812.0, "whLifetime": 9000000.0 },
                { "type": "eim", "activeCount": 1, "measurementType": "net-consumption", "wNow": -1498.4, "whLifetime": 1000.0 }
            ],
            "storage": [{ "type": "acb", "activeCount": 0, "wNow": 0, "whNow": 0, "percentFull": 0 }]
        });
        let p = production(&v);
        assert_eq!(p.inverters, Some((2250.0, Some(4471847.0))));
        assert_eq!(p.metered, Some((2310.4, Some(10240.0), Some(4552817.6))));
        assert_eq!(p.home, Some((812.0, Some(9000000.0))));
        assert_eq!(p.net, Some(-1498.4));
        assert_eq!(p.acb, None, "no AC Batteries");
        // Without CTs the eim entries are there with activeCount 0 and mean nothing.
        let v = json!({ "production": [{ "type": "inverters", "activeCount": 4, "wNow": 900, "whLifetime": 10 },
            { "type": "eim", "activeCount": 0, "measurementType": "production", "wNow": 3 }] });
        let p = production(&v);
        assert_eq!(p.metered, None);
        assert_eq!(p.home, None);
        assert_eq!(p.inverters, Some((900.0, Some(10.0))));
        let p = production(
            &json!({ "storage": [{ "type": "acb", "activeCount": 2, "wNow": -260, "whNow": 840, "percentFull": 47 }] }),
        );
        assert_eq!(p.acb, Some((-260.0, Some(840.0), Some(47.0))));
    }

    #[test]
    fn reads_the_cts() {
        let m = meters(&json!([
            { "eid": 704643328, "state": "enabled", "measurementType": "production" },
            { "eid": 704643584, "state": "enabled", "measurementType": "net-consumption" },
            { "eid": 704643840, "state": "disabled", "measurementType": "storage" }
        ]));
        assert_eq!(m.len(), 2);
        let c = cts(
            &m,
            &json!([
                { "eid": 704643328, "activePower": 2310.4, "actEnergyDlvd": 4552817.6, "actEnergyRcvd": 12.0 },
                { "eid": 704643584, "activePower": -1498.4, "actEnergyDlvd": 3200000.5, "actEnergyRcvd": 5100000.25 },
                { "eid": 704643840, "activePower": 50.0 }
            ]),
        );
        assert_eq!(c.production.as_ref().map(|c| c.power), Some(2310.4));
        let net = c.net.unwrap();
        assert_eq!((net.power, net.delivered, net.received), (-1498.4, Some(3200000.5), Some(5100000.25)));
        assert_eq!(c.storage, None, "a disabled CT is left out");
    }

    #[test]
    fn reads_inverters_and_batteries() {
        let m = micros(&json!([
            { "serialNumber": "482301012345", "lastReportDate": 1700000000, "devType": 1, "lastReportWatts": 231, "maxReportWatts": 295 },
            { "serialNumber": "", "lastReportWatts": 1 }
        ]));
        assert_eq!(
            m,
            vec![Micro {
                serial: "482301012345".into(),
                watts: 231.0,
                max_watts: Some(295.0),
                last_report: Some(1700000000)
            }]
        );

        let mut b = batteries(&json!([
            { "type": "ENCHARGE", "devices": [
                { "serial_num": "122249012345", "percentFull": 40, "encharge_capacity": 3360, "temperature": 29 },
                { "serial_num": "122249012346", "percentFull": 60, "encharge_capacity": 10080, "temperature": 28 }
            ]},
            { "type": "ENPOWER", "devices": [{ "serial_num": "482234001234" }] }
        ]));
        assert_eq!(b.len(), 2);
        battery_power(
            &json!({ "devices:": [{ "serial_num": "122249012345", "real_power_mw": -1250000, "soc": 40 }] }),
            &mut b,
        );
        assert_eq!(b[0].power, Some(-1250.0));
        assert_eq!(b[1].power, None);
        assert_eq!(weighted_percent(&b), Some(55.0));
        assert_eq!(aggregate(&json!({ "ENC_agg_soc": 55, "ENC_agg_avail_energy": 7392 })), (Some(55.0), Some(7392.0)));
        assert_eq!(date(1_767_225_600), "2026-01-01");
    }
}
