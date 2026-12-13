use runewatt_harness::fakes::night_sky::SkyServices;
use runewatt_harness::*;
use std::time::Duration;

/// The harness clock: 2026-01-01T00:00Z, 19:00 on New Year's Eve in New York, already dark,
/// two days before the full Moon.
const NOW: i64 = 1_767_225_600;

fn harness(cfg: Value, sky: &SkyServices, revoke: &[&str]) -> Harness {
    let net = FakeNet::new()
        .http("api.open-meteo.com", sky.clone())
        .http("my.meteoblue.com", sky.clone())
        .http("www.7timer.info", sky.clone());
    let mut b = Harness::new("night-sky").config(cfg).net(net);
    for cap in revoke {
        b = b.revoke(cap);
    }
    let mut h = b.build().unwrap();
    h.set_foreign(
        "zone.home",
        "0",
        json!({"latitude":40.7128,"longitude":-74.0060,"radius":100,"friendly_name":"Home"}),
    )
    .unwrap();
    h
}

fn state(h: &Harness, domain: &str, uid: &str) -> String {
    h.state(&h.find(domain, uid)).state.clone()
}

fn time(h: &Harness, uid: &str) -> i64 {
    let s = state(h, "sensor", uid);
    chrono::DateTime::parse_from_rfc3339(&s).unwrap_or_else(|_| panic!("{uid} is not a timestamp: {s}")).timestamp()
}

#[test]
fn darkness_and_moon_come_from_the_home_location_without_any_request() {
    let sky = SkyServices::new(NOW);
    let mut h = harness(json!({}), &sky, &[]);
    h.init().unwrap();
    assert_eq!(state(&h, "sensor", "connection"), "installed");
    // Astronomical darkness in New York on Dec 31: about 18:15 to 05:45 EST.
    let (start, end) = (time(&h, "darkness_start"), time(&h, "darkness_end"));
    assert!((start - (NOW - 45 * 60)).abs() < 20 * 60, "darkness start {start}");
    assert!((end - (NOW + 10 * 3600 + 45 * 60)).abs() < 20 * 60, "darkness end {end}");
    // Full Moon is 2026-01-03 10:03 UTC.
    assert_eq!(state(&h, "sensor", "moon_phase"), "waxing_gibbous");
    let lit: f64 = state(&h, "sensor", "moon_illumination").parse().unwrap();
    assert!((85.0..99.0).contains(&lit), "{lit}");
    let phase = h.state(&h.find("sensor", "moon_phase"));
    assert_eq!(phase.attributes["options"].as_array().unwrap().len(), 8);
    // No forecast yet.
    assert_eq!(state(&h, "sensor", "tonight_score"), "unknown");
    assert_eq!(state(&h, "sensor", "tonight_rating"), "unknown");
    assert_eq!(state(&h, "binary_sensor", "good_tonight"), "unknown");
    assert_eq!(state(&h, "sensor", "best_window_start"), "unknown");
    let nights = h.state(&h.find("sensor", "tonight_score")).attributes["nights"].clone();
    assert_eq!(nights.as_array().unwrap().len(), 7);
    assert_eq!(nights[0]["date"], "2025-12-31");
    assert_eq!(nights[1]["date"], "2026-01-01");
    assert!(sky.state().requests.is_empty());
}

#[test]
fn without_a_location_it_asks_for_one() {
    let sky = SkyServices::new(NOW);
    let mut h = harness(json!({}), &sky, &["entities:read:zone.home"]);
    h.init().unwrap();
    assert_eq!(state(&h, "sensor", "connection"), "needs_setup");
    assert_eq!(state(&h, "sensor", "darkness_start"), "unavailable");
    assert!(h.call("night_sky.test_connection", &[], json!({})).is_err());
    assert!(sky.state().requests.is_empty());
    h.reconfigure(json!({"latitude":51.48,"longitude":0.0})).unwrap();
    assert_eq!(state(&h, "sensor", "connection"), "installed");
    time(&h, "darkness_start");
    // Half a location is a settings error.
    h.reconfigure(json!({"latitude":51.48})).unwrap();
    assert_eq!(state(&h, "sensor", "connection"), "needs_setup");
}

