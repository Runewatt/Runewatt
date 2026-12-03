//! A Wyoming client (docs/voice.md): how Runewatt talks to speech-to-text, text-to-speech and
//! wake-word services, and later to satellites.
//!
//! The protocol (Wyoming 1.11, MIT): each event is one line of JSON (`type`, `data`, and the
//! lengths of what follows), then `data_length` bytes of JSON merged over `data`, then
//! `payload_length` bytes of payload (audio). Every size is capped here, a service that talks too
//! long is cut off, and Wyoming has no encryption or sign-in: Runewatt sends services nothing but
//! audio and text.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::time::Duration;
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;

pub mod pocket;
pub mod satellite;
pub mod services;
pub mod wav;

/// The longest header line.
const MAX_HEADER: u64 = 64 * 1024;
/// The most data after a header.
const MAX_DATA: usize = 1024 * 1024;
/// The largest payload in one event: an audio chunk is a few kilobytes.
const MAX_PAYLOAD: usize = 4 * 1024 * 1024;
/// The most audio a service may send back for one request: about ten minutes at 22 kHz.
const MAX_AUDIO: usize = 32 * 1024 * 1024;
/// The most events in one answer.
const MAX_EVENTS: usize = 100_000;
/// How long to wait for a connection.
pub const CONNECT_FOR: Duration = Duration::from_secs(5);
/// How long a whole request may take.
pub const ANSWER_FOR: Duration = Duration::from_secs(60);
/// The protocol version Runewatt speaks.
const VERSION: &str = "1.11.0";

/// One event.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Event {
    pub kind: String,
    pub data: Map<String, Value>,
    pub payload: Vec<u8>,
}

impl Event {
    pub fn new(kind: &str, data: Value) -> Self {
        Event { kind: kind.into(), data: data.as_object().cloned().unwrap_or_default(), payload: vec![] }
    }

    fn str(&self, key: &str) -> Option<&str> {
        self.data.get(key).and_then(Value::as_str)
    }
}

#[derive(Debug)]
pub enum Error {
    Io(std::io::Error),
    /// The service broke the protocol, or said too much.
    Protocol(String),
    /// The service answered with an `error` event.
    Service(String),
    TimedOut,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Io(e) => write!(f, "{e}"),
            Error::Protocol(m) => write!(f, "the service doesn't speak Wyoming: {m}"),
            Error::Service(m) => write!(f, "the service said: {m}"),
            Error::TimedOut => write!(f, "the service didn't answer in time"),
        }
    }
}

impl std::error::Error for Error {}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Error::Io(e)
    }
}

fn bad(m: impl Into<String>) -> Error {
    Error::Protocol(m.into())
}

/// The next event, or `None` at the end of the stream.
pub async fn read_event<R: AsyncBufRead + Unpin>(r: &mut R) -> Result<Option<Event>, Error> {
    let mut line = Vec::new();
    (&mut *r).take(MAX_HEADER + 1).read_until(b'\n', &mut line).await?;
    if line.is_empty() {
        return Ok(None);
    }
    if line.last() != Some(&b'\n') {
        return Err(if line.len() as u64 > MAX_HEADER { bad("header too long") } else { bad("cut off") });
    }
    let header: Value = serde_json::from_slice(&line).map_err(|e| bad(format!("header: {e}")))?;
    let kind = header.get("type").and_then(Value::as_str).ok_or_else(|| bad("no type"))?.to_owned();
    let len = |k: &str| -> Result<usize, Error> {
        match header.get(k) {
            None | Some(Value::Null) => Ok(0),
            Some(v) => v.as_u64().and_then(|n| usize::try_from(n).ok()).ok_or_else(|| bad(format!("bad {k}"))),
        }
    };
    let (data_len, payload_len) = (len("data_length")?, len("payload_length")?);
    if data_len > MAX_DATA || payload_len > MAX_PAYLOAD {
        return Err(bad("event too large"));
    }
    let mut data = match header.get("data") {
        Some(Value::Object(m)) => m.clone(),
        None | Some(Value::Null) => Map::new(),
        Some(_) => return Err(bad("data isn't an object")),
    };
    if data_len > 0 {
        let mut buf = vec![0; data_len];
        r.read_exact(&mut buf).await?;
        match serde_json::from_slice(&buf).map_err(|e| bad(format!("data: {e}")))? {
            Value::Object(more) => data.extend(more),
            _ => return Err(bad("data isn't an object")),
        }
    }
    let mut payload = vec![0; payload_len];
    r.read_exact(&mut payload).await?;
    Ok(Some(Event { kind, data, payload }))
}

