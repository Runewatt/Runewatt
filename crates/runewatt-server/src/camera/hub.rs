//! One upstream connection per camera, shared by every viewer.
//!
//! A [`Stream`] starts pulling from the camera when its first viewer joins and stops a little
//! after its last one leaves ([`IDLE_GRACE`]), so switching dashboards doesn't reconnect. It
//! keeps the frames since the last key frame (one "group of pictures"), so a new viewer gets a
//! picture straight away instead of waiting for the camera's next key frame. If the camera
//! drops, it reconnects with backoff (1 s doubling to 30 s) for as long as anyone is watching.
//!
//! The camera's audio goes out on a channel of its own, live only: nothing is cached, and
//! listeners that fall behind skip ahead.

use super::audio::AudioParams;
use super::rtsp::{self, Item, Params, StreamSource};
use bytes::Bytes;
use futures::future::BoxFuture;
use parking_lot::Mutex;
use std::sync::{Arc, Weak};
use std::time::Duration;
use tokio::sync::broadcast;
use tokio::task::JoinHandle;

/// How long a stream keeps its camera connection after the last viewer leaves.
pub const IDLE_GRACE: Duration = Duration::from_secs(10);
/// The cached group of pictures is dropped (until the next key frame) past these.
const MAX_GOP_FRAMES: usize = 600;
const MAX_GOP_BYTES: usize = 16 << 20;
/// Frames buffered per viewer before a slow one skips ahead to the next key frame.
const CHANNEL: usize = 512;
/// Audio frames buffered per listener (several seconds at 50 frames a second).
const AUDIO_CHANNEL: usize = 256;
const MAX_BACKOFF: Duration = Duration::from_secs(30);

/// One encoded picture (Annex B, with parameter sets before each key frame).
#[derive(Debug)]
pub struct Frame {
    pub data: Bytes,
    /// 90 kHz ticks since the stream started; keeps rising across reconnects.
    pub ts: u64,
    pub key: bool,
    pub params: Arc<Params>,
}

/// One audio frame from the camera, as it sent it.
#[derive(Debug)]
pub struct AudioFrame {
    pub data: Bytes,
    /// 90 kHz ticks, on the video's timeline.
    pub ts: u64,
    pub params: Arc<AudioParams>,
}

/// Where to pull from, worked out again on every (re)connect so a changed address or
/// password applies.
pub type SourceFn = Arc<dyn Fn() -> BoxFuture<'static, Result<StreamSource, String>> + Send + Sync>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status {
    Idle,
    Connecting,
    Live,
    /// Waiting to reconnect, with why the last attempt ended.
    Retrying(String),
}

struct Inner {
    gop: Vec<Arc<Frame>>,
    gop_bytes: usize,
    viewers: usize,
    /// Bumped on every join, so a pending idle stop can tell a viewer came and went.
    epoch: u64,
    task: Option<JoinHandle<()>>,
    status: Status,
    /// Timestamps continue from here after a reconnect.
    next_ts: u64,
    connects: u64,
}

pub struct Stream {
    pub name: String,
    source: SourceFn,
    tx: broadcast::Sender<Arc<Frame>>,
    audio_tx: broadcast::Sender<Arc<AudioFrame>>,
    inner: Mutex<Inner>,
    grace: Duration,
    me: Weak<Stream>,
}

/// A viewer's place in a stream. Dropping it leaves.
pub struct Viewer {
    /// Frames since the last key frame, oldest first (empty if none yet).
    pub backlog: Vec<Arc<Frame>>,
    pub rx: broadcast::Receiver<Arc<Frame>>,
    /// The camera's audio, from now on.
    pub audio_rx: broadcast::Receiver<Arc<AudioFrame>>,
    stream: Arc<Stream>,
}

impl Viewer {
    pub fn stream(&self) -> &Arc<Stream> {
        &self.stream
    }
}

impl Drop for Viewer {
    fn drop(&mut self) {
        self.stream.leave();
    }
}

impl Stream {
    pub fn new(name: impl Into<String>, source: SourceFn) -> Arc<Self> {
        Self::with_grace(name, source, IDLE_GRACE)
    }

    pub fn with_grace(name: impl Into<String>, source: SourceFn, grace: Duration) -> Arc<Self> {
        let (tx, _) = broadcast::channel(CHANNEL);
        let (audio_tx, _) = broadcast::channel(AUDIO_CHANNEL);
        Arc::new_cyclic(|me| Self {
            name: name.into(),
            source,
            tx,
            audio_tx,
            inner: Mutex::new(Inner {
                gop: Vec::new(),
                gop_bytes: 0,
                viewers: 0,
                epoch: 0,
                task: None,
                status: Status::Idle,
                next_ts: 0,
                connects: 0,
            }),
            grace,
            me: me.clone(),
        })
    }

    pub fn status(&self) -> Status {
        self.inner.lock().status.clone()
    }

    pub fn viewers(&self) -> usize {
        self.inner.lock().viewers
    }

