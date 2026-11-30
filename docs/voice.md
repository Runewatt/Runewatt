# Voice (design)

**Status: being built.** The conversation agent works from the API, the web app's quick actions
and automations, and asks before risky changes (steps 2 and 3, v0.4.16–v0.4.20). Speech services
and pipelines are set up in Settings › Voice (steps 4 and 5, from v0.4.21); the rest is the plan
the releases follow. This page turns into the user guide as the steps land.

Voice control for the home: say "turn off the kitchen lights" to a speaker in the kitchen, or type
it, and it happens, with an answer. Runewatt does it the way it does remote access: it brings no
cloud service and no speech engine of its own. It speaks the **Wyoming protocol**, so the
speech-to-text, text-to-speech and wake-word servers people already run (faster-whisper, Piper,
openWakeWord, and the voice satellites built on them) work with it unchanged.

## The pieces

```text
satellite (mic + speaker)            Runewatt                               Wyoming servers
  wake word on the device ──audio──▶ pipeline ──audio──▶ speech-to-text ──▶ (faster-whisper)
                                        │ text
                                        ▼
                                     conversation agent ──▶ services, states
                                        │ answer text
  speaker ◀──────────────audio──────── pipeline ◀──audio── text-to-speech ◀─ (Piper)
```

- **The conversation agent** turns a sentence into an action and an answer. It is Runewatt's own
  and runs without any speech: the web app's text box, the REST API and automations use it too.
- **Wyoming services** are servers the admin adds by address, or that Runewatt finds on the LAN
  (`_wyoming._tcp`). Runewatt connects to them as a client.
- **A pipeline** joins a language, a speech-to-text service, the agent and a text-to-speech
  service. There can be several (one per language, say), and one is the default.
- **Satellites** are the microphones and speakers: a Raspberry Pi running wyoming-satellite, an
  ESP32 voice kit, or the installed web app with push-to-talk.

## The conversation agent

Text in, an intent out, then an action and an answer. No language model: sentences are matched
against templates, so it's fast, local, and does the same thing every time. A language model
agent could come later through the MCP tools, which already limit what a token can do.

