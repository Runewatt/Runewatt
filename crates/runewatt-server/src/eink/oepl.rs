//! OpenEPaperLink tags (docs/eink.md): electronic shelf labels running open firmware, kept
//! supplied by an access point on the home network. Runewatt asks the access point which tags it
//! knows, and pushes each added tag's picture to it whenever the picture changes: the next photo
//! once the refresh time has passed, or a dashboard whose readings changed. The access point
//! reduces the picture to the tag's inks and hands it over at the tag's next check-in.

use super::{Frame, Frames, Kind, Show, clean_name, invalid};
use runewatt_api::ext::WsError;
use runewatt_eink::oepl;
use runewatt_eink::render::{self, Palette};
use serde_json::{Value, json};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

/// How often the tags are looked after.
const TICK: Duration = Duration::from_secs(60);
const TIMEOUT: Duration = Duration::from_secs(15);
/// The most an access point's answer may be.
const MAX_ANSWER: usize = 1 << 20;

fn client() -> Result<reqwest::Client, String> {
    // Plain http, but reqwest wants a TLS provider before it builds a client.
    let _ = rustls::crypto::ring::default_provider().install_default();
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .no_proxy()
        .timeout(TIMEOUT)
        .user_agent(concat!("Runewatt/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|e| e.to_string())
}

async fn get_json(c: &reqwest::Client, url: &str) -> Result<Value, String> {
    let r = c.get(url).send().await.map_err(|e| format!("the access point didn't answer: {e}"))?;
    if !r.status().is_success() {
        return Err(format!("the access point answered {}", r.status()));
    }
    // Read as it comes, so an answer that never ends doesn't fill memory first.
    let mut r = r;
    let mut body = Vec::new();
    while let Some(chunk) = r.chunk().await.map_err(|e| format!("the access point's answer broke off: {e}"))? {
        if body.len() + chunk.len() > MAX_ANSWER {
            return Err("the access point's answer is too long".into());
        }
        body.extend_from_slice(&chunk);
    }
    serde_json::from_slice(&body).map_err(|_| "the access point's answer isn't JSON".into())
}

/// Every tag an access point knows, and the types they are.
async fn tags(
    c: &reqwest::Client,
    base: &str,
) -> Result<(Vec<oepl::Tag>, HashMap<u16, Option<oepl::TagType>>), String> {
    let mut tags = Vec::new();
    let mut pos = 0;
    for _ in 0..oepl::MAX_PAGES {
        let (page, next) = oepl::parse_tags(&get_json(c, &format!("{base}/get_db?pos={pos}")).await?);
        tags.extend(page);
        match next {
            Some(n) if n > pos => pos = n,
            _ => break,
        }
    }
    let mut types = HashMap::new();
    for hw in tags.iter().map(|t| t.hw_type).collect::<BTreeSet<_>>() {
        let t = get_json(c, &format!("{base}{}", oepl::tag_type_path(hw))).await.ok();
        types.insert(hw, t.as_ref().and_then(oepl::parse_tag_type));
    }
    Ok((tags, types))
}

async fn upload(c: &reqwest::Client, base: &str, mac: &str, jpeg: &[u8], dither: bool) -> Result<(), String> {
    let boundary = format!("runewatt{}", super::random_hex(12));
    let (content_type, body) = oepl::upload_body(mac, dither, jpeg, &boundary);
    let r = c
        .post(format!("{base}/imgupload"))
        .header(reqwest::header::CONTENT_TYPE, content_type)
        .body(body)
        .send()
        .await
        .map_err(|e| format!("the access point didn't answer: {e}"))?;
    if r.status().is_success() { Ok(()) } else { Err(format!("the access point answered {}", r.status())) }
}

/// The background job: looks after the tags every minute until Runewatt stops.
pub async fn run(frames: Arc<Frames>) {
    let c = match client() {
        Ok(c) => c,
        Err(e) => {
            tracing::warn!("OpenEPaperLink tags won't be updated: {e}");
            return;
        }
    };
    let mut pusher = Pusher::default();
    let mut tick = tokio::time::interval(TICK);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        tick.tick().await;
        pusher.tick(&frames, &c).await;
    }
}

#[derive(Default)]
struct Pusher {
    /// The picture each tag was last given (by its file name, which changes with the picture).
    pushed: HashMap<String, String>,
    /// Tags whose last push failed, so a dead access point is logged once, not every minute.
    failing: HashSet<String>,
}

impl Pusher {
    async fn tick(&mut self, frames: &Arc<Frames>, c: &reqwest::Client) {
        let tags: Vec<Frame> =
            frames.saved.lock().frames.iter().filter(|f| f.kind == Kind::Oepl && f.added).cloned().collect();
        let ids: HashSet<&str> = tags.iter().map(|f| f.id.as_str()).collect();
        self.pushed.retain(|id, _| ids.contains(id.as_str()));
        self.failing.retain(|id| ids.contains(id.as_str()));
        for f in &tags {
            let (Some(base), Some(mac)) = (&f.ap, &f.mac) else { continue };
            if let Ok(v) = get_json(c, &format!("{base}/get_db?mac={mac}")).await
                && let Some(t) = oepl::parse_tags(&v).0.into_iter().find(|t| &t.mac == mac)
            {
                frames.oepl_seen(&f.id, &t);
            }
            let Some((filename, jpeg, dither)) = frames.oepl_picture(&f.id).await else { continue };
            if self.pushed.get(&f.id) == Some(&filename) {
                continue;
            }
            match upload(c, base, mac, &jpeg, dither).await {
                Ok(()) => {
                    self.pushed.insert(f.id.clone(), filename);
                    if self.failing.remove(&f.id) {
                        tracing::info!(frame = %f.name, "OpenEPaperLink tag updated again");
                    }
                }
                Err(e) if self.failing.insert(f.id.clone()) => {
                    tracing::warn!(frame = %f.name, "couldn't update an OpenEPaperLink tag: {e}");
                }
                Err(e) => tracing::debug!(frame = %f.name, "couldn't update an OpenEPaperLink tag: {e}"),
            }
        }
    }
}

impl Frames {
    /// `runewatt/eink/oepl_tags`: what an access point knows, for the add list.
    pub async fn oepl_tags(&self, ap: &str) -> Result<Value, WsError> {
        let base = oepl::base_url(ap).ok_or_else(|| invalid("enter the access point's address, like 192.168.1.40"))?;
        let c = client().map_err(|e| WsError::new("unknown_error", e))?;
        let (tags, types) = tags(&c, &base).await.map_err(|e| WsError::new("unavailable", e))?;
        let added: HashSet<String> = self
            .saved
            .lock()
            .frames
            .iter()
            .filter(|f| f.kind == Kind::Oepl && f.ap.as_deref() == Some(&base))
            .filter_map(|f| f.mac.clone())
            .collect();
        let list: Vec<Value> = tags
            .iter()
            .map(|t| {
                let ty = types.get(&t.hw_type).cloned().flatten();
                json!({
                    "mac": t.mac,
                    "alias": t.alias,
                    "hw_type": t.hw_type,
                    "model": ty.as_ref().map(|t| t.name.clone()).filter(|n| !n.is_empty()),
                    "width": ty.as_ref().map(|t| t.width),
                    "height": ty.as_ref().map(|t| t.height),
                    "colors": ty.as_ref().map(|t| t.colors.clone()).unwrap_or_default(),
                    "battery": t.battery_mv.map(oepl::battery_percent),
                    "rssi": t.rssi,
                    "last_seen": t.last_seen.and_then(|s| chrono::DateTime::from_timestamp(s, 0)),
                    "added": added.contains(&t.mac),
                })
            })
            .collect();
        Ok(json!({"ap": base, "tags": list}))
    }

    /// Add an OpenEPaperLink tag; its picture goes to the access point within a minute.
    pub fn add_oepl(
        &self,
        ap: &str,
        mac: &str,
        name: &str,
        width: u32,
        height: u32,
        model: Option<&str>,
    ) -> Result<Value, WsError> {
        let base = oepl::base_url(ap).ok_or_else(|| invalid("enter the access point's address, like 192.168.1.40"))?;
        let mac = oepl::normalize_mac(mac).ok_or_else(|| invalid("a tag's MAC address is 12 or 16 hex digits"))?;
        let name = clean_name(if name.trim().is_empty() { "E-ink tag" } else { name })?;
        if !(16..=render::MAX_PANEL).contains(&width) || !(16..=render::MAX_PANEL).contains(&height) {
            return Err(invalid(format!("width and height are 16 to {} pixels", render::MAX_PANEL)));
        }
        let mut saved = self.saved.lock();
        if saved.frames.iter().filter(|f| f.added).count() >= super::MAX_FRAMES {
            return Err(invalid(format!("at most {} frames", super::MAX_FRAMES)));
        }
        if saved.frames.iter().any(|f| f.kind == Kind::Oepl && f.mac.as_deref() == Some(&mac)) {
            return Err(invalid("that tag is added already"));
        }
        let mut frame = Self::new_frame(Kind::Oepl, name, width, height, Palette::Color);
        frame.added = true;
        frame.ap = Some(base);
        frame.mac = Some(mac);
        frame.model =
            model.map(|m| m.trim().chars().take(super::MAX_NAME).collect()).filter(|m: &String| !m.is_empty());
        let view = frame.view(None);
        saved.frames.push(frame.clone());
        self.save(&saved);
        drop(saved);
        self.publish(&frame);
        Ok(view)
    }

    /// What the access point says about a tag: when it last checked in, its battery and signal.
    fn oepl_seen(&self, id: &str, t: &oepl::Tag) {
        let changed = {
            let mut saved = self.saved.lock();
            let Some(f) = saved.frames.iter_mut().find(|f| f.id == id) else { return };
            let before = (f.seen, f.battery_voltage, f.rssi);
            if let Some(s) = t.last_seen.and_then(|s| chrono::DateTime::from_timestamp(s, 0)) {
                f.seen = Some(s);
            }
            if let Some(mv) = t.battery_mv {
                f.battery_voltage = Some(mv as f32 / 1000.0);
            }
            if t.rssi.is_some() {
                f.rssi = t.rssi;
            }
            (before != (f.seen, f.battery_voltage, f.rssi)).then(|| f.clone())
        };
        if let Some(f) = changed {
            self.publish(&f);
        }
    }

    /// The picture a tag should have now: its file name, a JPEG of the tag's size, and whether
    /// the access point should dither it (photos) or map each pixel to the nearest ink (text).
    async fn oepl_picture(self: &Arc<Self>, id: &str) -> Option<(String, Vec<u8>, bool)> {
        let me = self.clone();
        let id = id.to_owned();
        tokio::task::spawn_blocking(move || {
            let (refresh, show) = {
                let saved = me.saved.lock();
                let f = saved.frames.iter().find(|f| f.id == id)?;
                (f.refresh_minutes, f.show)
            };
            let current = me.shown.lock().get(&id).cloned();
            let due = current.as_ref().is_none_or(|s| s.at.elapsed().as_secs() >= u64::from(refresh) * 60);
            let shown = if due { me.draw(&id, current.is_some() && show == Show::Photos)? } else { current? };
            // Photos come out as JPEG (full color, for the access point to dither); text screens
            // as PNG, crisp.
            let photo = shown.image.ext == "jpg";
            let jpeg = if photo {
                shown.image.bytes.clone()
            } else {
                oepl::jpeg(&render::decode_kept(&shown.image.bytes).ok()?)
            };
            Some((shown.filename, jpeg, photo))
        })
        .await
        .ok()
        .flatten()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::routing::{get, post};

    /// A fake access point with two tags, keeping what is uploaded.
    async fn fake_ap() -> (String, Arc<parking_lot::Mutex<Vec<Vec<u8>>>>) {
        let uploads = Arc::new(parking_lot::Mutex::new(Vec::new()));
        let kept = uploads.clone();
        let app = axum::Router::new()
            .route(
                "/get_db",
                get(|q: axum::extract::Query<HashMap<String, String>>| async move {
                    let all = [
                        json!({"mac": "00000197E5CB3B38", "alias": "Kitchen", "hwType": 1, "lastseen": 1765400000, "batteryMv": 2950, "RSSI": -61, "pending": 0}),
                        json!({"mac": "0000021A2B3C4D5E", "alias": "", "hwType": 0x33, "lastseen": 1765400100, "batteryMv": 2700, "RSSI": -70, "pending": 0}),
                    ];
                    let page = match (q.get("mac"), q.get("pos").map(String::as_str)) {
                        (Some(m), _) => json!({"tags": all.iter().filter(|t| t["mac"] == m.as_str()).collect::<Vec<_>>()}),
                        (None, Some("1")) => json!({"tags": [all[1]]}),
                        _ => json!({"tags": [all[0]], "continu": 1}),
                    };
                    axum::Json(page)
                }),
            )
            .route(
                "/tagtypes/01.json",
                get(|| async {
                    axum::Json(json!({"name": "M2 2.9\"", "width": 296, "height": 128, "colortable": {"white": [255,255,255], "black": [0,0,0], "red": [255,0,0]}}))
                }),
            )
            .route(
                "/imgupload",
                post(move |body: axum::body::Bytes| {
                    let kept = kept.clone();
                    async move {
                        kept.lock().push(body.to_vec());
                        "OK"
                    }
                }),
            );
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = l.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
        (addr.to_string(), uploads)
    }

    #[tokio::test]
    async fn tags_are_listed_added_and_sent_their_picture() {
        let (ap, uploads) = fake_ap().await;
        let frames = Frames::load(None, None);
        let found = frames.oepl_tags(&ap).await.unwrap();
        let tags = found["tags"].as_array().unwrap();
        assert_eq!(found["ap"], format!("http://{ap}"));
        assert_eq!(tags.len(), 2, "both pages: {found}");
        assert_eq!(
            (&tags[0]["alias"], &tags[0]["model"], &tags[0]["width"], &tags[0]["height"], &tags[0]["battery"]),
            (&json!("Kitchen"), &json!("M2 2.9\""), &json!(296), &json!(128), &json!(92))
        );
        // The access point doesn't describe the second tag's type: it can't be sized.
        assert_eq!((&tags[1]["width"], &tags[1]["added"]), (&Value::Null, &json!(false)));

        let added = frames.add_oepl(&ap, "01:97:E5:CB:3B:38", "Kitchen", 296, 128, Some("M2 2.9\"")).unwrap();
        assert_eq!((&added["kind"], &added["mac"]), (&json!("oepl"), &json!("00000197E5CB3B38")));
        assert!(frames.add_oepl(&ap, "00000197E5CB3B38", "Again", 296, 128, None).is_err(), "added once");
        assert_eq!(frames.oepl_tags(&ap).await.unwrap()["tags"][0]["added"], json!(true));
        assert!(
            frames
                .update(
                    added["id"].as_str().unwrap(),
                    super::super::Changes { palette: Some("mono".into()), ..Default::default() }
                )
                .is_err()
        );

        let c = client().unwrap();
        let mut pusher = Pusher::default();
        pusher.tick(&frames, &c).await;
        {
            let ups = uploads.lock();
            assert_eq!(ups.len(), 1);
            let body = String::from_utf8_lossy(&ups[0]);
            assert!(body.contains("name=\"mac\"\r\n\r\n00000197E5CB3B38\r\n"), "{body:.200}");
            // "No photos yet" is text: no dithering.
            assert!(body.contains("name=\"dither\"\r\n\r\n0\r\n"));
            let start = ups[0].windows(2).position(|w| w == [0xff, 0xd8]).unwrap();
            let end = ups[0].windows(2).rposition(|w| w == [0xff, 0xd9]).unwrap() + 2;
            let img = render::decode_kept(&ups[0][start..end]).unwrap();
            assert_eq!((img.width(), img.height()), (296, 128));
        }
        // What the access point said about the tag reached the frame.
        let list = frames.list();
        let f = &list["frames"][0];
        assert_eq!((&f["battery"], &f["rssi"], &f["seen"]), (&json!(92), &json!(-61), &json!("2025-12-10T20:53:20Z")));

        // The same picture isn't sent again; a changed one is.
        pusher.tick(&frames, &c).await;
        assert_eq!(uploads.lock().len(), 1);
        frames
            .update(
                added["id"].as_str().unwrap(),
                super::super::Changes { name: Some("Pantry".into()), ..Default::default() },
            )
            .unwrap();
        pusher.tick(&frames, &c).await;
        assert_eq!(uploads.lock().len(), 2);

        // A dead access point is retried, not fatal.
        frames.remove(added["id"].as_str().unwrap()).unwrap();
        frames.add_oepl("127.0.0.1:1", "00000197E5CB3B38", "Gone", 296, 128, None).unwrap();
        pusher.tick(&frames, &c).await;
        assert_eq!(pusher.failing.len(), 1);
        assert!(pusher.pushed.is_empty());
    }

    #[test]
    fn bad_tags_are_refused() {
        let frames = Frames::load(None, None);
        assert!(frames.add_oepl("not an address/", "00000197E5CB3B38", "x", 296, 128, None).is_err());
        assert!(frames.add_oepl("192.168.1.40", "zz", "x", 296, 128, None).is_err());
        assert!(frames.add_oepl("192.168.1.40", "00000197E5CB3B38", "x", 8, 128, None).is_err());
        let f = frames.add_oepl("192.168.1.40", "00000197E5CB3B38", " ", 296, 128, None).unwrap();
        assert_eq!(
            (&f["name"], &f["ap"], &f["palette"]),
            (&json!("E-ink tag"), &json!("http://192.168.1.40"), &json!("color"))
        );
    }
}
