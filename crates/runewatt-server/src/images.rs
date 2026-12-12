//! Scoped image reads. Private provider replies never expose source URLs to browsers.
use crate::{
    camera::snapshot::{self, SnapshotSource},
    entity_services::EntityServiceRouter,
    plugins::PluginSystem,
};
use base64::{Engine, engine::general_purpose::STANDARD};
use runewatt_api::{
    ext::{WsCommandSpec, WsError, WsExtension, WsFuture, WsRequest},
    scope::Need,
};
use runewatt_core::{EntityId, Runewatt};
use serde_json::{Value, json};
use std::{net::SocketAddr, sync::Arc, time::Duration};
use tokio::sync::Semaphore;
use url::Url;

const MAX_BYTES: usize = 2 << 20;
const CHUNK: usize = 32 * 1024;

pub struct Images {
    runewatt: Runewatt,
    router: Arc<EntityServiceRouter>,
    plugins: Option<Arc<PluginSystem>>,
    reads: Semaphore,
}

fn invalid() -> WsError {
    WsError::new("unavailable", "The image is unavailable or changed while loading")
}

fn picture_type(body: &[u8]) -> Option<&'static str> {
    if body.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if body.starts_with(b"\xff\xd8\xff") {
        Some("image/jpeg")
    } else if body.starts_with(b"GIF87a") || body.starts_with(b"GIF89a") {
        Some("image/gif")
    } else if body.starts_with(b"RIFF") && body.get(8..12) == Some(b"WEBP") {
        Some("image/webp")
    } else {
        None
    }
}

impl Images {
    pub fn new(runewatt: Runewatt, router: Arc<EntityServiceRouter>, plugins: Option<Arc<PluginSystem>>) -> Arc<Self> {
        Arc::new(Self { runewatt, router, plugins, reads: Semaphore::new(4) })
    }

    pub(crate) async fn content(&self, id: &EntityId) -> Result<(snapshot::Snapshot, String), WsError> {
        let _permit =
            self.reads.try_acquire().map_err(|_| WsError::new("busy", "Other images are loading; try again"))?;
        let state = self.runewatt.states.get(id).filter(|s| s.state != "unavailable").ok_or_else(invalid)?;
        let (owner, source) =
            self.router.ask_owner(id, "content_source", Default::default()).await.map_err(|_| invalid())?;
        let source = source.ok_or_else(invalid)?;
        let revision = source["revision"].as_str().filter(|s| !s.is_empty() && s.len() <= 128).ok_or_else(invalid)?;
        let (body, content_type) = if let Some(raw) = source.get("url") {
            let url = Url::parse(raw.as_str().ok_or_else(invalid)?).map_err(|_| invalid())?;
            if !matches!(url.scheme(), "http" | "https")
                || !url.username().is_empty()
                || url.password().is_some()
                || url.fragment().is_some()
            {
                return Err(invalid());
            }
            let host = url.host_str().ok_or_else(invalid)?.trim_matches(['[', ']']).to_string();
            let port = url.port_or_known_default().ok_or_else(invalid)?;
            let mut pin = None;
            if let Some(p) = self.plugins.as_ref() {
                let ip = p.manager.check_lan_target(&owner, "http", &host, port).await.map_err(|_| {
                    WsError::new(
                        "unauthorized",
                        "Allow this image host in the MQTT plugin's settings and network permissions",
                    )
                })?;
                pin = Some(SocketAddr::new(ip, port));
            }
            let src = SnapshotSource { url, pin, creds: None, cert_sha256: None, headers: vec![] };
            let pic = snapshot::fetch(&src).await.map_err(|_| invalid())?;
            (pic.body.to_vec(), pic.content_type)
        } else {
            let size =
                source["size"].as_u64().filter(|n| *n > 0 && *n <= MAX_BYTES as u64).ok_or_else(invalid)? as usize;
            let content_type = source["content_type"].as_str().ok_or_else(invalid)?.to_owned();
            let mut body = Vec::with_capacity(size);
            while body.len() < size {
                let offset = body.len();
                let (chunk_owner, chunk) = self
                    .router
                    .ask_owner(
                        id,
                        "content_chunk",
                        json!({"revision":revision,"offset":offset}).as_object().unwrap().clone(),
                    )
                    .await
                    .map_err(|_| invalid())?;
                let chunk = chunk.ok_or_else(invalid)?;
                if chunk_owner != owner
                    || chunk["revision"] != revision
                    || chunk["offset"].as_u64() != Some(offset as u64)
                {
                    return Err(invalid());
                }
                let encoded =
                    chunk["data"].as_str().filter(|s| s.len() <= CHUNK.div_ceil(3) * 4).ok_or_else(invalid)?;
                let decoded = STANDARD.decode(encoded).map_err(|_| invalid())?;
                if decoded.len() != CHUNK.min(size - offset) {
                    return Err(invalid());
                }
                body.extend_from_slice(&decoded);
            }
            (body, content_type)
        };
        if body.len() > MAX_BYTES
            || picture_type(&body) != Some(content_type.as_str())
            || self.router.owner_of(id).as_deref() != Some(&owner)
            || self.runewatt.states.get(id).is_none_or(|s| {
                s.state != state.state || s.attributes.get("image_revision") != state.attributes.get("image_revision")
            })
        {
            return Err(invalid());
        }
        Ok((snapshot::Snapshot { content_type, body: body.into() }, revision.into()))
    }

