//! The conversation agent (docs/voice.md): a sentence in, an action and an answer out. No
//! language model: sentences are matched against templates (`en.json`, see [`template`]), and
//! names come from the registries (entity names and aliases, area names and aliases).
//!
//! Voice has limits of its own. It sees only entities exposed to it ([`exposed`]): by default
//! lights, switches, fans, climate, media players, scenes, scripts, input booleans, sensors,
//! to-do lists, weather and covers that aren't garage doors, gates or doors; an entity's `conversation.should_expose`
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
//! Timers ([`timers`]) ring on the device they were set on, so they need a request that says
//! which (a satellite's): "set a 5 minute pizza timer", "how much time is left", "add a minute".
//!
//! Lists: "add milk to the groceries", "check off milk on the groceries",
//! "what's on the groceries". With one list, "add milk to the list" is enough.
//!
//! Announcements: "announce dinner is ready" says it on every speaker voice sees (not TVs),
//! "announce dinner is ready in the kitchen" only on the kitchen's.
//!
//! Media ([`media`]): "pause the music", "next song", "turn it up", "what's playing". And the
//! time, the date and the weather.
//!
//! A sentence none of that knows can go to a language model the home runs ([`brain`]), which
//! answers with sentences voice does know, each checked as if said.
//!
//! It answers in HA's `conversation.process` shape, so HA clients work with it.

pub mod brain;
mod media;
pub mod timers;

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
use std::collections::{BTreeMap, HashMap, HashSet};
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
/// Questions one person can have waiting: asking more drops their oldest, not someone else's.
const MAX_PENDING_EACH: usize = 5;

