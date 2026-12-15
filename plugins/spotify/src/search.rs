//! Results for the "Play on Spotify" page: the account's playlists, and Spotify's search.
use crate::player::clip16;
use runewatt_plugin_sdk::prelude::*;

/// The most results a search box shows.
pub const MAX_ITEMS: usize = 100;

/// One playlist of the account (`GET /me/playlists`).
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Playlist {
    pub uri: String,
    pub name: String,
    pub owner: String,
    pub count: Option<u64>,
}

fn text(v: &Value) -> Option<&str> {
    v.as_str().map(str::trim).filter(|s| !s.is_empty())
}

fn uri(v: &Value, kind: &str) -> Option<String> {
    let u = v["uri"].as_str()?;
    crate::player::spotify_uri(u).filter(|(k, _)| *k == kind).map(|(_, u)| u)
}

/// The playlists on one page of `GET /me/playlists` (a page may hold nulls).
pub fn playlists(page: &Value) -> Vec<Playlist> {
    page["items"]
        .as_array()
        .map(|items| {
            items
                .iter()
                .filter_map(|p| {
                    Some(Playlist {
                        uri: uri(p, "playlist")?,
                        name: clip16(text(&p["name"])?, 160),
                        owner: text(&p["owner"]["display_name"]).map(|s| clip16(s, 80)).unwrap_or_default(),
                        // Renamed from `tracks` to `items` in February 2026; read either.
                        count: p["items"]["total"].as_u64().or_else(|| p["tracks"]["total"].as_u64()),
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

fn item(id: String, title: &str, subtitle: String) -> Value {
    let mut v = json!({ "id": id, "title": clip16(title, 160) });
    if !subtitle.is_empty() {
        v["subtitle"] = json!(clip16(&subtitle, 160));
    }
    v
}

fn playlist_item(p: &Playlist) -> Value {
    let mut sub = String::from("Playlist");
    if !p.owner.is_empty() {
        sub += &format!(" · {}", p.owner);
    }
    if let Some(n) = p.count {
        sub += &format!(" · {n}");
    }
    item(p.uri.clone(), &p.name, sub)
}

/// The account's playlists whose name holds `query` (all of them for an empty one).
pub fn own(list: &[Playlist], query: &str) -> Vec<Value> {
    let q = query.trim().to_lowercase();
    list.iter()
        .filter(|p| q.is_empty() || p.name.to_lowercase().contains(&q))
        .take(MAX_ITEMS)
        .map(playlist_item)
        .collect()
}

fn names(v: &Value) -> String {
    v.as_array()
        .map(|a| a.iter().filter_map(|x| text(&x["name"])).take(4).collect::<Vec<_>>().join(", "))
        .unwrap_or_default()
}

/// Results of `GET /search` (types track, album, artist, playlist), after the account's own
/// matching playlists, without repeats, at most [`MAX_ITEMS`].
pub fn results(own: Vec<Value>, found: &Value) -> Vec<Value> {
    let mut out = own;
    let mut seen: std::collections::BTreeSet<String> =
        out.iter().filter_map(|v| v["id"].as_str().map(str::to_owned)).collect();
    let section = |key: &str| found[key]["items"].as_array().cloned().unwrap_or_default();
    let mut add = |v: Option<Value>| {
        if let Some(v) = v
            && seen.insert(v["id"].as_str().unwrap_or_default().to_owned())
            && out.len() < MAX_ITEMS
        {
            out.push(v);
        }
    };
    for t in section("tracks") {
        add((|| Some(item(uri(&t, "track")?, text(&t["name"])?, format!("Song · {}", names(&t["artists"])))))());
    }
    for a in section("albums") {
        add((|| Some(item(uri(&a, "album")?, text(&a["name"])?, format!("Album · {}", names(&a["artists"])))))());
    }
    for a in section("artists") {
        add((|| Some(item(uri(&a, "artist")?, text(&a["name"])?, "Artist".into())))());
    }
    for p in section("playlists") {
        add((|| {
            let owner = text(&p["owner"]["display_name"]).unwrap_or_default();
            let sub = if owner.is_empty() { "Playlist".into() } else { format!("Playlist · {owner}") };
            Some(item(uri(&p, "playlist")?, text(&p["name"])?, sub))
        })());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "37i9dQZF1DXcBWIGoYBM5M";

    #[test]
    fn lists_the_accounts_playlists() {
        let page = json!({"items":[
            {"name":"Morning","uri":format!("spotify:playlist:{ID}"),"owner":{"display_name":"me"},"items":{"total":12}},
            null,
            {"name":"Old shape","uri":"spotify:playlist:0123456789abcdefABCDEF","owner":{},"tracks":{"total":3}},
            {"name":"","uri":"spotify:playlist:0123456789abcdefABCDEG"},
            {"name":"Not a playlist","uri":"spotify:album:0123456789abcdefABCDEF"}
        ]});
        let list = playlists(&page);
        assert_eq!(list.len(), 2);
        assert_eq!(list[1].count, Some(3));
        let items = own(&list, "");
        assert_eq!(
            items[0],
            json!({"id":format!("spotify:playlist:{ID}"),"title":"Morning","subtitle":"Playlist · me · 12"})
        );
        assert_eq!(items[1]["subtitle"], "Playlist · 3");
        assert_eq!(own(&list, "MORN").len(), 1);
        assert!(own(&list, "nothing").is_empty());
    }

    #[test]
    fn merges_search_results_without_repeats() {
        let list = playlists(&json!({"items":[{"name":"Jazz evening","uri":format!("spotify:playlist:{ID}")}]}));
        let found = json!({
            "tracks":{"items":[{"name":"So What","uri":"spotify:track:4uLU6hMCjMI75M1A2tKUQC","artists":[{"name":"Miles Davis"}]},
                               {"name":"Broken","uri":"spotify:track:nope"}]},
            "albums":{"items":[{"name":"Kind of Blue","uri":"spotify:album:1weenld61qoidwYuZ1GESA","artists":[{"name":"Miles Davis"}]}]},
            "artists":{"items":[{"name":"Miles Davis","uri":"spotify:artist:0kbYTNQb4Pb1rPbbaF0pT4"}]},
            "playlists":{"items":[null,{"name":"Jazz evening","uri":format!("spotify:playlist:{ID}")},
                                  {"name":"Jazz classics","uri":"spotify:playlist:0123456789abcdefABCDEF","owner":{"display_name":"Spotify"}}]}
        });
        let r = results(own(&list, "jazz"), &found);
        let ids: Vec<_> = r.iter().map(|v| v["id"].as_str().unwrap()).collect();
        assert_eq!(
            ids,
            [
                format!("spotify:playlist:{ID}").as_str(),
                "spotify:track:4uLU6hMCjMI75M1A2tKUQC",
                "spotify:album:1weenld61qoidwYuZ1GESA",
                "spotify:artist:0kbYTNQb4Pb1rPbbaF0pT4",
                "spotify:playlist:0123456789abcdefABCDEF"
            ]
        );
        assert_eq!(r[1]["subtitle"], "Song · Miles Davis");
        assert_eq!(r[4]["subtitle"], "Playlist · Spotify");
        assert!(results(vec![], &json!({})).is_empty());
    }

    #[test]
    fn stays_within_the_search_box_limits() {
        let long = "x".repeat(400);
        let page = json!({"items": (0..150).map(|i| json!({"name":format!("{long}{i}"),
            "uri":format!("spotify:playlist:{:0>22}", i),"owner":{"display_name":long}})).collect::<Vec<_>>()});
        let list = playlists(&page);
        let items = own(&list, "");
        assert_eq!(items.len(), MAX_ITEMS);
        assert!(items.iter().all(|i| i["title"].as_str().unwrap().len() <= 160));
        assert!(items.iter().all(|i| i["subtitle"].as_str().unwrap().encode_utf16().count() <= 160));
        assert!(runewatt_plugin_sdk::serde_json::to_vec(&json!({"items":items})).unwrap().len() < 64 * 1024);
    }
}
