//! The skyline around the home, for the sky theme's hills: how high the land rises, in degrees
//! above the horizon, all the way around, out to [`REACH_KM`].
//!
//! The land comes from the public Terrain Tiles on AWS (elevation in PNG tiles, no account and
//! no key; the sources are listed at <https://github.com/tilezen/joerd/blob/master/docs/attribution.md>).
//! The tiles around the home are fetched once, [`CONNECTIONS`] at a time, the skyline worked out
//! from them, and only the skyline kept, in `<config>/skyline.json`: it's fetched again only
//! when the home moves. Like the street map, it needs Settings › Local network › Look up places
//! and maps online, and the request says nothing about the home but which tiles it wants (each
//! about 30 km across).
//!
//! The skyline has three layers, as the sky draws its hills: the far land ([`BANDS_KM`] 0), the
//! middle and the near. Each holds the highest angle the land in that band of distance reaches
//! at each half degree of compass bearing, seen from [`EYE_M`] above the ground at the home,
//! with the earth's curve and the usual bending of light near the ground taken off.

use super::{Enabled, GeoError, read_capped};
use runewatt_api::ext::{WsCommandSpec, WsExtension, WsFuture, WsRequest};
use runewatt_api::scope::Need;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Semaphore;
use tokio::time::Instant;

/// Terrain Tiles in the Terrarium encoding: height in meters = R * 256 + G + B / 256 - 32768.
pub const SOURCE: &str = "https://elevation-tiles-prod.s3.amazonaws.com/terrarium/{z}/{x}/{y}.png";
/// About 150 m a pixel at the equator, 110 m at mid-latitudes: plenty for hills 1 km away and more.
const ZOOM: u8 = 10;
/// How far out the land is looked at.
pub const REACH_KM: f64 = 80.0;
/// The distances (km) of the far, middle and near layers.
pub const BANDS_KM: [(f64, f64); 3] = [(25.0, REACH_KM), (6.0, 25.0), (0.8, 6.0)];
/// Bearings, every half degree.
pub const STEPS: usize = 720;
/// The eye's height over the ground at the home (a window, a little over the nearest roofs).
pub const EYE_M: f64 = 10.0;
const EARTH_KM: f64 = 6371.0;
/// Light bends down a little near the ground, so the land far off looks a little higher.
const REFRACTION: f64 = 0.13;
/// The lowest angle kept: the land below the horizon is the ground anyway.
const FLOOR_DEG: f64 = -3.0;
/// Tiles fetched at once, and the most fetched for one skyline (near the poles more are needed).
pub const CONNECTIONS: usize = 4;
const MAX_TILES: usize = 160;
const MAX_TILE_BYTES: usize = 1 << 20;
/// After a failure, the same home isn't tried again for this long.
const RETRY_AFTER: Duration = Duration::from_secs(10 * 60);
/// The home is the same place within about 100 m.
const SAME_PLACE: f64 = 1e-3;

/// Where the home is (`None` while it isn't set), read at each request.
pub type Home = Arc<dyn Fn() -> Option<(f64, f64)> + Send + Sync>;

/// The skyline: for each layer (far, middle, near), the land's height in degrees above the
/// horizon at bearings 0, 0.5, 1 … 359.5 (from north, toward east).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Skyline {
    pub lat: f64,
    pub lon: f64,
    /// Degrees between bearings.
    pub step: f64,
    pub layers: [Vec<f32>; 3],
}

impl Skyline {
    fn is_at(&self, lat: f64, lon: f64) -> bool {
        (self.lat - lat).abs() < SAME_PLACE && (self.lon - lon).abs() < SAME_PLACE
    }

    fn valid(&self) -> bool {
        self.step > 0.0 && self.layers.iter().all(|l| l.len() == STEPS && l.iter().all(|v| v.is_finite()))
    }
}

#[derive(Default)]
struct State {
    kept: Option<Skyline>,
    failed: Option<(Instant, f64, f64)>,
}

