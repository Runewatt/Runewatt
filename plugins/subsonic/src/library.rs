//! Reading the library out of the server's answers: albums, artists, playlists and songs as
//! search-box items, the songs to play, the counts and what plays on the server now.
//!
//! Answers are read leniently (older servers send one object where a list is expected, and
//! some leave fields out) but boundedly: every list is capped and every text clipped.
use crate::api::clip;
use runewatt_plugin_sdk::prelude::*;

/// The most results a search box shows.
pub const MAX_ITEMS: usize = 100;
/// The most songs one play request queues.
pub const MAX_SONGS: usize = 500;
/// The most entries read from any one list in an answer.
const MAX_LIST: usize = 5000;

/// A JSON list, where older servers send a single object for a list of one.
pub fn list(v: &Value) -> Vec<&Value> {
    match v {
        Value::Array(a) => a.iter().take(MAX_LIST).collect(),
        Value::Object(_) => vec![v],
        _ => vec![],
    }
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

fn text(v: &Value, max: usize) -> Option<String> {
    let s = match v {
        Value::String(s) => clip(s, max),
        Value::Number(n) => n.to_string(),
        _ => return None,
    };
    (!s.is_empty()).then_some(s)
}

/// A server's id for something: any text without control characters, up to 200 bytes.
fn id(v: &Value) -> Option<String> {
    let s = text(v, 200)?;
    (s.len() <= 200).then_some(s)
}

/// What an item's id names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Album,
    Artist,
    Playlist,
    Song,
}

impl Kind {
    fn prefix(self) -> &'static str {
        match self {
            Kind::Album => "al:",
            Kind::Artist => "ar:",
            Kind::Playlist => "pl:",
            Kind::Song => "so:",
        }
    }
}

/// An item id from the search box (`al:<id>`, ...), checked.
pub fn parse(item: &str) -> Option<(Kind, &str)> {
    let kind =
        [Kind::Album, Kind::Artist, Kind::Playlist, Kind::Song].into_iter().find(|k| item.starts_with(k.prefix()))?;
    let rest = &item[3..];
    (!rest.is_empty() && rest.len() <= 200 && !rest.chars().any(char::is_control)).then_some((kind, rest))
}

fn item(kind: Kind, id: &str, title: &str, parts: &[Option<String>]) -> Value {
    let mut v = json!({ "id": format!("{}{id}", kind.prefix()), "title": clip16(title, 160) });
    let sub: Vec<&str> = parts.iter().flatten().map(String::as_str).filter(|s| !s.is_empty()).collect();
    if !sub.is_empty() {
        v["subtitle"] = json!(clip16(&sub.join(" · "), 160));
    }
    v
}

fn count(n: Option<u64>, one: &str, many: &str) -> Option<String> {
    n.map(|n| if n == 1 { format!("1 {one}") } else { format!("{n} {many}") })
}

/// `m:ss`, or `h:mm:ss` from an hour on.
pub fn duration(secs: u64) -> String {
    let (h, m, s) = (secs / 3600, secs / 60 % 60, secs % 60);
    if h > 0 { format!("{h}:{m:02}:{s:02}") } else { format!("{m}:{s:02}") }
}

/// An album (from `getAlbumList2`, `search3` or `getArtist`) as an item.
pub fn album(a: &Value) -> Option<Value> {
    let i = id(&a["id"])?;
    let name = text(&a["name"], 160).or_else(|| text(&a["title"], 160))?;
    Some(item(
        Kind::Album,
        &i,
        &name,
        &[
            Some("Album".into()),
            text(&a["artist"], 80),
            a["year"].as_u64().filter(|y| *y > 0).map(|y| y.to_string()),
            count(a["songCount"].as_u64(), "song", "songs"),
        ],
    ))
}

/// An artist (from `getArtists` or `search3`) as an item.
pub fn artist(a: &Value) -> Option<Value> {
    let i = id(&a["id"])?;
    let name = text(&a["name"], 160)?;
    Some(item(Kind::Artist, &i, &name, &[Some("Artist".into()), count(a["albumCount"].as_u64(), "album", "albums")]))
}

/// A playlist (from `getPlaylists`) as an item.
pub fn playlist(p: &Value) -> Option<Value> {
    let i = id(&p["id"])?;
    let name = text(&p["name"], 160)?;
    Some(item(
        Kind::Playlist,
        &i,
        &name,
        &[Some("Playlist".into()), text(&p["owner"], 80), count(p["songCount"].as_u64(), "song", "songs")],
    ))
}

/// A song (from `search3`) as an item.
pub fn song_item(s: &Value) -> Option<Value> {
    let i = id(&s["id"])?;
    let title = text(&s["title"], 160)?;
    Some(item(
        Kind::Song,
        &i,
        &title,
        &[Some("Song".into()), text(&s["artist"], 80), text(&s["album"], 80), s["duration"].as_u64().map(duration)],
    ))
}

