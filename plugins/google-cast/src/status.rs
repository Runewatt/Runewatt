//! What a Cast device says about itself (`RECEIVER_STATUS`) and about what it plays
//! (`MEDIA_STATUS`), and the media player state and attributes made from them.

use runewatt_plugin_sdk::{Value, json};

/// The Default Media Receiver: plays a URL it is given, with no app of its own.
pub const DEFAULT_MEDIA_RECEIVER: &str = "CC1AD845";
/// The ambient screen (photos, the clock) a TV-attached device shows when nothing is cast.
pub const BACKDROP: &str = "E8C28D3C";

/// The app running on the receiver.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct App {
    pub app_id: String,
    pub name: String,
    pub session_id: String,
    /// Where messages for the app go (`destination_id`).
    pub transport_id: String,
    pub status_text: String,
    /// The receiver's own idle screen rather than something cast to it.
    pub idle: bool,
    /// Speaks the media namespace, so it can be asked what it plays.
    pub media: bool,
}

/// The receiver's status: its volume and the app it runs.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Receiver {
    /// 0 to 1, once known.
    pub level: Option<f64>,
    pub muted: bool,
    /// `fixed`: the volume is set on the amplifier or TV, not here.
    pub fixed: bool,
    pub app: Option<App>,
}

fn text(v: &Value, k: &str) -> String {
    v.get(k).and_then(Value::as_str).map(str::trim).unwrap_or("").to_string()
}

impl Receiver {
    /// From `RECEIVER_STATUS`'s `status`. A status without a volume (some send only the
    /// apps) keeps the volume known before.
    pub fn parse(status: &Value, before: &Receiver) -> Receiver {
        let vol = &status["volume"];
        let level = vol["level"].as_f64().map(|l| l.clamp(0.0, 1.0)).or(before.level);
        let muted = vol["muted"].as_bool().unwrap_or(before.muted);
        let fixed = vol["controlType"].as_str().map_or(before.fixed, |c| c == "fixed");
        let app = status["applications"].as_array().and_then(|apps| apps.first()).map(|a| {
            let app_id = text(a, "appId");
            let media = a["namespaces"]
                .as_array()
                .is_some_and(|ns| ns.iter().any(|n| n["name"].as_str() == Some(crate::proto::NS_MEDIA)));
            App {
                name: text(a, "displayName"),
                session_id: text(a, "sessionId"),
                transport_id: text(a, "transportId"),
                status_text: text(a, "statusText"),
                idle: a["isIdleScreen"].as_bool().unwrap_or(false) || app_id == BACKDROP,
                media,
                app_id,
            }
        });
        Receiver { level, muted, fixed, app }
    }

    /// The app, if it's something cast rather than the idle screen.
    pub fn active_app(&self) -> Option<&App> {
        self.app.as_ref().filter(|a| !a.idle)
    }
}

/// One media session of the app.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Media {
    pub session_id: i64,
    /// `IDLE`, `PLAYING`, `PAUSED`, `BUFFERING` (or `LOADING`).
    pub player_state: String,
    /// Seconds into the media when the status was sent, and when that was (ms since the epoch).
    pub position: f64,
    pub at_ms: u64,
    pub duration: Option<f64>,
    pub content_id: String,
    pub content_type: String,
    /// `music`, `movie`, `tvshow`, `image` or `video`, from the metadata type.
    pub kind: &'static str,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub series: String,
    pub image: String,
    pub live: bool,
}

fn kind(metadata_type: Option<u64>, content_type: &str) -> &'static str {
    match metadata_type {
        Some(1) => "movie",
        Some(2) => "tvshow",
        Some(3) => "music",
        Some(4) => "image",
        _ if content_type.starts_with("audio/") => "music",
        _ if content_type.starts_with("image/") => "image",
        _ => "video",
    }
}

