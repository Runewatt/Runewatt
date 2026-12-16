//! Pulling video from a camera over RTSP (with `retina`).
//!
//! RTP comes over the RTSP connection itself (interleaved TCP), which gets through NAT and
//! firewalls and needs no UDP ports. Frames come out in Annex B form with the parameter sets
//! (SPS/PPS, and VPS for H.265) before every key frame, which is what both WebRTC and
//! WebCodecs want. The first audio track in a codec Runewatt relays (AAC, G.711, Opus) comes
//! along too, as raw frames ([`super::audio`]); a camera that won't set it up plays without.

use super::audio::{AudioCodec, AudioParams, MAX_AUDIO_FRAME};
use bytes::Bytes;
use futures::StreamExt;
use retina::client::{Credentials, PlayOptions, Session, SessionGroup, SessionOptions, SetupOptions, Transport};
use retina::codec::{CodecItem, FrameFormat, ParameterSetInsertion, ParametersRef, aac, h26x};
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
    /// Take the camera's audio track too (Settings: Camera audio).
    pub audio: bool,
}

impl std::fmt::Debug for StreamSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Never print the password.
        f.debug_struct("StreamSource")
            .field("url", &self.url.as_str())
            .field("user", &self.creds.as_ref().map(|c| &c.0))
            .field("audio", &self.audio)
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

/// What comes from the camera.
pub enum Item<'a> {
    /// A picture; `ts` in 90 kHz ticks from the start of this connection.
    Video { ts: u64, key: bool, data: Bytes, params: &'a Arc<Params> },
    /// An audio frame, on the same 90 kHz timeline as the video.
    Audio { ts: u64, data: Bytes, params: &'a Arc<AudioParams> },
}

/// Annex B with parameter sets before each key frame for video, and raw AAC (with the
/// AudioSpecificConfig apart, as both symphonia and WebCodecs take it).
fn frame_format() -> FrameFormat {
    FrameFormat {
        h26x_framing: h26x::Framing::AnnexB,
        parameter_set_insertion: ParameterSetInsertion::EachKeyFrame,
        aac_framing: aac::Framing::Raw,
    }
}

fn ticks(ts: retina::Timestamp) -> u64 {
    let rate = i64::from(ts.clock_rate().get());
    (ts.elapsed().max(0) as i128 * 90_000 / rate as i128) as u64
}

/// Pull frames until the stream ends or fails, calling `on_item` for each. Returns whether any
/// video arrived, with the error if it failed.
pub async fn pull<F>(src: StreamSource, mut on_item: F) -> Result<bool, (bool, String)>
where
    F: FnMut(Item<'_>) + Send,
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
    let setup = || SetupOptions::default().transport(Transport::Tcp(Default::default())).frame_format(frame_format());
    step(session.setup(i, setup())).await.map_err(fail)?;
    let audio_track = if src.audio {
        session
            .streams()
            .iter()
            .position(|s| s.media() == "audio" && AudioCodec::from_encoding(s.encoding_name()).is_some())
    } else {
        None
    };
    let mut audio_id = None;
    if let Some(a) = audio_track {
        // Audio is a bonus: a camera that won't set it up still plays its video.
        match step(session.setup(a, setup())).await {
            Ok(()) => audio_id = Some(a),
            Err(e) => tracing::debug!("the camera's audio track couldn't be set up: {e}"),
        }
    }
    let playing = step(session.play(PlayOptions::default())).await.map_err(fail)?;
    let mut demuxed = playing.demuxed().map_err(|e| fail(e.to_string()))?;
    let mut params: Option<Arc<Params>> = None;
    let mut audio: Option<Arc<AudioParams>> = None;
    let mut got = false;
    loop {
        let item = match tokio::time::timeout(STALL_TIMEOUT, demuxed.next()).await {
            Err(_) => return Err((got, format!("no video for {} s", STALL_TIMEOUT.as_secs()))),
            Ok(None) => return Ok(got),
            Ok(Some(Err(e))) => return Err((got, e.to_string())),
            Ok(Some(Ok(item))) => item,
        };
        match item {
            CodecItem::VideoFrame(f) => {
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
                let ts = ticks(f.timestamp());
                let key = f.is_random_access_point();
                got = true;
                on_item(Item::Video { ts, key, data: Bytes::from(f.into_data()), params: p });
            }
            CodecItem::AudioFrame(f) if Some(f.stream_id()) == audio_id => {
                if f.data().is_empty() || f.data().len() > MAX_AUDIO_FRAME {
                    continue;
                }
                if audio.is_none() {
                    let stream = &demuxed.streams()[f.stream_id()];
                    let codec = AudioCodec::from_encoding(stream.encoding_name());
                    if let (Some(codec), Some(ParametersRef::Audio(a))) = (codec, stream.parameters()) {
                        let p = AudioParams {
                            codec,
                            sample_rate: a.clock_rate(),
                            channels: a.channels().get(),
                            config: if codec == AudioCodec::Aac { a.extra_data().to_vec() } else { Vec::new() },
                        };
                        if !p.sane() {
                            tracing::debug!("ignoring the camera's audio: {p:?}");
                            audio_id = None;
                            continue;
                        }
                        audio = Some(Arc::new(p));
                    }
                }
                let Some(p) = &audio else { continue };
                let ts = ticks(f.timestamp());
                on_item(Item::Audio { ts, data: Bytes::copy_from_slice(f.data()), params: p });
            }
            _ => {}
        }
    }
}

async fn step<T, E: std::fmt::Display>(f: impl Future<Output = Result<T, E>>) -> Result<T, String> {
    match tokio::time::timeout(STEP_TIMEOUT, f).await {
        Ok(Ok(v)) => Ok(v),
        Ok(Err(e)) => Err(e.to_string()),
        Err(_) => Err(format!("the camera didn't answer within {} s", STEP_TIMEOUT.as_secs())),
    }
}
