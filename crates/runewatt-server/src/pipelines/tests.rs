use super::*;
use crate::wyoming::services::Service;
use crate::wyoming::{Artifact, Info, Program};

fn voices(names: &[&str]) -> Vec<Artifact> {
    names
        .iter()
        .map(|n| Artifact { name: n.to_string(), languages: vec!["en_US".into()], ..Default::default() })
        .collect()
}

/// Piper and faster-whisper, as Settings › Voice would have them.
fn services() -> Arc<Services> {
    services_at(&runewatt_core::Runewatt::new_in_memory(), 10200)
}

/// The same, with Piper at `port` on this machine.
fn services_at(rw: &runewatt_core::Runewatt, piper_port: u16) -> Arc<Services> {
    let all = Services::load(None);
    all.with_entities(rw);
    let program = |name: &str| Artifact { name: name.into(), ..Default::default() };
    let piper = Info {
        tts: vec![Program {
            about: program("piper"),
            voices: voices(&["en_US-lessac-medium", "en_GB-alan-low"]),
            ..Default::default()
        }],
        ..Default::default()
    };
    let whisper =
        Info { asr: vec![Program { about: program("faster-whisper"), ..Default::default() }], ..Default::default() };
    for (id, name, port, info) in [("p1", "Piper", piper_port, piper), ("w1", "Whisper", 10300, whisper)] {
        all.insert(Service {
            id: id.into(),
            name: name.into(),
            host: "127.0.0.1".into(),
            port,
            info,
            checked_at: None,
            problem: None,
        });
    }
    all
}

fn msg(v: Value) -> Map<String, Value> {
    v.as_object().cloned().unwrap()
}

#[test]
fn there_is_always_one_and_it_is_preferred() {
    let p = Pipelines::load(None, services(), vec!["en".into()]);
    let (all, preferred) = p.list();
    assert_eq!(all.len(), 1);
    assert_eq!(preferred.as_deref(), Some(all[0].id.as_str()));
    assert_eq!(all[0].conversation_engine, AGENT);
    assert_eq!(p.get(None).unwrap().name, "Runewatt");
    assert!(p.delete(&all[0].id).is_err(), "the preferred one stays");
}

#[test]
fn a_pipeline_names_services_that_exist() {
    let p = Pipelines::load(None, services(), vec!["en".into()]);
    let made = p
        .create(&msg(json!({
            "name": " Kitchen ", "language": "en-US", "stt_engine": "stt.whisper", "stt_language": "en",
            "tts_engine": "tts.piper", "tts_language": "en_US", "tts_voice": "en_GB-alan-low", "wake_word_entity": ""
        })))
        .unwrap();
    assert_eq!((made.name.as_str(), made.conversation_language.as_str()), ("Kitchen", "en-US"));
    assert_eq!(made.wake_word_entity, None, "empty is none");

    let bad = |v: Value| p.create(&msg(v)).unwrap_err().message;
    assert!(bad(json!({"name": "x", "language": "fr"})).contains("understands en"));
    assert!(bad(json!({"name": "x", "language": "en", "stt_engine": "tts.piper"})).contains("speech-to-text"));
    assert!(
        bad(json!({"name": "x", "language": "en", "tts_engine": "tts.piper", "tts_voice": "nope"}))
            .contains("no voice")
    );
    assert!(
        bad(json!({"name": "x", "language": "en", "conversation_engine": "conversation.other"}))
            .contains("Runewatt's own")
    );
    assert!(bad(json!({"name": "", "language": "en"})).contains("name"));

    // Changing one field keeps the rest; a voice goes with its service.
    let changed = p.update(&made.id, &msg(json!({"tts_engine": null}))).unwrap();
    assert_eq!((changed.stt_engine.as_deref(), changed.tts_voice), (Some("stt.whisper"), None));
    p.set_preferred(&made.id).unwrap();
    assert_eq!(p.get(None).unwrap().id, made.id);
    let first = p.list().0[0].id.clone();
    p.delete(&first).unwrap();
    assert_eq!(p.list().0.len(), 1);
    assert!(p.update("gone", &msg(json!({}))).is_err());
}

/// Run a pipeline; the events it sent.
async fn run(p: &Pipelines, pipeline: Pipeline, start: run::Stage, end: run::Stage, text: &str) -> Vec<Value> {
    let events = Mutex::new(Vec::new());
    let r = run::Run {
        pipeline,
        start,
        end,
        text: text.into(),
        conversation_id: None,
        scopes: None,
        context: runewatt_core::Context::default(),
    };
    p.run(r, &|v| {
        events.lock().push(v);
        true
    })
    .await;
    events.into_inner()
}

fn kinds(events: &[Value]) -> Vec<&str> {
    events.iter().map(|e| e["type"].as_str().unwrap()).collect()
}