/// Write an event as the reference library does: data in its own block after the header.
pub async fn write_event<W: AsyncWrite + Unpin>(w: &mut W, e: &Event) -> Result<(), Error> {
    let mut header = json!({"type": e.kind, "version": VERSION});
    let data = if e.data.is_empty() { vec![] } else { serde_json::to_vec(&e.data).map_err(|e| bad(e.to_string()))? };
    if !data.is_empty() {
        header["data_length"] = json!(data.len());
    }
    if !e.payload.is_empty() {
        header["payload_length"] = json!(e.payload.len());
    }
    let mut out = serde_json::to_vec(&header).map_err(|e| bad(e.to_string()))?;
    out.push(b'\n');
    out.extend_from_slice(&data);
    out.extend_from_slice(&e.payload);
    w.write_all(&out).await?;
    w.flush().await?;
    Ok(())
}

/// A field that may be `null`, read as its default: services send `"speakers": null`.
fn or_default<'de, D: serde::Deserializer<'de>, T: Default + Deserialize<'de>>(d: D) -> Result<T, D::Error> {
    Ok(Option::<T>::deserialize(d)?.unwrap_or_default())
}

/// Who made a model or program, and where it comes from.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Attribution {
    pub name: String,
    pub url: String,
}

/// A model, voice or program a service offers.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Artifact {
    pub name: String,
    pub attribution: Attribution,
    #[serde(deserialize_with = "or_default")]
    pub installed: bool,
    pub description: Option<String>,
    pub version: Option<String>,
    /// Models and voices: the languages they know.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    #[serde(deserialize_with = "or_default")]
    pub languages: Vec<String>,
    /// Voices: their speakers.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    #[serde(deserialize_with = "or_default")]
    pub speakers: Vec<Speaker>,
    /// Wake-word models: the phrase.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub phrase: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Speaker {
    pub name: String,
}

/// A program a service runs: speech-to-text, text-to-speech, wake words, and so on.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Program {
    #[serde(flatten)]
    pub about: Artifact,
    /// Speech-to-text, wake words, intents: the models.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    #[serde(deserialize_with = "or_default")]
    pub models: Vec<Artifact>,
    /// Text-to-speech: the voices.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    #[serde(deserialize_with = "or_default")]
    pub voices: Vec<Artifact>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    #[serde(deserialize_with = "or_default")]
    pub supports_transcript_streaming: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    #[serde(deserialize_with = "or_default")]
    pub supports_synthesize_streaming: bool,
}

/// What a service offers: its answer to `describe`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Info {
    #[serde(deserialize_with = "or_default")]
    pub asr: Vec<Program>,
    #[serde(deserialize_with = "or_default")]
    pub tts: Vec<Program>,
    #[serde(deserialize_with = "or_default")]
    pub wake: Vec<Program>,
    #[serde(deserialize_with = "or_default")]
    pub handle: Vec<Program>,
    #[serde(deserialize_with = "or_default")]
    pub intent: Vec<Program>,
    #[serde(deserialize_with = "or_default")]
    pub mic: Vec<Program>,
    #[serde(deserialize_with = "or_default")]
    pub snd: Vec<Program>,
    /// Set when it's a satellite.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub satellite: Option<Map<String, Value>>,
}

impl Info {
    /// The languages its speech-to-text and text-to-speech know.
    pub fn languages(&self) -> Vec<String> {
        let mut out: Vec<String> = (self.asr.iter().flat_map(|p| &p.models))
            .chain(self.tts.iter().flat_map(|p| &p.voices))
            .flat_map(|a| a.languages.iter().cloned())
            .collect();
        out.sort();
        out.dedup();
        out
    }
}

/// Audio: 16-bit little-endian samples, interleaved by channel, as Wyoming sends it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Audio {
    pub rate: u32,
    /// Bytes per sample.
    pub width: u16,
    pub channels: u16,
    pub samples: Vec<u8>,
}

impl Audio {
    fn format(&self) -> Value {
        json!({"rate": self.rate, "width": self.width, "channels": self.channels})
    }

    /// How long it plays.
    pub fn duration(&self) -> Duration {
        let per_second = self.rate as u64 * self.width as u64 * self.channels as u64;
        if per_second == 0 {
            Duration::ZERO
        } else {
            Duration::from_secs_f64(self.samples.len() as f64 / per_second as f64)
        }
    }
}

/// A connection to one service.
pub struct Client {
    stream: BufReader<TcpStream>,
}

impl Client {
    /// Connect to `host:port`.
    pub async fn connect(addr: &str) -> Result<Self, Error> {
        let stream =
            tokio::time::timeout(CONNECT_FOR, TcpStream::connect(addr)).await.map_err(|_| Error::TimedOut)??;
        stream.set_nodelay(true)?;
        Ok(Client { stream: BufReader::new(stream) })
    }

