//! Running a pipeline: HA's `assist_pipeline/run`, from a typed sentence (`start_stage` `intent`)
//! or from text to say (`tts`). Its events are HA's: `run-start`, `intent-start`, `intent-end`,
//! `tts-start`, `tts-end`, `error` and `run-end`. Spoken answers are kept a while at
//! `/api/tts_proxy/<token>.wav`, where a player can fetch them without signing in: the token is
//! the key.
//!
//! Speech in (`stt`) takes 16 kHz, 16-bit mono audio from a channel: a satellite's microphone, or
//! over the WebSocket, binary frames as HA takes them (`run-start` names the
//! `stt_binary_handler_id`; each frame starts with that byte, and one with nothing after it ends
//! the audio), at `input.sample_rate`. It listens until the command ends ([`super::vad`]), the
//! audio stops, or 16 seconds pass, then the pipeline's speech-to-text service writes it down.
//! Wake words are the satellite's own.

use super::vad::{Heard, Segmenter};
use super::{AGENT, Pipeline, Pipelines};
use crate::conversation::{Agent, Request};
use crate::wyoming::{Audio, Voice, synthesize, transcribe, wav};
use parking_lot::Mutex;
use runewatt_api::ext::{EventSink, SubscriptionStarter, WsError, WsRequest};
use runewatt_api::routes::RouteSpec;
use runewatt_api::scope::Need;
use runewatt_core::Context;
use serde_json::{Value, json};
use std::collections::VecDeque;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// How long a spoken answer can be fetched.
const KEEP_FOR: Duration = Duration::from_secs(600);
/// The most spoken answers kept, and their most bytes.
const KEEP_MAX: usize = 64;
const KEEP_BYTES: usize = 64 * 1024 * 1024;
/// The longest text one run says.
pub(super) const MAX_SAY: usize = 1000;
/// The longest a command is listened for, and the most audio kept of it.
const LISTEN_FOR: Duration = Duration::from_secs(16);
const MAX_HEARD: usize = 16 * 32_000;

