use runewatt_harness::*;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicUsize, Ordering},
};
use std::time::Duration;

const NOW: i64 = 1_767_225_600;

fn config() -> Value {
    json!({"latitude":40.712812, "longitude":-74.006012})
}

fn forecast(now: i64) -> Value {
    let offset = -18000_i64;
    let day = (now + offset).div_euclid(86400) * 86400 - offset;
    json!({
        "utc_offset_seconds":offset, "timezone":"America/New_York",
        "current_units":{"temperature_2m":"°C","relative_humidity_2m":"%","pressure_msl":"hPa","wind_speed_10m":"km/h"},
        "hourly_units":{"temperature_2m":"°C","precipitation":"mm","precipitation_probability":"%","wind_speed_10m":"km/h"},
        "daily_units":{"temperature_2m_max":"°C","temperature_2m_min":"°C","precipitation_sum":"mm","precipitation_probability_max":"%","wind_speed_10m_max":"km/h"},
        "current":{"time":now,"temperature_2m":0,"is_day":0,"weather_code":0,"relative_humidity_2m":70,"pressure_msl":1013,"wind_speed_10m":12,"wind_direction_10m":90},
        "hourly":{"time":[now,now+3600,now+7200],"temperature_2m":[0,1,null],"is_day":[0,0,1],"weather_code":[0,63,999],"precipitation":[0,1,null],"precipitation_probability":[0,80,null],"wind_speed_10m":[12,20,null]},
        "daily":{"time":[day,day+86400,day+172800],"temperature_2m_max":[3,4,5],"temperature_2m_min":[-2,-1,null],"weather_code":[61,3,2],"precipitation_sum":[2,0,null],"precipitation_probability_max":[80,10,null],"wind_speed_10m_max":[20,15,null]}
    })
}

fn harness(cfg: Value, reply: impl FnMut(&Req) -> Resp + Send + 'static) -> (Harness, Arc<Mutex<Vec<Req>>>) {
    let requests = Arc::new(Mutex::new(Vec::new()));
    let reply = Arc::new(Mutex::new(reply));
    let endpoint = || {
        let requests = requests.clone();
        let reply = reply.clone();
        move |r: &Req| {
            requests.lock().unwrap().push(r.clone());
            reply.lock().unwrap()(r)
        }
    };
    let net = FakeNet::new().http("api.open-meteo.com", endpoint()).http("customer-api.open-meteo.com", endpoint());
    (Harness::new("open-meteo").config(cfg).net(net).build().unwrap(), requests)
}

#[test]
fn setup_requires_coordinates_then_exposes_current_and_both_forecasts_without_an_account() {
    let (mut h, requests) = harness(json!({}), |_| Resp::json(200, &forecast(NOW)));
    h.init().unwrap();
    assert_eq!(h.state(&h.find("sensor", "connection")).state, "needs_setup");
    assert!(h.call("open_meteo.test_connection", &[], json!({})).is_err());
    assert!(requests.lock().unwrap().is_empty());
    h.reconfigure(config()).unwrap();
    assert_eq!(h.state(&h.find("sensor", "connection")).state, "installed");
    let result = h.call("open_meteo.test_connection", &[], json!({})).unwrap().unwrap();
    assert_eq!(result["cached"], false);
    let id = h.find("weather", "forecast");
    let s = h.state(&id);
    assert_eq!(s.state, "clear-night");
    assert_eq!(s.attributes["temperature"], 0.0);
    assert_eq!(s.attributes["temperature_unit"], "°C");
    assert_eq!(s.attributes["humidity"], 70.0);
    assert_eq!(s.attributes["forecast"][0]["datetime"], "2025-12-31");
    assert_eq!(s.attributes["forecast_hourly"][1]["condition"], "rainy");
    assert!(s.attributes["forecast_hourly"][2].get("temperature").is_none(), "missing values must not become zero");
    assert_eq!(s.attributes["forecast_hourly"][2]["condition"], "unknown");
    assert_eq!(s.attributes["data_license"], "CC BY 4.0");
    for kind in ["daily", "hourly"] {
        let result = h.call("open_meteo.get_forecasts", &[], json!({"type":kind})).unwrap().unwrap();
        assert_eq!(result[&id]["forecast"].as_array().unwrap().len(), 3);
    }
    let reqs = requests.lock().unwrap();
    assert_eq!(reqs.len(), 1);
    assert!(reqs[0].url.starts_with("https://api.open-meteo.com/v1/forecast?"));
    assert!(reqs[0].url.contains("latitude=40.7128") && reqs[0].url.contains("longitude=-74.0060"));
    assert!(reqs[0].url.contains("timezone=auto") && reqs[0].url.contains("timeformat=unixtime"));
    assert!(!reqs[0].url.contains("apikey"));
}