    async fn read(&self, id: &EntityId) -> Result<Value, WsError> {
        let (picture, revision) = self.content(id).await?;
        Ok(
            json!({"url":format!("data:{};base64,{}",picture.content_type,STANDARD.encode(picture.body)),"revision":revision}),
        )
    }
}

pub struct ImagesExt(pub Arc<Images>);
impl WsExtension for ImagesExt {
    fn commands(&self) -> Vec<WsCommandSpec> {
        vec![
            WsCommandSpec::new("runewatt/image/read", Need::StatesRead, "Read the current image from an image entity")
                .params(json!({"type":"object","required":["entity_id"],"properties":{"entity_id":{"type":"string"}}})),
        ]
    }
    fn command(&self, ty: &str, req: WsRequest) -> Option<WsFuture> {
        if ty != "runewatt/image/read" {
            return None;
        }
        let me = self.0.clone();
        Some(Box::pin(async move {
            let raw = req.str("entity_id").ok_or_else(|| WsError::invalid("entity_id is required"))?;
            let id = EntityId::new(raw).map_err(|_| WsError::not_found("Image not found"))?;
            if id.domain() != "image" || !req.scopes.can_read_entity(raw) {
                return Err(WsError::not_found("Image not found"));
            }
            tokio::time::timeout(Duration::from_secs(20), me.read(&id)).await.map_err(|_| invalid())?
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[tokio::test]
    async fn image_chunks_reject_bad_lengths_revisions_types_and_changed_owners() {
        for mode in ["ok", "short", "revision", "offset", "type", "size", "owner"] {
            let h = Runewatt::new_in_memory();
            let router = EntityServiceRouter::new(h.clone());
            let id: EntityId = "image.test".parse().unwrap();
            h.states.set(id.clone(), "one", Default::default(), Default::default()).unwrap();
            let mut bytes = b"\x89PNG\r\n\x1a\n".to_vec();
            bytes.resize(CHUNK + 5, 0xff);
            let calls = Arc::new(AtomicUsize::new(0));
            let count = calls.clone();
            let weak = Arc::downgrade(&router);
            let eid = id.clone();
            router.claim(id.clone(),"test",Arc::new(move |c|{
                count.fetch_add(1,Ordering::SeqCst);
                let answer=if c.service=="content_source" {
                    if mode=="owner" { weak.upgrade().unwrap().release(&eid); }
                    json!({"revision":"one","size":if mode=="size" {MAX_BYTES+1} else {bytes.len()},"content_type":if mode=="type" {"image/svg+xml"} else {"image/png"}})
                } else {
                    assert_eq!(c.service,"content_chunk");assert_eq!(c.data["revision"],"one");
                    let offset=c.data["offset"].as_u64().unwrap() as usize;
                    let data=if mode=="short" {vec![]} else {bytes[offset..(offset+CHUNK).min(bytes.len())].to_vec()};
                    json!({"revision":if mode=="revision" {"two"} else {"one"},"offset":if mode=="offset" {offset+1} else {offset},"data":STANDARD.encode(data)})
                };
                Box::pin(async move { Ok(Some(answer)) })
            }));
            let images = Images::new(h, router, None);
            let got = images.read(&id).await;
            assert_eq!(got.is_ok(), mode == "ok", "{mode}");
            if mode == "ok" {
                assert!(got.unwrap()["url"].as_str().unwrap().starts_with("data:image/png;base64,"));
                assert_eq!(calls.load(Ordering::SeqCst), 3);
            }
        }
    }

    #[tokio::test]
    async fn image_urls_stay_private_and_redirects_and_mime_mismatches_fail() {
        let _ = rustls::crypto::ring::default_provider().install_default();
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let task = tokio::spawn(async move {
            loop {
                let (mut stream, _) = listener.accept().await.unwrap();
                tokio::spawn(async move {
                    let mut request = [0; 2048];
                    let n = stream.read(&mut request).await.unwrap();
                    let text = String::from_utf8_lossy(&request[..n]);
                    let status = if text.contains("/redirect") {
                        "302 Found\r\nLocation: http://127.0.0.1:1/private"
                    } else {
                        "200 OK"
                    };
                    let kind = if text.contains("/wrong") { "image/png" } else { "image/jpeg" };
                    stream.write_all(format!("HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: 6\r\nConnection: close\r\n\r\n").as_bytes()).await.unwrap();
                    stream.write_all(b"\xff\xd8\xff\xe0\xff\xd9").await.unwrap();
                });
            }
        });
        for path in ["ok", "redirect", "wrong"] {
            let h = Runewatt::new_in_memory();
            let router = EntityServiceRouter::new(h.clone());
            let id: EntityId = "image.test".parse().unwrap();
            h.states.set(id.clone(), "one", Default::default(), Default::default()).unwrap();
            router.claim(
                id.clone(),
                "test",
                Arc::new(move |_| {
                    Box::pin(async move {
                        Ok(Some(json!({"revision":"one","url":format!("http://{addr}/{path}?token=private")})))
                    })
                }),
            );
            let got = Images::new(h, router, None).read(&id).await;
            assert_eq!(got.is_ok(), path == "ok");
            if let Ok(answer) = got {
                assert!(!answer.to_string().contains("private"));
            }
        }
        task.abort();
    }
}
