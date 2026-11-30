//! The conversation agent (docs/voice.md): a sentence in, an action and an answer out. No
//! language model: sentences are matched against templates (`en.json`, see [`template`]), and
//! names come from the registries (entity names and aliases, area names and aliases).
//!
//! Voice has limits of its own. It sees only entities exposed to it ([`exposed`]): by default
//! lights, switches, fans, climate, media players, scenes, scripts, input booleans, sensors and
//! covers that aren't garage doors, gates or doors; an entity's `conversation.should_expose`
//! option (HA's) overrides that. Unlocking, disarming, opening a garage door or gate, and changing
//! more than [`MAX_TARGETS`] entities at once ask first ("are you sure?"), and only a "yes" from
//! the same person, in the same conversation, within [`CONFIRM_FOR`], goes ahead. Locks and alarm
//! panels that need a code are left to the app. When the request comes with a token
//! (REST, WebSocket), every call is also checked against it, and nothing happens unless all are
//! allowed.
//!
//! Before its own sentences it tries automations' `conversation` triggers (docs/automations.md):
//! a sentence one matches starts it, and the answer is what it sets with
//! `set_conversation_response` ("Done." if nothing). From a token, that takes the right to call
//! `automation.trigger`, since an automation does what it was given the rights to.
//!
//! It answers in HA's `conversation.process` shape, so HA clients work with it.

use runewatt_automation::sentence as template;

use futures::future::join_all;
use runewatt_api::Authed;
use runewatt_api::ext::{WsCommandSpec, WsError, WsExtension, WsFuture, WsRequest};
use runewatt_api::routes::RouteSpec;
use runewatt_api::scope::{Need, ScopeSet};
use runewatt_core::registry::EntityEntry;
use runewatt_core::{Context, Runewatt, ServiceCall, ServiceDescription, ServiceError};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use template::{Lexicon, Node};

/// The most entities one sentence changes without asking first.
pub const MAX_TARGETS: usize = 20;
/// The most entities one sentence may change at all.
const MAX_EVER: usize = 200;
/// How long a question ("are you sure?") waits for its answer.
pub const CONFIRM_FOR: std::time::Duration = std::time::Duration::from_secs(60);
/// The most questions waiting at once; the oldest goes first.
const MAX_PENDING: usize = 100;
/// The longest sentence looked at, in characters.
const MAX_TEXT: usize = 500;

#[derive(Deserialize)]
struct SentenceFile {
    language: String,
    words: Words,
    intents: BTreeMap<String, Vec<String>>,
    answers: BTreeMap<String, String>,
}

#[derive(Deserialize)]
struct Words {
    domain: BTreeMap<String, Vec<String>>,
    state: BTreeMap<String, Vec<String>>,
    /// Keys of [`COLORS`].
    color: BTreeMap<String, Vec<String>>,
    /// `away`, `home`, `night`: how an alarm panel arms.
    arm_mode: BTreeMap<String, Vec<String>>,
    /// The answers to "are you sure?".
    yes: Vec<String>,
    no: Vec<String>,
}

/// A color voice can set, as a light takes it.
#[derive(Debug, Clone, Copy)]
enum Color {
    Rgb([u8; 3]),
    Kelvin(u32),
}

/// The colors sentence files may name, by key. The same in every language.
const COLORS: &[(&str, Color)] = &[
    ("red", Color::Rgb([255, 0, 0])),
    ("orange", Color::Rgb([255, 128, 0])),
    ("yellow", Color::Rgb([255, 220, 0])),
    ("green", Color::Rgb([0, 255, 0])),
    ("cyan", Color::Rgb([0, 255, 255])),
    ("blue", Color::Rgb([0, 0, 255])),
    ("purple", Color::Rgb([150, 0, 255])),
    ("pink", Color::Rgb([255, 80, 180])),
    ("white", Color::Rgb([255, 255, 255])),
    ("warm_white", Color::Kelvin(2700)),
    ("cool_white", Color::Kelvin(6000)),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Intent {
    TurnOn,
    TurnOff,
    Toggle,
    SetBrightness,
    SetColor,
    SetTemperature,
    Open,
    Close,
    Stop,
    Lock,
    Unlock,
    Arm,
    Disarm,
    GetState,
    GetTemperature,
}

impl Intent {
    fn from_name(n: &str) -> Option<Self> {
        Some(match n {
            "turn_on" => Intent::TurnOn,
            "turn_off" => Intent::TurnOff,
            "toggle" => Intent::Toggle,
            "set_brightness" => Intent::SetBrightness,
            "set_color" => Intent::SetColor,
            "set_temperature" => Intent::SetTemperature,
            "open" => Intent::Open,
            "close" => Intent::Close,
            "stop" => Intent::Stop,
            "lock" => Intent::Lock,
            "unlock" => Intent::Unlock,
            "arm" => Intent::Arm,
            "disarm" => Intent::Disarm,
            "get_state" => Intent::GetState,
            "get_temperature" => Intent::GetTemperature,
            _ => return None,
        })
    }

    /// Tried in this order: the more specific first.
    const ORDER: [Intent; 15] = [
        Intent::SetBrightness,
        Intent::SetColor,
        Intent::SetTemperature,
        Intent::TurnOn,
        Intent::TurnOff,
        Intent::Toggle,
        Intent::Open,
        Intent::Close,
        Intent::Stop,
        Intent::Lock,
        Intent::Unlock,
        Intent::Arm,
        Intent::Disarm,
        Intent::GetTemperature,
        Intent::GetState,
    ];

    fn answer_key(self) -> &'static str {
        match self {
            Intent::TurnOn => "turn_on",
            Intent::TurnOff => "turn_off",
            Intent::Toggle => "toggle",
            Intent::SetBrightness => "set_brightness",
            Intent::SetColor => "set_color",
            Intent::SetTemperature => "set_temperature",
            Intent::Open => "open",
            Intent::Close => "close",
            Intent::Stop => "stop",
            Intent::Lock => "lock",
            Intent::Unlock => "unlock",
            Intent::Arm => "arm",
            Intent::Disarm => "disarm",
            Intent::GetState => "get_state",
            Intent::GetTemperature => "get_temperature",
        }
    }

    /// Whether it can act on an entity of `domain`.
    fn acts_on(self, domain: &str) -> bool {
        match self {
            Intent::TurnOn => matches!(
                domain,
                "light"
                    | "switch"
                    | "fan"
                    | "input_boolean"
                    | "media_player"
                    | "climate"
                    | "humidifier"
                    | "scene"
                    | "script"
            ),
            Intent::TurnOff | Intent::Toggle => {
                matches!(
                    domain,
                    "light" | "switch" | "fan" | "input_boolean" | "media_player" | "climate" | "humidifier"
                )
            }
            Intent::SetBrightness | Intent::SetColor => domain == "light",
            Intent::SetTemperature => domain == "climate",
            Intent::Open | Intent::Close | Intent::Stop => domain == "cover",
            Intent::Lock | Intent::Unlock => domain == "lock",
            Intent::Arm | Intent::Disarm => domain == "alarm_control_panel",
            Intent::GetState => true,
            Intent::GetTemperature => false,
        }
    }
}

