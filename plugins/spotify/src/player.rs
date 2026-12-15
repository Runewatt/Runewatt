//! Spotify's playback state turned into a media player, and what the player can do.
//! Pure functions over the Web API's JSON, so they test natively.
use runewatt_plugin_sdk::prelude::*;

// Media player feature bits (`supported_features`).
pub const PAUSE: u32 = 1;
pub const SEEK: u32 = 2;
pub const VOLUME_SET: u32 = 4;
pub const PREVIOUS: u32 = 16;
pub const NEXT: u32 = 32;
pub const PLAY_MEDIA: u32 = 512;
pub const VOLUME_STEP: u32 = 1024;
pub const SELECT_SOURCE: u32 = 2048;
pub const PLAY: u32 = 16384;
pub const SHUFFLE_SET: u32 = 32768;
pub const REPEAT_SET: u32 = 262144;
/// Everything a Premium account can do on an unrestricted device.
pub const ALL: u32 = PAUSE
    | SEEK
    | VOLUME_SET
    | PREVIOUS
    | NEXT
    | PLAY_MEDIA
    | VOLUME_STEP
    | SELECT_SOURCE
    | PLAY
    | SHUFFLE_SET
    | REPEAT_SET;

/// A Spotify Connect device.
#[derive(Debug, Clone, PartialEq)]
pub struct Device {
    pub id: Option<String>,
    pub name: String,
    pub kind: String,
    pub active: bool,
    pub restricted: bool,
    pub volume: Option<u64>,
    pub supports_volume: bool,
}

pub fn device(v: &Value) -> Option<Device> {
    let name = v["name"].as_str().map(str::trim).filter(|s| !s.is_empty())?;
    Some(Device {
        id: v["id"].as_str().filter(|s| !s.is_empty() && s.len() <= 128).map(str::to_owned),
        name: clip(name, 100),
        kind: v["type"].as_str().unwrap_or("").chars().take(40).collect(),
        active: v["is_active"].as_bool().unwrap_or(false),
        restricted: v["is_restricted"].as_bool().unwrap_or(false),
        volume: v["volume_percent"].as_u64().filter(|p| *p <= 100),
        supports_volume: v["supports_volume"].as_bool().unwrap_or(true),
    })
}

/// The answer from `GET /me/player/devices`: at most 32 devices, ones without a name left out.
pub fn devices(v: &Value) -> Vec<Device> {
    v["devices"].as_array().map(|a| a.iter().filter_map(device).take(32).collect()).unwrap_or_default()
}

/// The device a setting or a source choice names: by id, else by name (case ignored).
pub fn find<'a>(list: &'a [Device], wanted: &str) -> Option<&'a Device> {
    let wanted = wanted.trim();
    if wanted.is_empty() {
        return None;
    }
    list.iter()
        .find(|d| d.id.as_deref() == Some(wanted))
        .or_else(|| list.iter().find(|d| d.name.eq_ignore_ascii_case(wanted)))
}

/// At most `max` characters.
pub fn clip(s: &str, max: usize) -> String {
    s.chars().take(max).collect()
}

/// At most `max` UTF-16 units, which is how the web app measures.
pub fn clip16(s: &str, max: usize) -> String {
    let mut n = 0;
    s.chars()
        .take_while(|c| {
            n += c.len_utf16();
            n <= max
        })
        .collect()
}

/// Milliseconds since the epoch as an ISO 8601 time.
pub fn iso(ms: u64) -> String {
    let secs = (ms / 1000) as i64;
    let (z, rem) = (secs.div_euclid(86_400) + 719_468, secs.rem_euclid(86_400));
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + if m <= 2 { 1 } else { 0 };
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}.{:03}Z", rem / 3600, rem % 3600 / 60, rem % 60, ms % 1000)
}

/// The picture to show: the smallest one at least 300 pixels wide, else the largest.
pub fn image(images: &Value) -> Option<String> {
    let list: Vec<(u64, &str)> = images
        .as_array()?
        .iter()
        .filter_map(|i| {
            let url = i["url"].as_str().filter(|u| u.starts_with("https://") && u.len() <= 512)?;
            Some((i["width"].as_u64().unwrap_or(0), url))
        })
        .collect();
    list.iter()
        .filter(|(w, _)| *w >= 300)
        .min_by_key(|(w, _)| *w)
        .or_else(|| list.iter().max_by_key(|(w, _)| *w))
        .map(|(_, u)| (*u).to_owned())
}

