use super::*;
use crate::picture_sources::cache::tests::jpeg;
use crate::picture_sources::fetch::tests::serve;

struct Home {
    _tmp: tempfile::TempDir,
    config: PathBuf,
    sources: Arc<PictureSources>,
    dash: Arc<DashboardSystem>,
    frames: Arc<Frames>,
}

fn home_with(extra: Vec<PathBuf>) -> Home {
    let tmp = tempfile::tempdir().unwrap();
    let config = tmp.path().to_path_buf();
    let dash = DashboardSystem::load(&config, None);
    let frames = Frames::load(Some(&config), None);
    let sources = PictureSources::load(Some(&config), Box::new(move || extra.clone()));
    sources.set_dashboards(dash.clone());
    sources.set_frames(frames.clone());
    Home { _tmp: tmp, config, sources, dash, frames }
}

fn home() -> Home {
    home_with(Vec::new())
}

fn admin() -> Who {
    Who { scopes: Arc::new(ScopeSet::admin()), admin: true }
}

/// Someone who may change dashboards (and the picture library), but isn't an admin.
fn editor() -> Who {
    let s = ScopeSet::parse_all(&["dashboards:read", "dashboards:write", "states:read:*"]).unwrap();
    Who { scopes: Arc::new(s), admin: false }
}

fn who(scopes: &[&str]) -> Who {
    Who { scopes: Arc::new(ScopeSet::parse_all(scopes).unwrap()), admin: false }
}

fn wall(source: &str) -> Value {
    json!({"format": 1, "id": "wall", "title": "Wall", "sections": [{"id": "s", "cards": [
        {"id": "p", "type": "slideshow", "options": {"source": source, "interval": 30}},
    ]}]})
}

fn ids(list: &[Value]) -> Vec<&str> {
    list.iter().map(|v| v["id"].as_str().unwrap()).collect()
}

fn width_of(jpeg: &[u8]) -> u32 {
    runewatt_eink::render::decode_kept(jpeg).unwrap().width()
}

#[tokio::test]
async fn share_links_see_only_the_sources_their_dashboard_shows() {
    let h = home();
    let garden = h.sources.add(json!({"kind": "album", "name": "Garden"}), admin()).await.unwrap();
    assert_eq!(garden["id"], "garden");
    let attic = h.sources.add(json!({"kind": "album", "name": "Garden"}), admin()).await.unwrap();
    assert_eq!(attic["id"], "garden-2", "ids are unique");
    h.dash.save(&wall("garden"), &ScopeSet::admin()).unwrap();

    let share = ScopeSet::parse_all(&["dashboard:wall"]).unwrap();
    assert!(h.sources.may_read(&share, "garden"));
    for other in ["garden-2", LIBRARY, EINK] {
        assert!(!h.sources.may_read(&share, other), "{other}");
    }
    assert_eq!(ids(&h.sources.list(&Who { scopes: Arc::new(share), admin: false })), vec!["garden"]);
    // A share link for another dashboard sees nothing.
    let elsewhere = ScopeSet::parse_all(&["dashboard:kitchen"]).unwrap();
    assert!(!h.sources.may_read(&elsewhere, "garden"));

    // Whoever may read dashboards sees them all, as with dashboard pictures.
    let reader = who(&["dashboards:read"]);
    assert_eq!(ids(&h.sources.list(&reader)), vec![LIBRARY, EINK, "garden", "garden-2"]);
    // Tokens that can't read dashboards, and card tokens, see none.
    assert!(h.sources.list(&who(&["states:read:*"])).is_empty());
    let card = ScopeSet::parse_all(&["dashboards:read"]).unwrap().into_card();
    assert!(!h.sources.may_read(&card, "garden"));

    // Items are refused like the rest, and the token they hand out is for that source only.
    assert!(h.sources.items_for("garden-2", &who(&["dashboard:wall"]), "t1").is_err());
    let got = h.sources.items_for("garden", &who(&["dashboard:wall"]), "t1").unwrap();
    assert_eq!(got["path"], "/api/runewatt/pictures/garden/");
    let token = got["token"].as_str().unwrap();
    assert_eq!(h.sources.signer.verify(token, "garden").as_deref(), Some("t1"));
    assert!(h.sources.signer.verify(token, "garden-2").is_none());
}

