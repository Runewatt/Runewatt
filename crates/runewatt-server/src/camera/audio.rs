//! Camera audio: what a camera sends, and the codecs that get it to a browser.
//!
//! The camera's own audio goes through untouched wherever the browser can take it: G.711
//! (PCMU/PCMA) and Opus over WebRTC, and those plus AAC on the WebSocket stream, where WebCodecs
//! decodes it. AAC over WebRTC is the case that needs work, as WebRTC has no AAC: a
//! [`Transcoder`] decodes it (symphonia's AAC-LC decoder) and encodes Opus (opus-pure), both
//! pure Rust and in-process, or G.711 for a browser that offered no Opus.
//!
//! Talking goes the other way in G.711, which every browser sends and the ONVIF backchannel
//! takes, so it needs no codec at all ([`ulaw_to_alaw`] when the two sides differ).

use opus_pure::{Application, MAX_PACKET_BYTES, OpusEncoder};
use symphonia_core::codecs::audio::well_known::CODEC_ID_AAC;
use symphonia_core::codecs::audio::{AudioCodecParameters, AudioDecoder, AudioDecoderOptions};
use symphonia_core::packet::PacketRef;
use symphonia_core::units::{Duration as SymDuration, Timestamp as SymTimestamp};

/// Larger audio frames are dropped. An AAC frame is at most 768 bytes a channel; 20 ms of
/// 48 kHz stereo 16-bit PCM is 3840 bytes.
pub const MAX_AUDIO_FRAME: usize = 16 * 1024;
/// The sample rates taken from a camera.
pub const RATES: std::ops::RangeInclusive<u32> = 8000..=48_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AudioCodec {
    /// AAC (RTP `MPEG4-GENERIC`), as raw frames with the AudioSpecificConfig apart.
    Aac,
    Pcmu,
    Pcma,
    Opus,
}

impl AudioCodec {
    /// From an RTP encoding name (any case).
    pub fn from_encoding(name: &str) -> Option<Self> {
        match name.to_ascii_lowercase().as_str() {
            "mpeg4-generic" => Some(Self::Aac),
            "pcmu" => Some(Self::Pcmu),
            "pcma" => Some(Self::Pcma),
            "opus" => Some(Self::Opus),
            _ => None,
        }
    }
}

/// What a player needs to decode a camera's audio.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioParams {
    pub codec: AudioCodec,
    pub sample_rate: u32,
    pub channels: u16,
    /// AAC's AudioSpecificConfig (WebCodecs' `description`); empty for the others.
    pub config: Vec<u8>,
}

impl AudioParams {
    /// The WebCodecs codec string: `mp4a.40.<object type>`, `ulaw`, `alaw` or `opus`.
    pub fn webcodecs(&self) -> String {
        match self.codec {
            AudioCodec::Aac => format!("mp4a.40.{}", self.config.first().map_or(2, |b| b >> 3)),
            AudioCodec::Pcmu => "ulaw".into(),
            AudioCodec::Pcma => "alaw".into(),
            AudioCodec::Opus => "opus".into(),
        }
    }

    /// Plain enough to relay: a rate and channel count in range.
    pub fn sane(&self) -> bool {
        RATES.contains(&self.sample_rate)
            && (1..=2).contains(&self.channels)
            && (self.codec != AudioCodec::Aac || (2..=64).contains(&self.config.len()))
    }
}

// ----------------------------------------------------------------------------------- G.711

const ULAW_BIAS: i32 = 0x84;
const ULAW_CLIP: i32 = 32635;

/// 16-bit linear PCM to G.711 μ-law (ITU-T G.711, as in the classic Sun reference code).
pub fn ulaw_encode(pcm: i16) -> u8 {
    let mut s = i32::from(pcm);
    let sign = if s < 0 {
        s = -s;
        0x80
    } else {
        0
    };
    s = s.min(ULAW_CLIP) + ULAW_BIAS;
    let mut exponent = 7;
    let mut mask = 0x4000;
    while exponent > 0 && s & mask == 0 {
        exponent -= 1;
        mask >>= 1;
    }
    let mantissa = (s >> (exponent + 3)) & 0x0f;
    !((sign | (exponent << 4) | mantissa) as u8)
}

pub fn ulaw_decode(u: u8) -> i16 {
    let u = !u;
    let exponent = (u >> 4) & 7;
    let s = (((i32::from(u & 0x0f) << 3) + ULAW_BIAS) << exponent) - ULAW_BIAS;
    (if u & 0x80 != 0 { -s } else { s }) as i16
}