pub struct Horizon {
    source: String,
    enabled: Enabled,
    home: Home,
    file: Option<PathBuf>,
    client: reqwest::Client,
    /// Held while a skyline is found: everyone else waits for it rather than fetching too.
    state: tokio::sync::Mutex<State>,
}

impl Horizon {
    pub fn new(
        source: String,
        enabled: Enabled,
        home: Home,
        file: Option<PathBuf>,
        client: reqwest::Client,
    ) -> Arc<Self> {
        Arc::new(Self { source, enabled, home, file, client, state: Default::default() })
    }

    /// The skyline around the home, or `None` while the home's location isn't set.
    pub async fn skyline(&self) -> Result<Option<Skyline>, GeoError> {
        if !(self.enabled)() {
            return Err(GeoError::Off);
        }
        let Some((lat, lon)) =
            (self.home)().filter(|(lat, lon)| lat.is_finite() && lon.is_finite() && (*lat != 0.0 || *lon != 0.0))
        else {
            return Ok(None);
        };
        if lat.abs() > 84.0 {
            return Err(GeoError::Invalid("there's no elevation map that close to the pole".into()));
        }
        let mut st = self.state.lock().await;
        if let Some(s) = st.kept.as_ref().filter(|s| s.is_at(lat, lon)) {
            return Ok(Some(s.clone()));
        }
        if let Some(s) = self.read_file().filter(|s| s.is_at(lat, lon)) {
            st.kept = Some(s.clone());
            return Ok(Some(s));
        }
        if let Some((at, flat, flon)) = st.failed
            && at.elapsed() < RETRY_AFTER
            && (flat - lat).abs() < SAME_PLACE
            && (flon - lon).abs() < SAME_PLACE
        {
            return Err(GeoError::Unreachable(
                "the elevation map couldn't be read a moment ago; try again later".into(),
            ));
        }
        match self.find(lat, lon).await {
            Ok(s) => {
                self.write_file(&s);
                st.kept = Some(s.clone());
                st.failed = None;
                Ok(Some(s))
            }
            Err(e) => {
                st.failed = Some((Instant::now(), lat, lon));
                Err(e)
            }
        }
    }

    fn read_file(&self) -> Option<Skyline> {
        let bytes = std::fs::read(self.file.as_ref()?).ok()?;
        serde_json::from_slice::<Skyline>(&bytes).ok().filter(Skyline::valid)
    }

    fn write_file(&self, s: &Skyline) {
        let Some(path) = &self.file else { return };
        let Ok(bytes) = serde_json::to_vec(s) else { return };
        let tmp = path.with_extension("json.tmp");
        if std::fs::write(&tmp, bytes).and_then(|()| std::fs::rename(&tmp, path)).is_err() {
            let _ = std::fs::remove_file(&tmp);
            tracing::warn!("couldn't keep the skyline in {}", path.display());
        }
    }

    async fn find(&self, lat: f64, lon: f64) -> Result<Skyline, GeoError> {
        let wanted = tiles_around(lat, lon);
        if wanted.len() > MAX_TILES {
            return Err(GeoError::Invalid("the home is too near a pole for the elevation map".into()));
        }
        let gate = Arc::new(Semaphore::new(CONNECTIONS));
        let mut jobs = tokio::task::JoinSet::new();
        for (x, y) in wanted {
            let (client, url, gate) = (self.client.clone(), tile_url(&self.source, ZOOM, x, y), gate.clone());
            jobs.spawn(async move {
                let _turn = gate.acquire_owned().await;
                (x, y, fetch(&client, &url).await)
            });
        }
        let mut grid = Grid::default();
        while let Some(done) = jobs.join_next().await {
            let (x, y, got) = done.map_err(|e| GeoError::Unreachable(e.to_string()))?;
            if let Some(heights) = got? {
                grid.tiles.insert((x, y), heights);
            }
        }
        tokio::task::spawn_blocking(move || skyline(&grid, lat, lon))
            .await
            .map_err(|e| GeoError::Unreachable(e.to_string()))
    }
}