/// One language's sentences, parsed.
struct Language {
    code: String,
    intents: Vec<(Intent, Vec<Vec<Node>>)>,
    domains: Vec<(Vec<String>, String)>,
    states: Vec<(Vec<String>, String)>,
    colors: Vec<(Vec<String>, String)>,
    arm_modes: Vec<(Vec<String>, String)>,
    yes: Vec<Vec<String>>,
    no: Vec<Vec<String>>,
    answers: BTreeMap<String, String>,
}

impl Language {
    fn parse(json: &str) -> Result<Self, String> {
        let f: SentenceFile = serde_json::from_str(json).map_err(|e| e.to_string())?;
        let mut intents = Vec::new();
        for intent in Intent::ORDER {
            let templates = f.intents.get(intent.answer_key()).map(Vec::as_slice).unwrap_or_default();
            let parsed = templates.iter().map(|t| template::parse(t)).collect::<Result<Vec<_>, _>>()?;
            intents.push((intent, parsed));
        }
        if let Some(unknown) = f.intents.keys().find(|k| Intent::from_name(k).is_none()) {
            return Err(format!("no intent {unknown:?}"));
        }
        if let Some(unknown) = f.words.color.keys().find(|k| !COLORS.iter().any(|(c, _)| c == k)) {
            return Err(format!("no color {unknown:?}"));
        }
        if let Some(unknown) = f.words.arm_mode.keys().find(|k| !matches!(k.as_str(), "away" | "home" | "night")) {
            return Err(format!("no arm mode {unknown:?}"));
        }
        let words = |m: &BTreeMap<String, Vec<String>>| {
            m.iter().flat_map(|(k, ws)| ws.iter().map(move |w| (template::words(w), k.clone()))).collect()
        };
        Ok(Language {
            code: f.language,
            intents,
            domains: words(&f.words.domain),
            states: words(&f.words.state),
            colors: words(&f.words.color),
            arm_modes: words(&f.words.arm_mode),
            yes: f.words.yes.iter().map(|w| template::words(w)).collect(),
            no: f.words.no.iter().map(|w| template::words(w)).collect(),
            answers: f.answers,
        })
    }

    /// A phrase with its `{placeholders}` filled.
    fn fill(&self, key: &str, args: &[(&str, &str)]) -> String {
        let mut s = self.answers.get(key).cloned().unwrap_or_else(|| key.to_owned());
        for (k, v) in args {
            s = s.replace(&format!("{{{k}}}"), v);
        }
        s
    }

    /// An answer: a filled phrase that starts with a capital, even when a name filled its start.
    fn say(&self, key: &str, args: &[(&str, &str)]) -> String {
        let s = self.fill(key, args);
        let mut c = s.chars();
        c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
    }

    /// The word for a color key, as the sentences have it ("warm_white" → "warm white").
    fn color_word(&self, color: &str) -> String {
        self.colors
            .iter()
            .find(|(_, k)| k == color)
            .map(|(w, _)| w.join(" "))
            .unwrap_or_else(|| color.replace('_', " "))
    }

    /// The word for a state, as the sentences have it ("not_home" → "away").
    fn state_word(&self, state: &str) -> String {
        self.states
            .iter()
            .find(|(_, k)| k == state)
            .map(|(w, _)| w.join(" "))
            .unwrap_or_else(|| state.replace('_', " "))
    }
}

/// An entity voice can see.
#[derive(Debug, Clone)]
struct Ent {
    id: String,
    name: String,
    domain: String,
    area: Option<String>,
}

/// Everything voice can name right now.
#[derive(Default)]
struct Names {
    ents: Vec<Ent>,
    /// Each way to say an entity: its words, and which entity.
    phrases: Vec<(Vec<String>, usize)>,
    /// Each way to say an area: its words, its id and name.
    areas: Vec<(Vec<String>, String, String)>,
}

