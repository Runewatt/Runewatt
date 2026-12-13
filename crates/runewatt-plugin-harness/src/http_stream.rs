//! Deterministic internet-stream transport. Production host policy is tested
//! separately; this fake delivers bounded chunks through the actual WIT ABI.
use crate::bindings::runewatt::http_stream::http_stream as w;
use crate::host::HostState;
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use wasmtime::component::Resource;

#[derive(Clone, Default)]
pub struct Body(pub Arc<Mutex<VecDeque<Option<Vec<u8>>>>>);
impl Body {
    pub fn push(&self, bytes: impl Into<Vec<u8>>) {
        self.0.lock().unwrap().push_back(Some(bytes.into()));
    }
    pub fn close(&self) {
        self.0.lock().unwrap().push_back(None);
    }
}
pub struct Reply {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Body,
}
type Open = Box<dyn FnMut(&str, &[(String, String)]) -> Result<Reply, String> + Send>;
#[derive(Default)]
pub struct FakeStreams {
    open: Option<Open>,
    pub opened: usize,
    pub closed: Arc<std::sync::atomic::AtomicUsize>,
    pub generation: u64,
}
impl FakeStreams {
    pub fn new(open: impl FnMut(&str, &[(String, String)]) -> Result<Reply, String> + Send + 'static) -> Self {
        Self { open: Some(Box::new(open)), ..Self::default() }
    }
}
pub struct Response {
    reply: Reply,
    config: serde_json::Value,
    read: usize,
    limit: usize,
    generation: u64,
    closed: Arc<std::sync::atomic::AtomicUsize>,
}
impl Drop for Response {
    fn drop(&mut self) {
        self.closed.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }
}
impl w::Host for HostState {}
impl w::HostResponse for HostState {
    fn open(
        &mut self,
        url: String,
        headers: Vec<(String, String)>,
        timeout_ms: u32,
    ) -> Result<Resource<Response>, String> {
        if !self.grants.has_network() {
            return Err("network:http permission is required".into());
        }
        let (scheme, host) = runewatt_lan::url_host(&url).ok_or("invalid HTTP stream URL")?;
        let authority = url.split_once("://").map(|(_, rest)| rest.split('/').next().unwrap_or("")).unwrap_or("");
        if scheme != "https" || authority.contains('@') || !self.grants.host_allowed_with_config(&host, &self.config) {
            return Err("HTTP stream destination denied".into());
        }
        if timeout_ms > 10_000 || headers.len() > 64 || headers.iter().any(|(k, v)| k.len() + v.len() > 8192) {
            return Err("HTTP stream request exceeds limits".into());
        }
        let streams = &mut self.http_streams;
        if streams.opened.saturating_sub(streams.closed.load(std::sync::atomic::Ordering::Relaxed)) >= 4 {
            return Err("HTTP stream resource limit".into());
        }
        let reply = streams.open.as_mut().ok_or("No fake HTTP stream is configured")?(&url, &headers)?;
        streams.opened += 1;
        self.table
            .push(Response {
                reply,
                config: self.config.clone(),
                read: 0,
                limit: self.policy.http_max_response_body,
                generation: streams.generation,
                closed: streams.closed.clone(),
            })
            .map_err(|_| "HTTP response resource limit".into())
    }
    fn head(&mut self, response: Resource<Response>) -> w::ResponseHead {
        self.table
            .get(&response)
            .ok()
            .filter(|r| {
                self.grants.has_network() && r.config == self.config && r.generation == self.http_streams.generation
            })
            .map(|r| w::ResponseHead { status: r.reply.status, headers: r.reply.headers.clone() })
            .unwrap_or(w::ResponseHead { status: 0, headers: vec![] })
    }
    fn read(
        &mut self,
        response: Resource<Response>,
        max_bytes: u32,
        timeout_ms: u32,
    ) -> Result<Option<Vec<u8>>, String> {
        if max_bytes == 0 || max_bytes > 65536 || timeout_ms > 1000 {
            return Err("HTTP stream read exceeds limits".into());
        }
        let r = self.table.get_mut(&response).map_err(|_| "HTTP stream is closed")?;
        if !self.grants.has_network() || r.config != self.config || r.generation != self.http_streams.generation {
            return Err("HTTP stream permission or configuration changed".into());
        }
        let mut queue = r.reply.body.0.lock().unwrap();
        let mut bytes = match queue.pop_front() {
            None => return Ok(Some(vec![])),
            Some(None) => return Ok(None),
            Some(Some(bytes)) => bytes,
        };
        if bytes.len() > max_bytes as usize {
            queue.push_front(Some(bytes.split_off(max_bytes as usize)));
        }
        if bytes.len() > r.limit.saturating_sub(r.read) {
            return Err("HTTP stream response exceeds limit".into());
        }
        r.read += bytes.len();
        Ok(Some(bytes))
    }
    fn drop(&mut self, response: Resource<Response>) -> wasmtime::Result<()> {
        self.table.delete(response)?;
        Ok(())
    }
}
