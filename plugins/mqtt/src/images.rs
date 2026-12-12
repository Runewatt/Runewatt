//! Private image content; entity states contain only revision and availability metadata.
use super::{Readings, actions, s, tpl, triggers};
use base64::{Engine, engine::general_purpose::STANDARD};
use runewatt_plugin_sdk::prelude::*;
use sha2::{Digest, Sha256};

pub const MAX_IMAGE: usize = 1 << 20;
pub const MAX_TOTAL: usize = 8 << 20;
pub const CHUNK: usize = 32 * 1024;

pub struct Picture {
    pub bytes: Vec<u8>,
    pub url: Option<String>,
    pub revision: String,
    pub content_type: String,
    pub updated: String,
}

pub fn camera_valid(c: &Value) -> bool {
    s(c, "topic").is_some_and(triggers::valid_filter) && c.get("image_encoding").is_none_or(|v| v == "b64")
}

pub fn valid(c: &Value) -> bool {
    let image = c.get("image_topic");
    let url = c.get("url_topic");
    (image.is_some() ^ url.is_some())
        && image.or(url).and_then(Value::as_str).is_some_and(triggers::valid_filter)
        && c.get("image_encoding").is_none_or(|v| matches!(v.as_str(), Some("raw" | "b64")))
        && c.get("content_type").is_none_or(|v| {
            url.is_none() && matches!(v.as_str(), Some("image/png" | "image/jpeg" | "image/webp" | "image/gif"))
        })
}

pub fn same_source(a: &Value, b: &Value) -> bool {
    ["topic", "image_topic", "url_topic", "url_template", "image_encoding", "content_type"]
        .iter()
        .all(|k| a[*k] == b[*k])
}

fn mime(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if bytes.starts_with(b"\xff\xd8\xff") {
        Some("image/jpeg")
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some("image/gif")
    } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        Some("image/webp")
    } else {
        None
    }
}

pub fn receive(c: &Value, payload: &[u8], old: Option<&Picture>, entity_id: &str, camera: bool) -> Option<Picture> {
    let (bytes, url, content_type) = if !camera && c.get("url_topic").is_some() {
        if payload.len() > 8192 {
            return None;
        }
        let text = std::str::from_utf8(payload).ok()?;
        let text = match s(c, "url_template") {
            Some(t) => {
                tpl::render_message_variables(t, text, &json!({"entity_id":entity_id}))
                    .filter(|(_, present)| *present)?
                    .0
            }
            None => text.trim().to_string(),
        };
        let url = url::Url::parse(&text).ok()?;
        if !matches!(url.scheme(), "http" | "https")
            || url.host_str().is_none()
            || !url.username().is_empty()
            || url.password().is_some()
            || url.fragment().is_some()
        {
            return None;
        }
        (vec![], Some(url.to_string()), String::new())
    } else {
        let bytes = if s(c, "image_encoding") == Some("b64") {
            let compact: Vec<u8> = payload.iter().copied().filter(|b| !b.is_ascii_whitespace()).collect();
            STANDARD.decode(compact).ok()?
        } else {
            payload.to_vec()
        };
        if bytes.is_empty() || bytes.len() > MAX_IMAGE {
            return None;
        }
        let kind = mime(&bytes)?;
        if !camera && kind != s(c, "content_type").unwrap_or("image/jpeg") {
            return None;
        }
        (bytes, None, kind.to_string())
    };
    let mut values = Readings::new(0);
    if let Some(p) = old {
        values.insert("state".into(), p.updated.clone());
    }
    let updated = actions::recorded(&values).ok()?;
    let revision = format!("{:x}", Sha256::digest(url.as_ref().map_or(bytes.as_slice(), |s| s.as_bytes())));
    Some(Picture { bytes, url, revision, content_type, updated })
}

pub fn render(p: Option<&Picture>) -> (String, Value) {
    (
        p.map_or_else(|| "unknown".into(), |p| p.updated.clone()),
        json!({"has_image":p.is_some(),"image_revision":p.map(|p|&p.revision),
            "content_type":p.filter(|p|p.url.is_none()).map(|p|&p.content_type)}),
    )
}

pub fn camera_render(p: Option<&Picture>) -> (String, Value) {
    let (_, mut attrs) = render(p);
    attrs["snapshot_only"] = json!(true);
    attrs["frontend_stream_type"] = json!("snapshot");
    attrs["supported_features"] = json!(0);
    attrs["image_last_updated"] = json!(p.map(|p| &p.updated));
    (if p.is_some() { "idle" } else { "unknown" }.into(), attrs)
}

pub fn read(p: &Picture, service: &str, data: &Value) -> Result<Value> {
    if service == "content_source" {
        return Ok(if let Some(url) = &p.url {
            json!({"url":url,"revision":p.revision})
        } else {
            json!({"revision":p.revision,"size":p.bytes.len(),"content_type":p.content_type})
        });
    }
    if service != "content_chunk" || p.url.is_some() || s(data, "revision") != Some(&p.revision) {
        bail!("Image changed or is no longer available");
    }
    let offset = data["offset"].as_u64().and_then(|n| usize::try_from(n).ok()).ok_or("Invalid image offset")?;
    if offset >= p.bytes.len() || offset % CHUNK != 0 {
        bail!("Invalid image offset");
    }
    let end = (offset + CHUNK).min(p.bytes.len());
    Ok(json!({"revision":p.revision,"offset":offset,"data":STANDARD.encode(&p.bytes[offset..end])}))
}
