use runewatt_harness::fakes::forecast_solar::ForecastSolar;
use runewatt_harness::*;
use std::time::Duration;

/// The harness clock: 2026-01-01T00:00Z, 01:00 at the fake's UTC+1 location.
const NOW: i64 = 1_767_225_600;
const HOST: &str = "api.forecast.solar";

fn two_arrays() -> Value {
    json!({"arrays": [
        {"name": "South roof", "declination": 35, "azimuth": 0, "kwp": 4},
        {"name": "Garage west", "declination": 20, "azimuth": 90, "kwp": 2},
    ]})
}

fn harness(cfg: Value, api: &ForecastSolar, revoke: &[&str]) -> Harness {
    let mut b = Harness::new("forecast-solar").config(cfg).net(FakeNet::new().http(HOST, api.clone()));
    for cap in revoke {
        b = b.revoke(cap);
    }
    let mut h = b.build().unwrap();
    h.set_foreign(
        "zone.home",
        "0",
        json!({"latitude": 52.52, "longitude": 13.4049, "radius": 100, "friendly_name": "Home"}),
    )
    .unwrap();
    h
}

fn state(h: &Harness, uid: &str) -> String {
    h.state(&h.find("sensor", uid)).state.clone()
}

fn number(h: &Harness, uid: &str) -> f64 {
    let s = state(h, uid);
    s.parse().unwrap_or_else(|_| panic!("{uid} is not a number: {s}"))
}

#[test]
fn each_array_is_asked_for_once_and_the_forecasts_add_up() {
    let api = ForecastSolar::new(NOW);
    let mut h = harness(two_arrays(), &api, &[]);
    h.init().unwrap();
    assert_eq!(state(&h, "connection"), "installed");
    assert_eq!(state(&h, "energy_today"), "unknown");
    // The minute tick loads the forecast on its own.
    h.advance(Duration::from_secs(61)).unwrap();
    let reqs = api.state().requests.clone();
    assert_eq!(reqs.len(), 2);
    assert_eq!(reqs[0].path, "/estimate/52.52/13.40/35/0/4");
    assert_eq!(reqs[1].path, "/estimate/52.52/13.40/20/90/2");
    assert!(reqs.iter().all(|r| r.q("time") == Some("iso8601")));
    assert_eq!(state(&h, "connection"), "connected");

    // 6 kWp: today 2187.5 Wh per kWp, tomorrow half as much again.
    let today = (api.day_wh(4.0, 0) + api.day_wh(2.0, 0)) / 1000.0;
    assert!((number(&h, "energy_today") - today).abs() < 0.001, "{today}");
    assert!((number(&h, "energy_tomorrow") - today * 1.5).abs() < 0.001);
    // 01:00 local: dark.
    assert_eq!(state(&h, "power_now"), "0");
    assert_eq!(state(&h, "peak_time_today"), "2026-01-01T12:00:00+01:00");
    assert_eq!(h.state(&h.find("sensor", "peak_time_today")).attributes["peak_power"], 3000.0);

    let attrs = h.state(&h.find("sensor", "energy_today")).attributes.clone();
    let hours = attrs["forecast"].as_array().unwrap();
    assert_eq!(hours.len(), 16, "08:00 to 15:00 today and tomorrow");
    assert_eq!(hours[0]["datetime"], "2026-01-01T08:00:00+01:00");
    let first = (api.hours(4.0, 0)[0] + api.hours(2.0, 0)[0]) / 1000.0;
    assert!((hours[0]["energy"].as_f64().unwrap() - first).abs() < 0.001);
    let sum: f64 = hours[..8].iter().map(|x| x["energy"].as_f64().unwrap()).sum();
    assert!((sum - today).abs() < 0.01);
    assert_eq!(hours[8]["datetime"], "2026-01-02T08:00:00+01:00");
    assert_eq!(attrs["arrays"][1]["name"], "Garage west");
    assert!((attrs["arrays"][1]["energy_today"].as_f64().unwrap() - api.day_wh(2.0, 0) / 1000.0).abs() < 0.001);
    assert!((attrs["energy_remaining_today"].as_f64().unwrap() - today).abs() < 0.001);
    assert!(attrs["attribution"].as_str().unwrap().contains("Forecast.Solar"));
    let status = h.state(&h.find("sensor", "connection"));
    assert_eq!(status.attributes["requests_remaining"], 10);

    // Checking again within the hour asks nothing.
    let result = h.call("forecast_solar.test_connection", &[], json!({})).unwrap().unwrap();
    assert_eq!(result["cached"], true);
    assert_eq!(result["arrays"], 2);
    assert_eq!(api.state().requests.len(), 2);

    // The forecast and its age survive a restart.
    h.restart().unwrap();
    assert_eq!(state(&h, "connection"), "connected");
    assert!((number(&h, "energy_today") - today).abs() < 0.001);
    h.advance(Duration::from_secs(120)).unwrap();
    assert_eq!(api.state().requests.len(), 2);
}