/// 16-bit linear PCM to G.711 A-law.
pub fn alaw_encode(pcm: i16) -> u8 {
    const SEG_END: [i32; 8] = [0x1f, 0x3f, 0x7f, 0xff, 0x1ff, 0x3ff, 0x7ff, 0xfff];
    let mut s = i32::from(pcm) >> 3;
    let mask = if s >= 0 {
        0xd5
    } else {
        s = -s - 1;
        0x55
    };
    let Some(seg) = SEG_END.iter().position(|&e| s <= e) else { return 0x7f ^ mask };
    let mantissa = if seg < 2 { (s >> 1) & 0x0f } else { (s >> seg) & 0x0f };
    ((seg as i32) << 4 | mantissa) as u8 ^ mask
}

pub fn alaw_decode(a: u8) -> i16 {
    let a = a ^ 0x55;
    let mut t = i32::from(a & 0x0f) << 4;
    let seg = (a & 0x70) >> 4;
    match seg {
        0 => t += 8,
        1 => t += 0x108,
        _ => t = (t + 0x108) << (seg - 1),
    }
    (if a & 0x80 != 0 { t } else { -t }) as i16
}

/// μ-law bytes to A-law, in place.
pub fn ulaw_to_alaw(data: &mut [u8]) {
    for b in data {
        *b = alaw_encode(ulaw_decode(*b));
    }
}

/// A-law bytes to μ-law, in place.
pub fn alaw_to_ulaw(data: &mut [u8]) {
    for b in data {
        *b = ulaw_encode(alaw_decode(*b));
    }
}

fn to_i16(s: f32) -> i16 {
    (s.clamp(-1.0, 1.0) * 32767.0).round() as i16
}

// ------------------------------------------------------------------------------- resampling

/// Linear-interpolation resampling of one channel, kept across calls so blocks join without
/// a click. Plenty for a camera's microphone, and it never allocates per sample.
#[derive(Debug, Clone)]
pub struct Resampler {
    step: f64,
    /// Where the next output sample falls, in input samples after `prev` (which is at -1).
    pos: f64,
    prev: f32,
}

impl Resampler {
    pub fn new(from: u32, to: u32) -> Self {
        Self { step: f64::from(from) / f64::from(to), pos: 0.0, prev: 0.0 }
    }

    pub fn process(&mut self, input: &[f32], out: &mut Vec<f32>) {
        let n = input.len();
        if n == 0 {
            return;
        }
        while self.pos <= (n - 1) as f64 {
            let i = self.pos.floor();
            let f = (self.pos - i) as f32;
            // Between `prev` and the first sample, or between two of this block's.
            let (a, b) = if i < 0.0 {
                (self.prev, input[0])
            } else {
                let i = i as usize;
                (input[i], input.get(i + 1).copied().unwrap_or(input[i]))
            };
            out.push(a + (b - a) * f);
            self.pos += self.step;
        }
        self.pos -= n as f64;
        self.prev = input[n - 1];
    }
}

// ------------------------------------------------------------------------------------ AAC

/// AAC-LC frames to mono samples (stereo is mixed down), at the stream's own rate.
pub struct AacDecoder {
    dec: symphonia_codec_aac::AacDecoder,
    rate: u32,
    buf: Vec<f32>,
}

impl AacDecoder {
    /// From the AudioSpecificConfig (the SDP's `config=`).
    pub fn new(config: &[u8]) -> Result<Self, String> {
        let mut p = AudioCodecParameters::new();
        p.for_codec(CODEC_ID_AAC).with_extra_data(config.to_vec().into_boxed_slice());
        let dec = symphonia_codec_aac::AacDecoder::try_new(&p, &AudioDecoderOptions::default())
            .map_err(|e| format!("can't decode this AAC: {e}"))?;
        let rate = dec.codec_params().sample_rate.filter(|r| RATES.contains(r)).ok_or("unusual AAC sample rate")?;
        Ok(Self { dec, rate, buf: Vec::new() })
    }

    pub fn sample_rate(&self) -> u32 {
        self.rate
    }

    /// Decode one raw frame, adding its samples to `out`.
    pub fn decode(&mut self, frame: &[u8], out: &mut Vec<f32>) -> Result<(), String> {
        if frame.is_empty() || frame.len() > MAX_AUDIO_FRAME {
            return Err("bad AAC frame size".into());
        }
        let pkt = PacketRef::new(0, SymTimestamp::new(0), SymDuration::new(1024), frame);
        let decoded = self.dec.decode_ref(&pkt).map_err(|e| format!("AAC: {e}"))?;
        let channels = decoded.spec().channels().count().max(1);
        decoded.copy_to_vec_interleaved(&mut self.buf);
        if channels == 1 {
            out.extend_from_slice(&self.buf);
        } else {
            out.extend(self.buf.chunks_exact(channels).map(|c| c.iter().sum::<f32>() / channels as f32));
        }
        Ok(())
    }
}

