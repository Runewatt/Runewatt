use super::*;
use tokio::net::TcpListener;

async fn round_trip(e: &Event) -> Event {
    let (mut a, b) = tokio::io::duplex(1 << 20);
    write_event(&mut a, e).await.unwrap();
    drop(a);
    let mut r = BufReader::new(b);
    let back = read_event(&mut r).await.unwrap().unwrap();
    assert!(read_event(&mut r).await.unwrap().is_none(), "then the end");
    back
}

async fn read_bytes(bytes: &[u8]) -> Result<Option<Event>, Error> {
    read_event(&mut BufReader::new(bytes)).await
}

#[tokio::test]
async fn events_go_and_come_back_whole() {
    let mut e = Event::new("audio-chunk", json!({"rate": 16000, "width": 2, "channels": 1, "note": "é"}));
    e.payload = vec![1, 2, 3, 4];
    assert_eq!(round_trip(&e).await, e);
    let bare = Event::new("describe", json!({}));
    assert_eq!(round_trip(&bare).await, bare);
}

#[tokio::test]
async fn data_in_the_header_and_after_it_merge() {
    let more = br#"{"b":2,"a":3}"#;
    let mut bytes = format!("{{\"type\":\"x\",\"data\":{{\"a\":1}},\"data_length\":{}}}\n", more.len()).into_bytes();
    bytes.extend_from_slice(more);
    let e = read_bytes(&bytes).await.unwrap().unwrap();
    assert_eq!(Value::Object(e.data), json!({"a": 3, "b": 2}));
}

#[tokio::test]
async fn too_much_or_too_little_is_refused() {
    let huge = format!("{{\"type\":\"x\",\"payload_length\":{}}}\n", MAX_PAYLOAD + 1);
    assert!(matches!(read_bytes(huge.as_bytes()).await, Err(Error::Protocol(_))));
    let long = format!("{{\"type\":\"{}\"}}\n", "x".repeat(MAX_HEADER as usize));
    assert!(matches!(read_bytes(long.as_bytes()).await, Err(Error::Protocol(_))));
    assert!(matches!(read_bytes(b"{\"type\":\"x\"}").await, Err(Error::Protocol(_))), "no newline");
    assert!(matches!(read_bytes(b"{\"data\":{}}\n").await, Err(Error::Protocol(_))), "no type");
    assert!(matches!(read_bytes(b"{\"type\":\"x\",\"payload_length\":10}\nabc").await, Err(Error::Io(_))));
    assert!(matches!(read_bytes(b"{\"type\":\"x\",\"data_length\":-1}\n").await, Err(Error::Protocol(_))));
}

#[test]
fn wav_files_round_trip() {
    let a = Audio { rate: 22050, width: 2, channels: 1, samples: (0..200u8).collect() };
    let wav = wav::encode(&a);
    assert_eq!(wav.len(), 44 + 200);
    assert_eq!(wav::decode(&wav), Some(a.clone()));
    assert!((a.duration().as_secs_f64() - 100.0 / 22050.0).abs() < 1e-9);
    assert_eq!(wav::decode(b"RIFF\0\0\0\0WAVE"), None);
    assert_eq!(wav::decode(b"not a wav at all"), None);
}

/// The info a speech service gives, as faster-whisper and Piper shape it.
fn info() -> Value {
    json!({
        "asr": [{
            "name": "faster-whisper",
            "attribution": {"name": "Guillaume Klein", "url": "https://github.com/guillaumekln/faster-whisper/"},
            "installed": true, "description": "Faster Whisper transcription", "version": "2.4.0",
            "models": [{"name": "tiny-int8", "attribution": {"name": "Systran", "url": "https://huggingface.co"},
                        "installed": true, "description": null, "version": null, "languages": ["en", "de"]}],
            "supports_transcript_streaming": false
        }],
        "tts": [{
            "name": "piper", "attribution": {"name": "Michael Hansen", "url": "https://github.com/rhasspy/piper"},
            "installed": true, "description": "A fast, local, neural text to speech engine", "version": "1.6.0",
            "voices": [{"name": "en_US-lessac-medium", "attribution": {"name": "rhasspy", "url": ""}, "installed": true,
                        "description": null, "version": null, "languages": ["en_US"], "speakers": null}]
        }],
        "handle": [], "intent": [], "wake": [], "mic": [], "snd": [],
        "unknown_future_key": 1
    })
}