#[test]
fn power_now_follows_the_day_and_refreshes_are_spaced() {
    let api = ForecastSolar::new(NOW);
    let mut cfg = two_arrays();
    cfg["refresh_minutes"] = json!(1440);
    let mut h = harness(cfg, &api, &[]);
    h.init().unwrap();
    h.call("forecast_solar.test_connection", &[], json!({})).unwrap();
    // 12:00 local is the bell's top: half of 6 kWp.
    h.advance(Duration::from_secs(11 * 3600)).unwrap();
    assert_eq!(h.call("forecast_solar.test_connection", &[], json!({})).unwrap().unwrap()["cached"], true);
    assert_eq!(state(&h, "power_now"), "3000");
    // 12:30: halfway down to the 13:00 point.
    h.advance(Duration::from_secs(1800)).unwrap();
    h.call("forecast_solar.test_connection", &[], json!({})).unwrap();
    assert_eq!(state(&h, "power_now"), "2850");
    let remaining = h.state(&h.find("sensor", "energy_today")).attributes["energy_remaining_today"].as_f64().unwrap();
    let after = (api.hours(6.0, 0)[4] / 2.0 + api.hours(6.0, 0)[5..].iter().sum::<f64>()) / 1000.0;
    assert!((remaining - after).abs() < 0.001, "{remaining} vs {after}");
    // A day's refresh asks nothing more until then.
    assert_eq!(api.state().requests.len(), 2);

    // After midnight what was tomorrow is today, and the day-old forecast is refreshed.
    let today = (api.day_wh(6.0, 0)) / 1000.0;
    h.advance(Duration::from_secs(13 * 3600)).unwrap();
    assert_eq!(api.state().requests.len(), 4);
    h.call("forecast_solar.test_connection", &[], json!({})).unwrap();
    assert!((number(&h, "energy_today") - today * 1.5).abs() < 0.001);
    assert_eq!(state(&h, "energy_tomorrow"), "unknown", "the fake has no third day");
}