// ----------------------------------------------------------------------------- transcoding

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    Opus,
    Pcmu,
    Pcma,
}

impl Target {
    /// The RTP clock rate.
    pub fn clock_rate(self) -> u32 {
        match self {
            Self::Opus => 48_000,
            Self::Pcmu | Self::Pcma => 8000,
        }
    }
}

/// Packets are 20 ms.
const FRAME_MS: u32 = 20;
/// The Opus bit rate: a camera microphone in mono.
const OPUS_BITRATE: i32 = 32_000;

/// AAC to Opus or G.711, in 20 ms packets with RTP timestamps.
pub struct Transcoder {
    target: Target,
    dec: AacDecoder,
    rs: Option<Resampler>,
    enc: Option<OpusEncoder>,
    /// Samples at the encoder's rate, waiting for a full packet.
    pcm: Vec<f32>,
    decoded: Vec<f32>,
    /// Samples a packet takes at the encoder's rate.
    frame: usize,
    /// The next packet's RTP timestamp.
    next_ts: Option<u64>,
}

impl Transcoder {
    pub fn new(params: &AudioParams, target: Target) -> Result<Self, String> {
        if params.codec != AudioCodec::Aac {
            return Err("only AAC is transcoded".into());
        }
        let dec = AacDecoder::new(&params.config)?;
        let from = dec.sample_rate();
        // Opus takes 8, 12, 16, 24 or 48 kHz as it is; other rates go up to the next of those.
        let rate = match target {
            Target::Opus => [8000, 12_000, 16_000, 24_000, 48_000].into_iter().find(|&r| r >= from).unwrap_or(48_000),
            Target::Pcmu | Target::Pcma => 8000,
        };
        let enc = match target {
            Target::Opus => {
                let mut e = OpusEncoder::new(rate as i32, 1, Application::Audio).map_err(|e| format!("Opus: {e}"))?;
                e.bitrate_bps = OPUS_BITRATE;
                Some(e)
            }
            _ => None,
        };
        Ok(Self {
            target,
            dec,
            rs: (rate != from).then(|| Resampler::new(from, rate)),
            enc,
            pcm: Vec::new(),
            decoded: Vec::new(),
            frame: (rate * FRAME_MS / 1000) as usize,
            next_ts: None,
        })
    }

    pub fn target(&self) -> Target {
        self.target
    }