/// Spotify's repeat state as the player's (`off`, `all`, `one`), and back.
pub fn repeat_shown(state: &str) -> &'static str {
    match state {
        "context" => "all",
        "track" => "one",
        _ => "off",
    }
}
pub fn repeat_sent(mode: &str) -> Option<&'static str> {
    match mode {
        "off" => Some("off"),
        "all" => Some("context"),
        "one" => Some("track"),
        _ => None,
    }
}

/// What the player can do now. A read-only account (no Premium) can do nothing.
pub fn features(playback: Option<&Value>, device: Option<&Device>, read_only: bool, any_device: bool) -> u32 {
    if read_only {
        return 0;
    }
    let Some(p) = playback else {
        // Nothing active: start something somewhere, or move playback to a device.
        return if any_device { PLAY | PLAY_MEDIA | SELECT_SOURCE } else { PLAY_MEDIA | SELECT_SOURCE };
    };
    if device.is_some_and(|d| d.restricted) {
        // A restricted device takes no commands from the Web API; it can still be left.
        return SELECT_SOURCE | PLAY_MEDIA;
    }
    let mut f = ALL;
    if device.is_some_and(|d| !d.supports_volume || d.volume.is_none()) {
        f &= !(VOLUME_SET | VOLUME_STEP);
    }
    let off = |key: &str| p.pointer(&format!("/actions/disallows/{key}")).and_then(Value::as_bool) == Some(true);
    for (key, bit) in [
        ("pausing", PAUSE),
        ("resuming", PLAY),
        ("seeking", SEEK),
        ("skipping_next", NEXT),
        ("skipping_prev", PREVIOUS),
        ("toggling_shuffle", SHUFFLE_SET),
        ("transferring_playback", SELECT_SOURCE),
    ] {
        if off(key) {
            f &= !bit;
        }
    }
    if off("toggling_repeat_context") && off("toggling_repeat_track") {
        f &= !REPEAT_SET;
    }
    if p["item"].is_null() || p["currently_playing_type"] == "ad" {
        f &= !SEEK;
    }
    f
}

/// What is shown for a playback state (`None`: nothing is active, Spotify's 204).
pub struct Shown {
    pub state: &'static str,
    pub attrs: Value,
    /// Milliseconds until the item ends, while it plays.
    pub remaining_ms: Option<u64>,
    /// The context's URI, when it's a playlist.
    pub playlist: Option<String>,
}