#[test]
fn the_free_limit_is_respected() {
    // Two hours between refreshes, so only the limit decides when the next request goes out.
    let mut cfg = two_arrays();
    cfg["refresh_minutes"] = json!(120);
    let api = ForecastSolar::new(NOW);
    api.state().remaining = 1;
    let mut h = harness(cfg.clone(), &api, &[]);
    h.init().unwrap();
    let err = h.call("forecast_solar.test_connection", &[], json!({})).unwrap_err();
    assert!(err.contains("limit"), "{err}");
    // The answer said none are left, so the second array waits for the window to reset.
    assert_eq!(api.state().requests.len(), 1);
    assert_eq!(state(&h, "connection"), "unavailable");
    assert_eq!(state(&h, "energy_today"), "unknown", "a partial total would be too low");
    h.advance(Duration::from_secs(30 * 60)).unwrap();
    assert_eq!(api.state().requests.len(), 1);
    assert!(h.call("forecast_solar.test_connection", &[], json!({})).is_err());
    assert_eq!(api.state().requests.len(), 1);
    api.reset_window();
    h.advance(Duration::from_secs(31 * 60)).unwrap();
    // Only the missing array is asked for.
    let reqs = api.state().requests.clone();
    assert_eq!(reqs.len(), 2);
    assert_eq!(reqs[1].path, "/estimate/52.52/13.40/20/90/2");
    assert_eq!(state(&h, "connection"), "connected");
    assert!(number(&h, "energy_today") > 0.0);

    // A refused request (HTTP 429) also waits a whole window.
    let api = ForecastSolar::new(NOW);
    api.state().remaining = 0;
    let mut h = harness(cfg, &api, &[]);
    h.init().unwrap();
    let err = h.call("forecast_solar.test_connection", &[], json!({})).unwrap_err();
    assert!(err.contains("free limit"), "{err}");
    assert_eq!(api.state().requests.len(), 1);
    api.reset_window();
    h.advance(Duration::from_secs(59 * 60)).unwrap();
    assert_eq!(api.state().requests.len(), 1);
    h.advance(Duration::from_secs(2 * 60)).unwrap();
    assert_eq!(api.state().requests.len(), 3);
    assert_eq!(state(&h, "connection"), "connected");
}

#[test]
fn failures_back_off_and_come_back() {
    let api = ForecastSolar::new(NOW);
    api.state().status = Some(503);
    let mut h = harness(two_arrays(), &api, &[]);
    h.init().unwrap();
    let err = h.call("forecast_solar.test_connection", &[], json!({})).unwrap_err();
    assert!(err.contains("HTTP 503"), "{err}");
    assert_eq!(state(&h, "connection"), "unavailable");
    assert_eq!(api.state().requests.len(), 1);
    h.advance(Duration::from_secs(14 * 60)).unwrap();
    assert_eq!(api.state().requests.len(), 1);
    api.state().status = None;
    h.advance(Duration::from_secs(7 * 60)).unwrap();
    assert_eq!(api.state().requests.len(), 3);
    assert_eq!(state(&h, "connection"), "connected");

    // A refused array says why.
    api.state().status = Some(422);
    h.reconfigure(json!({"arrays": [{"name": "Flat", "declination": 0, "azimuth": 0, "kwp": 1.5}]})).unwrap();
    let err = h.call("forecast_solar.test_connection", &[], json!({})).unwrap_err();
    assert!(err.contains("Check the array settings"), "{err}");
}

#[test]
fn setup_problems_are_named_and_nothing_is_sent() {
    let api = ForecastSolar::new(NOW);
    let mut h = harness(two_arrays(), &api, &["entities:read:zone.home"]);
    h.init().unwrap();
    assert_eq!(state(&h, "connection"), "needs_setup");
    assert_eq!(state(&h, "energy_today"), "unavailable");
    let err = h.call("forecast_solar.test_connection", &[], json!({})).unwrap_err();
    assert!(err.contains("home location"), "{err}");

    let mut h = harness(json!({}), &api, &[]);
    h.init().unwrap();
    assert_eq!(state(&h, "connection"), "needs_setup");
    assert!(h.call("forecast_solar.test_connection", &[], json!({})).unwrap_err().contains("arrays"));

    let same = json!({"arrays": [
        {"name": "Roof", "declination": 35, "azimuth": 0, "kwp": 4},
        {"name": "roof", "declination": 20, "azimuth": 90, "kwp": 2},
    ]});
    h.reconfigure(same).unwrap();
    assert_eq!(state(&h, "connection"), "needs_setup");
    assert!(h.call("forecast_solar.test_connection", &[], json!({})).unwrap_err().contains("own name"));

    let mut h = harness(two_arrays(), &api, &["network:http"]);
    h.init().unwrap();
    let err = h.call("forecast_solar.test_connection", &[], json!({})).unwrap_err();
    assert!(err.contains("permission"), "{err}");
    assert!(api.state().requests.is_empty());
}