/// A pretend service: answers `describe`, `transcribe` (with the audio's length) and `synthesize`
/// (with a beep), and remembers what it was sent.
pub(crate) async fn service() -> (String, tokio::sync::mpsc::UnboundedReceiver<Event>) {
    service_saying(vec![]).await
}

/// A pretend service that hears `said`, one transcript after another, then the audio's length.
pub(crate) async fn service_saying(said: Vec<&'static str>) -> (String, tokio::sync::mpsc::UnboundedReceiver<Event>) {
    let said = std::sync::Arc::new(parking_lot::Mutex::new(std::collections::VecDeque::from(said)));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap().to_string();
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    tokio::spawn(async move {
        loop {
            let Ok((sock, _)) = listener.accept().await else { return };
            let (tx, said) = (tx.clone(), said.clone());
            tokio::spawn(async move {
                let (r, mut w) = sock.into_split();
                let mut r = BufReader::new(r);
                let mut heard = 0;
                while let Ok(Some(e)) = read_event(&mut r).await {
                    let _ = tx.send(e.clone());
                    let reply = match e.kind.as_str() {
                        "describe" => vec![Event::new("info", info())],
                        "audio-chunk" => {
                            heard += e.payload.len();
                            vec![]
                        }
                        "audio-stop" => {
                            let text = said.lock().pop_front().map(str::to_owned);
                            let text = text.unwrap_or_else(|| format!(" heard {heard} bytes "));
                            vec![
                                Event::new("transcript-start", json!({})),
                                Event::new("transcript", json!({"text": text})),
                            ]
                        }
                        "synthesize" if e.str("text") == Some("fail") => {
                            vec![Event::new("error", json!({"text": "no voice", "code": "x"}))]
                        }
                        "synthesize" => {
                            let mut chunk =
                                Event::new("audio-chunk", json!({"rate": 22050, "width": 2, "channels": 1}));
                            chunk.payload = vec![7; 100];
                            vec![
                                Event::new("audio-start", json!({"rate": 22050, "width": 2, "channels": 1})),
                                chunk.clone(),
                                chunk,
                                Event::new("audio-stop", json!({})),
                            ]
                        }
                        _ => vec![],
                    };
                    for e in reply {
                        write_event(&mut w, &e).await.unwrap();
                    }
                }
            });
        }
    });
    (addr, rx)
}

#[tokio::test]
async fn a_service_says_what_it_offers() {
    let (addr, _) = service().await;
    let info = describe(&addr).await.unwrap();
    assert_eq!(info.asr[0].about.name, "faster-whisper");
    assert_eq!(info.asr[0].models[0].languages, ["en", "de"]);
    assert_eq!(info.tts[0].voices[0].name, "en_US-lessac-medium");
    assert_eq!(info.languages(), ["de", "en", "en_US"]);
    assert!(info.satellite.is_none());
}

#[tokio::test]
async fn speech_goes_to_text_and_text_to_speech() {
    let (addr, mut sent) = service().await;
    let audio = Audio { rate: 16000, width: 2, channels: 1, samples: vec![0; 5000] };
    let text = transcribe(&addr, Some("faster-whisper"), Some("en"), &audio).await.unwrap();
    assert_eq!(text, "heard 5000 bytes");
    let kinds: Vec<String> = std::iter::from_fn(|| sent.try_recv().ok()).map(|e| e.kind).collect();
    assert_eq!(kinds[..3], ["select-program", "transcribe", "audio-start"]);
    assert_eq!(kinds.iter().filter(|k| *k == "audio-chunk").count(), 3, "2048-byte chunks");
    assert_eq!(kinds.last().unwrap(), "audio-stop");

    let voice = Voice { name: Some("en_US-lessac-medium".into()), ..Default::default() };
    let said = synthesize(&addr, None, "hello", &voice).await.unwrap();
    assert_eq!((said.rate, said.width, said.channels, said.samples.len()), (22050, 2, 1, 200));
    let ask = std::iter::from_fn(|| sent.try_recv().ok()).find(|e| e.kind == "synthesize").unwrap();
    assert_eq!(Value::Object(ask.data), json!({"text": "hello", "voice": {"name": "en_US-lessac-medium"}}));

    let err = synthesize(&addr, None, "fail", &Voice::default()).await.unwrap_err();
    assert_eq!(err.to_string(), "the service said: no voice");
}

