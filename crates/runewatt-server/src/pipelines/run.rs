//! Running a pipeline: HA's `assist_pipeline/run`, from a typed sentence (`start_stage` `intent`)
//! or from text to say (`tts`). Its events are HA's: `run-start`, `intent-start`, `intent-end`,
//! `tts-start`, `tts-end`, `error` and `run-end`. Spoken answers are kept a while at
//! `/api/tts_proxy/<token>.wav`, where a player can fetch them without signing in: the token is
//! the key. Speech in (`stt`, `wake_word`) comes with push-to-talk and satellites.

use super::{AGENT, Pipeline, Pipelines};
use crate::conversation::{Agent, Request};
use crate::wyoming::{Voice, synthesize, wav};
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
    pub conversation_id: Option<String>,
    pub scopes: Option<Arc<runewatt_api::scope::ScopeSet>>,
    pub context: Context,
}

impl Pipelines {
    /// Let runs reach the conversation agent.
    pub fn with_agent(&self, agent: Arc<Agent>) {
        let _ = self.agent.set(agent);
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
        if start < Stage::Intent {
            return Err(WsError::invalid("speech in comes with push-to-talk and satellites; start at intent or tts"));
        }
        let text = req.msg.pointer("/input/text").and_then(Value::as_str).unwrap_or("").trim().to_owned();
        if text.is_empty() || text.chars().count() > MAX_SAY {
            return Err(WsError::invalid(format!("input.text is required, up to {MAX_SAY} characters")));
        }
        let pipeline = self.get(req.str("pipeline")).ok_or_else(|| WsError::not_found("no such pipeline"))?;
        Ok(Run {
            pipeline,
            start,
            end,
            text,
            conversation_id: req.str("conversation_id").map(str::to_owned),
            scopes: Some(req.scopes.clone()),
            context: req.context(),
        })
    }

    /// Run it, telling `emit` each event as HA does.
    pub async fn run(&self, r: Run, emit: &(dyn Fn(Value) -> bool + Send + Sync)) {
        let send = |kind: &str, data: Value| {
            let at = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Micros, true);
            emit(json!({"type": kind, "data": data, "timestamp": at}))
        };
        let p = &r.pipeline;
        let fail = |code: &str, message: String| {
            send("error", json!({"code": code, "message": message}));
            send("run-end", Value::Null);
        };
        let runner = json!({"stt_binary_handler_id": null, "timeout": 300});
        let conversation_id = r.conversation_id.clone();
        if !send(
            "run-start",
            json!({"pipeline": p.id, "language": p.language, "conversation_id": conversation_id, "runner_data": runner}),
        ) {
            return;
        }
        let mut say = r.text.clone();
        if r.start == Stage::Intent {
            let Some(agent) = self.agent.get() else {
                return fail("intent-not-supported", "the agent isn't running".into());
            };
            send(
                "intent-start",
                json!({
                    "engine": AGENT, "language": p.conversation_language, "intent_input": r.text,
                    "conversation_id": conversation_id, "device_id": null, "prefer_local_intents": p.prefer_local_intents,
                }),
            );
            let reply = agent
                .process(Request {
                    text: r.text.clone(),
                    language: Some(p.conversation_language.clone()),
                    area: None,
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
