//! Voice pipelines (docs/voice.md, step 5), as HA's `assist_pipeline` has them: a language, a
//! speech-to-text service, the conversation agent, and a text-to-speech service and voice.
//! There can be several, one per language say, and one is preferred: it's the one used when
//! none is named.
//!
//! The speech services are the `stt.*` and `tts.*` entities Settings › Voice's services have
//! (wyoming/services.rs); the agent is Runewatt's own (`conversation.home_assistant`, HA's name
//! for the built-in agent, so HA clients and imports read it). Kept in
//! `<config>/.storage/assist_pipeline.pipelines`, in HA's layout (`items`, `preferred_item`).
//! WebSocket, HA's: `assist_pipeline/pipeline/list` and `get` for anyone signed in;
//! `create`, `update`, `delete` and `set_preferred` for admins;
//! `assist_pipeline/language/list`; and `assist_pipeline/run` (run.rs).

pub mod run;
pub mod speak;
pub mod vad;

use crate::wyoming::services::Services;
use parking_lot::Mutex;
use runewatt_api::ext::{WsCommandSpec, WsError, WsExtension, WsFuture, WsRequest};
use runewatt_api::scope::Need;
use runewatt_core::storage::Store;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::path::Path;
use std::sync::Arc;

pub const STORE_KEY: &str = "assist_pipeline.pipelines";
/// HA's id for the built-in agent, which here is Runewatt's.
pub const AGENT: &str = "conversation.home_assistant";
const MAX_PIPELINES: usize = 20;
const MAX_NAME: usize = 64;
const MAX_FIELD: usize = 255;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Pipeline {
    pub id: String,
    pub name: String,
    pub language: String,
    #[serde(default = "agent")]
    pub conversation_engine: String,
    #[serde(default)]
    pub conversation_language: String,
    #[serde(default)]
    pub stt_engine: Option<String>,
    #[serde(default)]
    pub stt_language: Option<String>,
    #[serde(default)]
    pub tts_engine: Option<String>,
    #[serde(default)]
    pub tts_language: Option<String>,
    #[serde(default)]
    pub tts_voice: Option<String>,
    #[serde(default)]
    pub wake_word_entity: Option<String>,
    #[serde(default)]
    pub wake_word_id: Option<String>,
    #[serde(default)]
    pub prefer_local_intents: bool,
}