/// `runewatt/geo/skyline`: the skyline around the home, for anyone signed in (the sky theme
/// draws it for everyone). It takes no place: only the home's is ever looked up.
pub struct SkylineExt(pub Arc<Horizon>);

impl WsExtension for SkylineExt {
    fn commands(&self) -> Vec<WsCommandSpec> {
        let layer = json!({"type": "array", "items": {"type": "number"}, "minItems": STEPS, "maxItems": STEPS});
        vec![
            WsCommandSpec::new(
                "runewatt/geo/skyline",
                Need::Authenticated,
                "How high the land around the home rises, in degrees, every half degree of bearing (far, middle and near land), from public elevation maps; null while the home's location isn't set",
            )
            .result(json!({"oneOf": [{"type": "null"}, {"type": "object", "properties": {
                "lat": {"type": "number"}, "lon": {"type": "number"}, "step": {"type": "number"},
                "layers": {"type": "array", "items": layer, "minItems": 3, "maxItems": 3}}}]})),
        ]
    }

    fn command(&self, ty: &str, _req: WsRequest) -> Option<WsFuture> {
        let me = self.0.clone();
        Some(match ty {
            "runewatt/geo/skyline" => {
                Box::pin(async move { Ok(serde_json::to_value(me.skyline().await?).unwrap_or_default()) })
            }
            _ => return None,
        })
    }
}

fn tile_url(source: &str, z: u8, x: u32, y: u32) -> String {
    source.replace("{z}", &z.to_string()).replace("{x}", &x.to_string()).replace("{y}", &y.to_string())
}

/// One tile's heights, or `None` where there's no tile (open sea).
async fn fetch(client: &reqwest::Client, url: &str) -> Result<Option<Vec<f32>>, GeoError> {
    let resp = client.get(url).send().await.map_err(|e| GeoError::Unreachable(e.without_url().to_string()))?;
    let status = resp.status();
    if status == reqwest::StatusCode::NOT_FOUND || status == reqwest::StatusCode::FORBIDDEN {
        return Ok(None);
    }
    if !status.is_success() {
        return Err(GeoError::Unreachable(format!("the elevation map answered {status}")));
    }
    let bytes = read_capped(resp, MAX_TILE_BYTES).await?;
    decode(&bytes).map(Some).ok_or_else(|| GeoError::Unreachable("an elevation tile couldn't be read".into()))
}

/// A Terrarium tile's heights in meters, row by row.
pub fn decode(png: &[u8]) -> Option<Vec<f32>> {
    let img = image::load_from_memory_with_format(png, image::ImageFormat::Png).ok()?.to_rgb8();
    if img.width() != 256 || img.height() != 256 {
        return None;
    }
    Some(img.pixels().map(|p| f32::from(p[0]) * 256.0 + f32::from(p[1]) + f32::from(p[2]) / 256.0 - 32768.0).collect())
}

/// Where a point is on the Web Mercator grid at [`ZOOM`], in pixels.
fn pixel(lat: f64, lon: f64) -> (f64, f64) {
    let n = f64::from(1u32 << ZOOM) * 256.0;
    let phi = lat.to_radians();
    ((lon + 180.0) / 360.0 * n, (1.0 - (phi.tan() + 1.0 / phi.cos()).ln() / std::f64::consts::PI) / 2.0 * n)
}