/// A call a plan makes: the target's index, domain, service and data.
type Call<'n> = (usize, &'n str, &'static str, Map<String, Value>);
/// The longest sentence looked at, in characters.
const MAX_TEXT: usize = 500;
/// The most words an item said for a list takes ("a big bag of dog food").
const MAX_ITEM_WORDS: usize = 12;
/// The most items "what's on the list" reads out; the rest are counted.
const MAX_READ: usize = 10;
/// The most words an announcement takes ("announce dinner is ready, come down").
const MAX_MESSAGE_WORDS: usize = 40;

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
    /// `hours`, `minutes`, `seconds`: how long a timer runs.
    #[serde(default)]
    unit: BTreeMap<String, Vec<String>>,
    /// Numbers said as words, one word each; a ten's word and a unit's add up ("twenty five").
    #[serde(default)]
    number: BTreeMap<String, u64>,
    /// What joins the parts of a duration ("5 minutes and 30 seconds").
    #[serde(default)]
    and: Vec<String>,
    /// "A minute and a half", "half an hour".
    #[serde(default)]
    half_after: Vec<String>,
    #[serde(default)]
    half_before: Vec<String>,
    /// Words a timer's name can't have.
    #[serde(default)]
    not_a_name: Vec<String>,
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
    StartTimer,
    CancelTimer,
    CancelAllTimers,
    TimerStatus,
    PauseTimer,
    ResumeTimer,
    AddTime,
    RemoveTime,
    AddItem,
    CompleteItem,
    ListItems,
    Announce,
    MediaPause,
    MediaResume,
    MediaNext,
    MediaPrevious,
    VolumeSet,
    VolumeUp,
    VolumeDown,
    NowPlaying,
    GetTime,
    GetDate,
    GetWeather,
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
            "start_timer" => Intent::StartTimer,
            "cancel_timer" => Intent::CancelTimer,
            "cancel_all_timers" => Intent::CancelAllTimers,
            "timer_status" => Intent::TimerStatus,
            "pause_timer" => Intent::PauseTimer,
            "resume_timer" => Intent::ResumeTimer,
            "add_time" => Intent::AddTime,
            "remove_time" => Intent::RemoveTime,
            "add_item" => Intent::AddItem,
            "complete_item" => Intent::CompleteItem,
            "list_items" => Intent::ListItems,
            "announce" => Intent::Announce,
            "media_pause" => Intent::MediaPause,
            "media_resume" => Intent::MediaResume,
            "media_next" => Intent::MediaNext,
            "media_previous" => Intent::MediaPrevious,
            "volume_set" => Intent::VolumeSet,
            "volume_up" => Intent::VolumeUp,
            "volume_down" => Intent::VolumeDown,
            "now_playing" => Intent::NowPlaying,
            "get_time" => Intent::GetTime,
            "get_date" => Intent::GetDate,
            "get_weather" => Intent::GetWeather,
            _ => return None,
        })
    }

    /// Tried in this order: the more specific first. Timers first, so "stop the timer" isn't a
    /// cover called "timer".
    const ORDER: [Intent; 38] = [
        Intent::StartTimer,
        Intent::CancelAllTimers,
        Intent::CancelTimer,
        Intent::TimerStatus,
        Intent::PauseTimer,
        Intent::ResumeTimer,
        Intent::AddTime,
        Intent::RemoveTime,
        Intent::AddItem,
        Intent::CompleteItem,
        Intent::ListItems,
        Intent::Announce,
        Intent::MediaPause,
        Intent::MediaResume,
        Intent::MediaNext,
        Intent::MediaPrevious,
        Intent::VolumeSet,
        Intent::VolumeUp,
        Intent::VolumeDown,
        Intent::NowPlaying,
        Intent::GetTime,
        Intent::GetDate,
        Intent::GetWeather,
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
            Intent::StartTimer => "start_timer",
            Intent::CancelTimer => "cancel_timer",
            Intent::CancelAllTimers => "cancel_all_timers",
            Intent::TimerStatus => "timer_status",
            Intent::PauseTimer => "pause_timer",
            Intent::ResumeTimer => "resume_timer",
            Intent::AddTime => "add_time",
            Intent::RemoveTime => "remove_time",
            Intent::AddItem => "add_item",
            Intent::CompleteItem => "complete_item",
            Intent::ListItems => "list_items",
            Intent::Announce => "announce",
            Intent::MediaPause => "media_pause",
            Intent::MediaResume => "media_resume",
            Intent::MediaNext => "media_next",
            Intent::MediaPrevious => "media_previous",
            Intent::VolumeSet => "volume_set",
            Intent::VolumeUp => "volume_up",
            Intent::VolumeDown => "volume_down",
            Intent::NowPlaying => "now_playing",
            Intent::GetTime => "get_time",
            Intent::GetDate => "get_date",
            Intent::GetWeather => "get_weather",
        }
    }

    fn is_timer(self) -> bool {
        matches!(
            self,
            Intent::StartTimer
                | Intent::CancelTimer
                | Intent::CancelAllTimers
                | Intent::TimerStatus
                | Intent::PauseTimer
                | Intent::ResumeTimer
                | Intent::AddTime
                | Intent::RemoveTime
        )
    }

    fn is_list(self) -> bool {
        matches!(self, Intent::AddItem | Intent::CompleteItem | Intent::ListItems)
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
            _ => false,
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
    /// Each way to say a unit, and which of hours, minutes, seconds it is.
    units: Vec<(Vec<String>, usize)>,
    numbers: HashMap<String, u64>,
    and: Vec<Vec<String>>,
    half_after: Vec<Vec<String>>,
    half_before: Vec<Vec<String>>,
    not_a_name: HashSet<String>,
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
        const UNITS: [&str; 3] = ["hours", "minutes", "seconds"];
        if let Some(unknown) = f.words.unit.keys().find(|k| !UNITS.contains(&k.as_str())) {
            return Err(format!("no unit {unknown:?}"));
        }
        if let Some(bad) = f.words.number.keys().find(|k| template::words(k) != [k.as_str()]) {
            return Err(format!("number {bad:?} isn't one word"));
        }
        let units = f
            .words
            .unit
            .iter()
            .flat_map(|(k, ws)| {
                let i = UNITS.iter().position(|u| u == k).unwrap_or_default();
                ws.iter().map(move |w| (template::words(w), i))
            })
            .collect();
        let phrases = |v: &[String]| v.iter().map(|w| template::words(w)).collect::<Vec<_>>();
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
            units,
            numbers: f.words.number.into_iter().collect(),
            and: phrases(&f.words.and),
            half_after: phrases(&f.words.half_after),
            half_before: phrases(&f.words.half_before),
            not_a_name: f.words.not_a_name.iter().flat_map(|w| template::words(w)).collect(),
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

    /// A duration as said: "1 hour and 30 minutes".
    fn duration(&self, hms: [u64; 3]) -> String {
        const KEYS: [(&str, &str); 3] = [
            ("duration_hour", "duration_hours"),
            ("duration_minute", "duration_minutes"),
            ("duration_second", "duration_seconds"),
        ];
        let mut parts: Vec<String> = hms
            .iter()
            .zip(KEYS)
            .filter(|(n, _)| **n > 0)
            .map(|(n, (one, many))| self.fill(if *n == 1 { one } else { many }, &[("n", &n.to_string())]))
            .collect();
        let Some(last) = parts.pop() else { return self.fill("timer_almost_done", &[]) };
        if parts.is_empty() {
            return last;
        }
        self.fill("duration_and", &[("rest", &parts.join(", ")), ("last", &last)])
    }

    /// A number at `at`: digits, or words ("twenty five"), with how many words it took.
    fn number(&self, words: &[String], at: usize) -> Option<(usize, f64)> {
        let w = words.get(at)?;
        if let Ok(n) = w.parse::<f64>() {
            return (n.is_finite() && n >= 0.0).then_some((1, n));
        }
        let n = *self.numbers.get(w)?;
        if n >= 20 && n % 10 == 0 && n < 100 {
            let ones = words.get(at + 1).and_then(|o| self.numbers.get(o)).filter(|o| (1..10).contains(*o));
            if let Some(o) = ones {
                return Some((2, (n + o) as f64));
            }
        }
        Some((1, n as f64))
    }

    /// One part of a duration at `at` ("5 minutes", "a minute and a half", "half an hour"): how
    /// many words, which unit, and how many of it.
    fn duration_part(&self, words: &[String], at: usize) -> Option<(usize, usize, f64)> {
        let phrase =
            |list: &[Vec<String>], at: usize| list.iter().filter(|p| starts_with(words, at, p)).map(Vec::len).max();
        let unit =
            |at: usize| self.units.iter().filter(|(p, _)| starts_with(words, at, p)).map(|(p, u)| (p.len(), *u)).max();
        if let Some(h) = phrase(&self.half_before, at)
            && let Some((ul, u)) = unit(at + h)
        {
            return Some((h + ul, u, 0.5));
        }
        let (nl, n) = self.number(words, at)?;
        let (ul, u) = unit(at + nl)?;
        let half = phrase(&self.half_after, at + nl + ul);
        Some((nl + ul + half.unwrap_or(0), u, n + if half.is_some() { 0.5 } else { 0.0 }))
    }

    /// Durations at `at`: each way one can end, as how many words and hours, minutes, seconds.
    fn durations(&self, words: &[String], at: usize) -> Vec<(usize, [u64; 3])> {
        let mut out = Vec::new();
        let (mut i, mut whole, mut secs) = (at, [0u64; 3], 0.0);
        while let Some((len, unit, n)) = self.duration_part(words, i) {
            if n.fract() == 0.0 {
                whole[unit] = whole[unit].saturating_add(n as u64);
            } else {
                secs += n * [3600.0, 60.0, 1.0][unit];
            }
            i += len;
            let extra = timers::hms(secs.round() as u64);
            out.push((i - at, std::array::from_fn(|k| whole[k].saturating_add(extra[k]))));
            if let Some(a) = self.and.iter().filter(|p| starts_with(words, i, p)).map(Vec::len).max() {
                i += a;
            }
        }
        out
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
    /// How long: hours, minutes, seconds, as said.
    Duration([u64; 3]),
    /// Which timer, by how long it was set for.
    TimerDuration([u64; 3]),
    /// A timer's name.
    TimerName(String),
    /// Something to put on a list, or to check off one, as said.
    Item(String),
    /// What to say on the speakers.
    Message(String),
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
            "duration" => self.lang.durations(words, at).into_iter().map(|(n, d)| (n, Fill::Duration(d))).collect(),
            "timer_duration" => {
                self.lang.durations(words, at).into_iter().map(|(n, d)| (n, Fill::TimerDuration(d))).collect()
            }
            "timer_name" => {
                let lang = self.lang;
                let fits = |w: &String| {
                    !lang.not_a_name.contains(w)
                        && !lang.numbers.contains_key(w)
                        && w.parse::<f64>().is_err()
                        && !lang.units.iter().any(|(p, _)| p.len() == 1 && p[0] == *w)
                        && !lang.and.iter().any(|p| p.len() == 1 && p[0] == *w)
                };
                (1..=3)
                    .take_while(|n| words.get(at + n - 1).is_some_and(fits))
                    .map(|n| (n, Fill::TimerName(words[at..at + n].join(" "))))
                    .collect()
            }
            "list" => self
                .at("name", words, at)
                .into_iter()
                .filter_map(|(n, f)| match f {
                    Fill::Entities(ids, said) => {
                        let ids: Vec<usize> =
                            ids.into_iter().filter(|&i| self.names.ents[i].domain == "todo").collect();
                        (!ids.is_empty()).then_some((n, Fill::Entities(ids, said)))
                    }
                    _ => None,
                })
                .collect(),
            "item" => (1..=MAX_ITEM_WORDS.min(words.len().saturating_sub(at)))
                .map(|n| (n, Fill::Item(words[at..at + n].join(" "))))
                .collect(),
            "message" => (1..=MAX_MESSAGE_WORDS.min(words.len().saturating_sub(at)))
                .map(|n| (n, Fill::Message(words[at..at + n].join(" "))))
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
        | "humidifier" | "sensor" | "binary_sensor" | "todo" | "weather" => true,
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
    /// The device it was said on (a satellite's): where its timers ring.
    pub device_id: Option<String>,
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
    timers: Arc<timers::Timers>,
    /// The local AI, for sentences voice doesn't know ([`brain`]).
    brain: std::sync::OnceLock<Arc<brain::Brain>>,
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
            timers: timers::Timers::new(),
            brain: Default::default(),
        })
    }

    /// The timers voice sets, for the devices they ring on.
    pub fn timers(&self) -> &Arc<timers::Timers> {
        &self.timers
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
        // Said on a satellite: its device, and that device's `assist_satellite` entity.
        let satellite = req.device_id.as_deref().and_then(|d| {
            let ents = self.runewatt.registries.device_entities(d);
            ents.into_iter().find(|e| e.entity_id.domain() == "assist_satellite").map(|e| e.entity_id.to_string())
        });
        let runs =
            engine.conversation(&req.text, Some(req.context.clone()), req.device_id.as_deref(), satellite.as_deref());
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
        let user = req.context.user_id.clone();
        let oldest = |pending: &HashMap<String, Pending>, mine: bool| {
            pending.iter().filter(|(_, p)| !mine || p.user == user).min_by_key(|(_, p)| p.until).map(|(k, _)| k.clone())
        };
        while pending.values().filter(|p| p.user == user).count() >= MAX_PENDING_EACH
            && let Some(k) = oldest(&pending, true)
        {
            pending.remove(&k);
        }
        while pending.len() >= MAX_PENDING
            && let Some(k) = oldest(&pending, false)
        {
            pending.remove(&k);
        }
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
                    device_id: None,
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

    /// Whether voice can use each entity in the house and the registry, as HA's
    /// `homeassistant/expose_entity/list` answers: `{"light.porch": {"conversation": true}}`.
    pub fn exposure(&self) -> Map<String, Value> {
        let reg = &self.runewatt.registries.entities;
        let entries: HashMap<String, EntityEntry> =
            reg.list().into_iter().map(|e| (e.entity_id.to_string(), e)).collect();
        let mut out = Map::new();
        for s in self.runewatt.states.all() {
            let id = s.entity_id.to_string();
            let on = exposed(entries.get(&id), s.entity_id.domain(), &s.attributes);
            out.insert(id, json!({"conversation": on}));
        }
        for (id, e) in &entries {
            if !out.contains_key(id) {
                let on = exposed(Some(e), e.entity_id.domain(), &Map::new());
                out.insert(id.clone(), json!({"conversation": on}));
            }
        }
        out
    }

    /// HA's `homeassistant/expose_entity`: let voice use these entities, or stop it. Only
    /// `conversation` is an assistant here; an entity needs a registry entry to keep the choice.
    fn expose(&self, msg: &Value) -> Result<(), WsError> {
        let assistants = msg.get("assistants").and_then(Value::as_array).cloned().unwrap_or_default();
        if !assistants.iter().all(|a| a == "conversation") {
            return Err(WsError::invalid("the only assistant is conversation"));
        }
        let ids: Vec<&str> =
            msg.get("entity_ids").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).collect();
        let Some(on) = msg.get("should_expose").and_then(Value::as_bool) else {
            return Err(WsError::invalid("should_expose is required"));
        };
        if ids.len() > 1000 {
            return Err(WsError::invalid("at most 1000 entities at once"));
        }
        let reg = &self.runewatt.registries.entities;
        let parsed: Vec<runewatt_core::EntityId> = ids
            .iter()
            .map(|id| {
                runewatt_core::EntityId::new(id).ok().filter(|e| reg.get(e).is_some()).ok_or_else(|| {
                    WsError::invalid(format!("{id} has no unique id, so voice's choice for it can't be kept"))
                })
            })
            .collect::<Result<_, _>>()?;
        if assistants.is_empty() {
            return Ok(());
        }
        for e in parsed {
            let opts = Map::from_iter([("should_expose".to_string(), json!(on))]);
            let upd = runewatt_core::registry::EntityUpdate {
                options: Some(("conversation".into(), opts)),
                ..Default::default()
            };
            reg.update(&e, upd).map_err(|err| WsError::invalid(err.to_string()))?;
        }
        Ok(())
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
        self.process_as(req, true).await
    }

    /// [`Self::process`]; with `think`, a sentence it doesn't know goes to the local AI. The AI's
    /// own commands come back here without it.
    async fn process_as(&self, req: Request, think: bool) -> Reply {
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
                    if intent.is_timer() {
                        return self.timer(lang, *intent, &fills, &req);
                    }
                    if intent.is_list() {
                        return self.list(lang, *intent, &fills, &req, &names).await;
                    }
                    if *intent == Intent::Announce {
                        return self.announce(lang, &fills, &req, &names).await;
                    }
                    if intent.is_fact() {
                        return self.fact(lang, *intent, &req, &names);
                    }
                    if intent.is_media() {
                        match self.media(lang, *intent, &fills, &req, &names).await {
                            Ok(r) => return r,
                            Err(r) => {
                                first_problem.get_or_insert(r);
                                continue;
                            }
                        }
                    }
                    match self.plan(lang, *intent, &fills, &req, &names) {
                        Ok(plan) => {
                            if let Some(q) = self.question(lang, &plan, &names) {
                                if let Err(r) = self.calls(lang, &plan, &req, &names) {
                                    return *r;
                                }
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
        let fallback = first_problem
            .map(|r| *r)
            .unwrap_or_else(|| Reply::error(lang, "no_intent_match", lang.say("no_match", &[])));
        // "It's dark in here", or a name said its own way: the AI may know.
        if think
            && matches!(fallback.outcome, Outcome::Error("no_intent_match" | "no_valid_targets"))
            && let Some(r) = self.think(lang, &req, &names).await
        {
            return r;
        }
        fallback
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
                Fill::Duration(_) | Fill::TimerDuration(_) | Fill::TimerName(_) | Fill::Item(_) | Fill::Message(_) => {}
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

    /// The calls a plan that changes things makes, once it's sure they may be made: a lock or
    /// panel that needs a code, or a call the token may not make, is refused. Checked before
    /// asking "are you sure?" too, so a question never names what the asker couldn't change.
    fn calls<'n>(
        &self,
        lang: &Language,
        plan: &Plan,
        req: &Request,
        names: &'n Names,
    ) -> Result<Vec<Call<'n>>, Box<Reply>> {
        let calls: Vec<Call<'n>> = plan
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
                    _ => unreachable!("answered above"),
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
            return Err(Box::new(Reply::error(lang, "failed_to_handle", lang.say("needs_code", &[("what", &name)]))));
        }
        if let Some(scopes) = &req.scopes {
            let refused = calls.iter().any(|(_, d, s, data)| {
                runewatt_api::rest::check_service_call(&self.runewatt, scopes, d, s, data, None).is_err()
            });
            if refused {
                return Err(Box::new(Reply::error(
                    lang,
                    "failed_to_handle",
                    lang.say("not_allowed", &[("what", &plan.what)]),
                )));
            }
        }
        Ok(calls)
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
                let calls = match self.calls(lang, &plan, req, names) {
                    Ok(c) => c,
                    Err(r) => return *r,
                };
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

    /// Say something on the speakers voice sees, or those in the area named: every media player
    /// that's on the network, but not TVs. Spoken with the voice assistant's own voice
    /// (`tts.speak` with no engine named), and only on players the request may play on.
    async fn announce(&self, lang: &Language, fills: &[(String, Fill)], req: &Request, names: &Names) -> Reply {
        let (mut message, mut area) = (None, None);
        for (_, f) in fills {
            match f {
                Fill::Message(m) => message = Some(m.as_str()),
                Fill::Area(id, name) => area = Some((id.as_str(), name.as_str())),
                _ => {}
            }
        }
        let Some(message) = message else {
            return Reply::error(lang, "no_intent_match", lang.say("no_match", &[]));
        };
        let readable = |id: &str| req.scopes.as_ref().is_none_or(|s| s.can_read_entity(id));
        let speaker = |e: &Ent| {
            e.domain == "media_player"
                && readable(&e.id)
                && area.is_none_or(|(a, _)| e.area.as_deref() == Some(a))
                && self.runewatt.states.get_str(&e.id).is_some_and(|s| {
                    !matches!(s.state.as_str(), "unavailable" | "unknown")
                        && s.attributes.get("device_class").and_then(Value::as_str) != Some("tv")
                })
        };
        let players: Vec<&Ent> = names.ents.iter().filter(|e| speaker(e)).collect();
        if players.is_empty() {
            let speech = match area {
                Some((_, name)) => lang.say("no_speakers_in", &[("area", name)]),
                None => lang.say("no_speakers", &[]),
            };
            return Reply::error(lang, "no_valid_targets", speech);
        }
        let mut said: Vec<char> = message.chars().collect();
        if let Some(c) = said.first_mut() {
            *c = c.to_uppercase().next().unwrap_or(*c);
        }
        let said: String = said.into_iter().collect();
        let mut data = Map::new();
        data.insert("message".into(), json!(said));
        data.insert("media_player_entity_id".into(), json!(players.iter().map(|e| e.id.as_str()).collect::<Vec<_>>()));
        if req.scopes.as_ref().is_some_and(|s| {
            runewatt_api::rest::check_service_call(&self.runewatt, s, "tts", "speak", &data, None).is_err()
        }) {
            return Reply::error(lang, "failed_to_handle", lang.say("not_allowed_announce", &[]));
        }
        let ok: Vec<(String, String)> = players.iter().map(|e| (e.id.clone(), e.name.clone())).collect();
        match self.runewatt.services.call("tts", "speak", data, None, req.context.clone(), false).await {
            Ok(_) => {
                let count = ok.len().to_string();
                let key = if ok.len() == 1 { "announced_one" } else { "announced" };
                let speech = lang.say(key, &[("count", &count), ("name", ok[0].1.as_str())]);
                Reply {
                    speech,
                    outcome: Outcome::ActionDone,
                    language: lang.code.clone(),
                    success: ok,
                    failed: vec![],
                    conversation_id: None,
                }
            }
            Err(e) => {
                tracing::info!("voice: announcing failed: {e}");
                Reply::error(lang, "failed_to_handle", lang.say("announce_failed", &[]))
            }
        }
    }

    /// Add to a to-do list, check something off one, or read one out. The list is the one named,
    /// or the only one voice sees; what's checked off is matched by its words, any case.
    async fn list(
        &self,
        lang: &Language,
        intent: Intent,
        fills: &[(String, Fill)],
        req: &Request,
        names: &Names,
    ) -> Reply {
        let (mut item, mut named) = (None, None);
        for (_, f) in fills {
            match f {
                Fill::Item(s) => item = Some(s.as_str()),
                Fill::Entities(ids, said) => named = Some((ids.clone(), said.as_str())),
                _ => {}
            }
        }
        let readable = |id: &str| req.scopes.as_ref().is_none_or(|s| s.can_read_entity(id));
        let mut lists = match &named {
            Some((ids, _)) => ids.clone(),
            None => (0..names.ents.len()).filter(|&i| names.ents[i].domain == "todo").collect(),
        };
        lists.retain(|&i| readable(&names.ents[i].id));
        let e = match lists[..] {
            [one] => &names.ents[one],
            [] => {
                let speech = match named {
                    Some((_, said)) => lang.say("no_targets", &[("what", said)]),
                    None => lang.say("no_lists", &[]),
                };
                return Reply::error(lang, "no_valid_targets", speech);
            }
            _ => {
                let count = lists.len().to_string();
                return Reply::error(lang, "no_valid_targets", lang.say("which_list", &[("count", &count)]));
            }
        };
        let list = e.name.as_str();
        let entity = Map::from_iter([("entity_id".to_string(), json!(e.id))]);
        let allowed = |service: &str, data: &Map<String, Value>| {
            req.scopes.as_ref().is_none_or(|s| {
                runewatt_api::rest::check_service_call(&self.runewatt, s, "todo", service, data, None).is_ok()
            })
        };
        let not_allowed = || Reply::error(lang, "failed_to_handle", lang.say("not_allowed", &[("what", list)]));
        let failed = || Reply::error(lang, "failed_to_handle", lang.say("failed", &[("what", list)]));
        let done = |speech: String, outcome: Outcome| Reply {
            speech,
            outcome,
            language: lang.code.clone(),
            success: vec![(e.id.clone(), e.name.clone())],
            failed: vec![],
            conversation_id: None,
        };
        // What's still to do, in the list's order.
        let open = || async {
            let mut data = entity.clone();
            data.insert("status".into(), json!(["needs_action"]));
            let answer = self.runewatt.services.call("todo", "get_items", data, None, req.context.clone(), true).await;
            let items = answer.ok()??.get(&e.id)?.get("items")?.as_array()?.clone();
            Some(items)
        };
        match intent {
            Intent::AddItem => {
                let Some(said) = item else { return failed() };
                let mut c = said.chars();
                let summary: String = c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default();
                let mut data = entity.clone();
                data.insert("item".into(), json!(summary));
                if !allowed("add_item", &data) {
                    return not_allowed();
                }
                match self.runewatt.services.call("todo", "add_item", data, None, req.context.clone(), false).await {
                    Ok(_) => done(lang.say("item_added", &[("item", said), ("list", list)]), Outcome::ActionDone),
                    Err(err) => {
                        tracing::info!(entity = %e.id, "voice: todo.add_item failed: {err}");
                        failed()
                    }
                }
            }
            Intent::CompleteItem => {
                let Some(said) = item else { return failed() };
                let mut check = entity.clone();
                check.extend([("item".to_string(), json!(said)), ("status".to_string(), json!("completed"))]);
                if !allowed("update_item", &check) {
                    return not_allowed();
                }
                let Some(items) = open().await else { return failed() };
                let wanted = template::words(said);
                let found = items
                    .iter()
                    .find(|i| i.get("summary").and_then(Value::as_str).is_some_and(|s| template::words(s) == wanted));
                let Some(uid) = found.and_then(|i| i.get("uid")).and_then(Value::as_str) else {
                    return Reply::error(
                        lang,
                        "no_valid_targets",
                        lang.say("no_such_item", &[("item", said), ("list", list)]),
                    );
                };
                check.insert("item".into(), json!(uid));
                match self.runewatt.services.call("todo", "update_item", check, None, req.context.clone(), false).await
                {
                    Ok(_) => done(lang.say("item_completed", &[("item", said), ("list", list)]), Outcome::ActionDone),
                    Err(err) => {
                        tracing::info!(entity = %e.id, "voice: todo.update_item failed: {err}");
                        failed()
                    }
                }
            }
            _ => {
                let Some(items) = open().await else {
                    return Reply::error(lang, "no_valid_targets", lang.say("unknown_state", &[]));
                };
                let said: Vec<&str> = items.iter().filter_map(|i| i.get("summary")?.as_str()).collect();
                let speech = match said.len() {
                    0 => lang.say("list_empty", &[("list", list)]),
                    n => {
                        let read = &said[..n.min(MAX_READ)];
                        let mut items = match read {
                            [one] => (*one).to_owned(),
                            [rest @ .., last] => lang.fill("list_and", &[("rest", &rest.join(", ")), ("last", last)]),
                            [] => String::new(),
                        };
                        if n > MAX_READ {
                            items = lang.fill(
                                "list_more",
                                &[("items", &read.join(", ")), ("count", &(n - MAX_READ).to_string())],
                            );
                        }
                        lang.say("list_items", &[("list", list), ("items", &items)])
                    }
                };
                done(speech, Outcome::QueryAnswer)
            }
        }
    }

    /// Do what a sentence says to the timers of the device it was said on.
    fn timer(&self, lang: &Language, intent: Intent, fills: &[(String, Fill)], req: &Request) -> Reply {
        use timers::Which;
        let Some(device) = req.device_id.as_deref() else {
            return Reply::error(lang, "failed_to_handle", lang.say("timers_need_device", &[]));
        };
        let (mut amount, mut which) = (None, Which::default());
        for (_, f) in fills {
            match f {
                Fill::Duration(d) => amount = Some(*d),
                Fill::TimerDuration(d) => which.start = Some(*d),
                Fill::TimerName(n) => which.name = Some(n.clone()),
                _ => {}
            }
        }
        // Said of a timer to change it, a duration is which one: "cancel the 5 minute timer".
        if !matches!(intent, Intent::StartTimer | Intent::AddTime | Intent::RemoveTime) {
            which.start = which.start.or(amount.take());
        }
        let done = |speech: String| Reply {
            speech,
            outcome: if intent == Intent::TimerStatus { Outcome::QueryAnswer } else { Outcome::ActionDone },
            language: lang.code.clone(),
            success: vec![],
            failed: vec![],
            conversation_id: None,
        };
        let t = &self.timers;
        if intent == Intent::StartTimer {
            let start = amount.unwrap_or_default();
            return match t.start(device, which.name.clone(), start) {
                Some(timer) => {
                    let duration = lang.duration(timer.start);
                    match &timer.name {
                        Some(name) => done(lang.say("timer_started_named", &[("name", name), ("duration", &duration)])),
                        None => done(lang.say("timer_started", &[("duration", &duration)])),
                    }
                }
                None => Reply::error(lang, "failed_to_handle", lang.say("timer_refused", &[])),
            };
        }
        let mut ids = t.find(device, &which);
        let none = || {
            let any = !t.of(device).is_empty();
            Reply::error(lang, "no_valid_targets", lang.say(if any { "no_such_timer" } else { "no_timers" }, &[]))
        };
        if intent == Intent::CancelAllTimers {
            let n = ids.iter().filter(|id| t.cancel(id).is_some()).count();
            return match n {
                0 => none(),
                1 => done(lang.say("timer_cancelled", &[])),
                n => done(lang.say("timers_cancelled", &[("count", &n.to_string())])),
            };
        }
        // Pausing means a running one; resuming, a paused one.
        let mine = t.of(device);
        let active = |id: &String| mine.iter().any(|m| m.id == *id && m.active);
        match intent {
            Intent::PauseTimer => ids.retain(active),
            Intent::ResumeTimer => ids.retain(|id| !active(id)),
            _ => {}
        }
        if ids.is_empty() {
            return none();
        }
        if intent == Intent::TimerStatus {
            let found: Vec<&timers::Timer> = mine.iter().filter(|m| ids.contains(&m.id)).collect();
            if let [one] = found[..] {
                let left = lang.duration(timers::hms(one.seconds));
                return done(match (&one.name, one.active) {
                    (_, false) => lang.say("timer_left_paused", &[("duration", &left)]),
                    (Some(name), _) => lang.say("timer_left_named", &[("duration", &left), ("name", name)]),
                    (None, _) => lang.say("timer_left", &[("duration", &left)]),
                });
            }
            let next = found.iter().filter(|m| m.active).map(|m| m.seconds).min();
            let left = lang.duration(timers::hms(next.unwrap_or(0)));
            return done(lang.say("timers_left", &[("count", &found.len().to_string()), ("duration", &left)]));
        }
        let [id] = &ids[..] else {
            let count = ids.len().to_string();
            return Reply::error(lang, "failed_to_handle", lang.say("which_timer", &[("count", &count)]));
        };
        // Never past 24 hours, so it fits.
        let by = timers::total(amount.unwrap_or_default()).min(timers::MAX_SECONDS) as i64;
        if intent == Intent::AddTime
            && mine
                .iter()
                .find(|m| m.id == *id)
                .is_some_and(|m| m.seconds.saturating_add(by as u64) > timers::MAX_SECONDS)
        {
            return Reply::error(lang, "failed_to_handle", lang.say("timer_too_long", &[]));
        }
        let said = amount.map(|d| lang.duration(d)).unwrap_or_default();
        let (changed, key) = match intent {
            Intent::CancelTimer => (t.cancel(id), "timer_cancelled"),
            Intent::PauseTimer => (t.pause(id), "timer_paused"),
            Intent::ResumeTimer => (t.resume(id), "timer_resumed"),
            Intent::AddTime => (t.add(id, by), "timer_added"),
            Intent::RemoveTime => (t.add(id, -by), "timer_removed"),
            _ => (None, "no_such_timer"),
        };
        match changed {
            Some(_) => done(lang.say(key, &[("duration", &said)])),
            None => none(),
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
    use axum::extract::State;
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
                post(move |State(s): State<runewatt_api::AppState>, Authed(p): Authed, body: axum::body::Bytes| {
                    let a = a.clone();
                    async move {
                        if p.scopes.is_share() || p.scopes.is_card() {
                            return (axum::http::StatusCode::FORBIDDEN, axum::Json(json!({"message": "voice isn't for this token"})));
                        }
                        let body: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
                        let Some(text) = body.get("text").and_then(Value::as_str) else {
                            return (axum::http::StatusCode::BAD_REQUEST, axum::Json(json!({"message": "text is required"})));
                        };
                        let req = Request {
                            text: text.to_owned(),
                            language: body.get("language").and_then(Value::as_str).map(str::to_owned),
                            area: None,
                            device_id: None,
                            scopes: Some(p.scopes.clone()),
                            // In the activity log, what it does is theirs.
                            context: s.activity.context(&p),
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
            WsCommandSpec::new(
                "homeassistant/expose_entity/list",
                Need::Admin,
                "Whether voice can use each entity (HA's command; Runewatt's only assistant is conversation)",
            ),
            WsCommandSpec::new(
                "homeassistant/expose_entity",
                Need::Admin,
                "Let voice use entities, or stop it (HA's command; only entities with a unique id)",
            )
            .params(json!({"type": "object", "required": ["assistants", "entity_ids", "should_expose"], "properties": {
                "assistants": {"type": "array", "items": {"type": "string"}},
                "entity_ids": {"type": "array", "items": {"type": "string"}},
                "should_expose": {"type": "boolean"},
            }})),
        ]
    }

    fn command(&self, ty: &str, req: WsRequest) -> Option<WsFuture> {
        match ty {
            "homeassistant/expose_entity/list" => {
                let agent = self.0.clone();
                return Some(Box::pin(async move { Ok(json!({"exposed_entities": agent.exposure()})) }));
            }
            "homeassistant/expose_entity" => {
                let agent = self.0.clone();
                return Some(Box::pin(async move { agent.expose(&req.msg).map(|()| Value::Null) }));
            }
            "conversation/process" => {}
            _ => return None,
        }
        let agent = self.0.clone();
        Some(Box::pin(async move {
            // Voice is for the people of the home, not for a dashboard's share link or a code card.
            if req.scopes.is_share() || req.scopes.is_card() {
                return Err(WsError::unauthorized());
            }
            let text =
                req.msg.get("text").and_then(Value::as_str).ok_or_else(|| WsError::invalid("text is required"))?;
            let r = Request {
                text: text.to_owned(),
                language: req.msg.get("language").and_then(Value::as_str).map(str::to_owned),
                area: None,
                device_id: None,
                scopes: Some(req.scopes.clone()),
                context: req.context(),
                conversation_id: req.msg.get("conversation_id").and_then(Value::as_str).map(str::to_owned),
            };
            Ok(agent.process(r).await.to_json())
        }))
    }
}

#[cfg(test)]
mod tests;