#[tokio::test]
async fn albums_hold_library_pictures() {
    let h = home();
    let pond = h.dash.add_picture(&jpeg(1600, 1200), Some("Pond"), &ScopeSet::admin()).unwrap();
    let pond = pond["asset_id"].as_str().unwrap().to_owned();
    let roof = h.dash.add_picture(&jpeg(800, 600), Some("Roof"), &ScopeSet::admin()).unwrap();
    let roof = roof["asset_id"].as_str().unwrap().to_owned();

    // Editors make albums; unknown pictures are refused before anything is added.
    assert!(
        h.sources.add(json!({"kind": "album", "name": "X", "pictures": ["0".repeat(64)]}), editor()).await.is_err()
    );
    assert!(
        h.sources
            .add(json!({"kind": "album", "name": "X"}), who(&["dashboards:read", "dashboards:write"]))
            .await
            .is_err(),
        "needs the full view"
    );
    let a = h.sources.add(json!({"kind": "album", "name": "Garden", "pictures": [pond]}), editor()).await.unwrap();
    assert_eq!((a["kind"].as_str(), a["count"].as_u64()), (Some("album"), Some(1)));
    assert_eq!(h.sources.items(LIBRARY).unwrap().len(), 2);
    let items = h.sources.items("garden").unwrap();
    assert_eq!((items[0].id.as_str(), items[0].name.as_str()), (pond.as_str(), "Pond"));

    // Pictures are made at the width asked for, never bigger than they are.
    assert_eq!(width_of(&h.sources.image("garden", &pond, 400).unwrap()), 480);
    assert_eq!(width_of(&h.sources.image(LIBRARY, &roof, 4000).unwrap()), 800);
    assert!(h.sources.image("garden", &roof, 480).is_err(), "not in the album");

    let both = h
        .sources
        .update(json!({"source_id": "garden", "name": "Yard", "pictures": [pond, roof]}), editor())
        .await
        .unwrap();
    assert_eq!((both["name"].as_str(), both["count"].as_u64()), (Some("Yard"), Some(2)));

    // In use: said, and removed only when forced; the pictures leave the album, not the library.
    h.dash.save(&wall("garden"), &ScopeSet::admin()).unwrap();
    let tried = h.sources.remove("garden", false, &editor()).unwrap();
    assert_eq!((tried["removed"].as_bool(), tried["used_by"][0]["id"].as_str()), (Some(false), Some("wall")));
    assert!(h.sources.remove("garden", true, &editor()).unwrap()["removed"].as_bool().unwrap());
    assert!(h.dash.pictures().list().iter().all(|p| p.albums.is_empty()));
    assert_eq!(h.sources.items(LIBRARY).unwrap().len(), 2);
    assert!(h.sources.remove(LIBRARY, true, &admin()).is_err(), "built in");
}

#[tokio::test]
async fn folders_are_admin_only_and_stay_under_their_roots() {
    let outside = tempfile::tempdir().unwrap();
    std::fs::write(outside.path().join("far.jpg"), jpeg(64, 48)).unwrap();
    let h = home();
    let trip = h.config.join(PICTURES_DIR).join("trip");
    std::fs::create_dir_all(&trip).unwrap();
    std::fs::write(trip.join("beach.jpg"), jpeg(1200, 900)).unwrap();
    std::fs::write(trip.join("notes.txt"), b"not a picture").unwrap();

    assert!(h.sources.add(json!({"kind": "folder", "name": "Trip", "path": "trip"}), editor()).await.is_err());
    let out = outside.path().to_string_lossy().into_owned();
    let e = h.sources.add(json!({"kind": "folder", "name": "Far", "path": out}), admin()).await.unwrap_err();
    assert!(e.message.contains("Pictures"), "{}", e.message);
    assert!(h.sources.add(json!({"kind": "folder", "name": "Up", "path": "../.storage"}), admin()).await.is_err());

    let t = h.sources.add(json!({"kind": "folder", "name": "Trip", "path": "trip"}), admin()).await.unwrap();
    assert_eq!((t["count"].as_u64(), t["error"].as_str()), (Some(1), None));
    assert!(t["path"].as_str().unwrap().ends_with("trip"), "admins see where: {t}");
    let seen = h.sources.list(&editor());
    let seen = seen.iter().find(|v| v["id"] == "trip").unwrap();
    assert!(seen.get("path").is_none(), "others don't: {seen}");
    let item = h.sources.items("trip").unwrap().remove(0);
    assert_eq!(item.name, "beach");
    assert_eq!(width_of(&h.sources.image("trip", &item.id, 960).unwrap()), 960);
    assert!(h.sources.image("trip", "0123456789abcdef", 960).is_err());

    // A file added later shows up when it's walked again.
    std::fs::write(trip.join("dune.png"), jpeg(10, 10)).unwrap();
    assert_eq!(h.sources.rescan("trip", &admin()).await.unwrap()["count"], 2);
    assert!(h.sources.rescan("trip", &editor()).await.is_err());
    // A folder that goes says so, and shows nothing.
    std::fs::remove_dir_all(&trip).unwrap();
    let gone = h.sources.rescan("trip", &admin()).await.unwrap();
    assert_eq!(gone["count"], 0);
    assert!(gone["error"].is_string());

    // More roots come from the setting (or RUNEWATT_PICTURE_FOLDERS).
    let h = home_with(vec![outside.path().to_path_buf()]);
    let far = h.sources.add(json!({"kind": "folder", "name": "Far", "path": out}), admin()).await.unwrap();
    assert_eq!(far["count"], 1);
}