#[test]
fn clear_and_overcast_forecasts_drive_tonights_score_window_and_switch() {
    let sky = SkyServices::new(NOW);
    let mut h = harness(json!({"good_score":20, "min_window_hours":1}), &sky, &[]);
    h.init().unwrap();
    let result = h.call("night_sky.test_connection", &[], json!({})).unwrap().unwrap();
    assert_eq!(result["cached"], false);
    assert_eq!(result["provider"], "open-meteo");
    assert_eq!(result["seeing"], "7Timer!");
    assert_eq!(result["location_source"], "home");

    let om = sky.requests_to("api.open-meteo.com");
    assert_eq!(om.len(), 1);
    assert_eq!(om[0].q("latitude"), Some("40.7128"));
    assert_eq!(om[0].q("longitude"), Some("-74.0060"));
    let hourly = om[0].q("hourly").unwrap();
    for field in
        ["cloud_cover_low", "cloud_cover_mid", "cloud_cover_high", "visibility", "dew_point_2m", "wind_speed_250hPa"]
    {
        assert!(hourly.contains(field), "{field}");
    }
    let timer = sky.requests_to("www.7timer.info");
    assert_eq!(timer.len(), 1);
    assert_eq!(
        (timer[0].q("lat"), timer[0].q("lon"), timer[0].q("output")),
        (Some("40.71"), Some("-74.01"), Some("json"))
    );

    // Clear but under a bright Moon: every hour still clears the low threshold.
    assert_eq!(state(&h, "sensor", "connection"), "connected");
    assert_eq!(state(&h, "binary_sensor", "good_tonight"), "on");
    let score: u8 = state(&h, "sensor", "tonight_score").parse().unwrap();
    assert!((20..100).contains(&score), "{score}");
    assert!(["great", "good", "fair", "poor"].contains(&state(&h, "sensor", "tonight_rating").as_str()));
    assert_eq!(time(&h, "best_window_end"), time(&h, "darkness_end"));
    assert!(time(&h, "best_window_start") >= NOW);
    assert_eq!(state(&h, "sensor", "cloud_cover"), "0");
    let seeing: f64 = state(&h, "sensor", "seeing").parse().unwrap();
    assert!((seeing - 0.625).abs() < 0.01, "7Timer! class 2 is 0.5–0.75 arcsec: {seeing}");
    let attrs = h.state(&h.find("sensor", "tonight_score")).attributes.clone();
    assert!(attrs["attribution"].as_str().unwrap().contains("Open-Meteo"));
    assert!(attrs["nights"][1]["score"].is_number());
    let forecast = h.call("night_sky.get_forecast", &[], json!({})).unwrap().unwrap();
    assert_eq!(forecast["nights"].as_array().unwrap().len(), 7);
    assert!(!forecast["nights"][0]["hours"].as_array().unwrap().is_empty());
    assert!(forecast["nights"][0]["hours"][0]["moon_altitude"].is_number());

    // The clouds roll in; the next hourly refresh turns the switch off.
    sky.state().low_cloud = 100.0;
    h.advance(Duration::from_secs(3600 + 360)).unwrap();
    assert_eq!(sky.requests_to("api.open-meteo.com").len(), 2);
    assert_eq!(state(&h, "binary_sensor", "good_tonight"), "off");
    assert_eq!(state(&h, "sensor", "tonight_rating"), "poor");
    assert_eq!(state(&h, "sensor", "tonight_score"), "0");
    assert_eq!(state(&h, "sensor", "best_window_start"), "unknown");
    assert_eq!(state(&h, "sensor", "cloud_cover"), "100");

    // The cache and schedule survive a restart.
    h.restart().unwrap();
    assert_eq!(h.call("night_sky.test_connection", &[], json!({})).unwrap().unwrap()["cached"], true);
    assert_eq!(state(&h, "sensor", "tonight_rating"), "poor");
    assert_eq!(sky.requests_to("api.open-meteo.com").len(), 2);
}

