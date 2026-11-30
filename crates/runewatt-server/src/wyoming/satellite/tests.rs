use super::*;
use crate::wyoming::services::Service;
use crate::wyoming::{Artifact, Info, Program};
use tokio::net::TcpListener;
use tokio::net::tcp::{OwnedReadHalf, OwnedWriteHalf};

/// The satellite's side of a connection.
struct Sat {
    r: BufReader<OwnedReadHalf>,
    w: OwnedWriteHalf,
}

impl Sat {
    async fn accept(l: &TcpListener) -> Sat {
        let (sock, _) = tokio::time::timeout(Duration::from_secs(10), l.accept()).await.expect("connected to").unwrap();
        let (r, w) = sock.into_split();
        Sat { r: BufReader::new(r), w }
    }

    /// The next event Runewatt sends, answering pings; None when it hangs up.
    async fn next(&mut self) -> Option<Event> {
        loop {
            let e = tokio::time::timeout(Duration::from_secs(10), read_event(&mut self.r)).await.expect("an event");
            let e = e.ok().flatten()?;
            if e.kind == "ping" {
                self.send(Event::new("pong", json!({}))).await;
                continue;
            }
            return Some(e);
        }
    }

    async fn send(&mut self, e: Event) {
        write_event(&mut self.w, &e).await.unwrap();
    }

    /// Say something: `ms` of quiet, loud or quiet again, as 16 kHz chunks.
    async fn say(&mut self, parts: &[(usize, bool)]) {
        for &(ms, loud) in parts {
            let audio: Vec<u8> = (0..ms * 16)
                .flat_map(|i| {
                    (if loud { ((i as f32 * 0.07).sin() * 6000.0) as i16 } else { (i % 5) as i16 }).to_le_bytes()
                })
                .collect();
            for c in audio.chunks(CHUNK_BYTES) {
                let mut e = Event::new("audio-chunk", json!({"rate": 16000, "width": 2, "channels": 1}));
                e.payload = c.to_vec();
                self.send(e).await;
            }
        }
    }
}

fn speech_service(port: u16) -> Service {
    let program = |name: &str| Artifact { name: name.into(), ..Default::default() };
    Service {
        id: "s1".into(),
        name: "Speech".into(),
        host: "127.0.0.1".into(),
        port,
        info: Info {
            asr: vec![Program { about: program("faster-whisper"), ..Default::default() }],
            tts: vec![Program { about: program("piper"), ..Default::default() }],
            ..Default::default()
        },
        checked_at: None,
        problem: None,
    }
}

fn satellite(port: u16) -> Service {
    let about = json!({"name": "Kitchen", "description": "Wyoming satellite", "version": "1.4.1"});
    Service {
        id: "k1".into(),
        name: "Kitchen".into(),
        host: "127.0.0.1".into(),
        port,
        info: Info { satellite: about.as_object().cloned(), ..Default::default() },
        checked_at: None,
        problem: None,
    }
}

fn state(rw: &Runewatt, id: &str) -> String {
    rw.states.get_str(id).map(|s| s.state.clone()).unwrap_or_default()
}

