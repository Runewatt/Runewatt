//! Instance-owned internet response bodies. No tasks outlive the owner.
use crate::bridge::{BridgeError, BridgeResult, HttpResponse, HttpStream};
use std::collections::HashMap;
use std::sync::Arc;
use tokio::sync::Mutex;

pub(crate) const MAX_STREAMS: usize = 4;
pub const MAX_STREAM_READ: usize = 64 * 1024;
pub(crate) struct Entry {
    _permit: tokio::sync::OwnedSemaphorePermit,
    pub body: Box<dyn HttpStream>,
    pub head: HttpResponse,
    pub url: String,
    pub config: String,
    pub generation: u64,
    pub read: usize,
    pub limit: usize,
}
pub(crate) struct Streams {
    next: u64,
    generation: u64,
    slots: Arc<tokio::sync::Semaphore>,
    pub entries: HashMap<u64, Arc<Mutex<Entry>>>,
}
impl Default for Streams {
    fn default() -> Self {
        Self {
            next: 0,
            generation: 0,
            slots: Arc::new(tokio::sync::Semaphore::new(MAX_STREAMS)),
            entries: HashMap::new(),
        }
    }
}
impl Streams {
    pub fn insert(&mut self, entry: Entry) -> BridgeResult<u64> {
        if self.entries.len() >= MAX_STREAMS {
            return Err(BridgeError::LimitExceeded("at most four HTTP streams per instance".into()));
        }
        self.next = self
            .next
            .checked_add(1)
            .ok_or_else(|| BridgeError::LimitExceeded("HTTP stream identifiers exhausted".into()))?;
        self.entries.insert(self.next, Arc::new(Mutex::new(entry)));
        Ok(self.next)
    }
}