    /// One camera frame (`ts90`: 90 kHz) in; whole packets out, each with its RTP timestamp in
    /// the target's clock. A jump in the camera's timing (a reconnect, lost audio) starts the
    /// timestamps again from the camera's.
    pub fn push(&mut self, ts90: u64, frame: &[u8]) -> Result<Vec<(u64, Vec<u8>)>, String> {
        let clock = u64::from(self.target.clock_rate());
        let ts = (u128::from(ts90) * u128::from(clock) / 90_000) as u64;
        // Clock ticks per sample at the encoder's rate (48 kHz Opus fed 16 kHz: 3).
        let per_sample = clock / (self.frame as u64 * 1000 / u64::from(FRAME_MS)).max(1);
        let expected = self.next_ts.map(|n| n + self.pcm.len() as u64 * per_sample);
        if expected.is_none_or(|e| e.abs_diff(ts) > clock / 2) {
            self.pcm.clear();
            self.next_ts = Some(ts);
        }
        self.decoded.clear();
        self.dec.decode(frame, &mut self.decoded)?;
        match &mut self.rs {
            Some(rs) => rs.process(&self.decoded, &mut self.pcm),
            None => self.pcm.extend_from_slice(&self.decoded),
        }
        let mut out = Vec::new();
        let ticks = clock * u64::from(FRAME_MS) / 1000;
        while self.pcm.len() >= self.frame {
            let block: Vec<f32> = self.pcm.drain(..self.frame).collect();
            let packet = match (&mut self.enc, self.target) {
                (Some(enc), _) => {
                    let mut buf = vec![0u8; MAX_PACKET_BYTES];
                    let n = enc.encode(&block, self.frame, &mut buf).map_err(|e| format!("Opus: {e}"))?;
                    buf.truncate(n);
                    buf
                }
                (None, Target::Pcma) => block.iter().map(|&s| alaw_encode(to_i16(s))).collect(),
                (None, _) => block.iter().map(|&s| ulaw_encode(to_i16(s))).collect(),
            };
            let ts = self.next_ts.unwrap_or(0);
            self.next_ts = Some(ts + ticks);
            out.push((ts, packet));
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn g711_matches_the_reference_points_and_round_trips() {
        assert_eq!(ulaw_encode(0), 0xff);
        assert_eq!(ulaw_encode(-1), 0x7f);
        assert_eq!(ulaw_encode(i16::MAX), 0x80);
        assert_eq!(ulaw_encode(i16::MIN), 0x00);
        assert_eq!(alaw_encode(0), 0xd5);
        assert_eq!(alaw_encode(i16::MAX), 0xaa);
        assert_eq!(alaw_encode(i16::MIN), 0x2a);
        assert_eq!(ulaw_decode(0xff), 0);
        assert_eq!(alaw_decode(0xd5), 8);
        for s in (-32768i32..=32767).step_by(97) {
            let s = s as i16;
            let tol = (i32::from(s).abs() / 16).max(16);
            let u = i32::from(ulaw_decode(ulaw_encode(s)));
            assert!((u - i32::from(s)).abs() <= tol, "μ-law {s} came back {u}");
            let a = i32::from(alaw_decode(alaw_encode(s)));
            assert!((a - i32::from(s)).abs() <= tol, "A-law {s} came back {a}");
        }
        // Every code decodes and encodes back to itself (except μ-law's two zeros).
        for b in 0..=255u8 {
            assert_eq!(alaw_encode(alaw_decode(b)), b, "A-law {b:#x}");
            if b != 0x7f {
                assert_eq!(ulaw_encode(ulaw_decode(b)), b, "μ-law {b:#x}");
            }
        }
        let mut d = [0xffu8, 0x80, 0x00];
        ulaw_to_alaw(&mut d);
        assert_eq!(d, [0xd5, 0xaa, 0x2a]);
        alaw_to_ulaw(&mut d);
        // A-law has no zero: its smallest step (+8) comes back as μ-law's +8.
        assert_eq!(ulaw_decode(d[0]), 8);
    }

    #[test]
    fn resampling_keeps_the_rate_and_joins_blocks() {
        let tone = |rate: u32, n: usize| -> Vec<f32> {
            (0..n).map(|i| (i as f32 * 440.0 * std::f32::consts::TAU / rate as f32).sin()).collect()
        };
        let input = tone(44_100, 44_100);
        let mut whole = Vec::new();
        Resampler::new(44_100, 48_000).process(&input, &mut whole);
        assert!((whole.len() as i64 - 48_000).abs() <= 1, "{}", whole.len());
        let mut parts = Vec::new();
        let mut rs = Resampler::new(44_100, 48_000);
        for c in input.chunks(1000) {
            rs.process(c, &mut parts);
        }
        assert_eq!(parts.len(), whole.len());
        assert!(parts.iter().zip(&whole).all(|(a, b)| (a - b).abs() < 1e-5), "blocks join seamlessly");
        // A 440 Hz tone is still 440 Hz: compare against the tone made at 48 kHz.
        let want = tone(48_000, whole.len());
        let err = whole.iter().zip(&want).map(|(a, b)| (a - b).abs()).fold(0.0f32, f32::max);
        assert!(err < 0.02, "{err}");
        let mut down = Vec::new();
        Resampler::new(16_000, 8000).process(&tone(16_000, 1600), &mut down);
        assert_eq!(down.len(), 800);
    }

    #[test]
    fn webcodecs_names() {
        let p = |codec, config: &[u8]| AudioParams { codec, sample_rate: 16_000, channels: 1, config: config.to_vec() };
        assert_eq!(p(AudioCodec::Aac, &[0x14, 0x08]).webcodecs(), "mp4a.40.2");
        assert_eq!(p(AudioCodec::Pcmu, &[]).webcodecs(), "ulaw");
        assert_eq!(p(AudioCodec::Pcma, &[]).webcodecs(), "alaw");
        assert_eq!(p(AudioCodec::Opus, &[]).webcodecs(), "opus");
        assert!(p(AudioCodec::Aac, &[0x14, 0x08]).sane());
        assert!(!p(AudioCodec::Aac, &[]).sane(), "AAC needs its config");
        assert!(!AudioParams { sample_rate: 96_000, ..p(AudioCodec::Pcmu, &[]) }.sane());
        assert_eq!(AudioCodec::from_encoding("MPEG4-GENERIC"), Some(AudioCodec::Aac));
        assert_eq!(AudioCodec::from_encoding("G726-32"), None);
    }

    #[test]
    fn garbage_aac_is_refused_without_panicking() {
        assert!(AacDecoder::new(&[]).is_err());
        assert!(AacDecoder::new(&[0xff, 0xff]).is_err());
        // 16 kHz mono AAC-LC.
        let mut d = AacDecoder::new(&[0x14, 0x08]).unwrap();
        assert_eq!(d.sample_rate(), 16_000);
        let mut out = Vec::new();
        for junk in [&[0u8; 1][..], &[0xff; 300], &vec![0x55; MAX_AUDIO_FRAME + 1]] {
            let _ = d.decode(junk, &mut out);
        }
        assert!(d.decode(&[], &mut out).is_err());
    }
}