#[tokio::test]
async fn nobody_there_is_an_error_not_a_hang() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap().to_string();
    drop(listener);
    assert!(describe(&addr).await.is_err());

    // One that accepts and hangs up.
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap().to_string();
    tokio::spawn(async move {
        while let Ok((s, _)) = listener.accept().await {
            drop(s);
        }
    });
    assert!(matches!(describe(&addr).await, Err(Error::Protocol(_) | Error::Io(_))));
}

#[tokio::test]
async fn services_are_added_checked_tried_and_removed() {
    use services::Services;
    let (addr, _) = service().await;
    let (host, port) = addr.rsplit_once(':').unwrap();
    let port: u16 = port.parse().unwrap();
    let all = Services::load(None);
    let rw = runewatt_core::Runewatt::new_in_memory();
    all.with_entities(&rw);

    let s = all.add(host, port, None).await.unwrap();
    assert_eq!(s.name, "faster-whisper + piper");
    // An entity for each thing it does, which pipelines name.
    assert_eq!(rw.states.get_str("stt.faster_whisper_piper").unwrap().state, "unknown");
    assert!(rw.states.get_str("tts.faster_whisper_piper").is_some());
    assert!(rw.states.get_str("wake_word.faster_whisper_piper").is_none());
    assert_eq!(all.for_entity("tts.faster_whisper_piper").unwrap().id, s.id);
    assert_eq!(all.entity_of(&s, "stt").as_deref(), Some("stt.faster_whisper_piper"));
    assert_eq!(s.info.tts[0].about.name, "piper");
    assert!(all.add(host, port, Some("again")).await.is_err(), "once only");
    assert!(all.add("not a host!", port, None).await.is_err());
    let closed = TcpListener::bind("127.0.0.1:0").await.unwrap().local_addr().unwrap().port();
    let e = all.add("127.0.0.1", closed, None).await.unwrap_err();
    assert_eq!(e.code, "unavailable");
    assert_eq!(all.items().len(), 1);

    // The placeholder a restart puts up isn't kept once the service is back; a real state is.
    let restored = Map::from_iter([("restored".to_string(), json!(true))]);
    let tts = runewatt_core::EntityId::new("tts.faster_whisper_piper").unwrap();
    rw.states.set(tts.clone(), "unavailable", restored, Default::default()).unwrap();
    let stt = runewatt_core::EntityId::new("stt.faster_whisper_piper").unwrap();
    rw.states.set(stt, "2026-12-14T12:00:00+00:00", Default::default(), Default::default()).unwrap();
    let checked = all.check(&s.id).await.unwrap();
    assert!(checked.problem.is_none());
    assert_eq!(rw.states.get_str("tts.faster_whisper_piper").unwrap().state, "unknown");
    assert_eq!(rw.states.get_str("stt.faster_whisper_piper").unwrap().state, "2026-12-14T12:00:00+00:00");

    // Piper's 200 bytes at 22 kHz are 72 samples at 16 kHz.
    let tried = all.try_speech("hello there", None, None, None).await.unwrap();
    assert_eq!(tried["heard"], json!("heard 144 bytes"));
    let wav =
        base64::Engine::decode(&base64::engine::general_purpose::STANDARD, tried["wav"].as_str().unwrap()).unwrap();
    assert_eq!(wav::decode(&wav).unwrap().samples.len(), 200);
    assert!(all.try_speech("", None, None, None).await.is_err());
    // One of the service's own voices, by name; nothing else.
    let tried = all.try_speech("hello there", None, None, Some("en_US-lessac-medium")).await.unwrap();
    assert_eq!(tried["voice"], json!("en_US-lessac-medium"));
    assert!(all.try_speech("hello there", None, None, Some("someone-else")).await.is_err());

    all.remove(&s.id).unwrap();
    assert!(all.items().is_empty());
    assert!(rw.states.get_str("stt.faster_whisper_piper").is_none(), "and its entities go");
    assert!(rw.registries.entities.list().iter().all(|e| e.platform != "wyoming"));
    assert!(all.try_speech("hello", None, None, None).await.is_err(), "nothing to say it with");
}

