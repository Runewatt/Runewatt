//! Playing on a speaker Runewatt already controls: which speakers can be chosen, whether the
//! chosen one can play an address and queue more, and what to send it.
use crate::library::Song;
use runewatt_plugin_sdk::prelude::*;

/// `media_player` feature bits (as in Home Assistant).
pub const PLAY_MEDIA: u64 = 512;
pub const MEDIA_ENQUEUE: u64 = 2_097_152;

/// How a choice from the search box is played.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// Replace what plays.
    Play,
    /// Right after the song playing now.
    Next,
    /// At the end of the speaker's queue.
    Add,
}

/// The speaker chosen to play on, as read from its state.
#[derive(Debug, Clone, PartialEq)]
pub struct Speaker {
    pub id: String,
    pub name: String,
    /// It takes `enqueue` with `play_media` (a queue of its own).
    pub queues: bool,
}

/// Whether a speaker can play what Runewatt hands it, from its state and attributes.
pub fn speaker(id: &str, state: Option<(&str, &Value)>) -> Result<Speaker> {
    let Some((state, attrs)) = state else {
        return Err(Error::not_found(format!(
            "{id} doesn't exist (any more). Choose another speaker under Play on, or fix the list in Settings."
        )));
    };
    let name = attrs["friendly_name"].as_str().map(|n| crate::api::clip(n, 80)).unwrap_or_else(|| id.to_owned());
    if matches!(state, "unavailable" | "unknown") {
        return Err(Error::unavailable(format!("{name} is unavailable right now.")));
    }
    let features = attrs["supported_features"].as_u64().unwrap_or(0);
    if features & PLAY_MEDIA == 0 {
        return Err(Error::unsupported(format!(
            "{name} can't play music from an address. Choose a speaker that can, such as a Google Cast or HEOS speaker."
        )));
    }
    Ok(Speaker { id: id.to_owned(), name, queues: features & MEDIA_ENQUEUE != 0 })
}

/// What to send, in order: each song's index and its `enqueue` value. A speaker with a queue
/// gets them all (the first replacing what plays, or all going next or last); one without
/// gets only the first.
pub fn plan(songs: usize, mode: Mode, queues: bool) -> Result<Vec<(usize, Option<&'static str>)>> {
    if songs == 0 {
        return Err(Error::not_found("There are no songs to play in that."));
    }
    if !queues {
        return match mode {
            Mode::Play => Ok(vec![(0, None)]),
            Mode::Next | Mode::Add => {
                Err(Error::unsupported("This speaker has no queue to add to. Choose Play instead."))
            }
        };
    }
    Ok(match mode {
        Mode::Play => (0..songs).map(|i| (i, Some(if i == 0 { "replace" } else { "add" }))).collect(),
        Mode::Add => (0..songs).map(|i| (i, Some("add"))).collect(),
        // Each one goes right after what plays, so the last is sent first.
        Mode::Next => (0..songs).rev().map(|i| (i, Some("next"))).collect(),
    })
}

/// The file type the speaker is told: what the server transcodes to, else the file's own.
pub fn ext(song: &Song, mp3: bool) -> &str {
    if mp3 { "mp3" } else { song.suffix.as_deref().unwrap_or("mp3") }
}

/// The `play_media` data for one song at an address Runewatt serves.
pub fn media(song: &Song, url: &str, enqueue: Option<&str>, mp3: bool) -> Value {
    let mut extra = json!({ "title": song.title });
    if let Some(a) = &song.artist {
        extra["artist"] = json!(a);
    }
    if let Some(a) = &song.album {
        extra["album"] = json!(a);
    }
    let mut v = json!({
        "media_content_id": url,
        "media_content_type": "music",
        "extra": extra,
    });
    if mp3 || song.suffix.is_some() {
        v["extra"]["content_type"] = json!(mime(ext(song, mp3)));
    }
    if let Some(e) = enqueue {
        v["enqueue"] = json!(e);
    }
    v
}

fn mime(ext: &str) -> &'static str {
    match ext {
        "mp3" => "audio/mpeg",
        "flac" => "audio/flac",
        "ogg" | "oga" | "opus" => "audio/ogg",
        "m4a" | "aac" | "mp4" => "audio/mp4",
        "wav" => "audio/wav",
        _ => "audio/mpeg",
    }
}

/// The choices for "Play on": each speaker's name, with its id where two share a name.
pub fn options(speakers: &[(String, String)]) -> Vec<(String, String)> {
    speakers
        .iter()
        .map(|(id, name)| {
            let shared = speakers.iter().filter(|(_, n)| n == name).count() > 1;
            let label = if shared { format!("{name} ({id})") } else { name.clone() };
            (label, id.clone())
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn song(suffix: Option<&str>) -> Song {
        Song {
            id: "s1".into(),
            title: "One".into(),
            artist: Some("A".into()),
            album: None,
            suffix: suffix.map(Into::into),
            cover: None,
            secs: Some(60),
        }
    }

    #[test]
    fn checks_speakers() {
        let ok = json!({"friendly_name":"Kitchen","supported_features": PLAY_MEDIA | MEDIA_ENQUEUE});
        let s = speaker("media_player.kitchen", Some(("idle", &ok))).unwrap();
        assert_eq!(s.name, "Kitchen");
        assert!(s.queues);
        let plain = json!({"friendly_name":"Den","supported_features": PLAY_MEDIA});
        assert!(!speaker("media_player.den", Some(("off", &plain))).unwrap().queues);
        let no = json!({"friendly_name":"TV","supported_features": 1});
        assert!(speaker("media_player.tv", Some(("on", &no))).unwrap_err().is_unsupported());
        assert!(speaker("media_player.tv", Some(("unavailable", &ok))).is_err());
        assert!(speaker("media_player.gone", None).is_err());
    }

    #[test]
    fn plans() {
        assert_eq!(plan(3, Mode::Play, true).unwrap(), [(0, Some("replace")), (1, Some("add")), (2, Some("add"))]);
        assert_eq!(plan(2, Mode::Add, true).unwrap(), [(0, Some("add")), (1, Some("add"))]);
        assert_eq!(plan(3, Mode::Next, true).unwrap(), [(2, Some("next")), (1, Some("next")), (0, Some("next"))]);
        assert_eq!(plan(3, Mode::Play, false).unwrap(), [(0, None)]);
        assert!(plan(3, Mode::Add, false).is_err());
        assert!(plan(0, Mode::Play, true).is_err());
    }

    #[test]
    fn media_data() {
        let v = media(&song(Some("flac")), "http://h/x.flac", Some("add"), false);
        assert_eq!(v["extra"]["content_type"], "audio/flac");
        assert_eq!(v["enqueue"], "add");
        assert_eq!(v["extra"]["artist"], "A");
        let v = media(&song(Some("flac")), "http://h/x.mp3", None, true);
        assert_eq!(v["extra"]["content_type"], "audio/mpeg");
        assert!(v.get("enqueue").is_none());
        assert!(media(&song(None), "u", None, false)["extra"].get("content_type").is_none());
    }

    #[test]
    fn option_labels() {
        let o = options(&[
            ("media_player.a".into(), "Speaker".into()),
            ("media_player.b".into(), "Speaker".into()),
            ("media_player.c".into(), "Kitchen".into()),
        ]);
        assert_eq!(o[0].0, "Speaker (media_player.a)");
        assert_eq!(o[2].0, "Kitchen");
    }
}
