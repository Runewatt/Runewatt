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

/// The same, with Piper and Whisper at `port` on this machine.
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
    for (id, name, port, info) in [("p1", "Piper", piper_port, piper), ("w1", "Whisper", piper_port, whisper)] {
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
        audio: None,
        binary_handler: None,
        area: None,
        device_id: None,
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

/// A run from speech: `audio` sent in chunks, then closed when `stop`.
async fn hear(p: &Pipelines, pipeline: Pipeline, end: run::Stage, audio: Vec<u8>, stop: bool) -> Vec<Value> {
    let (tx, rx) = tokio::sync::mpsc::channel(1024);
    for c in audio.chunks(2048) {
        tx.send(c.to_vec()).await.unwrap();
    }
    let keep = (!stop).then_some(tx);
    let events = Mutex::new(Vec::new());
    let r = run::Run {
        pipeline,
        start: run::Stage::Stt,
        end,
        text: String::new(),
        audio: Some(rx),
        binary_handler: None,
        area: None,
        device_id: None,
        conversation_id: None,
        scopes: None,
        context: runewatt_core::Context::default(),
    };
    p.run(r, &|v| {
        events.lock().push(v);
        true
    })
    .await;
    drop(keep);
    events.into_inner()
}

/// `ms` of speech-loud tone, or of near silence, as 16 kHz 16-bit mono.
fn sound(ms: usize, loud: bool) -> Vec<u8> {
    (0..ms * 16)
        .flat_map(|i| (if loud { ((i as f32 * 0.07).sin() * 6000.0) as i16 } else { (i % 7) as i16 }).to_le_bytes())
        .collect()
}

#[tokio::test]
async fn a_spoken_command_is_heard_until_it_ends_then_answered() {
    let (addr, _) = crate::wyoming::tests::service().await;
    let port: u16 = addr.rsplit_once(':').unwrap().1.parse().unwrap();
    let rw = runewatt_core::Runewatt::new_in_memory();
    let p = Pipelines::load(None, services_at(&rw, port), vec!["en".into()]);
    p.with_agent(crate::conversation::Agent::new(&rw));
    let id = p.list().0[0].id.clone();
    let full = p.update(&id, &msg(json!({"stt_engine": "stt.whisper", "tts_engine": "tts.piper"}))).unwrap();
    let speech = [sound(300, false), sound(1200, true), sound(900, false), sound(2000, true)].concat();

    let events = hear(&p, full.clone(), run::Stage::Tts, speech.clone(), false).await;
    assert_eq!(
        kinds(&events),
        [
            "run-start",
            "stt-start",
            "stt-vad-start",
            "stt-vad-end",
            "stt-end",
            "intent-start",
            "intent-end",
            "tts-start",
            "tts-end",
            "run-end"
        ]
    );
    assert_eq!(events[1]["data"]["metadata"]["sample_rate"], 16000);
    // Heard up to the end of the command: 0.3 s quiet, 1.2 s speech, 0.7 s silence, in whole chunks.
    let text = events[5]["data"]["intent_input"].as_str().unwrap().to_owned();
    let bytes: usize = text.trim_start_matches("heard ").trim_end_matches(" bytes").parse().unwrap();
    assert!((2200 * 32..2200 * 32 + 2048).contains(&bytes), "{text}");
    assert_eq!(events[3]["data"]["timestamp"], 2200);

    // Only as far as the words.
    let events = hear(&p, full.clone(), run::Stage::Stt, speech.clone(), false).await;
    assert_eq!(kinds(&events), ["run-start", "stt-start", "stt-vad-start", "stt-vad-end", "stt-end", "run-end"]);
    assert_eq!(events[4]["data"]["stt_output"]["text"], json!(text));

    // Silence isn't written down; audio its sender stopped is.
    let events = hear(&p, full.clone(), run::Stage::Stt, sound(20_000, false), false).await;
    assert_eq!(kinds(&events), ["run-start", "stt-start", "error", "run-end"]);
    assert_eq!(events[2]["data"]["code"], "stt-no-text-recognized");
    let events = hear(&p, full.clone(), run::Stage::Stt, sound(500, false), true).await;
    assert_eq!(kinds(&events), ["run-start", "stt-start", "stt-end", "run-end"]);

    // No speech-to-text, or a wake word asked for.
    let deaf = p.update(&id, &msg(json!({"stt_engine": null}))).unwrap();
    let events = hear(&p, deaf.clone(), run::Stage::Tts, speech.clone(), false).await;
    assert_eq!(events[1]["data"]["code"], "stt-provider-missing");
    let events = run(&p, deaf, run::Stage::WakeWord, run::Stage::Tts, "hi").await;
    assert_eq!(events[1]["data"]["code"], "wake-word-not-supported");
}

/// An `assist_pipeline/run` message from an admin's WebSocket connection with `binary` streams.
fn ws_request(msg: Value, binary: Arc<runewatt_api::ext::BinaryHandlers>) -> WsRequest {
    use runewatt_api::auth::{Principal, TokenKind, User};
    let scopes = Arc::new(runewatt_api::scope::ScopeSet::parse_all(&["admin"]).unwrap());
    let user = User {
        id: "u".into(),
        name: "Sam".into(),
        is_owner: true,
        is_admin: true,
        system_generated: false,
        is_active: true,
    };
    let principal = Principal {
        user,
        token_id: "t".into(),
        token_name: "phone".into(),
        kind: TokenKind::User,
        scopes: scopes.clone(),
        expires_at: None,
        via: runewatt_api::activity::Via::WebSocket,
    };
    WsRequest {
        id: 1,
        msg,
        user_id: "u".into(),
        is_admin: true,
        scopes,
        token_id: "t".into(),
        token_name: "phone".into(),
        principal,
        activity: Default::default(),
        binary,
    }
}

#[tokio::test]
async fn speech_comes_over_the_websocket_in_binary_frames() {
    let (addr, _) = crate::wyoming::tests::service().await;
    let port: u16 = addr.rsplit_once(':').unwrap().1.parse().unwrap();
    let rw = runewatt_core::Runewatt::new_in_memory();
    let p = Pipelines::load(None, services_at(&rw, port), vec!["en".into()]);
    p.with_agent(crate::conversation::Agent::new(&rw));
    let id = p.list().0[0].id.clone();
    p.update(&id, &msg(json!({"stt_engine": "stt.whisper"}))).unwrap();
    let binary = Arc::new(runewatt_api::ext::BinaryHandlers::default());
    let ask = |v: Value| ws_request(v, binary.clone());

    // At 32 kHz, as a browser might send it: heard at 16.
    let r = ask(json!({"type": "assist_pipeline/run", "start_stage": "stt", "end_stage": "stt",
        "input": {"sample_rate": 32000}}));
    let run = p.run_for(&r).unwrap();
    let handler = run.binary_handler.expect("a binary stream");
    let speech = [sound(300, false), sound(1200, true), sound(900, false)].concat();
    let doubled: Vec<u8> = speech.chunks(2).flat_map(|s| [s[0], s[1], s[0], s[1]]).collect();
    for c in doubled.chunks(4096) {
        binary.frame(&[&[handler][..], c].concat());
    }
    binary.frame(&[handler]);
    let events = Mutex::new(Vec::new());
    p.run(run, &|v| {
        events.lock().push(v);
        true
    })
    .await;
    let events = events.into_inner();
    assert_eq!(events[0]["data"]["runner_data"]["stt_binary_handler_id"], handler);
    assert_eq!(kinds(&events), ["run-start", "stt-start", "stt-vad-start", "stt-vad-end", "stt-end", "run-end"]);
    let text = events[4]["data"]["stt_output"]["text"].as_str().unwrap().to_owned();
    let bytes: usize = text.trim_start_matches("heard ").trim_end_matches(" bytes").parse().unwrap();
    assert!((2200 * 32..2200 * 32 + 2048).contains(&bytes), "{text}");

    // Typed text needs no stream; wake words and odd rates are refused.
    let typed = ask(json!({"type": "assist_pipeline/run", "start_stage": "intent", "end_stage": "intent",
        "input": {"text": "hi"}}));
    assert_eq!(p.run_for(&typed).unwrap().binary_handler, None);
    let wake = ask(json!({"type": "assist_pipeline/run", "start_stage": "wake_word", "end_stage": "stt"}));
    assert!(p.run_for(&wake).is_err());
    let odd = ask(json!({"type": "assist_pipeline/run", "start_stage": "stt", "end_stage": "stt",
        "input": {"sample_rate": 4}}));
    assert!(p.run_for(&odd).is_err());
    // A rate that isn't a whole number is refused, not taken as 16 kHz.
    for rate in [json!(44100.0), json!("44100")] {
        let r = ask(json!({"type": "assist_pipeline/run", "start_stage": "stt", "end_stage": "stt",
            "input": {"sample_rate": rate}}));
        assert!(p.run_for(&r).is_err(), "{rate}");
    }
}

/// Real Piper speech, then a quiet room, through a pipeline's `stt` stage with real
/// faster-whisper (`.github/workflows/voice.yml`): the command must end by itself, at the right
/// place, and come back as its words.
#[tokio::test]
#[ignore = "needs real Wyoming services: RUNEWATT_WYOMING_TTS and RUNEWATT_WYOMING_ASR"]
async fn real_speech_is_heard_through_a_pipeline() {
    use crate::wyoming::{Voice, describe, services, synthesize};
    let var = |k: &str| std::env::var(k).unwrap_or_else(|_| panic!("set {k} to host:port"));
    let (tts, asr) = (var("RUNEWATT_WYOMING_TTS"), var("RUNEWATT_WYOMING_ASR"));
    let until = std::time::Instant::now() + std::time::Duration::from_secs(600);
    for addr in [&tts, &asr] {
        while let Err(e) = describe(addr).await {
            assert!(std::time::Instant::now() < until, "{addr}: {e}");
            tokio::time::sleep(std::time::Duration::from_secs(5)).await;
        }
    }
    let rw = runewatt_core::Runewatt::new_in_memory();
    let all = Services::load(None);
    all.with_entities(&rw);
    for addr in [&tts, &asr] {
        let (host, port) = addr.rsplit_once(':').unwrap();
        all.add(host, port.parse().unwrap(), None).await.unwrap();
    }
    let entity = |domain: &str| rw.states.all_in_domain(domain)[0].entity_id.to_string();
    let p = Pipelines::load(None, all, vec!["en".into()]);
    let id = p.list().0[0].id.clone();
    let pipeline = p.update(&id, &msg(json!({"stt_engine": entity("stt")}))).unwrap();

    let said = synthesize(&tts, None, "Turn off the porch light.", &Voice::default()).await.unwrap();
    let speech = services::to_16k_mono(&said).unwrap().samples;
    let audio = [sound(500, false), speech.clone(), sound(3000, false)].concat();
    let events = hear(&p, pipeline, run::Stage::Stt, audio, false).await;
    for e in &events {
        println!("VOICE event {e}");
    }
    assert_eq!(kinds(&events), ["run-start", "stt-start", "stt-vad-start", "stt-vad-end", "stt-end", "run-end"]);
    let ended = events[3]["data"]["timestamp"].as_u64().unwrap();
    let spoken_until = 500 + (speech.len() / 32) as u64;
    assert!(
        ended > spoken_until && ended < spoken_until + 1500,
        "ended at {ended} ms; speech ended at {spoken_until} ms"
    );
    let heard = events[4]["data"]["stt_output"]["text"].as_str().unwrap().to_lowercase();
    println!("VOICE piped {heard:?}");
    assert!(heard.contains("porch"), "heard {heard:?}");
}