    pub async fn send(&mut self, e: &Event) -> Result<(), Error> {
        write_event(self.stream.get_mut(), e).await
    }

    /// The next event; the end of the stream before an answer is an error.
    pub async fn next(&mut self) -> Result<Event, Error> {
        let e = read_event(&mut self.stream).await?.ok_or_else(|| bad("it hung up"))?;
        if e.kind == "error" {
            return Err(Error::Service(e.str("text").unwrap_or("an error").to_owned()));
        }
        Ok(e)
    }

    /// Choose which of its programs answers, for the rest of the connection.
    pub async fn select(&mut self, program: &str) -> Result<(), Error> {
        self.send(&Event::new("select-program", json!({"name": program}))).await
    }
}

/// Run `f` with a fresh connection, within [`ANSWER_FOR`].
async fn with<T>(addr: &str, f: impl AsyncFnOnce(&mut Client) -> Result<T, Error>) -> Result<T, Error> {
    tokio::time::timeout(ANSWER_FOR, async {
        let mut c = Client::connect(addr).await?;
        f(&mut c).await
    })
    .await
    .map_err(|_| Error::TimedOut)?
}

/// What a service offers.
pub async fn describe(addr: &str) -> Result<Info, Error> {
    with(addr, async |c| {
        c.send(&Event::new("describe", json!({}))).await?;
        for _ in 0..MAX_EVENTS {
            let e = c.next().await?;
            if e.kind == "info" {
                return serde_json::from_value(Value::Object(e.data)).map_err(|e| bad(format!("info: {e}")));
            }
        }
        Err(bad("no info"))
    })
    .await
}

/// About this much audio goes in each chunk.
const CHUNK_SAMPLES: usize = 1024;

/// What was said in `audio`: speech-to-text.
pub async fn transcribe(
    addr: &str,
    program: Option<&str>,
    language: Option<&str>,
    audio: &Audio,
) -> Result<String, Error> {
    with(addr, async |c| {
        if let Some(p) = program {
            c.select(p).await?;
        }
        let mut ask = json!({});
        if let Some(l) = language {
            ask["language"] = json!(l);
        }
        c.send(&Event::new("transcribe", ask)).await?;
        c.send(&Event::new("audio-start", audio.format())).await?;
        let chunk = (CHUNK_SAMPLES * audio.width as usize * audio.channels as usize).max(1);
        for part in audio.samples.chunks(chunk) {
            let mut e = Event::new("audio-chunk", audio.format());
            e.payload = part.to_vec();
            c.send(&e).await?;
        }
        c.send(&Event::new("audio-stop", json!({}))).await?;
        for _ in 0..MAX_EVENTS {
            let e = c.next().await?;
            if e.kind == "transcript" {
                return Ok(e.str("text").unwrap_or_default().trim().to_owned());
            }
        }
        Err(bad("no transcript"))
    })
    .await
}

/// Which voice says it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Voice {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub speaker: Option<String>,
}

/// `text`, said: text-to-speech.
pub async fn synthesize(addr: &str, program: Option<&str>, text: &str, voice: &Voice) -> Result<Audio, Error> {
    with(addr, async |c| {
        if let Some(p) = program {
            c.select(p).await?;
        }
        let mut ask = json!({"text": text});
        if *voice != Voice::default() {
            ask["voice"] = serde_json::to_value(voice).map_err(|e| bad(e.to_string()))?;
        }
        c.send(&Event::new("synthesize", ask)).await?;
        let mut audio: Option<Audio> = None;
        for _ in 0..MAX_EVENTS {
            let e = c.next().await?;
            let num = |k: &str| e.data.get(k).and_then(Value::as_u64);
            match e.kind.as_str() {
                "audio-start" => {
                    let (Some(rate), Some(width), Some(channels)) = (num("rate"), num("width"), num("channels")) else {
                        return Err(bad("audio-start without its format"));
                    };
                    if !(1..=4).contains(&width) || !(1..=8).contains(&channels) || !(1..=384_000).contains(&rate) {
                        return Err(bad("an audio format Runewatt can't play"));
                    }
                    audio = Some(Audio {
                        rate: rate as u32,
                        width: width as u16,
                        channels: channels as u16,
                        samples: vec![],
                    });
                }
                "audio-chunk" => {
                    let a = audio.as_mut().ok_or_else(|| bad("audio before audio-start"))?;
                    if a.samples.len() + e.payload.len() > MAX_AUDIO {
                        return Err(bad("too much audio"));
                    }
                    a.samples.extend_from_slice(&e.payload);
                }
                "audio-stop" => return audio.ok_or_else(|| bad("audio-stop before audio-start")),
                _ => {}
            }
        }
        Err(bad("the audio never ended"))
    })
    .await
}

#[cfg(test)]
pub(crate) mod tests;
