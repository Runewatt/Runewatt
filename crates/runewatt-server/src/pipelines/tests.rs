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
    let rw = runewatt_core::Runewatt::new_in_memory();
    let all = Services::load(None);
    all.with_entities(&rw);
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
    for (id, name, port, info) in [("p1", "Piper", 10200, piper), ("w1", "Whisper", 10300, whisper)] {
        all.insert(Service {
            id: id.into(),
            name: name.into(),
            host: "10.0.0.5".into(),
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