#[derive(Debug, Clone)]
enum Fill {
    /// Entities by one name (several can share it), and the name as said.
    Entities(Vec<usize>, String),
    Area(String, String),
    /// A domain, and the word said for it ("lights").
    Domain(String, String),
    Number(f64),
    State(String),
    /// A key of [`COLORS`].
    Color(String),
    ArmMode(String),
}

struct Lex<'a> {
    lang: &'a Language,
    names: &'a Names,
}

fn starts_with(words: &[String], at: usize, phrase: &[String]) -> bool {
    !phrase.is_empty() && words.get(at..at + phrase.len()).is_some_and(|w| w == phrase)
}

impl Lexicon for Lex<'_> {
    type Value = Fill;

    fn at(&self, slot: &str, words: &[String], at: usize) -> Vec<(usize, Fill)> {
        match slot {
            "name" => {
                let mut by: BTreeMap<&[String], Vec<usize>> = BTreeMap::new();
                for (p, i) in &self.names.phrases {
                    if starts_with(words, at, p) {
                        let v = by.entry(p.as_slice()).or_default();
                        if !v.contains(i) {
                            v.push(*i);
                        }
                    }
                }
                by.into_iter().map(|(p, ids)| (p.len(), Fill::Entities(ids, p.join(" ")))).collect()
            }
            "area" => self
                .names
                .areas
                .iter()
                .filter(|(p, ..)| starts_with(words, at, p))
                .map(|(p, id, name)| (p.len(), Fill::Area(id.clone(), name.clone())))
                .collect(),
            "domain" => self
                .lang
                .domains
                .iter()
                .filter(|(p, _)| starts_with(words, at, p))
                .map(|(p, d)| (p.len(), Fill::Domain(d.clone(), p.join(" "))))
                .collect(),
            "state" => self
                .lang
                .states
                .iter()
                .filter(|(p, _)| starts_with(words, at, p))
                .map(|(p, s)| (p.len(), Fill::State(s.clone())))
                .collect(),
            "color" => self
                .lang
                .colors
                .iter()
                .filter(|(p, _)| starts_with(words, at, p))
                .map(|(p, c)| (p.len(), Fill::Color(c.clone())))
                .collect(),
            "arm_mode" => self
                .lang
                .arm_modes
                .iter()
                .filter(|(p, _)| starts_with(words, at, p))
                .map(|(p, m)| (p.len(), Fill::ArmMode(m.clone())))
                .collect(),
            "number" => words
                .get(at)
                .and_then(|w| w.parse::<f64>().ok())
                .filter(|n| n.is_finite())
                .map(|n| (1, Fill::Number(n)))
                .into_iter()
                .collect(),
            _ => vec![],
        }
    }
}

/// Whether voice may see an entity: its `conversation.should_expose` option, else by domain.
pub fn exposed(entry: Option<&EntityEntry>, domain: &str, attributes: &Map<String, Value>) -> bool {
    if let Some(e) = entry {
        if e.disabled_by.is_some() || e.hidden_by.is_some() {
            return false;
        }
        let option = e.options.get("conversation").and_then(|o| o.get("should_expose")).and_then(Value::as_bool);
        if let Some(b) = option {
            return b;
        }
        if e.entity_category.is_some() {
            return false;
        }
    }
    let class = attributes.get("device_class").and_then(Value::as_str);
    match domain {
        "light" | "switch" | "fan" | "climate" | "media_player" | "scene" | "script" | "input_boolean"
        | "humidifier" | "sensor" | "binary_sensor" => true,
        "cover" => !matches!(class, Some("garage" | "gate" | "door")),
        _ => false,
    }
}

/// A state as voice says it: a door sensor that's `on` is `open`.
fn spoken_state(domain: &str, state: &str, attributes: &Map<String, Value>) -> String {
    let class = attributes.get("device_class").and_then(Value::as_str).unwrap_or_default();
    match (domain, class, state) {
        ("binary_sensor", "door" | "window" | "garage_door" | "opening", "on") => "open".into(),
        ("binary_sensor", "door" | "window" | "garage_door" | "opening", "off") => "closed".into(),
        ("binary_sensor", "motion" | "occupancy" | "presence", "on") => "detected".into(),
        ("binary_sensor", "motion" | "occupancy" | "presence", "off") => "clear".into(),
        _ => state.to_owned(),
    }
}

fn number_text(n: f64) -> String {
    if n.fract() == 0.0 { format!("{n:.0}") } else { format!("{n}") }
}