#[test]
fn meteoblue_without_seeing_falls_back_to_7timer_and_keeps_the_key_private() {
    let sky = SkyServices::new(NOW);
    sky.state().meteoblue_seeing = false;
    let mut h = harness(json!({"provider":"meteoblue", "meteoblue_api_key":"mb-test-key"}), &sky, &[]);
    h.init().unwrap();
    let result = h.call("night_sky.test_connection", &[], json!({})).unwrap().unwrap();
    assert_eq!(result["seeing"], "7Timer!");
    let mb = sky.requests_to("my.meteoblue.com");
    assert_eq!(mb.len(), 2);
    assert!(mb[0].path.contains("seeing-1h") && !mb[1].path.contains("seeing-1h"));
    assert!(mb[1].path.contains("clouds-1h") && mb[1].path.contains("basic-1h"));
    assert_eq!(mb[0].q("apikey"), Some("mb-test-key"));
    assert_eq!(mb[0].q("timeformat"), Some("timestamp_utc"));
    assert_eq!(sky.requests_to("www.7timer.info").len(), 1);
    let status = h.state(&h.find("sensor", "connection"));
    assert_eq!(status.state, "connected");
    assert!(status.attributes["error"].as_str().unwrap().contains("does not include seeing"));
    assert_eq!(h.state(&h.find("sensor", "seeing")).attributes["source"], "7Timer!");
    assert!(state(&h, "sensor", "tonight_score").parse::<u8>().is_ok());
    let stored = String::from_utf8_lossy(h.host().storage.get("forecast-v1").unwrap()).into_owned();
    assert!(!stored.contains("mb-test-key"));

    // A wrong key is reported without echoing it.
    h.reconfigure(json!({"provider":"meteoblue", "meteoblue_api_key":"wrong-key-123"})).unwrap();
    let err = h.call("night_sky.test_connection", &[], json!({})).unwrap_err();
    assert!(err.contains("API key"), "{err}");
    assert!(!err.contains("wrong-key-123"));
    assert_eq!(state(&h, "sensor", "connection"), "unavailable");
    // Darkness and Moon times are still there.
    time(&h, "darkness_end");
}

#[test]
fn meteoblue_seeing_is_used_directly_and_refreshes_are_spaced_for_credits() {
    let sky = SkyServices::new(NOW);
    let mut h = harness(json!({"provider":"meteoblue", "meteoblue_api_key":"mb-test-key"}), &sky, &[]);
    h.init().unwrap();
    h.call("night_sky.test_connection", &[], json!({})).unwrap();
    assert_eq!(sky.requests_to("my.meteoblue.com").len(), 1);
    assert!(sky.requests_to("www.7timer.info").is_empty());
    assert_eq!(state(&h, "sensor", "seeing"), "0.9");
    assert!(
        h.state(&h.find("sensor", "tonight_score")).attributes["attribution"].as_str().unwrap().contains("meteoblue")
    );
    // The 60 minute setting is raised to three hours for meteoblue.
    h.advance(Duration::from_secs(2 * 3600)).unwrap();
    assert_eq!(sky.requests_to("my.meteoblue.com").len(), 1);
    h.advance(Duration::from_secs(3600 + 360)).unwrap();
    assert_eq!(sky.requests_to("my.meteoblue.com").len(), 2);
}

#[test]
fn without_internet_permission_only_the_forecast_is_missing() {
    let sky = SkyServices::new(NOW);
    let mut h = harness(json!({"seeing_7timer": false}), &sky, &["network:http"]);
    h.init().unwrap();
    let err = h.call("night_sky.test_connection", &[], json!({})).unwrap_err();
    assert!(err.contains("permission"), "{err}");
    assert!(sky.state().requests.is_empty());
    assert_eq!(state(&h, "sensor", "connection"), "unavailable");
    time(&h, "darkness_start");
    assert!(state(&h, "sensor", "moon_illumination").parse::<f64>().is_ok());
    // Without 7Timer! and with Open-Meteo there is no seeing source, so no seeing sensor.
    assert!(!h.entity_ids().iter().any(|id| id.contains("seeing")));
}

#[test]
fn provider_failures_back_off_and_keep_astronomy() {
    let sky = SkyServices::new(NOW);
    sky.state().status = Some(503);
    let mut h = harness(json!({}), &sky, &[]);
    h.init().unwrap();
    let err = h.call("night_sky.test_connection", &[], json!({})).unwrap_err();
    assert!(err.contains("HTTP 503"), "{err}");
    assert_eq!(state(&h, "sensor", "connection"), "unavailable");
    assert_eq!(state(&h, "sensor", "tonight_rating"), "unknown");
    time(&h, "darkness_start");
    // The next try waits at least 15 minutes.
    h.advance(Duration::from_secs(14 * 60)).unwrap();
    assert_eq!(sky.requests_to("api.open-meteo.com").len(), 1);
    sky.state().status = None;
    h.advance(Duration::from_secs(7 * 60)).unwrap();
    assert_eq!(sky.requests_to("api.open-meteo.com").len(), 2);
    assert_eq!(state(&h, "sensor", "connection"), "connected");
}