fn agent() -> String {
    AGENT.into()
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Data {
    #[serde(default)]
    items: Vec<Pipeline>,
    #[serde(default)]
    preferred_item: Option<String>,
}

pub struct Pipelines {
    store: Option<Store>,
    data: Mutex<Data>,
    services: Arc<Services>,
    /// The languages the agent knows.
    languages: Vec<String>,
    agent: std::sync::OnceLock<Arc<crate::conversation::Agent>>,
    spoken: run::Spoken,
    /// Where the server listens (`tts.speak`'s address when Settings gives none).
    serving_at: std::sync::OnceLock<std::net::SocketAddr>,
}

fn new_id() -> String {
    // HA's are ULIDs, lowercase; any unique string reads the same to clients.
    hex::encode(rand::random::<[u8; 13]>())
}

impl Pipelines {
    /// Load the pipelines; with none, there's one: the agent alone, in its first language.
    pub fn load(config_dir: Option<&Path>, services: Arc<Services>, languages: Vec<String>) -> Arc<Self> {
        let store = Store::new(config_dir, STORE_KEY, 1, 1);
        let mut data = match store.as_ref().map(Store::load_or_default::<Data>) {
            Some(Ok(d)) => d,
            Some(Err(e)) => {
                tracing::error!("couldn't read the voice pipelines ({e}); starting with one");
                Data::default()
            }
            None => Data::default(),
        };
        let first = languages.first().cloned().unwrap_or_else(|| "en".into());
        if data.items.is_empty() {
            let p = Pipeline {
                id: new_id(),
                name: "Runewatt".into(),
                language: first.clone(),
                conversation_engine: AGENT.into(),
                conversation_language: first,
                stt_engine: None,
                stt_language: None,
                tts_engine: services
                    .items()
                    .iter()
                    .find(|s| s.id == crate::wyoming::pocket::ID)
                    .and_then(|s| services.entity_of(s, "tts")),
                tts_language: None,
                tts_voice: None,
                wake_word_entity: None,
                wake_word_id: None,
                prefer_local_intents: false,
            };
            data.preferred_item = Some(p.id.clone());
            data.items.push(p);
        }
        if !data.items.iter().any(|p| Some(&p.id) == data.preferred_item.as_ref()) {
            data.preferred_item = data.items.first().map(|p| p.id.clone());
        }
        Arc::new(Pipelines {
            store,
            data: Mutex::new(data),
            services,
            languages,
            agent: Default::default(),
            spoken: Default::default(),
            serving_at: Default::default(),
        })
    }

    fn save(&self, d: &Data) {
        if let Some(s) = &self.store
            && let Err(e) = s.save(d)
        {
            tracing::error!("couldn't save the voice pipelines: {e}");
        }
    }

    pub fn list(&self) -> (Vec<Pipeline>, Option<String>) {
        let d = self.data.lock();
        (d.items.clone(), d.preferred_item.clone())
    }

    /// A pipeline by id, or the preferred one.
    pub fn get(&self, id: Option<&str>) -> Option<Pipeline> {
        let d = self.data.lock();
        let id = id.or(d.preferred_item.as_deref())?;
        d.items.iter().find(|p| p.id == id).cloned()
    }

    /// The fields of a pipeline, checked: each engine must be one there is, and the voice the
    /// text-to-speech service's own.
    fn checked(&self, mut p: Pipeline) -> Result<Pipeline, WsError> {
        let too_long = |s: &str| s.chars().count() > MAX_FIELD;
        p.name = p.name.trim().to_owned();
        if p.name.is_empty() || p.name.chars().count() > MAX_NAME {
            return Err(WsError::invalid(format!("a name, up to {MAX_NAME} characters")));
        }
        for f in [
            &p.stt_engine,
            &p.stt_language,
            &p.tts_engine,
            &p.tts_language,
            &p.tts_voice,
            &p.wake_word_entity,
            &p.wake_word_id,
        ]
        .into_iter()
        .flatten()
        {
            if too_long(f) {
                return Err(WsError::invalid("a field is too long"));
            }
        }
        if !self.languages.iter().any(|l| same_language(l, &p.language)) {
            return Err(WsError::invalid(format!("the agent understands {} so far", self.languages.join(", "))));
        }
        if p.conversation_language.is_empty() {
            p.conversation_language = p.language.clone();
        }
        if p.conversation_engine != AGENT {
            return Err(WsError::invalid(format!("the agent is {AGENT}, Runewatt's own")));
        }
        // An empty choice is no choice.
        for f in [
            &mut p.stt_engine,
            &mut p.stt_language,
            &mut p.tts_engine,
            &mut p.tts_language,
            &mut p.tts_voice,
            &mut p.wake_word_entity,
            &mut p.wake_word_id,
        ] {
            if f.as_deref().is_some_and(|s| s.trim().is_empty()) {
                *f = None;
            }
        }
        if let Some(e) = &p.stt_engine {
            let s = self.services.for_entity(e).filter(|s| !s.info.asr.is_empty());
            s.ok_or_else(|| WsError::invalid(format!("{e} isn't a speech-to-text service")))?;
        }
        match &p.tts_engine {
            Some(e) => {
                let s = self.services.for_entity(e).filter(|s| !s.info.tts.is_empty());
                let s = s.ok_or_else(|| WsError::invalid(format!("{e} isn't a text-to-speech service")))?;
                if let Some(v) = &p.tts_voice
                    && !s.info.tts.iter().flat_map(|t| &t.voices).any(|x| &x.name == v)
                {
                    return Err(WsError::invalid(format!("{} has no voice {v}", s.name)));
                }
            }
            None => p.tts_voice = None,
        }
        if let Some(e) = &p.wake_word_entity {
            let s = self.services.for_entity(e).filter(|s| !s.info.wake.is_empty());
            s.ok_or_else(|| WsError::invalid(format!("{e} isn't a wake-word service")))?;
        }
        Ok(p)
    }

    /// Fields from a message, over `base`.
    fn from_msg(base: Option<&Pipeline>, m: &Map<String, Value>) -> Result<Pipeline, WsError> {
        let mut v = match base {
            Some(b) => serde_json::to_value(b).map_err(|e| WsError::invalid(e.to_string()))?,
            None => json!({"id": "", "name": "", "language": ""}),
        };
        let fields = [
            "name",
            "language",
            "conversation_engine",
            "conversation_language",
            "stt_engine",
            "stt_language",
            "tts_engine",
            "tts_language",
            "tts_voice",
            "wake_word_entity",
            "wake_word_id",
            "prefer_local_intents",
        ];
        for f in fields {
            if let Some(x) = m.get(f) {
                v[f] = x.clone();
            }
        }
        serde_json::from_value(v).map_err(|e| WsError::invalid(e.to_string()))
    }

    pub fn create(&self, m: &Map<String, Value>) -> Result<Pipeline, WsError> {
        let mut p = self.checked(Self::from_msg(None, m)?)?;
        p.id = new_id();
        let mut d = self.data.lock();
        if d.items.len() >= MAX_PIPELINES {
            return Err(WsError::invalid(format!("at most {MAX_PIPELINES} pipelines")));
        }
        d.items.push(p.clone());
        self.save(&d);
        Ok(p)
    }

    pub fn update(&self, id: &str, m: &Map<String, Value>) -> Result<Pipeline, WsError> {
        let base = self.get(Some(id)).ok_or_else(|| WsError::not_found("no such pipeline"))?;
        let mut p = self.checked(Self::from_msg(Some(&base), m)?)?;
        p.id = id.to_owned();
        let mut d = self.data.lock();
        let slot = d.items.iter_mut().find(|x| x.id == id).ok_or_else(|| WsError::not_found("no such pipeline"))?;
        *slot = p.clone();
        self.save(&d);
        Ok(p)
    }

    pub fn delete(&self, id: &str) -> Result<(), WsError> {
        let mut d = self.data.lock();
        if d.preferred_item.as_deref() == Some(id) {
            return Err(WsError::invalid("the preferred pipeline can't be deleted; prefer another first"));
        }
        let before = d.items.len();
        d.items.retain(|p| p.id != id);
        if d.items.len() == before {
            return Err(WsError::not_found("no such pipeline"));
        }
        self.save(&d);
        Ok(())
    }

    pub fn set_preferred(&self, id: &str) -> Result<(), WsError> {
        let mut d = self.data.lock();
        if !d.items.iter().any(|p| p.id == id) {
            return Err(WsError::not_found("no such pipeline"));
        }
        d.preferred_item = Some(id.to_owned());
        self.save(&d);
        Ok(())
    }
}

/// `en` and `en-US` (or `en_US`) are the same language here.
fn same_language(a: &str, b: &str) -> bool {
    let base = |s: &str| s.split(['-', '_']).next().unwrap_or("").to_ascii_lowercase();
    !b.is_empty() && base(a) == base(b)
}

/// HA's `assist_pipeline/*` WebSocket commands.
pub struct PipelinesExt(pub Arc<Pipelines>);

impl WsExtension for PipelinesExt {
    fn commands(&self) -> Vec<WsCommandSpec> {
        let fields = json!({
            "name": {"type": "string"}, "language": {"type": "string"},
            "conversation_engine": {"type": "string"}, "conversation_language": {"type": "string"},
            "stt_engine": {"type": ["string", "null"]}, "stt_language": {"type": ["string", "null"]},
            "tts_engine": {"type": ["string", "null"]}, "tts_language": {"type": ["string", "null"]},
            "tts_voice": {"type": ["string", "null"]}, "wake_word_entity": {"type": ["string", "null"]},
            "wake_word_id": {"type": ["string", "null"]}, "prefer_local_intents": {"type": "boolean"},
        });
        let mut update = fields.clone();
        update["pipeline_id"] = json!({"type": "string"});
        let id =
            json!({"type": "object", "required": ["pipeline_id"], "properties": {"pipeline_id": {"type": "string"}}});
        vec![
            WsCommandSpec::new(
                "assist_pipeline/pipeline/list",
                Need::Authenticated,
                "The voice pipelines, and which is preferred",
            ),
            WsCommandSpec::new(
                "assist_pipeline/pipeline/get",
                Need::Authenticated,
                "A voice pipeline, or the preferred one",
            )
            .params(json!({"type": "object", "properties": {"pipeline_id": {"type": "string"}}})),
            WsCommandSpec::new("assist_pipeline/pipeline/create", Need::Admin, "Add a voice pipeline")
                .params(json!({"type": "object", "required": ["name", "language"], "properties": fields})),
            WsCommandSpec::new("assist_pipeline/pipeline/update", Need::Admin, "Change a voice pipeline")
                .params(json!({"type": "object", "required": ["pipeline_id"], "properties": update})),
            WsCommandSpec::new("assist_pipeline/pipeline/delete", Need::Admin, "Remove a voice pipeline")
                .params(id.clone()),
            WsCommandSpec::new(
                "assist_pipeline/pipeline/set_preferred",
                Need::Admin,
                "Choose the pipeline used when none is named",
            )
            .params(id),
            WsCommandSpec::new("assist_pipeline/language/list", Need::Authenticated, "The languages voice understands"),
            WsCommandSpec::new(
                "assist_pipeline/run",
                Need::Authenticated,
                "Run a pipeline from a typed sentence (start_stage intent) or text to say (tts); its events follow",
            )
            .params(json!({
                "type": "object", "required": ["start_stage", "end_stage", "input"],
                "properties": {
                    "start_stage": {"enum": ["wake_word", "stt", "intent", "tts"]}, "end_stage": {"enum": ["wake_word", "stt", "intent", "tts"]},
                    "input": {"type": "object", "properties": {"text": {"type": "string"}}},
                    "pipeline": {"type": "string"}, "conversation_id": {"type": ["string", "null"]}, "timeout": {"type": "number"},
                },
            }))
            .subscription(),
        ]
    }

    fn command(&self, ty: &str, req: WsRequest) -> Option<WsFuture> {
        let me = self.0.clone();
        let fields = |req: &WsRequest| req.msg.as_object().cloned().unwrap_or_default();
        let id = |req: &WsRequest| {
            req.str("pipeline_id").map(str::to_owned).ok_or_else(|| WsError::invalid("pipeline_id is required"))
        };
        match ty {
            "assist_pipeline/pipeline/list" => Some(Box::pin(async move {
                let (pipelines, preferred) = me.list();
                Ok(json!({"pipelines": pipelines, "preferred_pipeline": preferred}))
            })),
            "assist_pipeline/pipeline/get" => Some(Box::pin(async move {
                let p = me.get(req.str("pipeline_id")).ok_or_else(|| WsError::not_found("no such pipeline"))?;
                Ok(json!(p))
            })),
            "assist_pipeline/pipeline/create" => Some(Box::pin(async move { Ok(json!(me.create(&fields(&req))?)) })),
            "assist_pipeline/pipeline/update" => {
                Some(Box::pin(async move { Ok(json!(me.update(&id(&req)?, &fields(&req))?)) }))
            }
            "assist_pipeline/pipeline/delete" => Some(Box::pin(async move {
                me.delete(&id(&req)?)?;
                Ok(Value::Null)
            })),
            "assist_pipeline/pipeline/set_preferred" => Some(Box::pin(async move {
                me.set_preferred(&id(&req)?)?;
                Ok(Value::Null)
            })),
            "assist_pipeline/language/list" => Some(Box::pin(async move { Ok(json!({"languages": me.languages})) })),
            _ => None,
        }
    }

    fn subscribe(&self, ty: &str, req: &WsRequest) -> Option<Result<runewatt_api::ext::SubscriptionStarter, WsError>> {
        (ty == "assist_pipeline/run").then(|| self.0.subscribe_run(req))
    }
}

#[cfg(test)]
mod tests;