- **Intents** for a first release: turn on, turn off and toggle (lights, switches, fans, media
  players, scripts, scenes, input booleans), set brightness and color, set temperature, open,
  close and stop covers, ask a state ("is the garage door open?", "what's the temperature in the
  den?"), and timers, which ring on the satellite they were set on.
- **Names** come from the registries: entity names, device names, area names and area aliases.
  Entity aliases are added to the entity registry for this, as HA has them, so "the big lamp" can
  mean `light.floor_lamp_2`. "In the kitchen" limits a command to an area; said on a satellite
  that has an area, "turn off the lights" means its own area.
- **Sentences** are Runewatt's own templates, one file per language
  (`crates/runewatt-server/src/conversation/en.json`), written for this and not copied from
  elsewhere: words, `[optional words]`, `(one|another)` and slots (`{name}`, `{area}`,
  `{domain}`, `{number}`, `{state}`). The file also holds the domain and state words and the
  answers. When a second language comes, its state and domain words should come from the common
  dictionary (docs/localization.md), so it needs only its sentence patterns. English first; others
  as people write them.
- **Answers** are short and in the pipeline's language: "Turned off 3 lights in the kitchen.",
  "The garage door is open." When it isn't sure, it says what it heard and does nothing.
- **Where it can be used:** a `conversation.process` service (HA's name and fields), HA's
  `POST /api/conversation/process`, a WebSocket command for the web app, and a `conversation`
  trigger so an automation can answer a sentence of its own ("good night").

## What voice may do

Anyone near a microphone can speak, and a satellite has no account to sign in with. So voice gets
its own limits, separate from any user's:

- **Exposed entities.** Voice sees only entities exposed to it. By default that's lights,
  switches, fans, climate, humidifiers, media players, scenes, scripts, input booleans, sensors,
  binary sensors, and covers that aren't garage doors, gates or doors. Hidden and disabled
  entities, and configuration and diagnostic ones, aren't exposed. Locks, alarm panels, garage
  doors, gates and anything a plugin marks sensitive aren't exposed until the admin exposes them,
  entity by entity: each entity's settings (in its details) have a "Voice can use it" switch,
  with a warning on locks, alarm panels, garage doors, gates and doors, and a field for its other
  names. A list on Settings › Voice of everything voice can see comes with pipelines. Under the hood that's HA's entity option,
  `conversation.should_expose`, set with `config/entity_registry/update` (`options_domain`
  `conversation`); it overrides the default either way.
- **Confirming.** Unlocking a lock, disarming an alarm panel, and opening a garage door, gate or
  door ask first ("Unlock Front door? Say yes to go ahead.") and never happen from one sentence.
  The answer carries a `conversation_id` and `continue_conversation: true`; "yes" (or "sure", "go
  ahead"…) sent with that id within a minute, by the same user, does it; "no" or "never mind"
  cancels; anything else drops the question and is handled as a sentence of its own. The token's
  scopes are checked again when the yes comes, and before asking: a token that couldn't do it,
  or a lock that needs a code, is answered at once, so a question never names what the asker
  couldn't change. Each person has at most 5 questions waiting; asking more drops their oldest.
  The quick actions toast has a Yes button, and a satellite takes the yes it hears next.
- **Codes.** A lock or panel that needs a code (`code_format`; for arming, also
  `code_arm_required`) isn't changed by voice: a code said out loud isn't a secret. The answer
  says to use the app.
- **Who did it.** Each action records the satellite (or user, from the web app) that caused it, so
  history says "by voice, on Kitchen" (docs/api.md, "Activity log").
- **Bulk changes.** A sentence that would touch more than 20 entities answers with the count and
  asks to confirm, as above. More than 200 is refused outright.
- **Tokens.** From the REST API or the WebSocket, the token's own scopes apply too: if any call a
  sentence comes to isn't allowed, nothing happens and the answer says so. `conversation.process`
  as a service has voice's limits alone, so only a token that can read every entity may call it.
  Share links and code cards can't use voice at all: not the service, `conversation/process`,
  its REST endpoint or `assist_pipeline/run`.
- **Whole house.** "Turn off the lights" with no room, said where no area is known, asks "Which
  room do you mean?" unless there's only one such entity.

## Wyoming

A small client module in the server: newline-terminated JSON headers, then optional JSON data
(`data_length` bytes) and binary payload (`payload_length` bytes). Events from the protocol's
README (Wyoming 1.11, MIT): `describe`/`info`; `audio-start`/`audio-chunk`/`audio-stop`;
`transcribe`/`transcript` (and its streaming form); `synthesize` (and its streaming form);
`detect`/`detection`/`not-detected`; `voice-started`/`voice-stopped`; the satellite events
(`run-satellite`, `pause-satellite`, `run-pipeline`, `streaming-started`, `streaming-stopped`,
`played`) and the timer events. Unknown events are skipped, and every frame size is capped.
Audio is converted only from and to 8 kHz or more, and one conversion makes at most 64 MiB, so a
format that claims a tiny rate can't ask for gigabytes. A satellite's microphone is taken as the
WebSocket's is: 16-bit, 8 to 48 kHz.

- **Adding a service:** an address, or one found on the LAN. Runewatt sends `describe` and shows
  what the `info` reply offers: models, languages, voices, whether it streams.
- **Speech-to-text:** `transcribe`, then audio as 16 kHz, 16-bit mono chunks, then `audio-stop`;
  the answer is a `transcript`. Streamed transcripts are shown as they come.
- **Text-to-speech:** `synthesize` with the text and voice; audio comes back. It's resampled for
  the satellite or played as a WAV through a media player (a `tts.speak` service, and an audio URL
  the media player can fetch with a short-lived token).
- **Satellites:** Runewatt connects to the satellite, as HA does, and sends `run-satellite`. The
  satellite detects its wake word itself and sends `run-pipeline` and audio; Runewatt answers with
  the transcript, the answer's audio, and the pipeline events the satellite shows on its LEDs.
  Each satellite is a device with an area, a mute switch and an "in progress" sensor.
- **Checked against the protocol's own code (step 4):** Runewatt is the side that connects, to
  services and satellites alike. The reference library writes `data` as its own block after the
  header (`data_length`), and reads it either way; Runewatt does the same. A service with several
  programs takes `select-program` first. Piper describes each voice under `voices` (not `models`,
  as the README says), with `"speakers": null` when it has none. LAN discovery is
  `_wyoming._tcp.local.`, with no TXT records. The usual ports: 10300 faster-whisper, 10200 Piper,
  10400 openWakeWord, 10700 wyoming-satellite.

Wyoming has no encryption or authentication. The settings page says so, services on another
network should be reached over a VPN, and Runewatt sends them nothing but audio and text.

## Steps

Each step is a release, as code cards were.

1. **This design.**
2. **The conversation agent**, English: intents, names from the registries, entity aliases,
   exposed entities and their settings, answers; `conversation.process`, the REST endpoint, the
   WebSocket command, and a text box in the web app. *v0.4.16: the agent and its API, with turn
   on and off, brightness, temperature, open and close, and questions about states and
   temperatures. v0.4.17: Say in quick actions (Ctrl/⌘+K), and the voice switch and aliases in
   each entity's settings. v0.4.18: toggle, colors (red to pink, warm and cool white) and
   stopping covers, and device names. Step 2 is done.*
3. **The `conversation` trigger**, and confirmations ("are you sure?"). *v0.4.19: the trigger and
   `set_conversation_response` (docs/automations.md), in the automation editor too. v0.4.20:
   confirmations, with lock, unlock, arm (away, home, night) and disarm. Step 3 is done.*
4. **Wyoming services:** the client, adding and discovering services, the `info` they report, and
   a test that sends a WAV through speech-to-text and back through text-to-speech. *v0.4.21:
   the client (`crates/runewatt-server/src/wyoming`): events, `describe`, `transcribe`,
   `synthesize`, and WAV files, tested against a pretend service. v0.4.22: Settings › Voice adds
   services by address or from the LAN, shows what each offers, and has a Try that says a
   sentence with a text-to-speech service, plays it, and hears it back with a speech-to-text one
   (`runewatt/voice/services/*` over the WebSocket, for admins). v0.4.23: the same round trip
   in CI against real faster-whisper and Piper containers (`.github/workflows/voice.yml`: when
   the client changes, weekly, and on demand). Step 4 is done.*
5. **Pipelines:** language, services, agent; text-to-speech to media players (`tts.speak`).
   *v0.4.23: pipelines, stored and edited (HA's `assist_pipeline/pipeline/*` and
   `assist_pipeline/language/list`, in `assist_pipeline.pipelines` as HA keeps them), and the
   `stt.*`, `tts.*` and `wake_word.*` entities each service gets; Settings › Voice edits them.
   v0.4.24: running one (`assist_pipeline/run`) from a typed sentence or from text to say, with
   HA's events; spoken answers are kept ten minutes at `/api/tts_proxy/`, and quick actions can
   speak their answers (Settings › Voice). v0.4.25: `tts.speak` says a message on media players,
   which fetch it at the internal address from Settings › General (else the external one, else
   this computer's own); a token may only speak on players it can read and call
   `media_player.play_media` on. Step 5 is done; speech input comes with push-to-talk and
   satellites.*
6. **Satellites:** connecting, `run-satellite`, the satellite device and its entities, timers.
   *v0.4.26: speech in. A pipeline run can start at speech-to-text, from 16 kHz audio: Runewatt
   decides when the command has ended (0.3 s of speech starts it, 0.7 s of silence ends it once
   it's a second long, 15 s at most, as HA's segmenter does; by loudness above the room's noise),
   then the pipeline's speech-to-text service writes it down. Silence isn't sent to be written
   down. The real-services CI job checks it with Piper's speech and a quiet room.
   v0.4.27: satellites, added in Settings › Voice like a service (usually port 10700). Runewatt
   keeps each connected (pinged every 2 s, reconnected 10 s after it goes), and as HA does sends
   `run-satellite`, then answers each `run-pipeline` from speech with `transcribe`,
   `voice-started`, `voice-stopped`, `transcript`, `synthesize`, the answer's audio in the
   format it asks for (`snd_format`, else 22050 Hz mono) and any `error`. Runs that start at a
   wake word are refused: the satellite hears its own. Each satellite is a device with an
   `assist_satellite` entity (idle, listening, processing, responding), an "Assist in progress"
   sensor, a Mute switch (a muted satellite isn't connected to) and an Assistant select (which
   pipeline); what's said on it applies to its entity's area, else its device's. Checked against
   a pretend satellite; a CI job with the real wyoming-satellite could come with step 8.
   v0.4.28: timers. Said on a satellite, "set a 5 minute pizza timer", "set a timer for an hour
   and a half", "how much time is left (on the pizza timer)", "pause", "resume", "add 2 minutes
   to the pizza timer", "take 30 seconds off", "cancel the 5 minute timer" and "cancel all
   timers" work on that satellite's timers, found by name, by how long they were set for, or as
   the only one ("Which timer?" when several match). Each satellite is told `timer-started`,
   `timer-updated`, `timer-cancelled` and `timer-finished`, as HA tells it, and rings its own.
   Durations are said in digits or words ("twenty five seconds"), up to 24 hours, 20 timers a
   device. Timers live in memory, as HA's do: a restart forgets them. Said anywhere else, a timer
   gets "Timers need a voice satellite to ring on."
   v0.4.29: who did it. What a satellite is told to do is its doing in the activity log
   (`via: "voice"`, the satellite's entity and name), so a device's history says "by voice, on
   Kitchen"; a sentence typed in the app or sent to `POST /api/conversation/process` is the
   sender's, where before it was no one's. Step 6 is done.*
7. **Push-to-talk in the installed web app**, through the default pipeline.
   *v0.4.30: speech over the WebSocket, as HA takes it. `assist_pipeline/run` can start at
   `stt`: its `run-start` names a `stt_binary_handler_id`, and the client sends the microphone's
   16-bit mono audio (at `input.sample_rate`, 8000 to 48000 Hz, heard at 16 kHz) as binary
   frames, each starting with that id byte; a frame of just the id ends it. Runewatt still ends
   the command itself when the speaker stops. Frames for a stream that isn't open are dropped.
   Since v0.4.32 a connection can have 8 streams open at once, a frame is at most 16 KiB (a
   bigger one ends its stream) and 64 wait at most, so a connection holds at most 8 MiB of audio;
   once the command is heard, what follows is dropped. A sample split across frames is put back
   together, and a `sample_rate` that isn't a whole number is refused.*
   *v0.4.31: the button. Quick actions show a microphone when the preferred pipeline has
   speech-to-text and the page may use one (https or localhost). The browser's audio goes at its
   own rate (a microphone faster than 48 kHz is averaged down), the microphone closes when
   Runewatt hears the end of the command, or after 20 seconds, or when pressed again, and the
   answer shows as a toast with what was heard, spoken too when Settings › Voice says so. The
   run isn't sent again after a reconnect, so a spoken command is never done twice. Step 7 is
   done.*
8. **An independent review** of the limits above, then the user guide.
   *v0.4.32: the review (docs/reviews/v0.4-review-voice.md) found seven bugs and four likely
   ones at the limits; all are fixed. Audio is bounded in bytes, a tiny claimed rate can't
   exhaust memory, a long audio chunk can both start and end a command, timers can't overflow
   or be added past 24 hours, satellites answer "are you sure?", a satellite that goes stops its
   run, questions are asked only of those who may do the thing, and share links and code cards
   can't use voice. The user guide comes next.*

Tests run against fake Wyoming servers written in Rust, so CI needs no speech engine. A CI job
with real faster-whisper and Piper containers could come later.

## Not planned

- A speech engine inside Runewatt. Bringing your own keeps the server small, and the engines
  people prefer change faster than Runewatt's releases.
- A cloud voice service or relay.
- Wake-word detection on the server. Satellites detect their own wake word, so audio leaves a
  room only after it's heard. A server-side wake word for microphones that can't could come later,
  through openWakeWord.