impl Media {
    /// From `MEDIA_STATUS`'s `status` list. A receiver leaves `media` out when it hasn't
    /// changed, so what was known of the same session is kept. An empty list (or a session
    /// that ended) means nothing is loaded.
    pub fn update(before: Option<&Media>, statuses: &Value, now_ms: u64) -> Option<Media> {
        let s = statuses.as_array()?.first()?;
        let session_id = s["mediaSessionId"].as_i64()?;
        let mut m = match before {
            Some(b) if b.session_id == session_id => b.clone(),
            _ => Media { session_id, ..Media::default() },
        };
        m.player_state = text(s, "playerState");
        if let Some(t) = s["currentTime"].as_f64() {
            m.position = t.max(0.0);
            m.at_ms = now_ms;
        }
        let media = &s["media"];
        if media.is_object() {
            m.content_id = text(media, "contentId");
            m.content_type = text(media, "contentType");
            m.duration = media["duration"].as_f64().filter(|d| *d > 0.0);
            m.live = media["streamType"].as_str() == Some("LIVE");
            let meta = &media["metadata"];
            m.kind = kind(meta["metadataType"].as_u64(), &m.content_type);
            m.title = text(meta, "title");
            m.artist = [text(meta, "artist"), text(meta, "albumArtist"), text(meta, "subtitle")]
                .into_iter()
                .find(|a| !a.is_empty())
                .unwrap_or_default();
            m.album = text(meta, "albumName");
            m.series = text(meta, "seriesTitle");
            m.image = meta["images"]
                .as_array()
                .and_then(|i| i.iter().find_map(|i| i["url"].as_str()))
                .unwrap_or("")
                .to_string();
        } else if m.kind.is_empty() {
            m.kind = "video";
        }
        // A session that went idle because it finished, was stopped or failed is over.
        if m.player_state == "IDLE" && s["idleReason"].is_string() {
            return None;
        }
        Some(m)
    }
}

/// `YYYY-MM-DDThh:mm:ss.mmmZ` for ms since the epoch.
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

/// The media player's state and attributes. `device_class` is `tv` or `speaker` when known.
pub fn shown(r: &Receiver, media: Option<&Media>, device_class: Option<&str>) -> (&'static str, Value) {
    let mut a = json!({});
    if let Some(c) = device_class {
        a["device_class"] = json!(c);
    }
    if let Some(l) = r.level {
        a["volume_level"] = json!((l * 100.0).round() / 100.0);
        a["is_volume_muted"] = json!(r.muted);
    }
    let Some(app) = r.active_app() else { return ("off", a) };
    if !app.name.is_empty() {
        a["app_name"] = json!(app.name);
    }
    a["app_id"] = json!(app.app_id);
    let Some(m) = media else { return ("idle", a) };
    let state = match m.player_state.as_str() {
        "PLAYING" => "playing",
        "PAUSED" => "paused",
        "BUFFERING" | "LOADING" => "buffering",
        _ => "idle",
    };
    if !m.content_id.is_empty() {
        a["media_content_id"] = json!(m.content_id);
    }
    a["media_content_type"] = json!(m.kind);
    for (k, v) in [
        ("media_title", &m.title),
        ("media_artist", &m.artist),
        ("media_album_name", &m.album),
        ("media_series_title", &m.series),
        ("media_image_url", &m.image),
    ] {
        if !v.is_empty() {
            a[k] = json!(v);
        }
    }
    if let Some(d) = m.duration.filter(|_| !m.live) {
        a["media_duration"] = json!(d.round());
    }
    if m.at_ms > 0 && !m.live {
        a["media_position"] = json!(m.position.round());
        a["media_position_updated_at"] = json!(iso(m.at_ms));
    }
    (state, a)
}