impl crate::runtime::HostSide {
    pub(crate) fn close_http_streams(&self) {
        let mut streams = self.http_streams.lock().unwrap();
        streams.generation = streams.generation.wrapping_add(1);
        streams.entries.clear();
    }
    pub(crate) async fn http_stream_open(
        &self,
        url: String,
        headers: Vec<(String, String)>,
        timeout_ms: u32,
    ) -> BridgeResult<u64> {
        let req = self.shared.http_request("GET".into(), url.clone(), headers, None, Some(timeout_ms.min(10_000)))?;
        let config = self.shared.config_json.lock().unwrap().clone();
        let (permit, generation) = {
            let streams = self.http_streams.lock().unwrap();
            let permit = streams
                .slots
                .clone()
                .try_acquire_owned()
                .map_err(|_| BridgeError::LimitExceeded("at most four HTTP streams per instance".into()))?;
            (permit, streams.generation)
        };
        let limit = req.max_response_bytes;
        let (mut head, body) = tokio::time::timeout(
            std::time::Duration::from_millis(u64::from(req.timeout_ms.max(1))),
            self.shared.bridge.http_stream(&self.shared.id, req),
        )
        .await
        .map_err(|_| BridgeError::Timeout("HTTP stream open timed out".into()))??;
        if head.headers.len() > 64 || head.headers.iter().any(|(k, v)| k.len() + v.len() > 8192) {
            return Err(BridgeError::LimitExceeded("HTTP stream response headers exceed limits".into()));
        }
        head.body.clear();
        let mut streams = self.http_streams.lock().unwrap();
        if generation != streams.generation || config != *self.shared.config_json.lock().unwrap() {
            return Err(BridgeError::Denied("HTTP stream configuration changed".into()));
        }
        streams.insert(Entry { _permit: permit, body, head, url, config, generation, read: 0, limit })
    }
    async fn http_stream_entry(&self, id: u64) -> BridgeResult<Arc<Mutex<Entry>>> {
        self.http_streams
            .lock()
            .unwrap()
            .entries
            .get(&id)
            .cloned()
            .ok_or_else(|| BridgeError::NotFound("HTTP stream is closed".into()))
    }
    pub(crate) async fn http_stream_head(&self, id: u64) -> BridgeResult<HttpResponse> {
        let entry = self.http_stream_entry(id).await?;
        let stream = tokio::time::timeout(std::time::Duration::from_secs(1), entry.lock())
            .await
            .map_err(|_| BridgeError::Timeout("HTTP stream is busy".into()))?;
        self.check_stream(id, &stream)?;
        Ok(stream.head.clone())
    }
    fn check_stream(&self, id: u64, stream: &Entry) -> BridgeResult<()> {
        if stream.config != *self.shared.config_json.lock().unwrap() {
            return Err(BridgeError::Denied("HTTP stream configuration changed".into()));
        }
        let streams = self.http_streams.lock().unwrap();
        if stream.generation != streams.generation || !streams.entries.contains_key(&id) {
            return Err(BridgeError::Denied("HTTP stream was closed or reconfigured".into()));
        }
        self.shared.http_request("GET".into(), stream.url.clone(), vec![], None, Some(1))?;
        Ok(())
    }
    pub(crate) async fn http_stream_read(
        &self,
        id: u64,
        max_bytes: u32,
        timeout_ms: u32,
    ) -> BridgeResult<Option<Vec<u8>>> {
        if max_bytes == 0 || max_bytes as usize > MAX_STREAM_READ || timeout_ms > 1000 {
            return Err(BridgeError::Invalid("HTTP reads require 1..65536 bytes and at most 1000 ms".into()));
        }
        let entry = self.http_stream_entry(id).await?;
        let timeout = std::time::Duration::from_millis(u64::from(timeout_ms.max(1)));
        let result = tokio::time::timeout(timeout, async {
            let mut stream = entry.lock().await;
            self.check_stream(id, &stream)?;
            let bytes = match tokio::time::timeout(timeout, stream.body.read(max_bytes as usize, timeout)).await {
                Ok(value) => value?,
                Err(_) => return Ok(Some(vec![])),
            };
            self.check_stream(id, &stream)?;
            if let Some(bytes) = &bytes {
                if bytes.len() > max_bytes as usize || bytes.len() > stream.limit.saturating_sub(stream.read) {
                    return Err(BridgeError::LimitExceeded("HTTP stream body exceeds its response limit".into()));
                }
                stream.read += bytes.len();
            }
            Ok(bytes)
        })
        .await
        .unwrap_or_else(|_| Ok(Some(vec![])));
        if result.is_err() || matches!(result, Ok(None)) {
            self.http_streams.lock().unwrap().entries.remove(&id);
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::policy::{Grants, HostPolicy};
    use crate::runtime::{HostSide, Shared, TokenBucket};
    use std::sync::Mutex as StdMutex;
    use std::time::Duration;

    fn host(approved: bool) -> Arc<HostSide> {
        host_with_bridge(approved, crate::testing::MemoryBridge::new())
    }
    fn host_with_bridge(approved: bool, bridge: Arc<crate::testing::MemoryBridge>) -> Arc<HostSide> {
        let manifest = serde_json::from_value(serde_json::json!({"manifest_version":1,"id":"test.stream","name":"Stream","version":"1.0.0","api":"0.2.0","domains":["stream"],"capabilities":[{"capability":"network:http","reason":"Events"}],"network":{"allow":["api.example.com"]}})).unwrap();
        let policy = Arc::new(HostPolicy::default());
        let grants =
            Grants::from_manifest(&manifest, &if approved { vec!["network:http".into()] } else { vec![] }, &policy);
        let shared = Shared {
            id: "test.stream".into(),
            grants,
            policy,
            bridge,
            config_json: StdMutex::new("{}".into()),
            owned: StdMutex::default(),
            mailbox: tokio::sync::mpsc::channel(8).0,
            next_timer: 1.into(),
            stats: Default::default(),
            state_bytes: StdMutex::default(),
            global_state_bytes: Default::default(),
            write_bucket: StdMutex::new(TokenBucket::new(10., 10.)),
            event_bucket: StdMutex::new(TokenBucket::new(10., 10.)),
            log_bucket: StdMutex::new(TokenBucket::new(10., 10.)),
            logs_dropped: Default::default(),
            inflight: Default::default(),
            consecutive_timeouts: Default::default(),
            latency_ewma_ms: Default::default(),
            abort: Default::default(),
            lan: None,
            udp6_owner: Default::default(),
            catalog: Default::default(),
            smtp: Default::default(),
        };
        Arc::new(HostSide::new(Arc::new(shared)))
    }
    struct Body {
        delay: Duration,
        bytes: Vec<u8>,
        drops: Arc<std::sync::atomic::AtomicUsize>,
    }
    impl Drop for Body {
        fn drop(&mut self) {
            self.drops.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
    }
    #[async_trait::async_trait]
    impl HttpStream for Body {
        async fn read(&mut self, _: usize, _: Duration) -> BridgeResult<Option<Vec<u8>>> {
            tokio::time::sleep(self.delay).await;
            Ok(Some(self.bytes.clone()))
        }
    }
    fn insert(
        host: &HostSide,
        delay: Duration,
        bytes: &[u8],
        limit: usize,
        drops: Arc<std::sync::atomic::AtomicUsize>,
    ) -> u64 {
        let mut streams = host.http_streams.lock().unwrap();
        let permit = streams.slots.clone().try_acquire_owned().unwrap();
        let generation = streams.generation;
        streams
            .insert(Entry {
                _permit: permit,
                body: Box::new(Body { delay, bytes: bytes.into(), drops }),
                head: HttpResponse { status: 200, headers: vec![("X-Test".into(), "private".into())], body: vec![] },
                url: "https://api.example.com/events".into(),
                config: "{}".into(),
                generation,
                read: 0,
                limit,
            })
            .unwrap()
    }
    #[tokio::test]
    async fn stream_requires_existing_http_grant_and_exact_destination() {
        let denied = host(false);
        assert!(matches!(
            denied.http_stream_open("https://api.example.com/events".into(), vec![], 50).await,
            Err(BridgeError::Denied(_))
        ));
        let h = host(true);
        for url in [
            "https://evil.example/events",
            "http://api.example.com/events",
            "https://name:secret@api.example.com/events",
        ] {
            assert!(h.http_stream_open(url.into(), vec![], 50).await.is_err());
        }
        assert!(
            h.http_stream_open(
                "https://api.example.com/events".into(),
                vec![("Host".into(), "evil.example".into())],
                50
            )
            .await
            .is_err()
        );
    }
    #[tokio::test]
    async fn stream_open_is_bounded_and_invalidated_while_headers_are_pending() {
        let bridge = crate::testing::MemoryBridge::new();
        let h = host_with_bridge(true, bridge.clone());
        let drops = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let gate = Arc::new(tokio::sync::Notify::new());
        let queue = |blocked| {
            bridge.http_stream_replies.lock().unwrap().push_back(crate::testing::TestStreamReply {
                gate: if blocked { Some(gate.clone()) } else { None },
                head: HttpResponse { status: 200, headers: vec![], body: b"discarded buffered data".to_vec() },
                body: Box::new(Body { delay: Duration::ZERO, bytes: b"event".to_vec(), drops: drops.clone() }),
            });
        };
        queue(true);
        assert!(matches!(
            h.http_stream_open("https://api.example.com/events".into(), vec![], 10).await,
            Err(BridgeError::Timeout(_))
        ));
        assert_eq!(drops.load(std::sync::atomic::Ordering::Relaxed), 1);
        queue(true);
        let pending = h.http_stream_open("https://api.example.com/events".into(), vec![], 1000);
        let reconfigure = async {
            tokio::task::yield_now().await;
            h.close_http_streams();
            gate.notify_one();
        };
        let (result, ()) = tokio::join!(pending, reconfigure);
        assert!(matches!(result, Err(BridgeError::Denied(_))));
        assert_eq!(drops.load(std::sync::atomic::Ordering::Relaxed), 2);
        queue(false);
        let id = h.http_stream_open("https://api.example.com/events".into(), vec![], 1000).await.unwrap();
        assert!(h.http_stream_head(id).await.unwrap().body.is_empty());
        assert_eq!(h.http_stream_read(id, 64, 100).await.unwrap(), Some(b"event".to_vec()));
        h.close_http_streams();
        assert_eq!(drops.load(std::sync::atomic::Ordering::Relaxed), 3);
    }
    #[tokio::test]
    async fn stream_bounds_idle_reads_lock_waits_cumulative_bytes_and_resources() {
        let h = host(true);
        let drops = Arc::default();
        let id = insert(&h, Duration::ZERO, b"abc", 5, drops);
        assert_eq!(h.http_stream_read(id, 3, 100).await.unwrap(), Some(b"abc".to_vec()));
        assert!(matches!(h.http_stream_read(id, 3, 100).await, Err(BridgeError::LimitExceeded(_))));
        assert!(h.http_stream_head(id).await.is_err());
        let id = insert(&h, Duration::from_secs(5), b"later", 100, Arc::default());
        assert!(h.http_stream_read(id, 0, 10).await.is_err());
        assert!(h.http_stream_read(id, 65537, 10).await.is_err());
        assert!(h.http_stream_read(id, 10, 1001).await.is_err());
        let started = tokio::time::Instant::now();
        assert_eq!(h.http_stream_read(id, 10, 10).await.unwrap(), Some(vec![]));
        assert!(started.elapsed() < Duration::from_secs(1));
        let entry = h.http_stream_entry(id).await.unwrap();
        let _lock = entry.lock().await;
        assert_eq!(h.http_stream_read(id, 10, 10).await.unwrap(), Some(vec![]));
        for _ in 0..3 {
            insert(&h, Duration::ZERO, b"", 10, Arc::default());
        }
        assert!(matches!(
            h.http_stream_open("https://api.example.com/events".into(), vec![], 10).await,
            Err(BridgeError::LimitExceeded(_))
        ));
    }
    #[tokio::test]
    async fn stream_reconfigure_during_pending_read_cannot_deliver_old_bytes_or_headers() {
        for change_config in [false, true] {
            let h = host(true);
            let drops = Arc::new(std::sync::atomic::AtomicUsize::new(0));
            let id = insert(&h, Duration::from_millis(50), b"old-account-event", 100, drops.clone());
            let read = h.http_stream_read(id, 100, 500);
            let revoke = async {
                tokio::time::sleep(Duration::from_millis(10)).await;
                if change_config {
                    *h.shared.config_json.lock().unwrap() = "{\"account\":\"new\"}".into();
                } else {
                    h.close_http_streams();
                }
            };
            let (result, ()) = tokio::join!(read, revoke);
            assert!(matches!(result, Err(BridgeError::Denied(_))));
            assert!(h.http_stream_head(id).await.is_err());
            assert_eq!(drops.load(std::sync::atomic::Ordering::Relaxed), 1);
        }
    }
    #[tokio::test]
    async fn stream_reconfigure_invalidates_headers_and_never_reuses_handle() {
        let h = host(true);
        let id = insert(&h, Duration::ZERO, b"old", 100, Arc::default());
        assert_eq!(h.http_stream_head(id).await.unwrap().status, 200);
        h.close_http_streams();
        let next = insert(&h, Duration::ZERO, b"new", 100, Arc::default());
        assert!(next > id);
        assert!(h.http_stream_head(id).await.is_err());
        assert_eq!(h.http_stream_read(next, 10, 100).await.unwrap(), Some(b"new".to_vec()));
        *h.shared.config_json.lock().unwrap() = "null".into();
        assert!(h.http_stream_head(next).await.is_err());
    }
}