/// What a request asks, and who asks.
pub struct Request {
    pub text: String,
    /// `en`, `en-US`, … Absent: English.
    pub language: Option<String>,
    /// The area the request comes from (a satellite's), for "turn off the lights".
    pub area: Option<String>,
    /// The token's scopes, when one asks: every call must be allowed by it.
    pub scopes: Option<Arc<ScopeSet>>,
    pub context: Context,
    /// The conversation it continues: the answer to a question it was asked.
    pub conversation_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Outcome {
    ActionDone,
    QueryAnswer,
    /// HA's error codes: `no_intent_match`, `no_valid_targets`, `failed_to_handle`, …
    Error(&'static str),
}

/// The answer.
#[derive(Debug, Clone)]
pub struct Reply {
    pub speech: String,
    pub outcome: Outcome,
    pub language: String,
    pub success: Vec<(String, String)>,
    pub failed: Vec<(String, String)>,
    /// Set when it asked a question: send the answer with this id.
    pub conversation_id: Option<String>,
}

impl Reply {
    fn error(lang: &Language, code: &'static str, speech: String) -> Self {
        Reply {
            speech,
            outcome: Outcome::Error(code),
            language: lang.code.clone(),
            success: vec![],
            failed: vec![],
            conversation_id: None,
        }
    }

    /// HA's `conversation.process` response.
    pub fn to_json(&self) -> Value {
        let target = |v: &[(String, String)]| -> Vec<Value> {
            v.iter().map(|(id, name)| json!({"type": "entity", "id": id, "name": name})).collect()
        };
        let (kind, data) = match &self.outcome {
            Outcome::ActionDone => (
                "action_done",
                json!({"targets": [], "success": target(&self.success), "failed": target(&self.failed)}),
            ),
            Outcome::QueryAnswer => {
                ("query_answer", json!({"targets": [], "success": target(&self.success), "failed": []}))
            }
            Outcome::Error(code) => ("error", json!({"code": code})),
        };
        json!({
            "response": {
                "speech": {"plain": {"speech": self.speech, "extra_data": null}},
                "card": {},
                "language": self.language,
                "response_type": kind,
                "data": data,
            },
            "conversation_id": self.conversation_id,
            "continue_conversation": self.conversation_id.is_some(),
        })
    }
}

/// What a matched sentence comes to.
struct Plan {
    intent: Intent,
    targets: Vec<usize>,
    /// How the answer names the targets.
    what: String,
    number: Option<f64>,
    state: Option<String>,
    color: Option<String>,
    arm_mode: Option<String>,
    area: Option<(String, String)>,
}

/// A question waiting for its answer.
struct Pending {
    user: Option<String>,
    lang: String,
    plan: Plan,
    names: Arc<Names>,
    until: std::time::Instant,
}

pub struct Agent {
    runewatt: Runewatt,
    langs: Vec<Language>,
    automations: std::sync::OnceLock<Arc<runewatt_automation::engine::Engine>>,
    /// Questions waiting for their answers, by conversation id.
    pending: parking_lot::Mutex<HashMap<String, Pending>>,
}

/// How long an answer waits for the automations a sentence started; past it, each answers with
/// what it has set so far and keeps running.
const AUTOMATION_WAIT: std::time::Duration = std::time::Duration::from_secs(10);

impl Agent {
    pub fn new(runewatt: &Runewatt) -> Arc<Self> {
        let en = Language::parse(include_str!("en.json")).expect("en.json is checked by a test");
        Arc::new(Agent {
            runewatt: runewatt.clone(),
            langs: vec![en],
            automations: Default::default(),
            pending: Default::default(),
        })
    }

    /// Let sentences start automations with `conversation` triggers.
    pub fn with_automations(self: &Arc<Self>, engine: Arc<runewatt_automation::engine::Engine>) {
        let _ = self.automations.set(engine);
    }

    /// The automations a sentence starts, and their answer; `None` when none matches.
    async fn automation_answer(&self, req: &Request) -> Option<Reply> {
        let engine = self.automations.get()?;
        if req.scopes.as_ref().is_some_and(|s| !s.can_call("automation", "trigger")) {
            return None;
        }
        let runs = engine.conversation(&req.text, Some(req.context.clone()));
        if runs.is_empty() {
            return None;
        }
        let waits = runs.iter().map(|(id, run)| async move {
            match tokio::time::timeout(AUTOMATION_WAIT, engine.wait(id, run)).await {
                Ok(t) => t,
                Err(_) => engine.trace(id, run),
            }
            .and_then(|t| t.conversation_response)
        });
        let said = join_all(waits).await.into_iter().flatten().find(|s| !s.trim().is_empty());
        let lang = self.lang(req.language.as_deref()).unwrap_or(&self.langs[0]);
        let language = req.language.clone().unwrap_or_else(|| lang.code.clone());
        Some(Reply {
            speech: said.unwrap_or_else(|| lang.say("done", &[])),
            outcome: Outcome::ActionDone,
            language,
            success: vec![],
            failed: vec![],
            conversation_id: None,
        })
    }

    /// The answer to a question this conversation was asked: "yes" goes ahead, "no" doesn't.
    /// Anything else drops the question, and the sentence is handled afresh (`None`).
    async fn answer(&self, req: &Request) -> Option<Reply> {
        let id = req.conversation_id.as_ref()?;
        let p = {
            let mut pending = self.pending.lock();
            let now = std::time::Instant::now();
            pending.retain(|_, p| p.until > now);
            pending.remove(id)?
        };
        // Only whoever was asked answers.
        if p.user != req.context.user_id {
            return None;
        }
        let lang = self.lang(Some(&p.lang))?;
        let words = template::words(&req.text);
        if lang.yes.contains(&words) {
            return Some(self.run(lang, p.plan, req, &p.names).await);
        }
        if lang.no.contains(&words) {
            let mut r = Reply::error(lang, "failed_to_handle", lang.say("cancelled", &[]));
            r.outcome = Outcome::ActionDone;
            return Some(r);
        }
        None
    }

    /// What to ask before doing a plan, if anything: unlocking, disarming, opening a garage door
    /// or gate, or changing many things at once.
    fn question(&self, lang: &Language, plan: &Plan, names: &Names) -> Option<String> {
        let what = [("what", plan.what.as_str())];
        if plan.targets.len() > MAX_TARGETS {
            let count = plan.targets.len().to_string();
            return Some(lang.say("confirm_many", &[("count", &count)]));
        }
        match plan.intent {
            Intent::Unlock => Some(lang.say("confirm_unlock", &what)),
            Intent::Disarm => Some(lang.say("confirm_disarm", &what)),
            Intent::Open => {
                let gated = plan.targets.iter().any(|&i| {
                    let s = self.runewatt.states.get_str(&names.ents[i].id);
                    let class = s.as_ref().and_then(|s| s.attributes.get("device_class")?.as_str().map(str::to_owned));
                    matches!(class.as_deref(), Some("garage" | "gate" | "door"))
                });
                gated.then(|| lang.say("confirm_open", &what))
            }
            _ => None,
        }
    }

    /// Ask, and keep the plan until the answer comes.
    fn ask(&self, lang: &Language, speech: String, plan: Plan, names: Arc<Names>, req: &Request) -> Reply {
        let id = hex::encode(rand::random::<[u8; 16]>());
        let mut pending = self.pending.lock();
        let now = std::time::Instant::now();
        pending.retain(|_, p| p.until > now);
        while pending.len() >= MAX_PENDING {
            let Some(oldest) = pending.iter().min_by_key(|(_, p)| p.until).map(|(k, _)| k.clone()) else { break };
            pending.remove(&oldest);
        }
        let user = req.context.user_id.clone();
        pending.insert(id.clone(), Pending { user, lang: lang.code.clone(), plan, names, until: now + CONFIRM_FOR });
        Reply {
            speech,
            outcome: Outcome::QueryAnswer,
            language: lang.code.clone(),
            success: vec![],
            failed: vec![],
            conversation_id: Some(id),
        }
    }

    /// Register `conversation.process`. It acts with voice's limits alone: whoever may call it
    /// may change what voice may.
    pub fn register_service(self: &Arc<Self>) {
        let desc = ServiceDescription {
            name: Some("Process".into()),
            description: Some("Do what a sentence says, with voice's limits, and answer it.".into()),
            fields: json!({
                "text": {"required": true, "example": "Turn on the kitchen lights", "selector": {"text": {}}},
                "language": {"example": "en", "selector": {"language": {}}},
                "agent_id": {"selector": {"text": {}}},
                "conversation_id": {"selector": {"text": {}}},
            })
            .as_object()
            .cloned()
            .unwrap_or_default(),
            supports_response: runewatt_core::service::SupportsResponse::Optional,
            ..Default::default()
        };
        let weak = Arc::downgrade(self);
        let r = self.runewatt.services.register_fn("conversation", "process", desc, move |call: ServiceCall| {
            let weak = weak.clone();
            async move {
                let me = weak.upgrade().ok_or_else(|| ServiceError::Failed("shutting down".into()))?;
                let text = call
                    .data
                    .get("text")
                    .and_then(Value::as_str)
                    .ok_or_else(|| ServiceError::Validation("text is required".into()))?;
                let req = Request {
                    text: text.to_owned(),
                    language: call.data.get("language").and_then(Value::as_str).map(str::to_owned),
                    area: None,
                    scopes: None,
                    context: call.context.clone(),
                    conversation_id: call.data.get("conversation_id").and_then(Value::as_str).map(str::to_owned),
                };
                Ok(Some(me.process(req).await.to_json()))
            }
        });
        if let Err(e) = r {
            tracing::error!("registering conversation.process: {e}");
        }
    }

    /// The languages it understands.
    pub fn languages(&self) -> Vec<String> {
        self.langs.iter().map(|l| l.code.clone()).collect()
    }

    fn lang(&self, code: Option<&str>) -> Option<&Language> {
        let code = code.unwrap_or("en").to_ascii_lowercase();
        let base = code.split(['-', '_']).next().unwrap_or_default();
        self.langs.iter().find(|l| l.code == base)
    }

    fn names(&self) -> Names {
        let reg = &self.runewatt.registries;
        // Each device's area and name (the one its owner gave it, else its own).
        let devices: HashMap<String, (Option<String>, Option<String>)> = reg
            .devices
            .list()
            .into_iter()
            .map(|d| (d.id.clone(), (d.area_id.clone(), d.name_by_user.clone().or(d.name.clone()))))
            .collect();
        let entries: HashMap<String, EntityEntry> =
            reg.entities.list().into_iter().map(|e| (e.entity_id.to_string(), e)).collect();
        let mut n = Names::default();
        for s in self.runewatt.states.all() {
            let id = s.entity_id.to_string();
            let domain = s.entity_id.domain().to_owned();
            let entry = entries.get(&id);
            if !exposed(entry, &domain, &s.attributes) {
                continue;
            }
            let name = s
                .attributes
                .get("friendly_name")
                .and_then(Value::as_str)
                .map(str::to_owned)
                .or_else(|| entry.and_then(|e| e.name.clone()))
                .unwrap_or_else(|| s.entity_id.object_id().replace('_', " "));
            let area = entry.and_then(|e| {
                e.area_id.clone().or_else(|| e.device_id.as_ref().and_then(|d| devices.get(d)?.0.clone()))
            });
            let i = n.ents.len();
            n.phrases.push((template::words(&name), i));
            for a in entry.map(|e| e.aliases.as_slice()).unwrap_or_default() {
                n.phrases.push((template::words(a), i));
            }
            // Its device's name too: "turn on the desk lamp" for the light of a device called that.
            // A device's sensors share it, and each intent keeps only what it can act on.
            if let Some(device) = entry.and_then(|e| devices.get(e.device_id.as_deref()?)?.1.as_deref()) {
                n.phrases.push((template::words(device), i));
            }
            n.ents.push(Ent { id, name, domain, area });
        }
        for a in reg.areas.list() {
            for said in std::iter::once(&a.name).chain(&a.aliases) {
                n.areas.push((template::words(said), a.area_id.clone(), a.name.clone()));
            }
        }
        n
    }

    /// Do what a sentence says, and answer it.
    pub async fn process(&self, req: Request) -> Reply {
        if let Some(r) = self.answer(&req).await {
            return r;
        }
        if req.text.chars().count() <= MAX_TEXT
            && let Some(r) = self.automation_answer(&req).await
        {
            return r;
        }
        let Some(lang) = self.lang(req.language.as_deref()) else {
            let en = &self.langs[0];
            return Reply::error(en, "failed_to_handle", en.say("language", &[]));
        };
        if req.text.chars().count() > MAX_TEXT {
            return Reply::error(lang, "no_intent_match", lang.say("no_match", &[]));
        }
        let words = template::words(&req.text);
        let names = Arc::new(self.names());
        let lex = Lex { lang, names: &names };
        let mut first_problem = None;
        for (intent, templates) in &lang.intents {
            for t in templates {
                for fills in template::matches(t, &words, &lex) {
                    match self.plan(lang, *intent, &fills, &req, &names) {
                        Ok(plan) => {
                            if let Some(q) = self.question(lang, &plan, &names) {
                                return self.ask(lang, q, plan, names.clone(), &req);
                            }
                            return self.run(lang, plan, &req, &names).await;
                        }
                        Err(r) => {
                            first_problem.get_or_insert(r);
                        }
                    }
                }
            }
        }
        first_problem.map(|r| *r).unwrap_or_else(|| Reply::error(lang, "no_intent_match", lang.say("no_match", &[])))
    }

    fn plan(
        &self,
        lang: &Language,
        intent: Intent,
        fills: &[(String, Fill)],
        req: &Request,
        names: &Names,
    ) -> Result<Plan, Box<Reply>> {
        let mut plan = Plan {
            intent,
            targets: vec![],
            what: String::new(),
            number: None,
            state: None,
            color: None,
            arm_mode: None,
            area: None,
        };
        let (mut named, mut domain) = (None, None);
        for (_, f) in fills {
            match f {
                Fill::Entities(ids, said) => named = Some((ids, said)),
                Fill::Area(id, name) => plan.area = Some((id.clone(), name.clone())),
                Fill::Domain(d, word) => domain = Some((d.clone(), word.clone())),
                Fill::Number(n) => plan.number = Some(*n),
                Fill::State(s) => plan.state = Some(s.clone()),
                Fill::Color(c) => plan.color = Some(c.clone()),
                Fill::ArmMode(m) => plan.arm_mode = Some(m.clone()),
            }
        }
        let no_targets = |what: &str| Reply::error(lang, "no_valid_targets", lang.say("no_targets", &[("what", what)]));
        if intent == Intent::GetTemperature {
            if plan.area.is_none() {
                plan.area = req
                    .area
                    .as_ref()
                    .and_then(|id| self.runewatt.registries.areas.get(id).map(|a| (a.area_id.clone(), a.name.clone())));
            }
            return Ok(plan);
        }
        if let Some((ids, said)) = named {
            plan.targets = ids.iter().copied().filter(|&i| intent.acts_on(&names.ents[i].domain)).collect();
            if let Some((area, _)) = &plan.area {
                plan.targets.retain(|&i| names.ents[i].area.as_ref() == Some(area));
            }
            let what = if let [one] = plan.targets[..] { names.ents[one].name.clone() } else { said.clone() };
            plan.what = lang.fill("what_one", &[("name", &what)]);
        } else if let Some((d, word)) = domain {
            if !intent.acts_on(&d) {
                return Err(Box::new(Reply::error(lang, "no_intent_match", lang.say("no_match", &[]))));
            }
            let area = plan.area.clone().or_else(|| {
                req.area
                    .as_ref()
                    .and_then(|id| self.runewatt.registries.areas.get(id).map(|a| (a.area_id.clone(), a.name.clone())))
            });
            let in_area = |e: &Ent| area.as_ref().is_none_or(|(a, _)| e.area.as_ref() == Some(a));
            plan.targets =
                (0..names.ents.len()).filter(|&i| names.ents[i].domain == d && in_area(&names.ents[i])).collect();
            plan.what = match &area {
                Some((_, name)) => lang.fill("what_area", &[("domain", &word), ("area", name)]),
                None => lang.fill("what_house", &[("domain", &word)]),
            };
            // "Turn off the lights", said where no area is known: a whole-house change only
            // when there's just one such entity.
            if area.is_none() && plan.targets.len() > 1 && intent != Intent::GetState {
                return Err(Box::new(Reply::error(lang, "no_valid_targets", lang.say("need_area", &[]))));
            }
            plan.area = area;
        } else if intent == Intent::SetTemperature {
            // "Set the temperature to 21": the area's thermostat, or the only one.
            let area = plan.area.clone().or_else(|| {
                req.area
                    .as_ref()
                    .and_then(|id| self.runewatt.registries.areas.get(id).map(|a| (a.area_id.clone(), a.name.clone())))
            });
            plan.targets = (0..names.ents.len())
                .filter(|&i| {
                    names.ents[i].domain == "climate"
                        && area.as_ref().is_none_or(|(a, _)| names.ents[i].area.as_ref() == Some(a))
                })
                .collect();
            if plan.targets.len() > 1 {
                return Err(Box::new(Reply::error(lang, "no_valid_targets", lang.say("need_area", &[]))));
            }
            plan.what = plan.targets.first().map(|&i| names.ents[i].name.clone()).unwrap_or_default();
        }
        if plan.targets.is_empty() {
            return Err(Box::new(no_targets(&plan.what)));
        }
        if plan.targets.len() > MAX_EVER {
            let count = plan.targets.len().to_string();
            return Err(Box::new(Reply::error(lang, "failed_to_handle", lang.say("too_many", &[("count", &count)]))));
        }
        Ok(plan)
    }

    async fn run(&self, lang: &Language, plan: Plan, req: &Request, names: &Names) -> Reply {
        let done = |speech: String, outcome: Outcome, success: Vec<(String, String)>, failed| Reply {
            speech,
            outcome,
            language: lang.code.clone(),
            success,
            failed,
            conversation_id: None,
        };
        let readable = |id: &str| req.scopes.as_ref().is_none_or(|s| s.can_read_entity(id));
        match plan.intent {
            Intent::GetState => {
                let e = &names.ents[plan.targets[0]];
                let Some(s) = self.runewatt.states.get_str(&e.id).filter(|_| readable(&e.id)) else {
                    return Reply::error(lang, "no_valid_targets", lang.say("no_targets", &[("what", &e.name)]));
                };
                let now = spoken_state(&e.domain, &s.state, &s.attributes);
                let mut said = lang.state_word(&now);
                if let Some(unit) = s.attributes.get("unit_of_measurement").and_then(Value::as_str) {
                    said = format!("{} {unit}", s.state);
                }
                let args = [("name", e.name.as_str()), ("state", said.as_str())];
                let speech = match &plan.state {
                    Some(asked) if *asked == now => lang.say("state_yes", &args),
                    Some(_) => lang.say("state_no", &args),
                    None => lang.say("state_is", &args),
                };
                done(speech, Outcome::QueryAnswer, vec![(e.id.clone(), e.name.clone())], vec![])
            }
            Intent::GetTemperature => {
                match self.temperature(plan.area.as_ref().map(|(a, _)| a.as_str()), names, &readable) {
                    Some((value, from)) => {
                        let speech = match &plan.area {
                            Some((_, area)) => lang.say("temperature_is", &[("value", &value), ("area", area)]),
                            None => lang.say("temperature_house", &[("value", &value)]),
                        };
                        done(speech, Outcome::QueryAnswer, vec![from], vec![])
                    }
                    None => match &plan.area {
                        Some(_) => Reply::error(lang, "no_valid_targets", lang.say("unknown_state", &[])),
                        None => Reply::error(lang, "no_valid_targets", lang.say("need_area", &[])),
                    },
                }
            }
            _ => {
                let calls: Vec<(usize, &str, &str, Map<String, Value>)> = plan
                    .targets
                    .iter()
                    .map(|&i| {
                        let e = &names.ents[i];
                        let mut data = Map::from_iter([("entity_id".to_string(), json!(e.id))]);
                        let service = match plan.intent {
                            Intent::TurnOn => "turn_on",
                            Intent::TurnOff => "turn_off",
                            Intent::Toggle => "toggle",
                            Intent::SetColor => {
                                let color = plan.color.as_deref().and_then(|c| COLORS.iter().find(|(k, _)| *k == c));
                                match color.map(|(_, c)| *c) {
                                    Some(Color::Rgb(rgb)) => data.insert("rgb_color".into(), json!(rgb)),
                                    Some(Color::Kelvin(k)) => data.insert("color_temp_kelvin".into(), json!(k)),
                                    None => None,
                                };
                                "turn_on"
                            }
                            Intent::SetBrightness => {
                                let pct = plan.number.unwrap_or(100.0).clamp(0.0, 100.0);
                                data.insert("brightness_pct".into(), json!(pct.round() as u64));
                                if pct == 0.0 { "turn_off" } else { "turn_on" }
                            }
                            Intent::SetTemperature => {
                                data.insert("temperature".into(), json!(plan.number.unwrap_or_default()));
                                "set_temperature"
                            }
                            Intent::Open => "open_cover",
                            Intent::Close => "close_cover",
                            Intent::Stop => "stop_cover",
                            Intent::Lock => "lock",
                            Intent::Unlock => "unlock",
                            Intent::Arm => match plan.arm_mode.as_deref() {
                                Some("home") => "alarm_arm_home",
                                Some("night") => "alarm_arm_night",
                                _ => "alarm_arm_away",
                            },
                            Intent::Disarm => "alarm_disarm",
                            Intent::GetState | Intent::GetTemperature => unreachable!("answered above"),
                        };
                        if service == "turn_off" {
                            data.remove("brightness_pct");
                        }
                        (i, e.domain.as_str(), service, data)
                    })
                    .collect();
                // A code isn't said out loud: locks and panels that need one are left to the app.
                let needs_code = calls.iter().find(|(i, d, svc, _)| {
                    let Some(s) = self.runewatt.states.get_str(&names.ents[*i].id) else { return false };
                    let has_format = s.attributes.get("code_format").is_some_and(|f| !f.is_null());
                    match (*d, *svc) {
                        ("lock", _) | ("alarm_control_panel", "alarm_disarm") => has_format,
                        ("alarm_control_panel", _) => {
                            has_format && s.attributes.get("code_arm_required").and_then(Value::as_bool).unwrap_or(true)
                        }
                        _ => false,
                    }
                });
                if let Some((i, ..)) = needs_code {
                    let name = names.ents[*i].name.clone();
                    return Reply::error(lang, "failed_to_handle", lang.say("needs_code", &[("what", &name)]));
                }
                if let Some(scopes) = &req.scopes {
                    let refused = calls.iter().any(|(_, d, s, data)| {
                        runewatt_api::rest::check_service_call(&self.runewatt, scopes, d, s, data, None).is_err()
                    });
                    if refused {
                        return Reply::error(
                            lang,
                            "failed_to_handle",
                            lang.say("not_allowed", &[("what", &plan.what)]),
                        );
                    }
                }
                let runs = calls.into_iter().map(|(i, d, s, data)| async move {
                    let r = self.runewatt.services.call(d, s, data, None, req.context.clone(), false).await;
                    if let Err(e) = &r {
                        tracing::info!(entity = %names.ents[i].id, "voice: {d}.{s} failed: {e}");
                    }
                    (i, r.is_ok())
                });
                let (mut success, mut failed) = (vec![], vec![]);
                for (i, ok) in join_all(runs).await {
                    let t = (names.ents[i].id.clone(), names.ents[i].name.clone());
                    if ok { success.push(t) } else { failed.push(t) }
                }
                if success.is_empty() {
                    return Reply::error(lang, "failed_to_handle", lang.say("failed", &[("what", &plan.what)]));
                }
                let number = plan.number.map(number_text).unwrap_or_default();
                let color = plan.color.as_deref().map(|c| lang.color_word(c)).unwrap_or_default();
                let args = [("what", plan.what.as_str()), ("number", &number), ("color", &color)];
                let speech = lang.say(plan.intent.answer_key(), &args);
                done(speech, Outcome::ActionDone, success, failed)
            }
        }
    }

    /// An area's temperature: a temperature sensor's, else a thermostat's current temperature.
    /// The house's, with no area: the one thermostat's, else the one temperature sensor's. With
    /// the entity it came from.
    fn temperature(
        &self,
        area: Option<&str>,
        names: &Names,
        readable: &dyn Fn(&str) -> bool,
    ) -> Option<(String, (String, String))> {
        let here = names.ents.iter().filter(|e| area.is_none_or(|a| e.area.as_deref() == Some(a)) && readable(&e.id));
        let (mut sensors, mut climates) = (vec![], vec![]);
        for e in here {
            let Some(s) = self.runewatt.states.get_str(&e.id) else { continue };
            let class = s.attributes.get("device_class").and_then(Value::as_str);
            if e.domain == "sensor" && class == Some("temperature") && s.state.parse::<f64>().is_ok() {
                let unit = s.attributes.get("unit_of_measurement").and_then(Value::as_str).unwrap_or("degrees");
                sensors.push((format!("{} {unit}", s.state), (e.id.clone(), e.name.clone())));
            } else if e.domain == "climate"
                && let Some(t) = s.attributes.get("current_temperature").and_then(Value::as_f64)
            {
                climates.push((format!("{} degrees", number_text(t)), (e.id.clone(), e.name.clone())));
            }
        }
        if area.is_some() {
            return sensors.into_iter().chain(climates).next();
        }
        match (climates.len(), sensors.len()) {
            (1, _) => climates.pop(),
            (0, 1) => sensors.pop(),
            _ => None,
        }
    }
}

/// `POST /api/conversation/process`, as in HA: the token's scopes apply on top of voice's limits.
pub fn routes(agent: Arc<Agent>) -> Vec<RouteSpec> {
    use axum::routing::post;
    vec![
        RouteSpec::post(
            "/api/conversation/process",
            "conversation_process",
            "conversation",
            Need::Authenticated,
            "Do what a sentence says and answer it, with voice's limits and this token's (docs/voice.md)",
            move || {
                let a = agent.clone();
                post(move |Authed(p): Authed, body: axum::body::Bytes| {
                    let a = a.clone();
                    async move {
                        let body: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
                        let Some(text) = body.get("text").and_then(Value::as_str) else {
                            return (axum::http::StatusCode::BAD_REQUEST, axum::Json(json!({"message": "text is required"})));
                        };
                        let req = Request {
                            text: text.to_owned(),
                            language: body.get("language").and_then(Value::as_str).map(str::to_owned),
                            area: None,
                            scopes: Some(p.scopes.clone()),
                            context: Context::with_user(p.user.id.clone()),
                            conversation_id: body.get("conversation_id").and_then(Value::as_str).map(str::to_owned),
                        };
                        (axum::http::StatusCode::OK, axum::Json(a.process(req).await.to_json()))
                    }
                })
            },
        )
        .body(json!({"type": "object", "required": ["text"], "properties": {"text": {"type": "string"}, "language": {"type": "string"}, "conversation_id": {"type": "string"}, "agent_id": {"type": "string"}}}))
        .response(json!({"type": "object"})),
    ]
}

/// `conversation/process` over the WebSocket, as in HA.
pub struct ConversationExt(pub Arc<Agent>);

impl WsExtension for ConversationExt {
    fn commands(&self) -> Vec<WsCommandSpec> {
        vec![
            WsCommandSpec::new(
                "conversation/process",
                Need::Authenticated,
                "Do what a sentence says and answer it, with voice's limits and this token's (docs/voice.md)",
            )
            .params(json!({"type": "object", "required": ["text"], "properties": {"text": {"type": "string"}, "language": {"type": "string"}, "conversation_id": {"type": "string"}, "agent_id": {"type": "string"}}})),
        ]
    }

    fn command(&self, ty: &str, req: WsRequest) -> Option<WsFuture> {
        if ty != "conversation/process" {
            return None;
        }
        let agent = self.0.clone();
        Some(Box::pin(async move {
            let text =
                req.msg.get("text").and_then(Value::as_str).ok_or_else(|| WsError::invalid("text is required"))?;
            let r = Request {
                text: text.to_owned(),
                language: req.msg.get("language").and_then(Value::as_str).map(str::to_owned),
                area: None,
                scopes: Some(req.scopes.clone()),
                context: Context::with_user(req.user_id.clone()),
                conversation_id: req.msg.get("conversation_id").and_then(Value::as_str).map(str::to_owned),
            };
            Ok(agent.process(r).await.to_json())
        }))
    }
}

#[cfg(test)]
mod tests;