#[test]
fn cache_and_refresh_schedule_survive_restart_but_location_and_credentials_do_not_reuse_it() {
    let calls = Arc::new(AtomicUsize::new(0));
    let n = calls.clone();
    let (mut h, _) = harness(config(), move |_| {
        let i = n.fetch_add(1, Ordering::SeqCst);
        Resp::json(200, &forecast(NOW + if i == 0 { 0 } else { 3900 }))
    });
    h.init().unwrap();
    h.call("open_meteo.test_connection", &[], json!({})).unwrap();
    let id = h.find("weather", "forecast");
    h.restart().unwrap();
    assert_eq!(h.find("weather", "forecast"), id);
    assert_eq!(h.call("open_meteo.test_connection", &[], json!({})).unwrap().unwrap()["cached"], true);
    h.advance(Duration::from_secs(3599)).unwrap();
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    h.advance(Duration::from_secs(301)).unwrap();
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    h.reconfigure(json!({"latitude":51.5,"longitude":-0.12})).unwrap();
    assert_eq!(h.state(&id).state, "unavailable");
    h.call("open_meteo.test_connection", &[], json!({})).unwrap();
    h.reconfigure(json!({"latitude":51.5,"longitude":-0.12,"api_key":"paid-key"})).unwrap();
    assert_eq!(h.state(&id).state, "unavailable");
    h.call("open_meteo.test_connection", &[], json!({})).unwrap();
    assert_eq!(calls.load(Ordering::SeqCst), 4);
    assert!(!String::from_utf8_lossy(h.host().storage.get("forecast-v1").unwrap()).contains("paid-key"));
}

#[test]
fn paid_endpoint_and_selected_wind_and_rain_units_match_the_response() {
    let (mut h, requests) = harness(
        json!({"latitude":0,"longitude":0,"api_key":"paid-key","wind_unit":"mph","precipitation_unit":"inch"}),
        |_| {
            let mut f = forecast(NOW);
            // The live API labels mph "mp/h" (checked 2026-12-12).
            for (group, key, value) in [
                ("current_units", "wind_speed_10m", "mp/h"),
                ("hourly_units", "wind_speed_10m", "mp/h"),
                ("daily_units", "wind_speed_10m_max", "mp/h"),
                ("hourly_units", "precipitation", "inch"),
                ("daily_units", "precipitation_sum", "inch"),
            ] {
                f[group][key] = json!(value);
            }
            Resp::json(200, &f)
        },
    );
    h.init().unwrap();
    h.call("open_meteo.test_connection", &[], json!({})).unwrap();
    assert_eq!(h.state(&h.find("weather", "forecast")).attributes["wind_speed_unit"], "mph");
    assert_eq!(h.state(&h.find("weather", "forecast")).attributes["precipitation_unit"], "inch");
    let reqs = requests.lock().unwrap();
    assert!(reqs[0].url.starts_with("https://customer-api.open-meteo.com/"));
    assert!(reqs[0].url.contains("apikey=paid-key") && reqs[0].url.contains("wind_speed_unit=mph"));
}

#[test]
fn malformed_forecasts_preserve_last_good_readings_and_report_failure() {
    let mut bad = Vec::new();
    for (path, value) in [
        ("temperature_2m", json!(null)),
        ("temperature_2m", json!(999)),
        ("is_day", json!(2)),
        ("time", json!(NOW - 7201)),
        ("weather_code", json!(1.5)),
    ] {
        let mut f = forecast(NOW);
        f["current"][path] = value;
        bad.push(f);
    }
    let mut f = forecast(NOW);
    f["hourly"]["temperature_2m"] = json!([1]);
    bad.push(f);
    let mut f = forecast(NOW);
    f["hourly"]["time"] = json!([NOW, NOW, NOW + 3600]);
    bad.push(f);
    let mut f = forecast(NOW);
    f["daily"]["temperature_2m_min"][0] = json!(10);
    bad.push(f);
    let mut f = forecast(NOW);
    f["current_units"]["temperature_2m"] = json!("°F");
    bad.push(f);
    let mut f = forecast(NOW);
    f["hourly"]["precipitation_probability"][0] = json!(110);
    bad.push(f);
    for invalid in bad {
        let count = Arc::new(AtomicUsize::new(0));
        let n = count.clone();
        let (mut h, _) = harness(config(), move |_| {
            if n.fetch_add(1, Ordering::SeqCst) == 0 {
                Resp::json(200, &forecast(NOW))
            } else {
                Resp::json(200, &invalid)
            }
        });
        h.init().unwrap();
        h.call("open_meteo.test_connection", &[], json!({})).unwrap();
        h.advance(Duration::from_secs(3900)).unwrap();
        let s = h.state(&h.find("weather", "forecast"));
        assert_eq!(s.state, "clear-night");
        assert_eq!(s.attributes["temperature"], 0.0);
        assert!(s.attributes["refresh_error"].as_str().unwrap().contains("invalid forecast"));
        assert_eq!(h.state(&h.find("sensor", "connection")).state, "unavailable");
    }
}

