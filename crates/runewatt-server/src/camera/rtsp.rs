//! Pulling video from a camera over RTSP (with `retina`).
//!
//! RTP comes over the RTSP connection itself (interleaved TCP), which gets through NAT and
//! firewalls and needs no UDP ports. Frames come out in Annex B form with the parameter sets
//! (SPS/PPS, and VPS for H.265) before every key frame, which is what both WebRTC and
//! WebCodecs want. Audio is ignored for now.

use bytes::Bytes;
use futures::StreamExt;
use retina::client::{Credentials, PlayOptions, Session, SessionGroup, SessionOptions, SetupOptions, Transport};
use retina::codec::{CodecItem, FrameFormat, ParametersRef};
use std::sync::{Arc, LazyLock};
use std::time::Duration;
use url::Url;

/// Each RTSP step (describe, setup, play) must answer within this.
const STEP_TIMEOUT: Duration = Duration::from_secs(10);
/// A stream that sends no video for this long is treated as dropped.
const STALL_TIMEOUT: Duration = Duration::from_secs(10);

/// Lets retina tear down sessions left over from a dropped connection before opening a new
/// one; some cameras allow only a couple of sessions at once.
static GROUP: LazyLock<Arc<SessionGroup>> = LazyLock::new(|| Arc::new(SessionGroup::default()));

/// Where to pull from. `url` already points at the address that passed the LAN checks.
#[derive(Clone)]
pub struct StreamSource {
    pub url: Url,
    pub creds: Option<(String, String)>,
}

impl std::fmt::Debug for StreamSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Never print the password.
        f.debug_struct("StreamSource")
            .field("url", &self.url.as_str())
            .field("user", &self.creds.as_ref().map(|c| &c.0))
            .finish()
    }
}

/// What a player needs to decode the stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Params {
    /// RFC 6381 codec string, e.g. `avc1.4D401F` or `hvc1.1.6.L93.B0`.
    pub codec: String,
    pub width: u32,
    pub height: u32,
}

impl Params {
    pub fn is_h264(&self) -> bool {
        self.codec.starts_with("avc1.")
    }
}

/// Pull frames until the stream ends or fails, calling `on_frame(ts, key, data, params)` for
/// each (`ts` in 90 kHz ticks from the start of this connection). Returns whether any frame
/// arrived, with the error if it failed.
pub async fn pull<F>(src: StreamSource, mut on_frame: F) -> Result<bool, (bool, String)>
where
    F: FnMut(u64, bool, Bytes, &Arc<Params>) + Send,
{
    let fail = |e: String| (false, e);
    let opts = SessionOptions::default()
        .creds(src.creds.map(|(username, password)| Credentials { username, password }))
        .user_agent(concat!("Runewatt/", env!("CARGO_PKG_VERSION")).to_owned())
        .session_group(GROUP.clone());
    let mut session = step(Session::describe(src.url, opts)).await.map_err(fail)?;
    let Some(i) =
        session.streams().iter().position(|s| s.media() == "video" && matches!(s.encoding_name(), "h264" | "h265"))
    else {
        let offered: Vec<String> =
            session.streams().iter().map(|s| format!("{}/{}", s.media(), s.encoding_name())).collect();
        return Err(fail(format!("the camera offers no H.264 or H.265 video (it offers {})", offered.join(", "))));
    };
    let setup = SetupOptions::default().transport(Transport::Tcp(Default::default())).frame_format(FrameFormat::SIMPLE);
    step(session.setup(i, setup)).await.map_err(fail)?;
    let playing = step(session.play(PlayOptions::default())).await.map_err(fail)?;
    let mut demuxed = playing.demuxed().map_err(|e| fail(e.to_string()))?;
    let mut params: Option<Arc<Params>> = None;
    let mut got = false;
    loop {
        let item = match tokio::time::timeout(STALL_TIMEOUT, demuxed.next()).await {
            Err(_) => return Err((got, format!("no video for {} s", STALL_TIMEOUT.as_secs()))),
            Ok(None) => return Ok(got),
            Ok(Some(Err(e))) => return Err((got, e.to_string())),
            Ok(Some(Ok(item))) => item,
        };
        let CodecItem::VideoFrame(f) = item else { continue };
        if (params.is_none() || f.has_new_parameters())
            && let Some(ParametersRef::Video(v)) = demuxed.streams()[f.stream_id()].parameters()
        {
            let (width, height) = v.pixel_dimensions();
            let p = Params { codec: v.rfc6381_codec().to_owned(), width, height };
            if params.as_deref() != Some(&p) {
                params = Some(Arc::new(p));
            }
        }
        let Some(p) = &params else { continue };
        let ts = f.timestamp();
        let rate = i64::from(ts.clock_rate().get());
        let ticks = (ts.elapsed().max(0) as i128 * 90_000 / rate as i128) as u64;
        let key = f.is_random_access_point();
        got = true;
        on_frame(ticks, key, Bytes::from(f.into_data()), p);
    }
}

async fn step<T, E: std::fmt::Display>(f: impl Future<Output = Result<T, E>>) -> Result<T, String> {
    match tokio::time::timeout(STEP_TIMEOUT, f).await {
        Ok(Ok(v)) => Ok(v),
        Ok(Err(e)) => Err(e.to_string()),
        Err(_) => Err(format!("the camera didn't answer within {} s", STEP_TIMEOUT.as_secs())),
    }
}