async fn until(what: &str, f: impl Fn() -> bool) {
    for _ in 0..200 {
        if f() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("waited for {what}");
}

/// Runewatt with a speech service that hears `said`, and the Kitchen satellite connected.
struct House {
    rw: Runewatt,
    services: Arc<Services>,
    pipelines: Arc<Pipelines>,
    sats: Arc<Satellites>,
    listener: TcpListener,
    sat: Sat,
}

async fn house(said: Vec<&'static str>, activity: Option<Arc<ActivityLog>>) -> House {
    let (speech, _) = crate::wyoming::tests::service_saying(said).await;
    let speech_port: u16 = speech.rsplit_once(':').unwrap().1.parse().unwrap();
    let rw = Runewatt::new_in_memory();
    let services = Services::load(None);
    services.with_entities(&rw);
    services.insert(speech_service(speech_port));
    let pipelines = Pipelines::load(None, services.clone(), vec!["en".into()]);
    pipelines.with_agent(crate::conversation::Agent::new(&rw));
    let first = pipelines.list().0[0].id.clone();
    let body = json!({"stt_engine": "stt.speech", "tts_engine": "tts.speech"});
    pipelines.update(&first, body.as_object().unwrap()).unwrap();
    let router = EntityServiceRouter::new(rw.clone());
    let sats = Satellites::load(None, rw.clone(), services.clone(), pipelines.clone());
    if let Some(log) = activity {
        sats.with_activity(log);
    }
    sats.start(router.clone());

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    services.insert(satellite(listener.local_addr().unwrap().port()));
    let mut sat = Sat::accept(&listener).await;
    assert_eq!(sat.next().await.unwrap().kind, "run-satellite");
    assert_eq!(sat.next().await.unwrap().kind, "describe");
    House { rw, services, pipelines, sats, listener, sat }
}

const RUN: &str =
    r#"{"start_stage": "asr", "end_stage": "tts", "snd_format": {"rate": 16000, "width": 2, "channels": 1}}"#;

/// Say a command, and read what comes back until the answer's audio ends: the events' kinds.
async fn command(sat: &mut Sat) -> Vec<Event> {
    sat.send(Event::new("run-pipeline", serde_json::from_str(RUN).unwrap())).await;
    sat.say(&[(300, false), (1200, true), (1000, false)]).await;
    let mut got = Vec::new();
    while let Some(e) = sat.next().await {
        let end = e.kind == "audio-stop";
        if e.kind != "audio-chunk" {
            got.push(e);
        }
        if end {
            break;
        }
    }
    got
}

#[tokio::test]
async fn a_satellite_is_connected_to_heard_and_answered() {
    let House { rw, services, pipelines, sats: _sats, listener, mut sat } = house(vec![], None).await;

    // A device, with its entities.
    let device = services.device_of("k1").expect("a device");
    let ids: Vec<String> =
        rw.registries.entities.entities_for_device(&device).iter().map(|e| e.entity_id.to_string()).collect();
    for id in [
        "assist_satellite.kitchen",
        "binary_sensor.kitchen_assist_in_progress",
        "switch.kitchen_mute",
        "select.kitchen_pipeline",
    ] {
        assert!(ids.contains(&id.to_owned()), "{id} in {ids:?}");
    }
    assert!(rw.states.get_str("stt.kitchen").is_none(), "a satellite isn't a speech service");
    until("idle", || state(&rw, "assist_satellite.kitchen") == "idle").await;
    assert_eq!(state(&rw, "switch.kitchen_mute"), "off");
    assert_eq!(state(&rw, "select.kitchen_pipeline"), PREFERRED);

    // It hears its wake word, then streams what's said; Runewatt hears where it ends.
    let run =
        json!({"start_stage": "asr", "end_stage": "tts", "snd_format": {"rate": 16000, "width": 2, "channels": 1}});
    sat.send(Event::new("run-pipeline", run.clone())).await;
    sat.say(&[(300, false), (1200, true), (1000, false)]).await;
    let mut got = Vec::new();
    let mut audio = 0;
    while let Some(e) = sat.next().await {
        match e.kind.as_str() {
            "audio-chunk" => {
                assert_eq!(e.data["rate"], 16000);
                audio += e.payload.len();
            }
            "audio-stop" => {
                got.push(e.kind);
                break;
            }
            _ => got.push(e.kind.clone()),
        }
        if e.kind == "transcript" {
            assert!(e.str("text").unwrap().starts_with("heard "), "{e:?}");
        }
    }
    assert_eq!(
        got,
        ["transcribe", "voice-started", "voice-stopped", "transcript", "synthesize", "audio-start", "audio-stop"]
    );
    // The pretend voice's 100 samples at 22050 Hz, at 16 kHz.
    assert_eq!(audio, 72 * 2);
    assert_eq!(state(&rw, "assist_satellite.kitchen"), "responding");
    sat.send(Event::new("played", json!({}))).await;
    until("idle once played", || state(&rw, "assist_satellite.kitchen") == "idle").await;
    until("not busy", || state(&rw, "binary_sensor.kitchen_assist_in_progress") == "off").await;

    // Its timers, and only its own, are told to it, and ring on it.
    let timers = pipelines.agent().unwrap().timers().clone();
    timers.start("another device", None, [0, 0, 1]).unwrap();
    let t = timers.start(&device, Some("tea".into()), [0, 0, 1]).unwrap();
    let e = sat.next().await.unwrap();
    assert_eq!(e.kind, "timer-started");
    assert_eq!(
        json!(e.data),
        json!({"id": t.id, "total_seconds": 1, "name": "tea", "start_hours": 0, "start_minutes": 0, "start_seconds": 1})
    );
    let e = sat.next().await.unwrap();
    assert_eq!((e.kind.as_str(), &json!(e.data)), ("timer-finished", &json!({"id": t.id})));
    let t = timers.start(&device, None, [0, 5, 0]).unwrap();
    assert_eq!(sat.next().await.unwrap().kind, "timer-started");
    timers.pause(&t.id).unwrap();
    let e = sat.next().await.unwrap();
    assert_eq!((e.kind.as_str(), &e.data["is_active"]), ("timer-updated", &json!(false)));
    timers.cancel(&t.id).unwrap();
    let e = sat.next().await.unwrap();
    assert_eq!((e.kind.as_str(), &json!(e.data)), ("timer-cancelled", &json!({"id": t.id})));

    // Wake words are the satellite's own.
    sat.send(Event::new("run-pipeline", json!({"start_stage": "wake", "end_stage": "tts"}))).await;
    let e = sat.next().await.unwrap();
    assert_eq!((e.kind.as_str(), e.str("code")), ("error", Some("wake-word-not-supported")));

    // Its Assistant: the preferred pipeline, or one by name.
    let call = |domain: &'static str, service: &'static str, data: Value| {
        let rw = rw.clone();
        async move {
            rw.services.call(domain, service, data.as_object().cloned().unwrap(), None, Context::new(), false).await
        }
    };
    call("select", "select_option", json!({"entity_id": "select.kitchen_pipeline", "option": "Runewatt"}))
        .await
        .unwrap();
    assert_eq!(state(&rw, "select.kitchen_pipeline"), "Runewatt");
    assert!(
        call("select", "select_option", json!({"entity_id": "select.kitchen_pipeline", "option": "Nope"}))
            .await
            .is_err()
    );

    // Muted, it's let go; unmuted, it's connected to again.
    call("switch", "turn_on", json!({"entity_id": "switch.kitchen_mute"})).await.unwrap();
    assert_eq!(state(&rw, "switch.kitchen_mute"), "on");
    assert!(sat.next().await.is_none(), "hung up");
    call("switch", "turn_off", json!({"entity_id": "switch.kitchen_mute"})).await.unwrap();
    let mut sat = Sat::accept(&listener).await;
    assert_eq!(sat.next().await.unwrap().kind, "run-satellite");
    assert_eq!(sat.next().await.unwrap().kind, "describe");

    // Removed, it's let go, with its device.
    services.remove("k1").unwrap();
    assert!(sat.next().await.is_none(), "hung up");
    assert!(services.device_of("k1").is_none());
    assert!(rw.states.get_str("assist_satellite.kitchen").is_none());
}

#[tokio::test]
async fn what_a_satellite_hears_is_its_doing_and_its_timers_ring_on_it() {
    let log = Arc::new(ActivityLog::default());
    let said = vec!["Turn on the porch light.", "Set a timer for 2 minutes.", "How much time is left?"];
    let House { rw, services, pipelines, sats: _sats, mut sat, .. } = house(said, Some(log.clone())).await;
    until("idle", || state(&rw, "assist_satellite.kitchen") == "idle").await;
    rw.states
        .set(
            EntityId::new("light.porch").unwrap(),
            "off",
            json!({"friendly_name": "Porch light"}).as_object().cloned().unwrap(),
            Default::default(),
        )
        .unwrap();
    let desc = runewatt_core::ServiceDescription::default();
    rw.services.register_fn("light", "turn_on", desc, |_call: ServiceCall| async { Ok(None) }).unwrap();
    let mut calls = rw.bus.subscribe(Some("call_service"));

    let got = command(&mut sat).await;
    let transcript = got.iter().find(|e| e.kind == "transcript").unwrap();
    assert_eq!(transcript.str("text"), Some("Turn on the porch light."));
    let call = tokio::time::timeout(Duration::from_secs(5), calls.recv()).await.unwrap().unwrap();
    assert_eq!(call.data["service"], "turn_on");
    // In the activity log, it's the satellite's doing.
    let actor = log.actor_of(&call.context.id).expect("attributed");
    assert_eq!(*actor, Actor::satellite("assist_satellite.kitchen", "Kitchen"));
    sat.send(Event::new("played", json!({}))).await;

    // A timer said to it is its own: it's told it started.
    let mut got = command(&mut sat).await;
    assert!(got.iter().any(|e| e.kind == "transcript"));
    if !got.iter().any(|e| e.kind == "timer-started") {
        // It's told from the timers, beside the run: maybe after the answer.
        got.push(sat.next().await.unwrap());
    }
    let started = got.iter().find(|e| e.kind == "timer-started").expect("told it started");
    assert_eq!(started.data["start_minutes"], 2);
    assert_eq!(started.data["total_seconds"], 120);
    let device = services.device_of("k1").unwrap();
    assert_eq!(pipelines.agent().unwrap().timers().of(&device).len(), 1);
    sat.send(Event::new("played", json!({}))).await;
    let got = command(&mut sat).await;
    assert!(
        got.iter().any(|e| e.kind == "synthesize" && e.str("text").is_some_and(|t| t.ends_with(" left."))),
        "{got:?}"
    );
}

#[tokio::test]
async fn a_satellite_answers_the_question_its_answer_asked() {
    let said = vec!["Unlock the front door.", "Yes."];
    let House { rw, sats: _sats, mut sat, .. } = house(said, None).await;
    until("idle", || state(&rw, "assist_satellite.kitchen") == "idle").await;
    rw.states
        .set(
            EntityId::new("lock.front_door").unwrap(),
            "locked",
            json!({"friendly_name": "Front door"}).as_object().cloned().unwrap(),
            Default::default(),
        )
        .unwrap();
    let desc = runewatt_core::ServiceDescription::default();
    rw.services.register_fn("lock", "unlock", desc, |_call: ServiceCall| async { Ok(None) }).unwrap();
    // Locks are voice's only when exposed to it.
    let reg = runewatt_core::registry::EntityRegistration {
        domain: "lock".into(),
        platform: "test".into(),
        unique_id: "front".into(),
        suggested_object_id: Some("front_door".into()),
        ..Default::default()
    };
    rw.registries.entities.get_or_create(reg).unwrap();
    let opts = Map::from_iter([("should_expose".to_string(), json!(true))]);
    let upd =
        runewatt_core::registry::EntityUpdate { options: Some(("conversation".into(), opts)), ..Default::default() };
    rw.registries.entities.update(&EntityId::new("lock.front_door").unwrap(), upd).unwrap();
    let mut calls = rw.bus.subscribe(Some("call_service"));

    let got = command(&mut sat).await;
    let asked = got.iter().find(|e| e.kind == "synthesize").expect("an answer");
    assert_eq!(asked.str("text"), Some("Unlock Front door? Say yes to go ahead."));
    assert!(tokio::time::timeout(Duration::from_millis(200), calls.recv()).await.is_err(), "not yet");
    sat.send(Event::new("played", json!({}))).await;

    // The yes it hears next answers it.
    command(&mut sat).await;
    let call = tokio::time::timeout(Duration::from_secs(5), calls.recv()).await.unwrap().unwrap();
    assert_eq!(call.data["service"], "unlock");
}