/// The MIME type to load a URL as: `media_content_type` when it is one, else from the URL's
/// extension, else from the kind of media named (`music`, `video`, `image`).
pub fn content_type(url: &str, kind: &str) -> String {
    if kind.contains('/') {
        return kind.to_string();
    }
    let path = url.split(['?', '#']).next().unwrap_or(url);
    let file = path.rsplit('/').next().unwrap_or("");
    let ext = file.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
    let by_ext = match ext.as_str() {
        "mp3" => "audio/mpeg",
        "wav" => "audio/wav",
        "aac" => "audio/aac",
        "m4a" => "audio/mp4",
        "ogg" | "oga" | "opus" => "audio/ogg",
        "flac" => "audio/flac",
        "webm" => "video/webm",
        "mp4" | "m4v" => "video/mp4",
        "m3u8" => "application/x-mpegURL",
        "mpd" => "application/dash+xml",
        "jpg" | "jpeg" => "image/jpeg",
        "png" => "image/png",
        "gif" => "image/gif",
        "webp" => "image/webp",
        _ => "",
    };
    if !by_ext.is_empty() {
        return by_ext.into();
    }
    match kind {
        "video" | "movie" | "tvshow" | "episode" | "channel" => "video/mp4",
        "image" => "image/jpeg",
        _ => "audio/mpeg",
    }
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn receiver_status(apps: Value) -> Value {
        json!({ "applications": apps, "volume": { "controlType": "attenuation", "level": 0.4000000059604645, "muted": false, "stepInterval": 0.05 } })
    }

    #[test]
    fn reads_the_receiver() {
        let r = Receiver::parse(&receiver_status(json!([])), &Receiver::default());
        assert_eq!(r.level, Some(0.4000000059604645));
        assert_eq!(r.app, None);
        assert_eq!(
            shown(&r, None, Some("speaker")),
            ("off", json!({"device_class": "speaker", "volume_level": 0.4, "is_volume_muted": false}))
        );

        let backdrop = receiver_status(json!([{ "appId": "E8C28D3C", "displayName": "Backdrop", "isIdleScreen": true,
            "namespaces": [{ "name": "urn:x-cast:com.google.cast.sse" }], "sessionId": "s1", "transportId": "s1" }]));
        let r = Receiver::parse(&backdrop, &r);
        assert!(r.app.as_ref().unwrap().idle);
        assert_eq!(shown(&r, None, None).0, "off");

        let yt = json!({ "applications": [{ "appId": "233637DE", "displayName": "YouTube", "isIdleScreen": false,
            "namespaces": [{ "name": "urn:x-cast:com.google.cast.media" }], "sessionId": "abc", "statusText": "YouTube", "transportId": "web-7" }] });
        let r = Receiver::parse(&yt, &r);
        let app = r.active_app().unwrap();
        assert_eq!((app.name.as_str(), app.transport_id.as_str(), app.media), ("YouTube", "web-7", true));
        assert_eq!(r.level, Some(0.4000000059604645), "a status without a volume keeps the one known");
        let (state, a) = shown(&r, None, Some("tv"));
        assert_eq!(state, "idle");
        assert_eq!(a["app_name"], "YouTube");
        assert_eq!(a["app_id"], "233637DE");

        let fixed = json!({ "volume": { "controlType": "fixed", "level": 1.0, "muted": true } });
        let r = Receiver::parse(&fixed, &r);
        assert!(r.fixed && r.muted);
    }

    #[test]
    fn reads_media_status() {
        let load = json!([{ "mediaSessionId": 3, "playerState": "BUFFERING", "currentTime": 0, "supportedMediaCommands": 274447,
            "media": { "contentId": "http://192.168.1.5:9288/song.mp3", "contentType": "audio/mpeg", "streamType": "BUFFERED", "duration": 245.3,
                "metadata": { "metadataType": 3, "title": "So What", "artist": "Miles Davis", "albumName": "Kind of Blue",
                    "images": [{ "url": "http://img.example/kob.jpg" }] } } }]);
        let m = Media::update(None, &load, 1_000).unwrap();
        assert_eq!((m.session_id, m.kind, m.duration), (3, "music", Some(245.3)));
        // Later statuses leave `media` out; what was known stays.
        let playing = json!([{ "mediaSessionId": 3, "playerState": "PLAYING", "currentTime": 12.6 }]);
        let m = Media::update(Some(&m), &playing, 1_766_000_000_123).unwrap();
        assert_eq!(m.title, "So What");
        assert_eq!(m.position, 12.6);
        let r = Receiver::parse(
            &json!({ "applications": [{ "appId": "CC1AD845", "displayName": "Default Media Receiver",
                "namespaces": [{ "name": "urn:x-cast:com.google.cast.media" }], "sessionId": "x", "transportId": "x" }],
                "volume": { "level": 0.25, "muted": false } }),
            &Receiver::default(),
        );
        let (state, a) = shown(&r, Some(&m), Some("speaker"));
        assert_eq!(state, "playing");
        assert_eq!(a["media_title"], "So What");
        assert_eq!(a["media_artist"], "Miles Davis");
        assert_eq!(a["media_album_name"], "Kind of Blue");
        assert_eq!(a["media_image_url"], "http://img.example/kob.jpg");
        assert_eq!(a["media_content_type"], "music");
        assert_eq!(a["media_duration"], 245.0);
        assert_eq!(a["media_position"], 13.0);
        assert_eq!(a["media_position_updated_at"], "2025-12-17T19:33:20.123Z");
        assert_eq!(a["app_name"], "Default Media Receiver");

        // A different session starts from nothing.
        let other = json!([{ "mediaSessionId": 4, "playerState": "PAUSED", "currentTime": 5 }]);
        let n = Media::update(Some(&m), &other, 2_000).unwrap();
        assert_eq!((n.title.as_str(), n.player_state.as_str()), ("", "PAUSED"));
        assert_eq!(shown(&r, Some(&n), None).0, "paused");

        // Finished, or nothing loaded.
        let done = json!([{ "mediaSessionId": 3, "playerState": "IDLE", "idleReason": "FINISHED" }]);
        assert_eq!(Media::update(Some(&m), &done, 3_000), None);
        assert_eq!(Media::update(Some(&m), &json!([]), 3_000), None);
    }

    #[test]
    fn live_streams_have_no_position() {
        let live = json!([{ "mediaSessionId": 1, "playerState": "PLAYING", "currentTime": 3600,
            "media": { "contentId": "http://radio.example/live", "contentType": "audio/aac", "streamType": "LIVE", "metadata": { "metadataType": 0, "title": "Jazz FM" } } }]);
        let m = Media::update(None, &live, 5_000).unwrap();
        let r = Receiver {
            app: Some(App { app_id: "CC1AD845".into(), media: true, ..App::default() }),
            ..Receiver::default()
        };
        let (_, a) = shown(&r, Some(&m), None);
        assert_eq!(a["media_title"], "Jazz FM");
        assert_eq!(a["media_content_type"], "music", "generic metadata, audio content");
        assert!(a.get("media_position").is_none());
        assert!(a.get("volume_level").is_none(), "no volume known yet");
    }

    #[test]
    fn picks_content_types() {
        assert_eq!(content_type("http://192.168.1.5:9288/api/tts_proxy/abc.wav", "music"), "audio/wav");
        assert_eq!(content_type("http://x/a.MP3?token=1", "music"), "audio/mpeg");
        assert_eq!(content_type("http://x/live/index.m3u8", "video"), "application/x-mpegURL");
        assert_eq!(content_type("http://x/stream", "music"), "audio/mpeg");
        assert_eq!(content_type("http://x/stream", "video"), "video/mp4");
        assert_eq!(content_type("http://x/photo", "image"), "image/jpeg");
        assert_eq!(content_type("http://x/file.mp3", "audio/flac"), "audio/flac");
        assert_eq!(content_type("http://x.example/dir.v2/", "music"), "audio/mpeg");
    }

    #[test]
    fn formats_times() {
        assert_eq!(iso(0), "1970-01-01T00:00:00.000Z");
        assert_eq!(iso(951_782_400_007), "2000-02-29T00:00:00.007Z");
    }
}