pub fn shown(playback: Option<&Value>, list: &[Device], read_only: bool, now: u64) -> Shown {
    let mut a = json!({ "app_name": "Spotify" });
    let names: Vec<&str> = {
        let mut seen = std::collections::BTreeSet::new();
        list.iter().map(|d| d.name.as_str()).filter(|n| seen.insert(n.to_ascii_lowercase())).collect()
    };
    if !names.is_empty() {
        a["source_list"] = json!(names);
    }
    let Some(p) = playback.filter(|p| p.is_object()) else {
        a["supported_features"] = json!(features(None, None, read_only, !list.is_empty()));
        return Shown { state: "idle", attrs: a, remaining_ms: None, playlist: None };
    };
    let device = device(&p["device"]);
    if let Some(d) = &device {
        a["source"] = json!(d.name);
        if let Some(v) = d.volume.filter(|_| d.supports_volume) {
            a["volume_level"] = json!(v as f64 / 100.0);
        }
        if !names.iter().any(|n| n.eq_ignore_ascii_case(&d.name)) {
            let mut with = names.clone();
            with.push(&d.name);
            a["source_list"] = json!(with);
        }
    }
    a["supported_features"] = json!(features(Some(p), device.as_ref(), read_only, true));
    if let Some(s) = p["shuffle_state"].as_bool() {
        a["shuffle"] = json!(s);
    }
    if let Some(r) = p["repeat_state"].as_str() {
        a["repeat"] = json!(repeat_shown(r));
    }
    let item = &p["item"];
    let playing = p["is_playing"].as_bool() == Some(true);
    let mut remaining_ms = None;
    if item.is_object() {
        let episode = item["type"] == "episode";
        let text = |v: &Value| v.as_str().map(str::trim).filter(|s| !s.is_empty()).map(|s| clip(s, 300));
        if let Some(t) = text(&item["name"]) {
            a["media_title"] = json!(t);
        }
        let artists: Vec<&str> = item["artists"]
            .as_array()
            .map(|l| l.iter().filter_map(|x| x["name"].as_str()).take(8).collect())
            .unwrap_or_default();
        if !artists.is_empty() {
            a["media_artist"] = json!(clip(&artists.join(", "), 300));
        } else if let Some(show) = text(&item["show"]["publisher"]).or_else(|| text(&item["show"]["name"])) {
            a["media_artist"] = json!(show);
        }
        if let Some(album) = text(&item["album"]["name"]) {
            a["media_album_name"] = json!(album);
        }
        if episode && let Some(show) = text(&item["show"]["name"]) {
            a["media_series_title"] = json!(show);
        }
        if let Some(uri) = item["uri"].as_str().filter(|u| u.len() <= 128) {
            a["media_content_id"] = json!(uri);
        }
        a["media_content_type"] = json!(if episode { "podcast" } else { "music" });
        let picture = image(&item["album"]["images"])
            .or_else(|| image(&item["images"]))
            .or_else(|| image(&item["show"]["images"]));
        if let Some(pic) = picture {
            a["entity_picture"] = json!(pic);
        }
        if let Some(duration) = item["duration_ms"].as_u64().filter(|d| *d > 0) {
            a["media_duration"] = json!(duration / 1000);
            if let Some(progress) = p["progress_ms"].as_u64() {
                let progress = progress.min(duration);
                a["media_position"] = json!(progress / 1000);
                // When the position was true: progress is measured at the response, so
                // `now` is right to within the request's own time.
                a["media_position_updated_at"] = json!(iso(now.saturating_sub(progress % 1000)));
                if playing {
                    remaining_ms = Some(duration - progress);
                }
            }
        }
    } else if p["currently_playing_type"] == "ad" {
        a["media_title"] = json!("Advertisement");
    }
    let playlist = (p["context"]["type"] == "playlist")
        .then(|| p["context"]["uri"].as_str().filter(|u| u.len() <= 128).map(str::to_owned))
        .flatten();
    if let Some(uri) = p["context"]["uri"].as_str().filter(|u| u.len() <= 128) {
        a["media_context_uri"] = json!(uri);
    }
    let state = if playing { "playing" } else { "paused" };
    Shown { state, attrs: a, remaining_ms, playlist }
}

/// A Spotify item from a URI or an open.spotify.com link: its kind and its URI.
pub fn spotify_uri(input: &str) -> Option<(&'static str, String)> {
    const KINDS: [&str; 6] = ["track", "episode", "album", "playlist", "artist", "show"];
    let s = input.trim();
    let (kind, id) = if let Some(rest) = s.strip_prefix("spotify:") {
        rest.split_once(':')?
    } else {
        let rest = s.strip_prefix("https://open.spotify.com/")?;
        let rest = rest.split(['?', '#']).next()?;
        let mut parts = rest.split('/').filter(|p| !p.is_empty());
        let mut first = parts.next()?;
        if first.starts_with("intl-") {
            first = parts.next()?;
        }
        let id = parts.next()?;
        if parts.next().is_some() {
            return None;
        }
        (first, id)
    };
    let kind = KINDS.into_iter().find(|k| *k == kind)?;
    (id.len() == 22 && id.bytes().all(|b| b.is_ascii_alphanumeric())).then(|| (kind, format!("spotify:{kind}:{id}")))
}