/// The tiles within [`REACH_KM`] of a point, and a little more.
fn tiles_around(lat: f64, lon: f64) -> Vec<(u32, u32)> {
    let dlat = (REACH_KM + 2.0) / 111.2;
    let dlon = (REACH_KM + 2.0) / (111.2 * lat.to_radians().cos().max(0.05));
    let side = 1i64 << ZOOM;
    let (x0, y0) = pixel((lat + dlat).min(85.0), lon - dlon);
    let (x1, y1) = pixel((lat - dlat).max(-85.0), lon + dlon);
    let (ty0, ty1) = ((y0 / 256.0).floor() as i64, (y1 / 256.0).floor() as i64);
    let (tx0, tx1) = ((x0 / 256.0).floor() as i64, (x1 / 256.0).floor() as i64);
    let mut out = Vec::new();
    for ty in ty0.max(0)..=ty1.min(side - 1) {
        for tx in tx0..=tx1 {
            // Across the antimeridian the grid wraps.
            out.push((tx.rem_euclid(side) as u32, ty as u32));
        }
    }
    out.sort_unstable();
    out.dedup();
    out
}

/// The heights fetched, by tile.
#[derive(Default)]
pub struct Grid {
    tiles: HashMap<(u32, u32), Vec<f32>>,
}

impl Grid {
    pub fn insert(&mut self, x: u32, y: u32, heights: Vec<f32>) {
        self.tiles.insert((x, y), heights);
    }

    fn at_pixel(&self, px: i64, py: i64) -> f32 {
        let side = 1i64 << ZOOM;
        let (tx, ty) = (px.div_euclid(256).rem_euclid(side), py.div_euclid(256));
        let Some(t) = self.tiles.get(&(tx as u32, ty as u32)) else { return 0.0 };
        let (ix, iy) = (px.rem_euclid(256) as usize, py.rem_euclid(256) as usize);
        // The sea's floor is no part of the skyline.
        t[iy * 256 + ix].max(0.0)
    }

    /// The height in meters at a point, between the four nearest pixels.
    fn height(&self, lat: f64, lon: f64) -> f64 {
        let (x, y) = pixel(lat, lon);
        let (x, y) = (x - 0.5, y - 0.5);
        let (fx, fy) = (x.floor(), y.floor());
        let (ax, ay) = (x - fx, y - fy);
        let (ix, iy) = (fx as i64, fy as i64);
        let h = |dx, dy| f64::from(self.at_pixel(ix + dx, iy + dy));
        let top = h(0, 0) * (1.0 - ax) + h(1, 0) * ax;
        let bottom = h(0, 1) * (1.0 - ax) + h(1, 1) * ax;
        top * (1.0 - ay) + bottom * ay
    }
}