    /// How many times the camera was connected to (for tests and diagnostics).
    pub fn connects(&self) -> u64 {
        self.inner.lock().connects
    }

    /// The current parameters, once the camera has sent any.
    pub fn params(&self) -> Option<Arc<Params>> {
        self.inner.lock().gop.first().map(|f| f.params.clone())
    }

    /// Start watching. Starts the camera connection if this is the first viewer.
    pub fn join(self: &Arc<Self>) -> Viewer {
        let mut g = self.inner.lock();
        g.viewers += 1;
        g.epoch += 1;
        if g.task.is_none() {
            g.status = Status::Connecting;
            g.task = Some(tokio::spawn(run(self.me.clone(), self.source.clone())));
        }
        // Subscribing under the lock that `push` takes means no frame is missed or repeated
        // between the backlog and the channel.
        let backlog = g.gop.clone();
        let rx = self.tx.subscribe();
        let audio_rx = self.audio_tx.subscribe();
        drop(g);
        Viewer { backlog, rx, audio_rx, stream: self.clone() }
    }

    fn leave(&self) {
        let mut g = self.inner.lock();
        g.viewers = g.viewers.saturating_sub(1);
        if g.viewers > 0 {
            return;
        }
        let epoch = g.epoch;
        let me = self.me.clone();
        let grace = self.grace;
        drop(g);
        let stop = async move {
            tokio::time::sleep(grace).await;
            if let Some(s) = me.upgrade() {
                s.stop_if_idle(epoch);
            }
        };
        // Viewers can be dropped outside a runtime (at shutdown); then there is nothing to stop.
        if let Ok(h) = tokio::runtime::Handle::try_current() {
            h.spawn(stop);
        }
    }

    fn stop_if_idle(&self, epoch: u64) {
        let mut g = self.inner.lock();
        if g.viewers == 0 && g.epoch == epoch {
            if let Some(t) = g.task.take() {
                t.abort();
            }
            g.gop.clear();
            g.gop_bytes = 0;
            g.status = Status::Idle;
            tracing::debug!(camera = %self.name, "no one watching; closed the camera connection");
        }
    }

    /// Stop now (the camera went away).
    pub fn close(&self) {
        let mut g = self.inner.lock();
        if let Some(t) = g.task.take() {
            t.abort();
        }
        g.gop.clear();
        g.gop_bytes = 0;
        g.status = Status::Idle;
    }

    fn push(&self, base: u64, ts: u64, key: bool, data: Bytes, params: &Arc<Params>) {
        let frame = Arc::new(Frame { data, ts: base + ts, key, params: params.clone() });
        let mut g = self.inner.lock();
        g.next_ts = g.next_ts.max(frame.ts + 3000);
        g.status = Status::Live;
        if key {
            g.gop.clear();
            g.gop_bytes = 0;
        }
        if key || !g.gop.is_empty() {
            if g.gop.len() < MAX_GOP_FRAMES && g.gop_bytes + frame.data.len() <= MAX_GOP_BYTES {
                g.gop_bytes += frame.data.len();
                g.gop.push(frame.clone());
            } else {
                // Too long without a key frame: new viewers wait for the next one.
                g.gop.clear();
                g.gop_bytes = 0;
            }
        }
        let _ = self.tx.send(frame);
    }

    fn push_audio(&self, base: u64, ts: u64, data: Bytes, params: &Arc<AudioParams>) {
        let _ = self.audio_tx.send(Arc::new(AudioFrame { data, ts: base + ts, params: params.clone() }));
    }
}

async fn run(me: Weak<Stream>, source: SourceFn) {
    let mut backoff = Duration::from_secs(1);
    loop {
        let why = match source().await {
            Err(e) => e,
            Ok(src) => {
                let Some(s) = me.upgrade() else { return };
                let base = {
                    let mut g = s.inner.lock();
                    g.connects += 1;
                    g.status = Status::Connecting;
                    g.next_ts
                };
                let name = s.name.clone();
                drop(s);
                let me2 = me.clone();
                let r = rtsp::pull(src, move |item| {
                    let Some(s) = me2.upgrade() else { return };
                    match item {
                        Item::Video { ts, key, data, params } => s.push(base, ts, key, data, params),
                        Item::Audio { ts, data, params } => s.push_audio(base, ts, data, params),
                    }
                })
                .await;
                match r {
                    Ok(got) | Err((got, _)) if got => backoff = Duration::from_secs(1),
                    _ => {}
                }
                let why = match r {
                    Ok(_) => "the camera ended the stream".to_owned(),
                    Err((_, e)) => e,
                };
                tracing::info!(camera = %name, "camera stream stopped: {why}; reconnecting in {backoff:?}");
                why
            }
        };
        match me.upgrade() {
            Some(s) => s.inner.lock().status = Status::Retrying(why),
            None => return,
        }
        tokio::time::sleep(backoff).await;
        backoff = (backoff * 2).min(MAX_BACKOFF);
    }
}