#[test]
fn errors_are_sanitized_retries_are_bounded_and_stale_readings_expire_then_recover() {
    let mode = Arc::new(AtomicUsize::new(0));
    let m = mode.clone();
    let (mut h, requests) = harness(config(), move |_| match m.load(Ordering::SeqCst) {
        0 => Resp::json(200, &forecast(NOW)),
        1 => Resp::json(503, &json!({"reason":"private-key secret-response"})),
        _ => Resp::json(200, &forecast(NOW + 7 * 3600)),
    });
    h.init().unwrap();
    h.call("open_meteo.test_connection", &[], json!({})).unwrap();
    mode.store(1, Ordering::SeqCst);
    h.advance(Duration::from_secs(3900)).unwrap();
    let count = requests.lock().unwrap().len();
    let error = h.call("open_meteo.test_connection", &[], json!({})).unwrap_err();
    assert!(error.contains("503") && !error.contains("secret") && !error.contains("private-key"));
    h.restart().unwrap();
    assert!(h.call("open_meteo.test_connection", &[], json!({})).is_err());
    assert_eq!(requests.lock().unwrap().len(), count);
    h.advance(Duration::from_secs(7 * 3600 - 3900)).unwrap();
    let id = h.find("weather", "forecast");
    let s = h.state(&id);
    assert_eq!(s.state, "unavailable");
    assert_eq!(s.attributes["stale"], true);
    assert!(s.attributes.get("temperature").is_none());
    assert_eq!(s.attributes["forecast"], json!([]));
    assert!(requests.lock().unwrap().len() <= 7);
    mode.store(2, Ordering::SeqCst);
    // A changed location is a new request; normal checks never bypass backoff.
    h.reconfigure(json!({"latitude":41,"longitude":-74})).unwrap();
    h.call("open_meteo.test_connection", &[], json!({})).unwrap();
    assert_eq!(h.state(&id).state, "clear-night");
    assert!(h.state(&id).attributes.get("refresh_error").is_none());
}

#[test]
fn retry_after_and_expiry_headers_are_honored_across_restart() {
    for (status, header, value, body) in
        [(429, "Retry-After", "10800", json!({})), (200, "Expires", "Thu, 01 Jan 2026 03:00:00 GMT", forecast(NOW))]
    {
        let (mut h, requests) = harness(config(), move |_| {
            let mut r = Resp::json(status, &body);
            r.headers.push((header.into(), value.into()));
            r
        });
        h.init().unwrap();
        let _ = h.call("open_meteo.test_connection", &[], json!({}));
        h.restart().unwrap();
        h.advance(Duration::from_secs(10799)).unwrap();
        let _ = h.call("open_meteo.test_connection", &[], json!({}));
        assert_eq!(requests.lock().unwrap().len(), 1);
        h.advance(Duration::from_secs(1)).unwrap();
        assert_eq!(requests.lock().unwrap().len(), 2);
    }
}

#[test]
fn permission_invalid_calls_and_oversized_data_fail_without_claiming_a_connection() {
    let mut denied = Harness::new("open-meteo").config(config()).revoke("network:http").build().unwrap();
    denied.init().unwrap();
    assert!(denied.call("open_meteo.test_connection", &[], json!({})).unwrap_err().contains("Allow internet access"));
    let cache: Value = serde_json::from_slice(denied.host().storage.get("forecast-v1").unwrap()).unwrap();
    assert_eq!(cache["next_attempt"], 0, "a denied permission did not contact the provider");
    let (mut h, requests) = harness(config(), |_| Resp::json(200, &json!({"large":"x".repeat(512*1024)})));
    h.init().unwrap();
    for (service, data) in [
        ("test_connection", json!({"force":true})),
        ("get_forecasts", json!({"type":"weekly"})),
        ("get_forecasts", json!({"type":7})),
    ] {
        assert!(h.call(&format!("open_meteo.{service}"), &[], data).is_err());
    }
    assert!(requests.lock().unwrap().is_empty());
    assert!(h.call("open_meteo.test_connection", &[], json!({})).is_err());
    assert_eq!(h.state(&h.find("weather", "forecast")).state, "unavailable");
    assert_eq!(h.state(&h.find("sensor", "connection")).state, "unavailable");
}