/// A failed stage: HA's error code, and what went wrong.
type Failed = (&'static str, String);

/// A spoken answer: its token, its WAV, and until when it's kept.
type Kept = (String, Arc<Vec<u8>>, Instant);

/// Spoken answers, by token.
#[derive(Default)]
pub struct Spoken {
    items: Mutex<VecDeque<Kept>>,
}

impl Spoken {
    /// Keep a WAV; its token.
    pub fn put(&self, wav: Vec<u8>) -> String {
        let token = hex::encode(rand::random::<[u8; 16]>());
        let mut items = self.items.lock();
        let now = Instant::now();
        items.retain(|(_, _, until)| *until > now);
        items.push_back((token.clone(), Arc::new(wav), now + KEEP_FOR));
        while items.len() > KEEP_MAX || items.iter().map(|(_, w, _)| w.len()).sum::<usize>() > KEEP_BYTES {
            items.pop_front();
        }
        token
    }

    pub fn get(&self, token: &str) -> Option<Arc<Vec<u8>>> {
        let now = Instant::now();
        self.items.lock().iter().find(|(t, _, until)| t == token && *until > now).map(|(_, w, _)| w.clone())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Stage {
    WakeWord,
    Stt,
    Intent,
    Tts,
}

impl Stage {
    fn parse(s: &str) -> Option<Stage> {
        Some(match s {
            "wake_word" => Stage::WakeWord,
            "stt" => Stage::Stt,
            "intent" => Stage::Intent,
            "tts" => Stage::Tts,
            _ => return None,
        })
    }
}

/// One run, checked.
pub struct Run {
    pub pipeline: Pipeline,
    pub start: Stage,
    pub end: Stage,
    pub text: String,
    /// Speech in, for a run that starts at `stt`: 16 kHz, 16-bit mono chunks. Closing it is
    /// `audio-stop`.
    pub audio: Option<tokio::sync::mpsc::Receiver<Vec<u8>>>,
    /// The WebSocket binary stream the audio comes on, for `run-start` to name.
    pub binary_handler: Option<u8>,
    /// Where it was said (an area id): a satellite's area.
    pub area: Option<String>,
    /// The device it was said on: a satellite's.
    pub device_id: Option<String>,
    pub conversation_id: Option<String>,
    pub scopes: Option<Arc<runewatt_api::scope::ScopeSet>>,
    pub context: Context,
}

impl Pipelines {
    /// Let runs reach the conversation agent.
    pub fn with_agent(&self, agent: Arc<Agent>) {
        let _ = self.agent.set(agent);
    }

    /// The conversation agent, once it's running.
    pub fn agent(&self) -> Option<&Arc<Agent>> {
        self.agent.get()
    }

    /// The run a `assist_pipeline/run` message asks for.
    pub fn run_for(&self, req: &WsRequest) -> Result<Run, WsError> {
        let stage = |k: &str| {
            let s = req.str(k).ok_or_else(|| WsError::invalid(format!("{k} is required")))?;
            Stage::parse(s).ok_or_else(|| WsError::invalid(format!("{k} is wake_word, stt, intent or tts")))
        };
        let (start, end) = (stage("start_stage")?, stage("end_stage")?);
        if end < start {
            return Err(WsError::invalid("end_stage comes before start_stage"));
        }
        if start < Stage::Stt {
            return Err(WsError::invalid("wake words are heard by satellites; start at stt, intent or tts"));
        }
        // Voice is for the people of the home, not for a dashboard's share link or a code card.
        if req.scopes.is_share() || req.scopes.is_card() {
            return Err(WsError::unauthorized());
        }
        let pipeline = self.get(req.str("pipeline")).ok_or_else(|| WsError::not_found("no such pipeline"))?;
        let (text, audio, binary_handler) = if start == Stage::Stt {
            let rate = match req.msg.pointer("/input/sample_rate") {
                None | Some(Value::Null) => Some(16_000),
                Some(v) => v.as_u64(),
            };
            let Some(rate) = rate.filter(|r| (8_000..=48_000).contains(r)) else {
                return Err(WsError::invalid("input.sample_rate is a whole number from 8000 to 48000"));
            };
            let (id, frames) =
                req.binary.open().ok_or_else(|| WsError::invalid("too many audio streams on this connection"))?;
            (String::new(), Some(at_16k(frames, rate as u32)), Some(id))
        } else {
            let text = req.msg.pointer("/input/text").and_then(Value::as_str).unwrap_or("").trim().to_owned();
            if text.is_empty() || text.chars().count() > MAX_SAY {
                return Err(WsError::invalid(format!("input.text is required, up to {MAX_SAY} characters")));
            }
            (text, None, None)
        };
        Ok(Run {
            pipeline,
            start,
            end,
            text,
            audio,
            binary_handler,
            area: None,
            device_id: None,
            conversation_id: req.str("conversation_id").map(str::to_owned),
            scopes: Some(req.scopes.clone()),
            context: req.context(),
        })
    }

    /// Run it, telling `emit` each event as HA does.
    pub async fn run(&self, mut r: Run, emit: &(dyn Fn(Value) -> bool + Send + Sync)) {
        let send = |kind: &str, data: Value| {
            let at = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Micros, true);
            emit(json!({"type": kind, "data": data, "timestamp": at}))
        };
        let p = &r.pipeline;
        let fail = |code: &str, message: String| {
            send("error", json!({"code": code, "message": message}));
            send("run-end", Value::Null);
        };
        let runner = json!({"stt_binary_handler_id": r.binary_handler, "timeout": 300});
        let conversation_id = r.conversation_id.clone();
        if !send(
            "run-start",
            json!({"pipeline": p.id, "language": p.language, "conversation_id": conversation_id, "runner_data": runner}),
        ) {
            return;
        }
        if r.start == Stage::WakeWord {
            return fail("wake-word-not-supported", "wake words are heard by the satellite".into());
        }
        if r.start == Stage::Stt {
            let heard = self.listen(p, r.audio.as_mut(), &send).await;
            // Heard: what the client sends now is dropped, not kept until the run ends.
            r.audio = None;
            match heard {
                Ok(text) => r.text = text,
                Err((code, message)) => return fail(code, message),
            }
        }
        let mut say = r.text.clone();
        if r.start <= Stage::Intent && r.end >= Stage::Intent {
            let Some(agent) = self.agent.get() else {
                return fail("intent-not-supported", "the agent isn't running".into());
            };
            send(
                "intent-start",
                json!({
                    "engine": AGENT, "language": p.conversation_language, "intent_input": r.text,
                    "conversation_id": conversation_id, "device_id": r.device_id, "prefer_local_intents": p.prefer_local_intents,
                }),
            );
            let reply = agent
                .process(Request {
                    text: r.text.clone(),
                    language: Some(p.conversation_language.clone()),
                    area: r.area.clone(),
                    device_id: r.device_id.clone(),
                    scopes: r.scopes.clone(),
                    context: r.context.clone(),
                    conversation_id: conversation_id.clone(),
                })
                .await;
            say = reply.speech.clone();
            send("intent-end", json!({"processed_locally": true, "intent_output": reply.to_json()}));
        }
        if r.end == Stage::Tts {
            let Some(engine) = &p.tts_engine else {
                return fail("tts-not-supported", format!("the {} pipeline has no text-to-speech", p.name));
            };
            let Some(service) = self.services.for_entity(engine) else {
                return fail("tts-not-supported", format!("{engine} isn't a text-to-speech service any more"));
            };
            let voice = Voice { name: p.tts_voice.clone(), language: p.tts_language.clone(), speaker: None };
            send(
                "tts-start",
                json!({"engine": engine, "language": p.tts_language.clone().unwrap_or_else(|| p.language.clone()), "voice": p.tts_voice, "tts_input": say}),
            );
            match synthesize(&service.address(), None, &say, &voice).await {
                Ok(audio) => {
                    let token = format!("{}.wav", self.spoken.put(wav::encode(&audio)));
                    let url = format!("/api/tts_proxy/{token}");
                    send(
                        "tts-end",
                        json!({"tts_output": {"media_id": format!("media-source://tts/{token}"), "token": token, "url": url, "mime_type": "audio/wav"}}),
                    );
                }
                Err(e) => return fail("tts-failed", format!("{}: {e}", service.name)),
            }
        }
        send("run-end", Value::Null);
    }

    /// The `stt` stage: audio until the command ends, then its words.
    async fn listen(
        &self,
        p: &Pipeline,
        audio: Option<&mut tokio::sync::mpsc::Receiver<Vec<u8>>>,
        send: &impl Fn(&str, Value) -> bool,
    ) -> Result<String, Failed> {
        let Some(engine) = &p.stt_engine else {
            return Err(("stt-provider-missing", format!("the {} pipeline has no speech-to-text", p.name)));
        };
        let Some(service) = self.services.for_entity(engine) else {
            return Err(("stt-provider-missing", format!("{engine} isn't a speech-to-text service any more")));
        };
        let Some(audio) = audio else {
            return Err(("stt-stream-failed", "no audio came".into()));
        };
        let language = p.stt_language.clone().unwrap_or_else(|| p.language.clone());
        let metadata = json!({"language": language, "format": "wav", "codec": "pcm", "bit_rate": 16, "sample_rate": 16000, "channel": 1});
        send("stt-start", json!({"engine": engine, "metadata": metadata}));
        let (mut seg, mut heard, mut stopped) = (Segmenter::default(), Vec::new(), false);
        let until = tokio::time::Instant::now() + LISTEN_FOR;
        loop {
            let chunk = match tokio::time::timeout_at(until, audio.recv()).await {
                Ok(Some(c)) => c,
                Ok(None) => {
                    stopped = true;
                    break;
                }
                Err(_) => break,
            };
            heard.extend_from_slice(&chunk[..chunk.len().min(MAX_HEARD.saturating_sub(heard.len()))]);
            let mut over = false;
            for h in seg.feed(&chunk) {
                match h {
                    Heard::Started(ms) => {
                        send("stt-vad-start", json!({"timestamp": ms}));
                    }
                    Heard::Ended(ms) => {
                        send("stt-vad-end", json!({"timestamp": ms}));
                        over = true;
                    }
                    Heard::TimedOut(_) => over = true,
                    Heard::Nothing => {}
                }
            }
            if over || heard.len() >= MAX_HEARD {
                break;
            }
        }
        // Silence isn't sent to be written down: speech-to-text makes up words for it. Audio
        // its sender stopped is, as the sender knows when someone spoke.
        if heard.is_empty() || (!seg.started() && !stopped) {
            return Err(("stt-no-text-recognized", "no speech was heard".into()));
        }
        let said = Audio { rate: 16_000, width: 2, channels: 1, samples: heard };
        let text = transcribe(&service.address(), None, Some(&language), &said)
            .await
            .map_err(|e| ("stt-stream-failed", format!("{}: {e}", service.name)))?;
        let text = text.trim().to_owned();
        if text.is_empty() {
            return Err(("stt-no-text-recognized", "no words were heard".into()));
        }
        send("stt-end", json!({"stt_output": {"text": text}}));
        Ok(text)
    }

    /// `assist_pipeline/run`, checked now, then run as a subscription.
    pub fn subscribe_run(self: &Arc<Self>, req: &WsRequest) -> Result<SubscriptionStarter, WsError> {
        let run = self.run_for(req)?;
        let me = self.clone();
        Ok(Box::new(move |sink: EventSink| {
            tokio::spawn(async move {
                let emit = move |v: Value| sink(v);
                me.run(run, &emit).await;
            })
        }))
    }

    /// A spoken answer, by its token (`<token>.wav`).
    pub fn spoken(&self, file: &str) -> Option<Arc<Vec<u8>>> {
        self.spoken.get(file.strip_suffix(".wav")?)
    }
}

/// 16-bit mono audio at `rate`, as 16 kHz, in whole samples: a frame with an odd byte leaves it
/// for the next, so a sample split across frames isn't heard a byte out.
fn at_16k(mut frames: tokio::sync::mpsc::Receiver<Vec<u8>>, rate: u32) -> tokio::sync::mpsc::Receiver<Vec<u8>> {
    let (tx, rx) = tokio::sync::mpsc::channel(runewatt_api::ext::BINARY_QUEUE);
    tokio::spawn(async move {
        let mut odd: Option<u8> = None;
        while let Some(f) = frames.recv().await {
            let mut samples = Vec::with_capacity(f.len() + 1);
            samples.extend(odd.take());
            samples.extend_from_slice(&f);
            if samples.len() % 2 == 1 {
                odd = samples.pop();
            }
            if samples.is_empty() {
                continue;
            }
            let samples = if rate == 16_000 {
                samples
            } else {
                let a = Audio { rate, width: 2, channels: 1, samples };
                let Some(a) = crate::wyoming::services::convert(&a, 16_000, 1) else { continue };
                a.samples
            };
            if tx.send(samples).await.is_err() {
                return;
            }
        }
    });
    rx
}

/// `GET /api/tts_proxy/<token>.wav`: a spoken answer, for whatever plays it.
pub fn routes(pipelines: Arc<Pipelines>) -> Vec<RouteSpec> {
    vec![
        RouteSpec::get(
            "/api/tts_proxy/{file}",
            "tts_proxy",
            "voice",
            Need::Public,
            "A spoken answer from a pipeline run, by the token its tts-end event gave (for ten minutes)",
            move || {
                let p = pipelines.clone();
                axum::routing::get(move |axum::extract::Path(file): axum::extract::Path<String>| {
                    let p = p.clone();
                    async move {
                        use axum::http::{StatusCode, header};
                        use axum::response::IntoResponse;
                        match p.spoken(&file) {
                            Some(w) => (
                                StatusCode::OK,
                                [(header::CONTENT_TYPE, "audio/wav"), (header::CACHE_CONTROL, "private, max-age=600")],
                                w.as_ref().clone(),
                            )
                                .into_response(),
                            None => StatusCode::NOT_FOUND.into_response(),
                        }
                    }
                })
            },
        )
        .not_for_agents(),
    ]
}
