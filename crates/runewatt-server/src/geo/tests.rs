//! Against a stand-in for Nominatim and the tile server on loopback: nothing here reaches the
//! internet.

use super::*;
use axum::extract::{Path as UrlPath, RawQuery, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::IntoResponse;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

#[derive(Default)]
struct Fake {
    /// Each request: its path, query and User-Agent.
    seen: Mutex<Vec<(String, String, String)>>,
    /// When each request came.
    at: Mutex<Vec<Instant>>,
    in_flight: AtomicUsize,
    most_in_flight: AtomicUsize,
    /// The tile server fails.
    broken: AtomicBool,
    /// The tile server says not to keep tiles.
    no_store: AtomicBool,
}

impl Fake {
    fn note(&self, path: String, query: Option<String>, h: &HeaderMap) {
        let ua = h.get(header::USER_AGENT).and_then(|v| v.to_str().ok()).unwrap_or_default().to_owned();
        self.seen.lock().push((path, query.unwrap_or_default(), ua));
        self.at.lock().push(Instant::now());
    }
    fn hits(&self) -> usize {
        self.seen.lock().len()
    }
}

const PNG: &[u8] = b"\x89PNG\r\n\x1a\nfake tile";

async fn serve() -> (Arc<Fake>, String) {
    let fake = Arc::new(Fake::default());
    let app = axum::Router::new()
        .route(
            "/search",
            axum::routing::get(|State(f): State<Arc<Fake>>, RawQuery(q): RawQuery, h: HeaderMap| async move {
                f.note("/search".into(), q, &h);
                axum::Json(json!([
                    {"lat": "51.5007", "lon": "-0.1246", "name": "Big Ben", "addresstype": "tourism",
                     "display_name": "Big Ben, Bridge Street, Westminster, London, SW1A 0AA, United Kingdom"},
                    {"lat": "1000", "lon": "0", "name": "Off the map", "display_name": "Nowhere"},
                    {"lat": "52.37", "lon": "4.89", "name": "", "type": "house",
                     "display_name": "12, Damrak, Amsterdam, Netherlands"}
                ]))
            }),
        )
        .route(
            "/reverse",
            axum::routing::get(|State(f): State<Arc<Fake>>, RawQuery(q): RawQuery, h: HeaderMap| async move {
                let sea = q.as_deref().is_some_and(|q| q.contains("lat=0&"));
                f.note("/reverse".into(), q, &h);
                if sea {
                    return axum::Json(json!({"error": "Unable to geocode"}));
                }
                axum::Json(json!({"lat": "41.8781", "lon": "-87.6298", "name": "", "addresstype": "road",
                    "display_name": "West Jackson Boulevard, Chicago, Illinois, United States"}))
            }),
        )
        .route(
            "/tiles/{z}/{x}/{y}",
            axum::routing::get(
                |State(f): State<Arc<Fake>>, UrlPath(p): UrlPath<(String, String, String)>, h: HeaderMap| async move {
                    f.note(format!("/tiles/{}/{}/{}", p.0, p.1, p.2), None, &h);
                    let now = f.in_flight.fetch_add(1, Ordering::SeqCst) + 1;
                    f.most_in_flight.fetch_max(now, Ordering::SeqCst);
                    tokio::time::sleep(Duration::from_millis(30)).await;
                    f.in_flight.fetch_sub(1, Ordering::SeqCst);
                    if f.broken.load(Ordering::SeqCst) {
                        return StatusCode::SERVICE_UNAVAILABLE.into_response();
                    }
                    if h.get(header::IF_NONE_MATCH).is_some_and(|v| v == "\"v1\"") {
                        return (StatusCode::NOT_MODIFIED, [(header::CACHE_CONTROL, "max-age=600")]).into_response();
                    }
                    let cc = if f.no_store.load(Ordering::SeqCst) { "no-store" } else { "max-age=600" };
                    ([(header::CACHE_CONTROL, cc), (header::ETAG, "\"v1\""), (header::CONTENT_TYPE, "image/png")], PNG)
                        .into_response()
                },
            ),
        )
        .with_state(fake.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (fake, format!("http://{addr}"))
}

fn geo(base: &str, dir: Option<&std::path::Path>, on: Arc<AtomicBool>) -> Arc<Geo> {
    let opts = GeoOptions {
        nominatim: base.to_owned(),
        tiles: format!("{base}/tiles/{{z}}/{{x}}/{{y}}"),
        tile_dir: dir.map(tiles::cache_dir),
        lookup_every: Duration::from_millis(200),
        ..GeoOptions::default()
    };
    Geo::new(opts, Arc::new(move || on.load(Ordering::SeqCst)))
}

#[tokio::test]
async fn searches_politely_and_remembers_answers() {
    let (fake, base) = serve().await;
    let g = geo(&base, None, Arc::new(AtomicBool::new(true)));
    let found = g.search("  big   ben ", Some(50), Some("en-GB")).await.unwrap();
    assert_eq!(
        found,
        json!([
            {"name": "Big Ben", "detail": "Big Ben, Bridge Street, Westminster, London, SW1A 0AA, United Kingdom",
             "lat": 51.5007, "lon": -0.1246, "kind": "tourism"},
            {"name": "12", "detail": "12, Damrak, Amsterdam, Netherlands", "lat": 52.37, "lon": 4.89, "kind": "house"}
        ])
    );
    let (path, query, ua) = fake.seen.lock()[0].clone();
    assert_eq!(path, "/search");
    let q: HashMap<String, String> = serde_urlencoded::from_str(&query).unwrap();
    assert_eq!(q["format"], "jsonv2");
    assert_eq!(q["q"], "big ben");
    assert_eq!(q["limit"], "10", "capped");
    assert_eq!(q["addressdetails"], "1");
    assert_eq!(q["accept-language"], "en-GB");
    assert_eq!(ua, USER_AGENT);
    assert!(ua.starts_with("Runewatt/") && ua.ends_with("(+https://github.com/Runewatt/Runewatt)"));

    // The same search again (spacing and case aside) is answered from memory.
    g.search("Big Ben", Some(10), Some("en-GB")).await.unwrap();
    assert_eq!(fake.hits(), 1);

    // Too short, or a language tag that isn't one: refused, or left out.
    assert!(matches!(g.search("ab", None, None).await, Err(GeoError::Invalid(_))));
    g.search("damrak", None, Some("en\r\nX-Evil: 1")).await.unwrap();
    let (_, query, _) = fake.seen.lock()[1].clone();
    assert!(!query.contains("accept-language"), "{query}");
    assert_eq!(fake.hits(), 2);
}

#[tokio::test]
async fn reverse_finds_the_address_or_nothing() {
    let (fake, base) = serve().await;
    let g = geo(&base, None, Arc::new(AtomicBool::new(true)));
    let here = g.reverse(41.878113, -87.629799, None).await.unwrap();
    assert_eq!(here["name"], "West Jackson Boulevard");
    assert_eq!(here["kind"], "road");
    // Within a meter it's the same question.
    g.reverse(41.878112, -87.629801, None).await.unwrap();
    assert_eq!(fake.hits(), 1);
    assert_eq!(g.reverse(0.0, 0.0, None).await.unwrap(), Value::Null);
    assert!(matches!(g.reverse(91.0, 0.0, None).await, Err(GeoError::Invalid(_))));
}

#[tokio::test]
async fn lookups_go_one_at_a_time_and_too_many_are_turned_away() {
    let (fake, base) = serve().await;
    let g = geo(&base, None, Arc::new(AtomicBool::new(true)));
    // Every 200 ms here (a second for the real thing), with at most three intervals' wait.
    let runs: Vec<_> = (0..6)
        .map(|i| {
            let g = g.clone();
            tokio::spawn(async move { g.search(&format!("street {i}"), None, None).await })
        })
        .collect();
    let mut busy = 0;
    for r in runs {
        match r.await.unwrap() {
            Ok(_) => {}
            Err(GeoError::Busy) => busy += 1,
            Err(e) => panic!("{e:?}"),
        }
    }
    assert_eq!((fake.hits(), busy), (4, 2));
    let mut at = fake.at.lock().clone();
    at.sort();
    for w in at.windows(2) {
        assert!(w[1] - w[0] >= Duration::from_millis(150), "{:?}", w[1] - w[0]);
    }
}

#[tokio::test]
async fn nothing_is_looked_up_while_the_setting_is_off() {
    let (fake, base) = serve().await;
    let dir = tempfile::tempdir().unwrap();
    let on = Arc::new(AtomicBool::new(false));
    let g = geo(&base, Some(dir.path()), on.clone());
    let t = Tile { z: 1, x: 1, y: 0 };
    assert_eq!(g.search("big ben", None, None).await, Err(GeoError::Off));
    assert_eq!(g.reverse(1.0, 2.0, None).await, Err(GeoError::Off));
    assert!(matches!(g.tile(t).await, Err(GeoError::Off)));
    assert_eq!(fake.hits(), 0);
    let e: WsError = GeoError::Off.into();
    assert_eq!(e.translation.unwrap().0, "lp.online_off");

    // Turned on, it applies at once; turned off again, even a kept tile isn't served.
    on.store(true, Ordering::SeqCst);
    assert!(g.tile(t).await.is_ok());
    assert!(g.search("big ben", None, None).await.is_ok());
    on.store(false, Ordering::SeqCst);
    assert!(matches!(g.tile(t).await, Err(GeoError::Off)));
    assert_eq!(g.search("big ben", None, None).await, Err(GeoError::Off));
}

#[tokio::test]
async fn tiles_are_kept_by_their_headers_and_fetched_two_at_a_time() {
    let (fake, base) = serve().await;
    let dir = tempfile::tempdir().unwrap();
    let g = geo(&base, Some(dir.path()), Arc::new(AtomicBool::new(true)));
    let t = Tile { z: 12, x: 2104, y: 1346 };
    let first = g.tile(t).await.unwrap();
    assert_eq!(first.png, PNG);
    assert!(first.max_age() > 500 && first.max_age() <= 600);
    assert_eq!(fake.seen.lock()[0].0, "/tiles/12/2104/1346");
    assert_eq!(fake.seen.lock()[0].2, USER_AGENT);
    assert!(dir.path().join(tiles::DIR).join("12-2104-1346.tile").exists());
    // Fresh: from the cache, even with the tile server down.
    fake.broken.store(true, Ordering::SeqCst);
    assert_eq!(g.tile(t).await.unwrap().png, PNG);
    assert_eq!(fake.hits(), 1);
    // Nothing kept and the server down: an error, not a picture.
    assert!(matches!(g.tile(Tile { z: 3, x: 1, y: 1 }).await, Err(GeoError::Unreachable(_))));
    fake.broken.store(false, Ordering::SeqCst);

    // A tile the server says not to keep isn't kept.
    fake.no_store.store(true, Ordering::SeqCst);
    g.tile(Tile { z: 3, x: 2, y: 2 }).await.unwrap();
    assert!(!dir.path().join(tiles::DIR).join("3-2-2.tile").exists());
    fake.no_store.store(false, Ordering::SeqCst);

    // A screenful at once still reaches the tile server two at a time.
    let runs: Vec<_> = (0..8)
        .map(|x| {
            let g = g.clone();
            tokio::spawn(async move { g.tile(Tile { z: 5, x, y: 3 }).await })
        })
        .collect();
    for r in runs {
        r.await.unwrap().unwrap();
    }
    assert_eq!(fake.most_in_flight.load(Ordering::SeqCst), tiles::CONNECTIONS);
}

#[tokio::test]
async fn a_stale_tile_is_checked_with_its_etag_and_served_when_the_server_is_down() {
    let (fake, base) = serve().await;
    let dir = tempfile::tempdir().unwrap();
    let g = geo(&base, Some(dir.path()), Arc::new(AtomicBool::new(true)));
    let t = Tile { z: 4, x: 3, y: 2 };
    let stale = tiles::Kept { png: PNG.to_vec(), expires: 1, etag: Some("\"v1\"".into()), last_modified: None };
    g.tiles.cache().put(t, &stale);
    // Asked again with its ETag: 304, kept for longer.
    let k = g.tile(t).await.unwrap();
    assert!(k.max_age() > 500);
    assert_eq!(fake.hits(), 1);
    assert!(g.tiles.cache().get(t).unwrap().max_age() > 500);
    // Gone stale again with the server down: the old one is better than none.
    g.tiles.cache().put(t, &stale);
    fake.broken.store(true, Ordering::SeqCst);
    assert_eq!(g.tile(t).await.unwrap().png, PNG);
}

#[test]
fn places_need_a_point_on_earth_and_a_name() {
    assert_eq!(place(&json!({"lat": "1", "lon": "2", "display_name": "A, B"})).unwrap()["name"], "A");
    assert_eq!(place(&json!({"lat": 1.5, "lon": 2, "name": "X"})).unwrap()["kind"], "place");
    assert!(place(&json!({"lat": "1", "lon": "200", "name": "X"})).is_none());
    assert!(place(&json!({"lat": "1", "lon": "2"})).is_none());
    assert!(place(&json!({"lat": "north", "lon": "2", "name": "X"})).is_none());
    assert_eq!(language(Some("pt-BR")).as_deref(), Some("pt-BR"));
    assert_eq!(language(Some("zh-Hant")).as_deref(), Some("zh-Hant"));
    assert_eq!(language(Some("e")), None);
    assert_eq!(language(Some("en,de")), None);
}