#[test]
fn condition_codes_and_date_boundaries_remain_distinct() {
    for (code, expected) in [
        (0, "sunny"),
        (2, "partlycloudy"),
        (3, "cloudy"),
        (45, "fog"),
        (55, "rainy"),
        (65, "pouring"),
        (67, "snowy-rainy"),
        (86, "snowy"),
        (95, "lightning-rainy"),
        (99, "hail"),
        (999, "unknown"),
    ] {
        let (mut h, _) = harness(config(), move |_| {
            let mut f = forecast(NOW);
            f["current"]["weather_code"] = json!(code);
            f["current"]["is_day"] = json!(1);
            Resp::json(200, &f)
        });
        h.init().unwrap();
        h.call("open_meteo.test_connection", &[], json!({})).unwrap();
        assert_eq!(h.state(&h.find("weather", "forecast")).state, expected);
    }
    let (mut h, _) = harness(config(), |_| {
        let mut f = forecast(NOW);
        f["utc_offset_seconds"] = json!(19800);
        f["timezone"] = json!("Asia/Kolkata");
        f["daily"]["time"] = json!([NOW - 19800, NOW + 86400 - 19800, NOW + 172800 - 19800]);
        Resp::json(200, &f)
    });
    h.init().unwrap();
    h.call("open_meteo.test_connection", &[], json!({})).unwrap();
    assert_eq!(h.state(&h.find("weather", "forecast")).attributes["forecast"][0]["datetime"], "2026-01-01");
}

#[test]
fn damaged_cached_attributes_are_discarded_without_crashing() {
    let (mut h, requests) = harness(config(), |_| Resp::json(200, &forecast(NOW)));
    h.init().unwrap();
    h.call("open_meteo.test_connection", &[], json!({})).unwrap();
    let mut cache: Value = serde_json::from_slice(h.host().storage.get("forecast-v1").unwrap()).unwrap();
    cache["data"]["attributes"] = Value::Null;
    h.host_mut().storage.insert("forecast-v1".into(), serde_json::to_vec(&cache).unwrap());
    h.restart().unwrap();
    assert_eq!(h.state(&h.find("weather", "forecast")).state, "unavailable");
    h.call("open_meteo.test_connection", &[], json!({})).unwrap();
    assert_eq!(requests.lock().unwrap().len(), 2);
    assert_eq!(h.state(&h.find("weather", "forecast")).state, "clear-night");
}

#[test]
fn full_size_responses_fit_the_host_attribute_limit() {
    let (mut h, _) = harness(config(), |_| {
        let mut f = forecast(NOW);
        for (kind, count, step) in [("hourly", 336, 3600), ("daily", 16, 86400)] {
            let first = f[kind]["time"][0].as_i64().unwrap();
            for (key, column) in f[kind].as_object_mut().unwrap() {
                let sample = column.as_array().unwrap().clone();
                *column = json!(
                    (0..count)
                        .map(|i| if key == "time" {
                            json!(first + i as i64 * step)
                        } else {
                            sample[i % sample.len()].clone()
                        })
                        .collect::<Vec<_>>()
                );
            }
        }
        Resp::json(200, &f)
    });
    h.init().unwrap();
    h.call("open_meteo.test_connection", &[], json!({})).unwrap();
    let state = h.state(&h.find("weather", "forecast"));
    assert_eq!(state.attributes["forecast"].as_array().unwrap().len(), 7);
    assert_eq!(state.attributes["forecast_hourly"].as_array().unwrap().len(), 48);
    assert!(state.attributes.to_string().len() <= 14 * 1024);
    h.restart().unwrap();
    assert_eq!(h.state(&h.find("sensor", "connection")).state, "connected");
}

#[test]
#[ignore = "contacts the public weather API once using Berlin example coordinates"]
fn live_public_forecast_smoke_check() {
    let mut h = Harness::new("open-meteo").live().config(json!({"latitude":52.52,"longitude":13.405})).build().unwrap();
    h.init().unwrap();
    h.call("open_meteo.test_connection", &[], json!({})).unwrap();
    let s = h.state(&h.find("weather", "forecast"));
    assert_ne!(s.state, "unavailable");
    assert_eq!(s.attributes["temperature_unit"], "°C");
    assert_eq!(s.attributes["forecast"].as_array().unwrap().len(), 7);
    assert_eq!(s.attributes["forecast_hourly"].as_array().unwrap().len(), 48);
    assert_eq!(h.state(&h.find("sensor", "connection")).state, "connected");
}