/// One song to play.
#[derive(Debug, Clone, PartialEq)]
pub struct Song {
    pub id: String,
    pub title: String,
    pub artist: Option<String>,
    pub album: Option<String>,
    /// The file's type (`flac`, `mp3`, ...), for the address the speaker gets.
    pub suffix: Option<String>,
    pub cover: Option<String>,
    pub secs: Option<u64>,
}

/// A song entry (`child`): skipped when it is a folder or a video.
pub fn song(s: &Value) -> Option<Song> {
    if s["isDir"] == true || s["isVideo"] == true || s["type"].as_str().is_some_and(|t| t != "music") {
        return None;
    }
    let suffix = s["suffix"]
        .as_str()
        .map(str::to_ascii_lowercase)
        .filter(|x| !x.is_empty() && x.len() <= 8 && x.chars().all(|c| c.is_ascii_alphanumeric()));
    Some(Song {
        id: id(&s["id"])?,
        title: text(&s["title"], 160).unwrap_or_else(|| "Untitled".into()),
        artist: text(&s["artist"], 160),
        album: text(&s["album"], 160),
        suffix,
        cover: id(&s["coverArt"]),
        secs: s["duration"].as_u64(),
    })
}

/// The songs in a list of entries (an album's `song`, a playlist's `entry`), at most `max`.
pub fn songs(entries: &Value, max: usize) -> Vec<Song> {
    list(entries).into_iter().filter_map(song).take(max).collect()
}

/// The albums of an artist (`getArtist`'s `artist.album`), by id.
pub fn album_ids(artist: &Value, max: usize) -> Vec<String> {
    list(&artist["album"]).into_iter().filter_map(|a| id(&a["id"])).take(max).collect()
}

/// What a search with an empty box shows: playlists, then the newest and some random albums.
pub fn browse(playlists: &Value, newest: &Value, random: &Value) -> Vec<Value> {
    let mut out: Vec<Value> =
        list(&playlists["playlists"]["playlist"]).into_iter().filter_map(playlist).take(30).collect();
    let mut seen = std::collections::BTreeSet::new();
    for a in list(&newest["albumList2"]["album"]).into_iter().chain(list(&random["albumList2"]["album"])) {
        if out.len() >= MAX_ITEMS {
            break;
        }
        if let Some(v) = album(a)
            && seen.insert(v["id"].as_str().unwrap_or_default().to_owned())
        {
            out.push(v);
        }
    }
    out
}

/// What a search finds: the playlists whose name holds the words, then `search3`'s artists,
/// albums and songs.
pub fn found(playlists: &Value, query: &str, result: &Value) -> Vec<Value> {
    let q = query.to_lowercase();
    let r = &result["searchResult3"];
    list(&playlists["playlists"]["playlist"])
        .into_iter()
        .filter(|p| p["name"].as_str().is_some_and(|n| n.to_lowercase().contains(&q)))
        .filter_map(playlist)
        .take(10)
        .chain(list(&r["artist"]).into_iter().filter_map(artist))
        .chain(list(&r["album"]).into_iter().filter_map(album))
        .chain(list(&r["song"]).into_iter().filter_map(song_item))
        .take(MAX_ITEMS)
        .collect()
}

/// The artists (`getArtists`) whose name holds `query`, all for an empty one.
pub fn artists(index: &Value, query: &str) -> Vec<Value> {
    let q = query.trim().to_lowercase();
    list(&index["artists"]["index"])
        .into_iter()
        .flat_map(|i| list(&i["artist"]))
        .filter(|a| q.is_empty() || a["name"].as_str().is_some_and(|n| n.to_lowercase().contains(&q)))
        .filter_map(artist)
        .take(MAX_ITEMS)
        .collect()
}

/// Library counts from `getArtists`: (artists, albums).
pub fn counts(index: &Value) -> (u64, u64) {
    let mut artists = 0u64;
    let mut albums = 0u64;
    for i in list(&index["artists"]["index"]) {
        for a in list(&i["artist"]) {
            artists += 1;
            albums += a["albumCount"].as_u64().unwrap_or(0);
        }
    }
    (artists, albums)
}