/// The body that starts `uri` playing: a single track or episode, or a whole context.
pub fn play_body(kind: &str, uri: &str) -> Value {
    if matches!(kind, "track" | "episode") { json!({ "uris": [uri] }) } else { json!({ "context_uri": uri }) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn playback() -> Value {
        json!({
            "device": {"id":"dev1","is_active":true,"is_private_session":false,"is_restricted":false,
                       "name":"Living Room","type":"Speaker","volume_percent":35,"supports_volume":true},
            "repeat_state":"context","shuffle_state":true,
            "context":{"type":"playlist","uri":"spotify:playlist:37i9dQZF1DXcBWIGoYBM5M"},
            "timestamp":1765800000000u64,"progress_ms":61500,"is_playing":true,
            "item":{"type":"track","name":"Song","uri":"spotify:track:4uLU6hMCjMI75M1A2tKUQC","duration_ms":200000,
                    "artists":[{"name":"One"},{"name":"Two"}],
                    "album":{"name":"Album","images":[
                        {"url":"https://i.scdn.co/image/big","width":640,"height":640},
                        {"url":"https://i.scdn.co/image/mid","width":300,"height":300},
                        {"url":"https://i.scdn.co/image/small","width":64,"height":64}]}},
            "currently_playing_type":"track",
            "actions":{"disallows":{"resuming":true}}
        })
    }

    #[test]
    fn shows_what_plays() {
        let list = devices(&json!({"devices":[
            {"id":"dev1","name":"Living Room","type":"Speaker","is_active":true,"volume_percent":35,"supports_volume":true},
            {"id":"dev2","name":"Kitchen","type":"CastAudio","volume_percent":20,"supports_volume":true},
            {"id":null,"name":"living room","type":"Speaker"},
            {"id":"dev4","name":"  ","type":"Speaker"}]}));
        assert_eq!(list.len(), 3);
        let s = shown(Some(&playback()), &list, false, 1_765_800_000_250);
        assert_eq!(s.state, "playing");
        let a = &s.attrs;
        assert_eq!(a["media_title"], "Song");
        assert_eq!(a["media_artist"], "One, Two");
        assert_eq!(a["media_album_name"], "Album");
        assert_eq!(a["media_content_id"], "spotify:track:4uLU6hMCjMI75M1A2tKUQC");
        assert_eq!(a["media_content_type"], "music");
        assert_eq!(a["entity_picture"], "https://i.scdn.co/image/mid");
        assert_eq!(a["media_duration"], 200);
        assert_eq!(a["media_position"], 61);
        assert_eq!(a["media_position_updated_at"], iso(1_765_799_999_750));
        assert_eq!(a["volume_level"], 0.35);
        assert_eq!(a["shuffle"], true);
        assert_eq!(a["repeat"], "all");
        assert_eq!(a["source"], "Living Room");
        assert_eq!(a["source_list"], json!(["Living Room", "Kitchen"]));
        assert_eq!(a["app_name"], "Spotify");
        assert_eq!(a["supported_features"], json!(ALL & !PLAY));
        assert_eq!(s.remaining_ms, Some(138_500));
        assert_eq!(s.playlist.as_deref(), Some("spotify:playlist:37i9dQZF1DXcBWIGoYBM5M"));
    }

    #[test]
    fn position_time_is_when_the_whole_second_was_reached() {
        let s = shown(Some(&playback()), &[], false, 10_000_700);
        // 61.5 s in at 10 000.700 s means 61 s in at 10 000.200 s.
        assert_eq!(s.attrs["media_position_updated_at"], iso(10_000_200));
        assert_eq!(iso(0), "1970-01-01T00:00:00.000Z");
        assert_eq!(iso(1_765_800_000_250), "2025-12-15T12:00:00.250Z");
    }

    #[test]
    fn paused_idle_and_episodes() {
        let mut p = playback();
        p["is_playing"] = json!(false);
        let s = shown(Some(&p), &[], false, 0);
        assert_eq!(s.state, "paused");
        assert_eq!(s.remaining_ms, None);
        assert_eq!(s.attrs["source_list"], json!(["Living Room"]), "the playing device is always a choice");

        let idle = shown(None, &[], false, 0);
        assert_eq!(idle.state, "idle");
        assert_eq!(idle.attrs["supported_features"], json!(PLAY_MEDIA | SELECT_SOURCE));
        assert!(idle.attrs.get("media_title").is_none());
        let one = devices(&json!({"devices":[{"id":"d","name":"Den","type":"Computer"}]}));
        assert_eq!(shown(None, &one, false, 0).attrs["supported_features"], json!(PLAY | PLAY_MEDIA | SELECT_SOURCE));

        p["item"] = json!({"type":"episode","name":"Ep 1","uri":"spotify:episode:512ojhOuo1ktJprKbVcKyQ","duration_ms":60000,
            "images":[{"url":"https://i.scdn.co/image/ep","width":640}],"show":{"name":"The Show","publisher":"Pub"}});
        p["currently_playing_type"] = json!("episode");
        let s = shown(Some(&p), &[], false, 0);
        assert_eq!(s.attrs["media_content_type"], "podcast");
        assert_eq!(s.attrs["media_artist"], "Pub");
        assert_eq!(s.attrs["media_series_title"], "The Show");
        assert_eq!(s.attrs["entity_picture"], "https://i.scdn.co/image/ep");
    }

    #[test]
    fn features_follow_the_account_device_and_disallows() {
        let p = playback();
        assert_eq!(shown(Some(&p), &[], true, 0).attrs["supported_features"], 0, "no Premium: read only");
        assert_eq!(shown(None, &[], true, 0).attrs["supported_features"], 0);
        let mut q = p.clone();
        q["device"]["is_restricted"] = json!(true);
        assert_eq!(shown(Some(&q), &[], false, 0).attrs["supported_features"], json!(SELECT_SOURCE | PLAY_MEDIA));
        let mut q = p.clone();
        q["device"]["supports_volume"] = json!(false);
        let f = shown(Some(&q), &[], false, 0).attrs["supported_features"].as_u64().unwrap() as u32;
        assert_eq!(f & (VOLUME_SET | VOLUME_STEP), 0);
        assert!(shown(Some(&q), &[], false, 0).attrs.get("volume_level").is_none());
        let mut q = p.clone();
        q["actions"]["disallows"] = json!({"skipping_prev":true,"seeking":true,"toggling_repeat_context":true});
        let f = shown(Some(&q), &[], false, 0).attrs["supported_features"].as_u64().unwrap() as u32;
        assert_eq!(f & (PREVIOUS | SEEK), 0);
        assert_ne!(f & REPEAT_SET, 0, "repeat one is still allowed");
        q["actions"]["disallows"]["toggling_repeat_track"] = json!(true);
        let f = shown(Some(&q), &[], false, 0).attrs["supported_features"].as_u64().unwrap() as u32;
        assert_eq!(f & REPEAT_SET, 0);
        let mut ad = p.clone();
        ad["item"] = Value::Null;
        ad["currently_playing_type"] = json!("ad");
        let s = shown(Some(&ad), &[], false, 0);
        assert_eq!(s.attrs["media_title"], "Advertisement");
        assert_eq!(s.attrs["supported_features"].as_u64().unwrap() as u32 & SEEK, 0);
    }

    #[test]
    fn repeat_modes_map_both_ways() {
        for (spotify, shown) in [("off", "off"), ("context", "all"), ("track", "one")] {
            assert_eq!(repeat_shown(spotify), shown);
            assert_eq!(repeat_sent(shown), Some(spotify));
        }
        assert_eq!(repeat_sent("sometimes"), None);
    }

    #[test]
    fn reads_spotify_uris_and_links() {
        let id = "4uLU6hMCjMI75M1A2tKUQC";
        assert_eq!(spotify_uri(&format!("spotify:track:{id}")), Some(("track", format!("spotify:track:{id}"))));
        assert_eq!(
            spotify_uri(&format!("https://open.spotify.com/playlist/{id}?si=abc")),
            Some(("playlist", format!("spotify:playlist:{id}")))
        );
        assert_eq!(
            spotify_uri(&format!("https://open.spotify.com/intl-de/album/{id}")),
            Some(("album", format!("spotify:album:{id}")))
        );
        for bad in [
            format!("spotify:user:{id}"),
            "spotify:track:short".into(),
            format!("spotify:track:{id}x"),
            format!("spotify:track:{}", "4uLU6hMCjMI75M1A2tKU-C"),
            format!("http://open.spotify.com/track/{id}"),
            format!("https://open.spotify.com.evil/track/{id}"),
            format!("https://open.spotify.com/track/{id}/more"),
            "".into(),
        ] {
            assert_eq!(spotify_uri(&bad), None, "{bad}");
        }
        assert_eq!(play_body("track", "spotify:track:x"), json!({"uris":["spotify:track:x"]}));
        assert_eq!(play_body("playlist", "spotify:playlist:x"), json!({"context_uri":"spotify:playlist:x"}));
    }

    #[test]
    fn finds_devices_by_id_or_name() {
        let list = devices(&json!({"devices":[{"id":"a1","name":"Kitchen"},{"id":"b2","name":"Den"}]}));
        assert_eq!(find(&list, "kitchen").unwrap().id.as_deref(), Some("a1"));
        assert_eq!(find(&list, "b2").unwrap().name, "Den");
        assert!(find(&list, "").is_none() && find(&list, "Garage").is_none());
        assert_eq!(clip16("ab😀cd", 3), "ab");
        assert_eq!(clip16("ab😀cd", 4), "ab😀");
    }
}