/// The skyline seen from `lat`, `lon`, from the heights in `grid`.
pub fn skyline(grid: &Grid, lat: f64, lon: f64) -> Skyline {
    let eye = grid.height(lat, lon) + EYE_M;
    let (phi1, lam1) = (lat.to_radians(), lon.to_radians());
    // Distances out: closer together near the home, where a little ground is a big angle.
    let mut dists = Vec::new();
    let mut d = BANDS_KM[2].0;
    while d <= REACH_KM {
        dists.push(d);
        d += (d * 0.01).max(0.05);
    }
    let per_bearing: Vec<[f32; 3]> = (0..STEPS)
        .map(|step| {
            let theta = (step as f64 * 360.0 / STEPS as f64).to_radians();
            let mut best = [FLOOR_DEG as f32; 3];
            for &d in &dists {
                let delta = d / EARTH_KM;
                let phi2 = (phi1.sin() * delta.cos() + phi1.cos() * delta.sin() * theta.cos()).asin();
                let lam2 = lam1 + (theta.sin() * delta.sin() * phi1.cos()).atan2(delta.cos() - phi1.sin() * phi2.sin());
                let lon2 = (lam2.to_degrees() + 540.0).rem_euclid(360.0) - 180.0;
                let drop = d * d / (2.0 * EARTH_KM) * (1.0 - REFRACTION) * 1000.0;
                let rise = grid.height(phi2.to_degrees(), lon2) - eye - drop;
                let angle = (rise / (d * 1000.0)).atan().to_degrees() as f32;
                for (b, (near, far)) in best.iter_mut().zip(BANDS_KM) {
                    if d >= near && d < far {
                        *b = b.max(angle);
                    }
                }
            }
            best
        })
        .collect();
    let layers = std::array::from_fn(|l| per_bearing.iter().map(|b| (b[l] * 100.0).round() / 100.0).collect());
    Skyline { lat, lon, step: 360.0 / STEPS as f64, layers }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The tiles around a point, all at `ground` meters, with a `peak` meters high
    /// square of land `km` away due south.
    fn world(lat: f64, lon: f64, ground: f32, peak: Option<(f64, f32)>) -> Grid {
        let mut g = Grid::default();
        for (x, y) in tiles_around(lat, lon) {
            g.insert(x, y, vec![ground; 256 * 256]);
        }
        if let Some((km, h)) = peak {
            let (px, py) = pixel(lat - km / 111.2, lon);
            for dy in -3..=3 {
                for dx in -3..=3 {
                    let (gx, gy) = (px as i64 + dx, py as i64 + dy);
                    let t = g.tiles.get_mut(&((gx / 256) as u32, (gy / 256) as u32)).unwrap();
                    t[(gy.rem_euclid(256) * 256 + gx.rem_euclid(256)) as usize] = h;
                }
            }
        }
        g
    }

    #[test]
    fn terrarium_pixels_are_meters() {
        let mut img = image::RgbImage::new(256, 256);
        img.put_pixel(0, 0, image::Rgb([128, 100, 128])); // 32768 + 100 + 0.5 - 32768
        img.put_pixel(1, 0, image::Rgb([127, 255, 0])); // -1
        let mut png = Vec::new();
        img.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        let h = decode(&png).unwrap();
        assert_eq!((h[0], h[1]), (100.5, -1.0));
        assert!(decode(b"not a picture").is_none());
    }

    #[test]
    fn the_tiles_around_a_home_are_a_few_dozen() {
        let n = tiles_around(45.0, 7.0).len();
        assert!((25..=64).contains(&n), "{n}");
        assert!(tiles_around(83.0, 0.0).len() > MAX_TILES);
        // Next to the antimeridian, tiles from both sides.
        let xs: Vec<u32> = tiles_around(-17.0, 179.9).iter().map(|t| t.0).collect();
        assert!(xs.contains(&0) && xs.contains(&1023));
    }

    #[test]
    fn flat_land_sinks_under_the_horizon_with_the_earth() {
        let s = skyline(&world(45.0, 7.0, 200.0, None), 45.0, 7.0);
        assert!(s.valid());
        for l in &s.layers {
            assert!(l.iter().all(|v| *v <= 0.0 && *v >= FLOOR_DEG as f32));
        }
        // Just under it: from 10 m up, the earth's curve hides about a tenth of a degree.
        assert!(
            s.layers.iter().all(|l| l.iter().all(|v| *v > -0.3)),
            "{:?}",
            s.layers.iter().map(|l| l[0]).collect::<Vec<_>>()
        );
    }

    #[test]
    fn a_mountain_to_the_south_stands_up_in_its_layer() {
        // 1500 m higher, 15 km south: about 5.7 degrees, in the middle layer, at bearing 180.
        let s = skyline(&world(45.0, 7.0, 200.0, Some((15.0, 1700.0))), 45.0, 7.0);
        let south = STEPS / 2;
        let a = s.layers[1][south];
        assert!((5.0..6.0).contains(&a), "{a}");
        assert!(s.layers[1][0] < 0.0, "nothing to the north");
        assert!(s.layers[0][south] < a && s.layers[2][south] < 0.0);
    }

    #[test]
    fn a_kept_skyline_must_be_whole() {
        let s = skyline(&world(10.0, 10.0, 0.0, None), 10.0, 10.0);
        assert!(s.is_at(10.0004, 9.9996) && !s.is_at(10.01, 10.0));
        let mut short = s.clone();
        short.layers[1].pop();
        assert!(!short.valid());
    }
}