#[tokio::test]
async fn a_typed_sentence_runs_through_the_agent_and_is_spoken() {
    let (addr, _) = crate::wyoming::tests::service().await;
    let port: u16 = addr.rsplit_once(':').unwrap().1.parse().unwrap();
    let rw = runewatt_core::Runewatt::new_in_memory();
    let services = services_at(&rw, port);
    let p = Pipelines::load(None, services, vec!["en".into()]);
    p.with_agent(crate::conversation::Agent::new(&rw));
    let id = p.list().0[0].id.clone();
    let spoken = p.update(&id, &msg(json!({"tts_engine": "tts.piper", "tts_voice": "en_US-lessac-medium"}))).unwrap();

    let events = run(&p, spoken.clone(), run::Stage::Intent, run::Stage::Tts, "make me a sandwich").await;
    assert_eq!(kinds(&events), ["run-start", "intent-start", "intent-end", "tts-start", "tts-end", "run-end"]);
    assert_eq!(events[0]["data"]["pipeline"], json!(id));
    let answer = &events[2]["data"]["intent_output"]["response"];
    assert_eq!(answer["speech"]["plain"]["speech"], "Sorry, I didn't understand that.");
    assert_eq!(events[3]["data"]["tts_input"], "Sorry, I didn't understand that.");
    let out = &events[4]["data"]["tts_output"];
    assert_eq!(out["mime_type"], "audio/wav");
    let token = out["token"].as_str().unwrap();
    assert_eq!(out["url"], json!(format!("/api/tts_proxy/{token}")));
    let wav = p.spoken(token).expect("kept for players");
    assert_eq!(crate::wyoming::wav::decode(&wav).unwrap().samples.len(), 200);
    assert!(p.spoken("nope.wav").is_none());

    // Text to say, alone.
    let events = run(&p, spoken, run::Stage::Tts, run::Stage::Tts, "Dinner is ready").await;
    assert_eq!(kinds(&events), ["run-start", "tts-start", "tts-end", "run-end"]);

    // A pipeline without text-to-speech answers in text, and says why it can't speak.
    let quiet = p.update(&id, &msg(json!({"tts_engine": null}))).unwrap();
    let events = run(&p, quiet.clone(), run::Stage::Intent, run::Stage::Intent, "make me a sandwich").await;
    assert_eq!(kinds(&events), ["run-start", "intent-start", "intent-end", "run-end"]);
    let events = run(&p, quiet, run::Stage::Intent, run::Stage::Tts, "make me a sandwich").await;
    assert_eq!(kinds(&events), ["run-start", "intent-start", "intent-end", "error", "run-end"]);
    assert_eq!(events[3]["data"]["code"], "tts-not-supported");
}

#[test]
fn spoken_answers_are_kept_a_while_and_not_too_many() {
    let s = run::Spoken::default();
    let first = s.put(vec![1, 2, 3]);
    assert_eq!(s.get(&first).unwrap().as_slice(), [1, 2, 3]);
    for _ in 0..64 {
        s.put(vec![0]);
    }
    assert!(s.get(&first).is_none(), "the oldest goes");
}

#[tokio::test]
async fn tts_speak_plays_on_media_players_from_the_settings_address() {
    let (addr, _) = crate::wyoming::tests::service().await;
    let port: u16 = addr.rsplit_once(':').unwrap().1.parse().unwrap();
    let rw = runewatt_core::Runewatt::new_in_memory();
    let p = Pipelines::load(None, services_at(&rw, port), vec!["en".into()]);
    p.register_speak(rw.clone());
    let played = Arc::new(Mutex::new(Vec::new()));
    let seen = played.clone();
    rw.services
        .register_fn(
            "media_player",
            "play_media",
            Default::default(),
            move |call: runewatt_core::service::ServiceCall| {
                let seen = seen.clone();
                async move {
                    seen.lock().push((call.targets().iter().map(ToString::to_string).collect::<Vec<_>>(), call.data));
                    Ok(None)
                }
            },
        )
        .unwrap();
    let speak = |data: Value| {
        let rw = rw.clone();
        async move { rw.services.call("tts", "speak", msg(data), None, runewatt_core::Context::new(), false).await }
    };
    let ok = json!({"entity_id": "tts.piper", "media_player_entity_id": ["media_player.kitchen"], "message": "Dinner is ready"});

    // Nowhere to fetch it from yet.
    assert!(speak(ok.clone()).await.is_err());
    p.serving_at("127.0.0.1:9288".parse().unwrap());
    speak(ok.clone()).await.unwrap();
    rw.config.write().internal_url = Some("http://runewatt.lan:9288/".into());
    speak(ok.clone()).await.unwrap();

    let played = played.lock().clone();
    assert_eq!(played.len(), 2);
    assert_eq!(played[0].0, ["media_player.kitchen"]);
    let url = |i: usize| played[i].1["media_content_id"].as_str().unwrap().to_owned();
    assert!(url(0).starts_with("http://127.0.0.1:9288/api/tts_proxy/"), "{}", url(0));
    assert!(url(1).starts_with("http://runewatt.lan:9288/api/tts_proxy/"), "{}", url(1));
    let file = url(1).rsplit_once('/').unwrap().1.to_owned();
    assert!(p.spoken(&file).is_some(), "kept for the player");

    for bad in [
        json!({"entity_id": "tts.piper", "media_player_entity_id": [], "message": "hi"}),
        json!({"entity_id": "tts.piper", "media_player_entity_id": "light.porch", "message": "hi"}),
        json!({"entity_id": "tts.piper", "media_player_entity_id": "media_player.kitchen", "message": " "}),
        json!({"entity_id": "stt.whisper", "media_player_entity_id": "media_player.kitchen", "message": "hi"}),
        json!({"media_player_entity_id": "media_player.kitchen", "message": "hi"}),
    ] {
        assert!(speak(bad.clone()).await.is_err(), "{bad}");
    }
}