#[tokio::test]
async fn addresses_are_fetched_and_made_afresh() {
    let h = home();
    let at = serve("HTTP/1.1 200 OK\r\nContent-Type: image/jpeg", jpeg(3000, 1500)).await;
    let url = format!("http://{at}/snap.jpg");
    assert!(h.sources.add(json!({"kind": "url", "name": "Cam", "url": url}), editor()).await.is_err(), "admins only");
    assert!(
        h.sources.add(json!({"kind": "url", "name": "Cam", "url": url, "every_minutes": 0}), admin()).await.is_err()
    );
    assert!(h.sources.add(json!({"kind": "url", "name": "Cam", "url": "file:///etc/passwd"}), admin()).await.is_err());
    let cam =
        h.sources.add(json!({"kind": "url", "name": "Cam", "url": url, "every_minutes": 5}), admin()).await.unwrap();
    assert_eq!((cam["count"].as_u64(), cam["every_minutes"].as_u64()), (Some(1), Some(5)));
    let item = h.sources.items("cam").unwrap().remove(0);
    assert_eq!(width_of(&h.sources.image("cam", &item.id, 2048).unwrap()), 2048);
    let seen = h.sources.list(&editor());
    assert!(seen.iter().find(|v| v["id"] == "cam").unwrap().get("url").is_none());

    // An answer that isn't a picture keeps the last one, and says why.
    let html = serve("HTTP/1.1 200 OK\r\nContent-Type: text/html", b"<html>".to_vec()).await;
    let changed =
        h.sources.update(json!({"source_id": "cam", "url": format!("http://{html}/")}), admin()).await.unwrap();
    assert!(changed["error"].is_string(), "{changed}");
}

#[tokio::test]
async fn eink_photos_are_a_source_and_frames_can_show_any() {
    let h = home();
    h.frames.add_photo("Lake", &jpeg(640, 480)).unwrap();
    let items = h.sources.items(EINK).unwrap();
    assert_eq!(items[0].name, "Lake");
    assert_eq!(width_of(&h.sources.image(EINK, &items[0].id, 480).unwrap()), 480);
    // The frames ask the sources through the feed.
    assert_eq!(h.sources.picture_ids(EINK).unwrap(), vec![items[0].id.clone()]);
    assert!(h.sources.picture_ids("nope").is_none());
    assert!(h.sources.remove(EINK, true, &admin()).is_err(), "built in");
}

#[test]
fn sources_are_kept() {
    let tmp = tempfile::tempdir().unwrap();
    let s = PictureSources::load(Some(tmp.path()), Box::new(Vec::new));
    let mut saved = Saved::default();
    saved.sources.push(Source {
        id: "cam".into(),
        name: "Cam".into(),
        kind: Kind::Url { url: "http://cam.local/x.jpg".into(), every_minutes: 3 },
        created: "2026-12-14T00:00:00Z".into(),
    });
    s.persist(saved).unwrap();
    assert!(tmp.path().join(PICTURES_DIR).is_dir(), "the pictures folder is made");
    let again = PictureSources::load(Some(tmp.path()), Box::new(Vec::new));
    assert_eq!(again.find("cam").unwrap().kind, Kind::Url { url: "http://cam.local/x.jpg".into(), every_minutes: 3 });
    let raw = std::fs::read_to_string(tmp.path().join(".storage").join(STORE_KEY)).unwrap();
    assert!(raw.contains("\"kind\": \"url\""), "{raw}");
}
