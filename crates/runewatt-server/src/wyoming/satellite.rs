//! Voice satellites (docs/voice.md, step 6): a microphone and speaker running wyoming-satellite,
//! or anything that speaks its side. Runewatt connects to each, as HA does, and sends
//! `run-satellite`. The satellite hears its own wake word, then sends `run-pipeline` and its
//! microphone; Runewatt runs the satellite's pipeline from speech and sends back what it shows
//! and plays: `transcribe`, `voice-started`, `voice-stopped`, `transcript`, `synthesize`, the
//! answer's audio and any `error`. It's pinged every 2 seconds, and reconnected 10 seconds after
//! it goes.
//!
//! Each satellite is a device with an `assist_satellite` entity (idle, listening, processing,
//! responding), an "Assist in progress" sensor, a Mute switch and an Assistant select (which
//! pipeline; the preferred one unless chosen). What's said on it applies to its area.

use super::services::{Services, convert};
use super::{Audio, Event, read_event, wav, write_event};
use crate::conversation::timers::TimerEvent;
use crate::entity_services::EntityServiceRouter;
use crate::pipelines::Pipelines;
use crate::pipelines::run::{Run, Stage};
use parking_lot::Mutex;
use runewatt_api::activity::{ActivityLog, Actor};
use runewatt_core::service::{ServiceCall, ServiceError, ServiceHandler};
use runewatt_core::storage::Store;
use runewatt_core::{Context, EntityId, Runewatt};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock, Weak};
use std::time::Duration;
use tokio::io::BufReader;
use tokio::net::TcpStream;
use tokio::sync::{broadcast, mpsc};