/// What plays on the server now (`getNowPlaying`): how many, and up to 10 of them.
pub fn now_playing(v: &Value) -> (usize, Vec<Value>) {
    let all = list(&v["nowPlaying"]["entry"]);
    let shown = all
        .iter()
        .take(10)
        .map(|e| {
            json!({
                "user": text(&e["username"], 80),
                "title": text(&e["title"], 160),
                "artist": text(&e["artist"], 160),
                "album": text(&e["album"], 160),
                "player": text(&e["playerName"], 80),
                "minutes_ago": e["minutesAgo"].as_u64(),
            })
        })
        .collect();
    (all.len(), shown)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids() {
        assert_eq!(parse("al:abc"), Some((Kind::Album, "abc")));
        assert_eq!(parse("so:1"), Some((Kind::Song, "1")));
        assert_eq!(parse("pl:"), None);
        assert_eq!(parse("xx:1"), None);
        assert_eq!(parse("ar:a\nb"), None);
        assert_eq!(parse(&format!("al:{}", "x".repeat(201))), None);
    }

    #[test]
    fn single_objects_are_lists() {
        let v = json!({"albumList2":{"album":{"id":"a1","name":"Kind of Blue","artist":"Miles Davis","year":1959,"songCount":5}}});
        let items = browse(&json!({}), &v, &json!({}));
        assert_eq!(
            items,
            [json!({"id":"al:a1","title":"Kind of Blue","subtitle":"Album · Miles Davis · 1959 · 5 songs"})]
        );
    }

    #[test]
    fn browses_without_repeats() {
        let pls = json!({"playlists":{"playlist":[{"id":"p1","name":"Morning","owner":"nick","songCount":1},{"id":7,"name":"Numbers"}]}});
        let newest = json!({"albumList2":{"album":[{"id":"a1","name":"One"},{"id":"a2","name":"Two"}]}});
        let random =
            json!({"albumList2":{"album":[{"id":"a2","name":"Two"},{"id":"a3","name":"Three"},{"name":"no id"}]}});
        let items = browse(&pls, &newest, &random);
        let ids: Vec<&str> = items.iter().map(|i| i["id"].as_str().unwrap()).collect();
        assert_eq!(ids, ["pl:p1", "pl:7", "al:a1", "al:a2", "al:a3"]);
        assert_eq!(items[0]["subtitle"], "Playlist · nick · 1 song");
    }

    #[test]
    fn finds() {
        let pls = json!({"playlists":{"playlist":[{"id":"p1","name":"Jazz evenings"},{"id":"p2","name":"Rock"}]}});
        let r = json!({"searchResult3":{
            "artist":[{"id":"r1","name":"Jazz Trio","albumCount":2}],
            "album":[{"id":"a1","name":"Jazz","artist":"Jazz Trio"}],
            "song":[{"id":"s1","title":"Jazz Song","artist":"Jazz Trio","album":"Jazz","duration":3725}]
        }});
        let items = found(&pls, "jazz", &r);
        let ids: Vec<&str> = items.iter().map(|i| i["id"].as_str().unwrap()).collect();
        assert_eq!(ids, ["pl:p1", "ar:r1", "al:a1", "so:s1"]);
        assert_eq!(items[1]["subtitle"], "Artist · 2 albums");
        assert_eq!(items[3]["subtitle"], "Song · Jazz Trio · Jazz · 1:02:05");
    }

    #[test]
    fn caps_and_clips() {
        let many: Vec<Value> =
            (0..300).map(|i| json!({"id": format!("s{i}"), "title": "é".repeat(400), "artist": "a"})).collect();
        let r = json!({"searchResult3":{"song": many}});
        let items = found(&json!({}), "x", &r);
        assert_eq!(items.len(), MAX_ITEMS);
        assert_eq!(items[0]["title"].as_str().unwrap().chars().count(), 160);
        let emoji = clip16(&"😀".repeat(100), 160);
        assert_eq!(emoji.chars().count(), 80);
    }

    #[test]
    fn reads_songs() {
        let album = json!({"album":{"song":[
            {"id":"s1","title":"One","artist":"A","album":"B","suffix":"FLAC","coverArt":"c1","duration":61},
            {"id":"d1","title":"Folder","isDir":true},
            {"id":"v1","title":"Clip","isVideo":true},
            {"id":"s2","suffix":"../x"}
        ]}});
        let s = songs(&album["album"]["song"], 10);
        assert_eq!(s.len(), 2);
        assert_eq!(s[0].suffix.as_deref(), Some("flac"));
        assert_eq!(s[0].cover.as_deref(), Some("c1"));
        assert_eq!(s[1].title, "Untitled");
        assert_eq!(s[1].suffix, None);
        assert_eq!(songs(&album["album"]["song"], 1).len(), 1);
        assert_eq!(album_ids(&json!({"album":[{"id":"a"},{"id":"b"},{}]}), 5), ["a", "b"]);
    }

    #[test]
    fn counts_and_now_playing() {
        let idx = json!({"artists":{"index":[
            {"name":"A","artist":[{"id":"1","name":"ABBA","albumCount":3},{"id":"2","name":"Air","albumCount":2}]},
            {"name":"B","artist":{"id":"3","name":"Bach","albumCount":10}}
        ]}});
        assert_eq!(counts(&idx), (3, 15));
        assert_eq!(artists(&idx, "a").len(), 3);
        assert_eq!(artists(&idx, "bach")[0]["id"], "ar:3");
        let np = json!({"nowPlaying":{"entry":[{"username":"nick","title":"One","artist":"A","album":"B","playerName":"phone","minutesAgo":2}]}});
        let (n, shown) = now_playing(&np);
        assert_eq!(n, 1);
        assert_eq!(shown[0]["user"], "nick");
        assert_eq!(shown[0]["minutes_ago"], 2);
        assert_eq!(now_playing(&json!({"nowPlaying":{}})).0, 0);
    }
}