#[test]
fn audio_is_made_what_speech_to_text_takes() {
    // Stereo 32 kHz: left 100, right 300, so mono 200, at half as many samples.
    let frame = [100i16.to_le_bytes(), 300i16.to_le_bytes()].concat();
    let a = Audio { rate: 32000, width: 2, channels: 2, samples: frame.repeat(64) };
    let m = services::to_16k_mono(&a).unwrap();
    assert_eq!((m.rate, m.width, m.channels, m.samples.len()), (16000, 2, 1, 64));
    assert!(m.samples.chunks(2).all(|s| i16::from_le_bytes([s[0], s[1]]) == 200));
    assert!(services::to_16k_mono(&Audio { width: 1, ..a.clone() }).is_none());
    // And what a speaker plays: 22050 Hz mono to 44100 Hz stereo, each channel the same.
    let piper = Audio { rate: 22050, width: 2, channels: 1, samples: 500i16.to_le_bytes().repeat(100) };
    let s = services::convert(&piper, 44100, 2).unwrap();
    assert_eq!((s.rate, s.channels, s.samples.len()), (44100, 2, 800));
    assert!(s.samples.chunks(2).all(|x| i16::from_le_bytes([x[0], x[1]]) == 500));
    assert_eq!(services::convert(&piper, 22050, 1).unwrap(), piper);
    assert!(services::convert(&piper, 0, 1).is_none());
}

/// Real faster-whisper and Piper, as `.github/workflows/voice.yml` runs them: Piper says a
/// sentence, faster-whisper hears it, directly and through Settings › Voice's Try.
#[tokio::test]
#[ignore = "needs real speech services: .github/workflows/voice.yml"]
async fn real_services_hear_what_they_say() {
    let var = |k: &str| std::env::var(k).unwrap_or_else(|_| panic!("set {k} to host:port"));
    let (tts, asr) = (var("RUNEWATT_WYOMING_TTS"), var("RUNEWATT_WYOMING_ASR"));
    // They fetch their models as they start.
    let until = std::time::Instant::now() + Duration::from_secs(600);
    for addr in [&tts, &asr] {
        let info = loop {
            match describe(addr).await {
                Ok(info) => break info,
                Err(e) if std::time::Instant::now() < until => {
                    println!("VOICE waiting for {addr}: {e}");
                    tokio::time::sleep(Duration::from_secs(5)).await;
                }
                Err(e) => panic!("{addr}: {e}"),
            }
        };
        println!("VOICE {addr} offers {}", serde_json::to_string(&info).unwrap());
    }

    let sentence = "Turn on the kitchen lights.";
    let said = synthesize(&tts, None, sentence, &Voice::default()).await.unwrap();
    println!(
        "VOICE said {:.2} s at {} Hz, {}-bit, {} channel(s)",
        said.duration().as_secs_f64(),
        said.rate,
        said.width * 8,
        said.channels
    );
    assert!(said.duration() > Duration::from_millis(500));
    if let Ok(out) = std::env::var("RUNEWATT_VOICE_OUT") {
        std::fs::write(out, wav::encode(&said)).unwrap();
    }
    let heard = transcribe(&asr, None, Some("en"), &services::to_16k_mono(&said).unwrap()).await.unwrap();
    println!("VOICE heard {heard:?}");
    let words = heard.to_lowercase();
    assert!(words.contains("kitchen") && words.contains("light"), "heard {heard:?}");

    let all = services::Services::load(None);
    for addr in [&tts, &asr] {
        let (host, port) = addr.rsplit_once(':').unwrap();
        all.add(host, port.parse().unwrap(), None).await.unwrap();
    }
    let tried = all.try_speech("Is the garage door open?", None, None, None).await.unwrap();
    println!("VOICE tried {}", tried["heard"]);
    assert!(tried["heard"].as_str().unwrap().to_lowercase().contains("garage"), "{tried}");
}