pub const STORE_KEY: &str = "runewatt.voice_satellites";
const RECONNECT: Duration = Duration::from_secs(10);
const PING_EVERY: Duration = Duration::from_secs(2);
/// Silence after a ping that means the satellite has gone.
const PING_TIMEOUT: Duration = Duration::from_secs(5);
/// The answer's audio, in chunks of 1024 16-bit samples, in the format a satellite asks for,
/// else HA's.
const CHUNK_BYTES: usize = 2048;
const SPEAKER: (u32, u16, u16) = (22050, 2, 1);
/// How much microphone audio may wait for the pipeline: about 16 s of 1024-sample chunks.
const MIC_QUEUE: usize = 256;
/// The Assistant select's option for the preferred pipeline.
pub const PREFERRED: &str = "preferred";
const OWNER: &str = "wyoming";

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct Settings {
    #[serde(default)]
    muted: bool,
    /// The pipeline's id; none for the preferred one.
    #[serde(default)]
    pipeline: Option<String>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Data {
    #[serde(default)]
    satellites: HashMap<String, Settings>,
}

/// A connection being kept: to which address, and the task keeping it.
struct Kept {
    address: String,
    task: tokio::task::JoinHandle<()>,
}

pub struct Satellites {
    rw: Runewatt,
    services: Arc<Services>,
    pipelines: Arc<Pipelines>,
    store: Option<Store>,
    data: Mutex<Data>,
    kept: Mutex<HashMap<String, Kept>>,
    /// The entities each satellite answers for, to let go of when it goes.
    claimed: Mutex<HashMap<String, Vec<EntityId>>>,
    router: OnceLock<Arc<EntityServiceRouter>>,
    /// Where what's said to a satellite is recorded as its doing.
    activity: OnceLock<Arc<ActivityLog>>,
    me: Weak<Satellites>,
    /// Counts runs, so a late "done speaking" doesn't end a newer one.
    runs: AtomicU64,
}

/// What a satellite asked for in `run-pipeline`.
#[derive(Debug, Clone)]
struct Asked {
    end: Stage,
    restart: bool,
    speaker: (u32, u16, u16),
}

impl Satellites {
    pub fn load(
        config_dir: Option<&Path>,
        rw: Runewatt,
        services: Arc<Services>,
        pipelines: Arc<Pipelines>,
    ) -> Arc<Self> {
        let store = Store::new(config_dir, STORE_KEY, 1, 1);
        let data = match store.as_ref().map(Store::load_or_default::<Data>) {
            Some(Ok(d)) => d,
            Some(Err(e)) => {
                tracing::error!("couldn't read the satellites' settings ({e}); starting afresh");
                Data::default()
            }
            None => Data::default(),
        };
        Arc::new_cyclic(|me| Satellites {
            rw,
            services,
            pipelines,
            store,
            data: Mutex::new(data),
            kept: Mutex::new(HashMap::new()),
            claimed: Mutex::new(HashMap::new()),
            router: OnceLock::new(),
            activity: OnceLock::new(),
            me: me.clone(),
            runs: AtomicU64::new(0),
        })
    }

    /// Connect to each satellite, now and as they're added, changed and removed.
    pub fn start(self: &Arc<Self>, router: Arc<EntityServiceRouter>) {
        let _ = self.router.set(router);
        let me = self.me.clone();
        self.services.on_change(move || {
            if let Some(me) = me.upgrade() {
                me.sync();
            }
        });
        self.sync();
    }

    fn settings(&self, id: &str) -> Settings {
        self.data.lock().satellites.get(id).cloned().unwrap_or_default()
    }

    fn change(&self, id: &str, f: impl FnOnce(&mut Settings)) {
        let mut d = self.data.lock();
        f(d.satellites.entry(id.to_owned()).or_default());
        if let Some(s) = &self.store
            && let Err(e) = s.save(&*d)
        {
            tracing::error!("couldn't save the satellites' settings: {e}");
        }
    }

    /// Start, restart and stop connections to match the satellites there are.
    pub fn sync(&self) {
        if tokio::runtime::Handle::try_current().is_err() {
            return;
        }
        let satellites: Vec<_> = self.services.items().into_iter().filter(|s| s.info.satellite.is_some()).collect();
        let mut kept = self.kept.lock();
        kept.retain(|id, k| {
            let still = satellites.iter().any(|s| &s.id == id && s.address() == k.address);
            if !still {
                k.task.abort();
            }
            still
        });
        let ids: Vec<&str> = satellites.iter().map(|s| s.id.as_str()).collect();
        self.data.lock().satellites.retain(|id, _| ids.contains(&id.as_str()));
        if let Some(router) = self.router.get() {
            self.claimed.lock().retain(|id, entities| {
                let still = ids.contains(&id.as_str());
                if !still {
                    for e in entities.iter() {
                        router.release(e);
                    }
                }
                still
            });
        }
        for s in &satellites {
            self.claim(&s.id);
            self.show_settings(&s.id);
            let running = kept.get(&s.id).is_some_and(|k| !k.task.is_finished());
            if running {
                continue;
            }
            if self.settings(&s.id).muted {
                kept.remove(&s.id);
                self.show(&s.id, "idle");
                continue;
            }
            let task = tokio::spawn(keep_connected(self.me.clone(), s.id.clone()));
            kept.insert(s.id.clone(), Kept { address: s.address(), task });
        }
    }

    /// Mute or unmute: a muted satellite isn't connected to, so it hears nothing for Runewatt.
    pub fn set_muted(&self, id: &str, muted: bool) {
        self.change(id, |s| s.muted = muted);
        if muted && let Some(k) = self.kept.lock().remove(id) {
            k.task.abort();
        }
        self.sync();
    }

    /// Choose a pipeline by name, or the preferred one.
    pub fn set_pipeline(&self, id: &str, option: &str) -> Result<(), ServiceError> {
        let chosen = if option == PREFERRED {
            None
        } else {
            let (all, _) = self.pipelines.list();
            let p = all
                .iter()
                .find(|p| p.name == option)
                .ok_or_else(|| ServiceError::Validation(format!("no pipeline is called {option}")))?;
            Some(p.id.clone())
        };
        self.change(id, |s| s.pipeline = chosen);
        self.show_settings(id);
        Ok(())
    }

    /// The pipeline a satellite runs: its own, else the preferred one.
    fn pipeline(&self, id: &str) -> Option<crate::pipelines::Pipeline> {
        let own = self.settings(id).pipeline;
        own.as_deref().and_then(|p| self.pipelines.get(Some(p))).or_else(|| self.pipelines.get(None))
    }

    /// The Mute switch and Assistant select answer to their services.
    fn claim(&self, id: &str) {
        let Some(router) = self.router.get() else { return };
        for key in ["mute", "pipeline"] {
            let Some(entity) = self.services.satellite_entity(id, key) else { continue };
            let mut claimed = self.claimed.lock();
            let mine = claimed.entry(id.to_owned()).or_default();
            if mine.contains(&entity) {
                continue;
            }
            mine.push(entity.clone());
            drop(claimed);
            let (me, id) = (self.me.clone(), id.to_owned());
            let handler: ServiceHandler = Arc::new(move |call: ServiceCall| {
                let (me, id) = (me.clone(), id.clone());
                Box::pin(async move {
                    let me = me.upgrade().ok_or_else(|| ServiceError::Failed("shutting down".into()))?;
                    match (call.domain.as_str(), call.service.as_str()) {
                        ("switch", "turn_on") => me.set_muted(&id, true),
                        ("switch", "turn_off") => me.set_muted(&id, false),
                        ("switch", "toggle") => me.set_muted(&id, !me.settings(&id).muted),
                        ("select", "select_option") => {
                            let option = call.data.get("option").and_then(Value::as_str).unwrap_or_default();
                            me.set_pipeline(&id, option)?;
                        }
                        (d, s) => {
                            return Err(ServiceError::Validation(format!("{d}.{s} isn't something a satellite does")));
                        }
                    }
                    Ok(None)
                })
            });
            router.claim(entity, OWNER, handler);
        }
    }

    fn set(&self, entity: Option<EntityId>, state: &str, attrs: Map<String, Value>) {
        if let Some(e) = entity {
            let _ = self.rw.states.set(e, state, attrs, Default::default());
        }
    }

    fn name(&self, id: &str) -> String {
        self.services.items().into_iter().find(|s| s.id == id).map(|s| s.name).unwrap_or_default()
    }

    /// The satellite's state: `idle`, `listening`, `processing`, `responding` or `unavailable`.
    fn show(&self, id: &str, state: &str) {
        let name = self.name(id);
        let mut attrs = Map::new();
        attrs.insert("friendly_name".into(), json!(name));
        attrs.insert("supported_features".into(), json!(0));
        attrs.insert("pipeline_entity_id".into(), json!(self.services.satellite_entity(id, "pipeline")));
        attrs.insert("vad_sensitivity_entity_id".into(), Value::Null);
        self.set(self.services.satellite_entity(id, "satellite"), state, attrs);
        let busy = match state {
            "listening" | "processing" | "responding" => "on",
            "unavailable" => "unavailable",
            _ => "off",
        };
        let mut attrs = Map::new();
        attrs.insert("friendly_name".into(), json!(format!("{name} Assist in progress")));
        self.set(self.services.satellite_entity(id, "assist_in_progress"), busy, attrs);
    }

    /// The Mute switch and Assistant select, as set.
    fn show_settings(&self, id: &str) {
        let (name, settings) = (self.name(id), self.settings(id));
        let mut attrs = Map::new();
        attrs.insert("friendly_name".into(), json!(format!("{name} Mute")));
        attrs.insert("icon".into(), json!(if settings.muted { "mdi:microphone-off" } else { "mdi:microphone" }));
        self.set(self.services.satellite_entity(id, "mute"), if settings.muted { "on" } else { "off" }, attrs);
        let (all, _) = self.pipelines.list();
        let chosen = settings.pipeline.as_deref().and_then(|p| all.iter().find(|x| x.id == p)).map(|p| p.name.clone());
        let options: Vec<String> =
            std::iter::once(PREFERRED.to_owned()).chain(all.iter().map(|p| p.name.clone())).collect();
        let mut attrs = Map::new();
        attrs.insert("friendly_name".into(), json!(format!("{name} Assistant")));
        attrs.insert("options".into(), json!(options));
        self.set(self.services.satellite_entity(id, "pipeline"), &chosen.unwrap_or_else(|| PREFERRED.into()), attrs);
    }

    /// Record what's said to satellites in the activity log, as theirs.
    pub fn with_activity(&self, log: Arc<ActivityLog>) {
        let _ = self.activity.set(log);
    }

    /// One connection, until the satellite goes.
    async fn session(&self, id: &str, stream: TcpStream) -> Result<(), super::Error> {
        let (r, mut w) = stream.into_split();
        let (out, mut outbox) = mpsc::unbounded_channel::<Event>();
        let writer = tokio::spawn(async move {
            while let Some(e) = outbox.recv().await {
                if write_event(&mut w, &e).await.is_err() {
                    break;
                }
            }
        });
        // Reading isn't safe to cancel mid-event, so it has a task of its own.
        let (inbox_tx, mut inbox) = mpsc::channel::<Result<Option<Event>, super::Error>>(64);
        let reader = tokio::spawn(async move {
            let mut r = BufReader::new(r);
            loop {
                let e = read_event(&mut r).await;
                let last = !matches!(e, Ok(Some(_)));
                if inbox_tx.send(e).await.is_err() || last {
                    break;
                }
            }
        });
        let _stop = Stop(vec![writer.abort_handle(), reader.abort_handle()]);
        let send = |e: Event| {
            let _ = out.send(e);
        };
        send(Event::new("run-satellite", json!({})));
        send(Event::new("describe", json!({})));
        let mut mic: Option<mpsc::Sender<Vec<u8>>> = None;
        // Its run, stopped if the satellite goes: half a command isn't acted on.
        let mut running = Running(None);
        // A question its last answer asked ("are you sure?"), answered by what it hears next.
        let mut question: Option<String> = None;
        let mut asked: Option<Asked> = None;
        let mut heard_at = tokio::time::Instant::now();
        let mut ping = tokio::time::interval(PING_EVERY);
        // Its timers: they're set on its device, and it rings them.
        let device = self.services.device_of(id);
        let mut timers = self.pipelines.agent().map(|a| a.timers().subscribe());
        loop {
            tokio::select! {
                e = inbox.recv() => {
                    let Some(e) = e.transpose()?.flatten() else { return Ok(()) };
                    heard_at = tokio::time::Instant::now();
                    match e.kind.as_str() {
                        "ping" => send(Event::new("pong", json!({"text": e.str("text")}))),
                        "run-pipeline" => {
                            let Some(a) = self.asked(&e, &send) else { continue };
                            if let Some(t) = running.0.take() {
                                t.abort();
                            }
                            let (tx, rx) = mpsc::channel(MIC_QUEUE);
                            mic = Some(tx);
                            running.0 = Some(self.run(id, &a, rx, out.clone(), question.take()));
                            asked = Some(a);
                        }
                        "audio-chunk" => {
                            if let Some(tx) = &mic
                                && let Some(chunk) = mic_audio(&e)
                            {
                                let _ = tx.try_send(chunk);
                            }
                        }
                        "audio-stop" => mic = None,
                        "played" => self.show(id, "idle"),
                        _ => {}
                    }
                }
                _ = ping.tick() => {
                    if heard_at.elapsed() > PING_EVERY + PING_TIMEOUT {
                        return Err(super::bad("the satellite stopped answering"));
                    }
                    send(Event::new("ping", json!({})));
                }
                t = async { timers.as_mut().expect("timers").recv().await }, if timers.is_some() => {
                    match t {
                        Ok(t) if device.as_ref() == Some(&t.timer().device_id) => send(timer_event(&t)),
                        Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => {}
                        Err(broadcast::error::RecvError::Closed) => timers = None,
                    }
                }
                done = async { running.0.as_mut().expect("a run").await }, if running.0.is_some() => {
                    running.0 = None;
                    mic = None;
                    let (failed, asks) = done.unwrap_or((true, None));
                    question = asks;
                    if let Some(a) = asked.clone().filter(|a| a.restart && !failed) {
                        let (tx, rx) = mpsc::channel(MIC_QUEUE);
                        mic = Some(tx);
                        running.0 = Some(self.run(id, &a, rx, out.clone(), question.take()));
                    }
                }
            }
        }
    }

    /// The run a `run-pipeline` asks for, or the error it gets: wake words and typed text are
    /// the satellite's business, so runs start from speech.
    fn asked(&self, e: &Event, send: &impl Fn(Event)) -> Option<Asked> {
        let refuse = |code: &str, text: &str| {
            send(Event::new("error", json!({"text": text, "code": code})));
            None
        };
        match e.str("start_stage") {
            Some("asr") => {}
            Some("wake") => {
                return refuse(
                    "wake-word-not-supported",
                    "Runewatt doesn't listen for wake words: turn on the satellite's own",
                );
            }
            _ => return refuse("start-stage-not-supported", "runs from a satellite start from speech (asr)"),
        }
        let end = match e.str("end_stage") {
            Some("asr") => Stage::Stt,
            Some("intent" | "handle") => Stage::Intent,
            Some("tts") => Stage::Tts,
            _ => return refuse("end-stage-not-supported", "end_stage is asr, handle or tts"),
        };
        let format = e.data.get("snd_format");
        let n = |k: &str| format.and_then(|f| f.get(k)).and_then(Value::as_u64).filter(|n| *n > 0);
        let speaker = match (n("rate"), n("width"), n("channels")) {
            (Some(rate), Some(2), Some(ch)) if (8_000..=192_000).contains(&rate) && ch <= 8 => {
                (rate as u32, 2, ch as u16)
            }
            _ => SPEAKER,
        };
        let restart = e.data.get("restart_on_end").and_then(Value::as_bool).unwrap_or(false);
        Some(Asked { end, restart, speaker })
    }

    /// Run the satellite's pipeline from its microphone. Done is whether it failed.
    fn run(
        &self,
        id: &str,
        asked: &Asked,
        mic: mpsc::Receiver<Vec<u8>>,
        out: mpsc::UnboundedSender<Event>,
        question: Option<String>,
    ) -> tokio::task::JoinHandle<(bool, Option<String>)> {
        let me = self.me.clone();
        let (id, asked) = (id.to_owned(), asked.clone());
        let run_no = self.runs.fetch_add(1, Ordering::SeqCst) + 1;
        // Its area: its own entity's, else its device's.
        let reg = &self.rw.registries;
        let area = self
            .services
            .satellite_entity(&id, "satellite")
            .and_then(|e| reg.entities.get(&e))
            .and_then(|e| e.area_id)
            .or_else(|| self.services.device_of(&id).and_then(|d| reg.devices.get(&d)).and_then(|d| d.area_id));
        let device_id = self.services.device_of(&id);
        let pipeline = self.pipeline(&id);
        // What it's told to do is its doing, in the activity log: "by voice, on Kitchen".
        let context = Context::new();
        if let Some(log) = self.activity.get()
            && let Some(entity) = self.services.satellite_entity(&id, "satellite")
        {
            let state = self.rw.states.get_str(entity.as_str());
            let name = state.as_ref().and_then(|s| s.attributes.get("friendly_name")?.as_str().map(str::to_owned));
            log.register(&context, Actor::satellite(entity.as_str(), name.as_deref().unwrap_or(&id)));
        }
        tokio::spawn(async move {
            let Some(me) = me.upgrade() else { return (true, None) };
            let Some(pipeline) = pipeline else {
                let _ =
                    out.send(Event::new("error", json!({"text": "there's no pipeline", "code": "pipeline-not-found"})));
                return (true, None);
            };
            let failed = std::sync::atomic::AtomicBool::new(false);
            let asks = Mutex::new(None::<String>);
            let spoke = std::sync::atomic::AtomicBool::new(false);
            let emit = |v: Value| {
                let kind = v["type"].as_str().unwrap_or_default();
                let data = &v["data"];
                match kind {
                    "stt-start" => me.show(&id, "listening"),
                    "intent-start" => me.show(&id, "processing"),
                    "tts-start" => me.show(&id, "responding"),
                    "error" => failed.store(true, Ordering::SeqCst),
                    "intent-end" => {
                        let r = &data["intent_output"];
                        if r["continue_conversation"].as_bool() == Some(true) {
                            *asks.lock() = r["conversation_id"].as_str().map(str::to_owned);
                        }
                    }
                    _ => {}
                }
                for e in to_satellite(kind, data) {
                    let _ = out.send(e);
                }
                if kind == "tts-end"
                    && let Some(token) = data.pointer("/tts_output/token").and_then(Value::as_str)
                    && let Some(said) = me.pipelines.spoken(token).and_then(|w| wav::decode(&w))
                {
                    let seconds = said.duration();
                    for e in speech(&said, asked.speaker) {
                        let _ = out.send(e);
                    }
                    spoke.store(true, Ordering::SeqCst);
                    // If the satellite never says it's played it, it's done after the audio.
                    let (me, id) = (me.me.clone(), id.clone());
                    tokio::spawn(async move {
                        tokio::time::sleep(seconds + Duration::from_secs(1)).await;
                        if let Some(me) = me.upgrade()
                            && me.runs.load(Ordering::SeqCst) == run_no
                        {
                            me.show(&id, "idle");
                        }
                    });
                }
                if kind == "run-end" && !spoke.load(Ordering::SeqCst) {
                    me.show(&id, "idle");
                }
                true
            };
            let run = Run {
                pipeline,
                start: Stage::Stt,
                end: asked.end,
                text: String::new(),
                audio: Some(mic),
                binary_handler: None,
                area,
                device_id,
                conversation_id: question,
                scopes: None,
                context,
            };
            me.pipelines.run(run, &emit).await;
            (failed.load(Ordering::SeqCst), asks.lock().take())
        })
    }
}

/// A satellite's run: whether it failed, and the question its answer asked. Stopped when dropped.
struct Running(Option<tokio::task::JoinHandle<(bool, Option<String>)>>);

impl Drop for Running {
    fn drop(&mut self) {
        if let Some(t) = &self.0 {
            t.abort();
        }
    }
}

/// Aborts tasks when dropped.
struct Stop(Vec<tokio::task::AbortHandle>);

impl Drop for Stop {
    fn drop(&mut self) {
        for t in &self.0 {
            t.abort();
        }
    }
}

/// Keep a satellite connected while it exists and isn't muted.
async fn keep_connected(me: Weak<Satellites>, id: String) {
    loop {
        let Some(sats) = me.upgrade() else { return };
        let Some(s) = sats.services.items().into_iter().find(|s| s.id == id) else { return };
        if sats.settings(&id).muted {
            sats.show(&id, "idle");
            return;
        }
        match tokio::time::timeout(RECONNECT, TcpStream::connect(s.address())).await {
            Ok(Ok(stream)) => {
                tracing::info!(satellite = %s.name, "connected to the satellite");
                sats.show(&id, "idle");
                if let Err(e) = sats.session(&id, stream).await {
                    tracing::info!(satellite = %s.name, "the satellite went: {e}");
                }
            }
            Ok(Err(e)) => tracing::debug!(satellite = %s.name, "couldn't reach the satellite: {e}"),
            Err(_) => tracing::debug!(satellite = %s.name, "the satellite didn't answer"),
        }
        sats.show(&id, "unavailable");
        drop(sats);
        tokio::time::sleep(RECONNECT).await;
    }
}

/// Microphone audio as pipelines take it: 16 kHz, 16-bit mono.
fn mic_audio(e: &Event) -> Option<Vec<u8>> {
    let n = |k: &str| e.data.get(k).and_then(Value::as_u64);
    let (rate, width, channels) = (n("rate")?, n("width")?, n("channels")?);
    // As the WebSocket takes it: 16-bit, 8 to 48 kHz.
    if width != 2 || !(8_000..=48_000).contains(&rate) || !(1..=8).contains(&channels) {
        return None;
    }
    let a = Audio { rate: rate as u32, width: 2, channels: channels as u16, samples: e.payload.clone() };
    super::services::to_16k_mono(&a).map(|a| a.samples)
}

/// What the satellite is told of a pipeline event, as HA tells it. The answer's audio is
/// [`speech`].
fn to_satellite(kind: &str, data: &Value) -> Vec<Event> {
    let s = |p: &str| data.pointer(p).cloned().unwrap_or(Value::Null);
    match kind {
        "stt-start" => vec![Event::new("transcribe", json!({"language": s("/metadata/language")}))],
        "stt-vad-start" => vec![Event::new("voice-started", json!({"timestamp": s("/timestamp")}))],
        "stt-vad-end" => vec![Event::new("voice-stopped", json!({"timestamp": s("/timestamp")}))],
        "stt-end" => vec![Event::new("transcript", json!({"text": s("/stt_output/text")}))],
        "tts-start" => vec![Event::new(
            "synthesize",
            json!({"text": s("/tts_input"), "voice": {"name": s("/voice"), "language": s("/language")}}),
        )],
        "error" => vec![Event::new("error", json!({"text": s("/message"), "code": s("/code")}))],
        _ => vec![],
    }
}

/// The answer's audio, in the satellite's format: `audio-start`, chunks, `audio-stop`.
fn speech(said: &Audio, (rate, width, channels): (u32, u16, u16)) -> Vec<Event> {
    let Some(a) = convert(said, rate, channels) else { return vec![] };
    let format = json!({"rate": rate, "width": width, "channels": channels});
    let per_ms = (rate as u64 * width as u64 * channels as u64) / 1000;
    let mut at = 0u64;
    let mut out =
        vec![Event::new("audio-start", json!({"rate": rate, "width": width, "channels": channels, "timestamp": 0}))];
    for c in a.samples.chunks(CHUNK_BYTES) {
        let mut e = Event::new("audio-chunk", format.clone());
        e.data.insert("timestamp".into(), json!(at));
        e.payload = c.to_vec();
        out.push(e);
        at += c.len() as u64 / per_ms.max(1);
    }
    out.push(Event::new("audio-stop", json!({"timestamp": at})));
    out
}

/// A timer's event, as a satellite takes it.
fn timer_event(e: &TimerEvent) -> Event {
    let t = e.timer();
    match e {
        TimerEvent::Started(_) => {
            let mut data = json!({
                "id": t.id, "total_seconds": t.seconds,
                "start_hours": t.start[0], "start_minutes": t.start[1], "start_seconds": t.start[2],
            });
            if let Some(name) = &t.name {
                data["name"] = json!(name);
            }
            Event::new("timer-started", data)
        }
        TimerEvent::Updated(_) => {
            Event::new("timer-updated", json!({"id": t.id, "is_active": t.active, "total_seconds": t.seconds}))
        }
        TimerEvent::Cancelled(_) => Event::new("timer-cancelled", json!({"id": t.id})),
        TimerEvent::Finished(_) => Event::new("timer-finished", json!({"id": t.id})),
    }
}

#[cfg(test)]
mod tests;
