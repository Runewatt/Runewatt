# Voice

Say "turn off the kitchen lights" to a speaker in the kitchen, or type it, and it happens, with
an answer. Docker builds and native release archives include **Pocket TTS**, a CPU speech
engine with an English model and six voices. Speech is generated locally: no account,
runtime downloads, or external service is needed. It also speaks the
**Wyoming protocol**, so the speech-to-text, text-to-speech and wake-word servers people already
run (faster-whisper, Piper, openWakeWord, and the voice satellites built on them) work with it
unchanged, on your own network.

Typing needs nothing extra: open quick actions (Ctrl/⌘+K, or the search button), type a sentence
and choose **Say**. Speaking needs a speech-to-text server; spoken answers can use the bundled
engine; a speaker in a room needs a satellite.

### Bundled speech

Settings › Voice lists **Pocket TTS** automatically. New installations use it in the initial
pipeline; existing pipelines keep their choices. Select it as a pipeline's text-to-speech
engine to enable it after an upgrade. **Try it** works without a speech-to-text server.

The helper starts on demand and exits after each answer, keeping no model in memory while
idle. One answer runs at a time, with a 60-second limit. Only packaged voice ids are accepted;
there is no voice-cloning upload or URL input. Native archives discover `tts/` beside the
server. `RUNEWATT_TTS_DIR` overrides that directory.

The default voices are Alba, Marius, Javert, Anna, Bill Boerst and Caro Davy (CC BY or CC0).
Settings › Voice and About contain credits and license links; the bundle also carries the
model card, voice terms and dependency notices. Custom Docker builds can add Cosette and Jean
with `--build-arg TTS_NONCOMMERCIAL=1`. Those two voices are **CC BY-NC 4.0**, labeled for
noncommercial use, and are excluded from official default builds.

`packaging/tts/assets.json` pins the model, tokenizer, voice embeddings and notices by URL
revision and SHA-256. The Dockerfile pins the upstream engine commit. Changing either requires
regenerating the dependency notices and About inventory and running the offline speech smoke
test. Downloads happen only during image construction.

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

- **The conversation agent** turns a sentence into an action and an answer. It's Runewatt's own,
  matches sentences against templates (no language model), and runs without any speech: quick
  actions, the API and automations use it too.
- **Speech services** are Wyoming servers you run, usually as containers, and add by address.
- **A pipeline** joins a language, a speech-to-text service, the agent and a text-to-speech
  service. One is preferred; satellites and push-to-talk use it unless told otherwise.
- **Satellites** are microphones and speakers in rooms: a Raspberry Pi running wyoming-satellite,
  or another Wyoming satellite. The web app's microphone button (push-to-talk) works without one.

## Setting it up

1. **Run the speech servers.** For English, faster-whisper (speech to text, port 10300) and
   Piper (text to speech, port 10200) are the usual pair; both publish container images. Run them
   on the same network as Runewatt.
2. **Add them in Settings › Voice.** Give a host and port, or press **Look on the network** to
   find servers that announce themselves. Each shows what it offers: models, languages, voices.
   **Try it** says a sentence with the text-to-speech service, plays it, and hears it back with
   the speech-to-text one, so you know both work.
3. **Set up the pipeline.** Under **Pipelines**, give the preferred pipeline a speech-to-text
   service, a text-to-speech service and a voice. Add more (one per language, say) and choose
   which is preferred. "None: typed only" and "None: answers as text" are fine too.
4. **Choose what voice can use.** Lights, switches, fans, climate, humidifiers, media players,
   scenes, scripts, input booleans, sensors, binary sensors, to-do lists, weather, and covers that
   aren't garage doors, gates or doors are voice's from the start. Locks, alarm panels, garage doors, gates and doors
   aren't until you say so. **What voice can use**, at the bottom of Settings › Voice, lists
   everything voice can use, room by room, with a switch on each; search it to add something
   else. Each entity's settings (open it, then the settings button) have the same switch,
   **Voice can use it**, and **Other names** ("the big lamp"). Hidden and disabled entities are
   never voice's; configuration and diagnostic ones aren't unless you add them.
5. **Add satellites** the same way as services, usually at port 10700. Runewatt keeps each
   connected, and each becomes a device with an `assist_satellite` entity (idle, listening,
   processing, responding), an "Assist in progress" sensor, a **Mute** switch (a muted satellite
   isn't connected to) and an **Assistant** choice (which pipeline). Give it a room with **Room
   and details**: "turn off the lights" said on it means that room.

Wyoming has no encryption or sign-in. Keep speech servers and satellites on your own network, or
reach them over a VPN. Runewatt sends them only audio and text.

## Talking to it

- **Quick actions.** Type a sentence and choose **Say**. With the preferred pipeline's
  speech-to-text set, a **microphone** button sits beside the search box: press it and speak.
  Runewatt hears when you've finished; press it again to finish sooner. The microphone needs the
  app opened over https (or on localhost); the browser asks the first time. The answer shows as a
  toast with what was heard. Turn on **Speak answers from quick actions on this device** in
  Settings › Voice to hear it too.
- **Satellites.** Say the wake word, then the command. The satellite hears its own wake word, so
  audio leaves the room only after it; Runewatt hears when the command ends and answers through
  the satellite's speaker.
- **Automations** can answer sentences of their own: see [Your own sentences](#your-own-sentences).

### What you can say

Names are entity names, their other names, device names and area names. "In the kitchen" limits
a command to a room; said on a satellite with a room, a command without one means that room. Case
and punctuation don't matter.

| To | Say |
| --- | --- |
| Turn on, off, toggle | "turn on the porch light", "switch the fan off", "toggle the lights in the den" |
| Brightness | "set the desk lamp to 40 percent", "dim the desk lamp to 20" |
| Color | "make the lamp blue", "set the lights in the bedroom to warm white" |
| Temperature | "set the thermostat to 21 degrees" |
| Covers | "open the kitchen blind", "close the blinds in the den", "stop the kitchen blind" |
| Locks and alarms | "lock the front door", "unlock the front door", "arm the alarm in night mode", "disarm the alarm" |
| Ask | "is the garage door open?", "what's the porch light?", "what's the temperature in the den?", "how warm is it in the den?" |
| Timers (satellites) | "set a 5 minute pizza timer", "how much time is left?", "pause the timer", "add 2 minutes to the pizza timer", "cancel all timers" |
| Lists | "add milk to the groceries", "put dog food on my shopping list", "check off milk on the groceries", "what's on the groceries?" |
| Announce | "announce dinner is ready", "announce dinner is ready in the kitchen", "tell everyone the car is here" |
| Media | "pause the music", "resume", "next song", "go back a song", "turn it up", "set the volume to 30", "turn down the den speaker", "what's playing?" |
| Time, date, weather | "what time is it?", "what's the date?", "what's the weather like?" |

Answers are short: "Turned off 3 lights in the kitchen.", "The garage door is open." When it
isn't sure what you meant, it says so and does nothing. "Turn off the lights" with no room, said
where no room is known, asks "Which room do you mean?" unless there's only one.

### Lists

Shared lists (a List helper, or any to-do list) take items by voice: "add milk to the groceries"
puts "Milk" at the end of the list called Groceries. With only one list, "add milk to the list"
is enough; with several, the answer asks which. "Check off milk" marks the item with those words
done (any case), and "what's on the groceries?" reads out what's still to do, the first 10 and how
many more. Lists are exposed to voice by default, like lights.

### Announcements

"Announce dinner is ready" says "Dinner is ready" on every speaker voice can use (every media
player that's on the network, but not TVs); "... in the kitchen" says it only on the kitchen's.
It's spoken with the preferred pipeline's text-to-speech engine and voice. Quick actions do the
same: type the message and choose Announce. A token announces only on players it can read and call
`media_player.play_media` on, as with `tts.speak`.

### Media

Without a name, media commands go to what's playing: "pause" pauses whatever plays, "resume"
picks up what's paused, in the room the request comes from. Said where nothing plays, they reach
the rest of the house, so "pause" in the kitchen stops the music in the den. Pausing several
players at once is fine; skipping or changing the volume on more than one, with no room to go by,
asks which room ("next song in the kitchen"). "Turn it up" and "turn it down" move the volume by
10 percent. Name a player ("turn up the den speaker") to reach it whatever it's doing.

The weather is the first weather entity voice sees, by entity id; hide the others from voice to
pick one. The time and date are in the home's time zone, in its unit system's style (2:05 PM in
US customary units, 14:05 otherwise).

### Timers

Timers belong to the satellite they were set on, which shows and rings them. Set them by
duration ("for an hour and a half", "twenty five seconds"), with a name if you like ("called the
roast"). Ask how much is left, pause, resume, add or take off time, or cancel one or all. A timer
is found by name, by how long it was set for, or as the only one; when several match, the answer
asks which. Up to 24 hours, 20 at a time on each satellite. Timers live in memory, as Home
Assistant's do, so a restart forgets them. Asked for anywhere but a satellite, a timer gets
"Timers need a voice satellite to ring on."

### "Are you sure?"

Unlocking, disarming, opening a garage door, gate or door, and anything that would change more
than 20 things at once ask first: "Unlock Front door? Say yes to go ahead." Say (or choose) yes
within a minute and it happens; "no" or "never mind" cancels; anything else drops the question.
In quick actions the answer has a **Yes** button; on a satellite, say yes after the next wake
word. More than 200 things at once is refused outright.

A lock or alarm panel that needs a code isn't changed by voice at all, as a code said out loud
isn't a secret: the answer says to use the app.

### Who did it

What a satellite is told to do is its doing: a device's history and the logbook say "by voice, on
Kitchen". A sentence typed or spoken in the app is yours, like any other change you make.

## Your own sentences

An automation with a `conversation` trigger answers its own sentences before the agent's:
"good night" can lock up, turn off the lights and answer "Sleep well." Sentences take
`[optional words]`, `(this|that)` and `{slots}` that take any words, and the run can answer with
`set_conversation_response`. Said on a satellite, the run sees its `trigger.device_id` and
`trigger.satellite_id`. See [automations](automations.md).

## Local AI

Voice's own sentences are quick and strict. For everything else, "it's too dark in here" or "I'm
off to bed, shut it all down", voice can ask a language model you run yourself, on another
computer or in its own container. It's off until an admin sets it up in Settings › Voice ›
Local AI.

- **Any OpenAI-style server** with chat and tool calls: Ollama, llama.cpp's server, vLLM,
  LM Studio, LocalAI. The address is the API's base, ending in `/v1`; for Ollama on another
  computer that's `http://its-address:11434/v1`. An API key is optional and is never shown again
  once saved. **Test** sends one short question and lists the models the server has.
- **A small model that can use tools** is enough, such as Qwen 3 (4B or 8B) or Llama 3.1 8B.
  Reasoning models work; their thinking is never spoken.
- **Only when voice doesn't understand.** A sentence voice knows, or your own sentences, never
  reach the model, so the usual commands stay instant and work with the AI's computer turned off.
  If the model is slow, busy or unreachable, the answer is the one voice would have given anyway.

**What it can do.** The model is given one tool: say a sentence to voice. Each command it gives
goes through voice exactly as if you had said it, with your account's limits, only what voice can
use, and its "are you sure?" questions, which only you can answer. It can't call services, read
anything voice couldn't, or see codes. It speaks the answer, after up to 4 rounds and 8 commands.

**What it's sent.** The sentence, the time, the room you're in, and the names, rooms and states
of what voice can use and you can read (at most 400, 32 KB). Point it only at a computer you
trust, on your own network; Runewatt doesn't follow redirects and keeps nothing it's sent back.

## What voice may do

Anyone near a microphone can speak, and a satellite has no account to sign in with, so voice has
its own limits, separate from any person's:

- **Only what's exposed**, as set in Settings › Voice or each entity's settings (above). Under
  the hood that's Home
  Assistant's entity option `conversation.should_expose`, set with
  `config/entity_registry/update` (`options_domain` `conversation`).
- **Questions first** for risky and big changes, and **no codes**, as above.
- **A token's own limits apply too.** From the API, if a sentence comes to a call the token may
  not make, nothing happens and the answer says so; a token that couldn't do something isn't
  asked "are you sure?" about it. Each person has at most 5 questions waiting.
- **Not for share links or code cards.** They can't use voice in any form.
- **`conversation.process`** as a service acts with voice's limits alone, so only a token that
  can read every entity may call it.

## For developers

Runewatt takes Home Assistant's voice API, so HA clients work:

- **`conversation/process`** over the WebSocket, **`POST /api/conversation/process`**, and the
  **`conversation.process`** service: `text`, optional `language` and `conversation_id`. The reply
  is HA's: `response.speech.plain.speech`, `response.response_type`, and for a question,
  `conversation_id` with `continue_conversation: true`.
- **Pipelines:** `assist_pipeline/pipeline/list`, `get`, `create`, `update`, `delete` and
  `set_preferred` (admins), and `assist_pipeline/language/list`.
- **`assist_pipeline/run`** starts at `stt`, `intent` or `tts` (wake words are the satellite's)
  and sends HA's events: `run-start`, `stt-start`, `stt-vad-start`, `stt-vad-end`, `stt-end`,
  `intent-start`, `intent-end`, `tts-start`, `tts-end`, `run-end`, `error`.
  - From `intent` or `tts`, `input.text` is the sentence or the words to say.
  - From `stt`, `run-start` names a `stt_binary_handler_id`. Send the microphone's 16-bit mono
    audio at `input.sample_rate` (8000 to 48000, a whole number; 16000 if left out) as binary
    WebSocket frames, each starting with that id byte; a frame of just the id ends it. Runewatt
    decides when the command has ended, so a client needn't. A connection can have 8 streams
    open, a frame is at most 16 KiB, and audio after the command is heard is dropped.
  - `tts-end` gives `tts_output.url`, a WAV at `/api/tts_proxy/<token>.wav` for ten minutes.
- **`tts.speak`** says a message on media players, which fetch it at the internal address from
  Settings › General. A token may only speak on players it can read and call
  `media_player.play_media` on. Without a `tts.*` target it uses the preferred pipeline's engine,
  voice and language.
- **What voice can use:** HA's `homeassistant/expose_entity/list` gives
  `exposed_entities`, `{"light.porch": {"conversation": true}}` for every entity, and
  `homeassistant/expose_entity` (`assistants: ["conversation"]`, `entity_ids`, `should_expose`)
  changes it, up to 1000 at once (admins). `conversation` is the only assistant, and an entity
  needs a unique id to keep the choice.
- **Settings › Voice** uses `runewatt/voice/services/*` (admins) for speech services.
- **The activity log** records a satellite's doing as `via: "voice"`, `token_kind: "satellite"`,
  its `assist_satellite` entity as `token_id` and its name ([API](api.md), "Activity log").

## Wyoming

A client module in the server (`crates/runewatt-server/src/wyoming`): newline-terminated JSON
headers, then optional JSON data (`data_length` bytes) and a binary payload (`payload_length`
bytes), as the protocol's README describes (Wyoming 1.11, MIT). Runewatt is the side that
connects, to services and satellites alike.

- **Services:** `describe`, and the `info` reply's models, languages and voices (Piper lists them
  under `voices`). A service with several programs takes `select-program` first. LAN discovery is
  `_wyoming._tcp.local.`. Usual ports: 10300 faster-whisper, 10200 Piper, 10400 openWakeWord,
  10700 wyoming-satellite.
- **Speech to text:** `transcribe`, audio as 16 kHz, 16-bit mono chunks, `audio-stop`; the answer
  is a `transcript`.
- **Text to speech:** `synthesize` with the text and voice; audio comes back, resampled for the
  satellite or kept as a WAV for media players.
- **Satellites:** Runewatt connects and sends `run-satellite`; the satellite sends `run-pipeline`
  and audio after its wake word; Runewatt answers with `transcribe`, `voice-started`,
  `voice-stopped`, `transcript`, `synthesize`, the answer's audio in the format it asks for
  (`snd_format`, else 22050 Hz mono) and any `error`, and tells it `timer-started`,
  `timer-updated`, `timer-cancelled` and `timer-finished`. It's pinged every 2 s and reconnected
  10 s after it goes. A satellite that goes mid-command stops its run.
- **Ending a command:** 0.3 s of speech starts it, 0.7 s of silence ends it once it's a second
  long, 15 s at most, judged by loudness above the room's noise (the timings of HA's segmenter).

## Limits

| What | Limit |
| --- | --- |
| A sentence | 1000 characters taken, 500 read by the agent |
| Listening | 16 s, 512 KB of audio |
| Push-to-talk | 8 streams a connection, 16 KiB frames, 64 waiting; the web app waits 3 minutes for an answer |
| Wyoming | 64 KiB header, 1 MiB data, 4 MiB payload, 32 MiB of answer audio, 100,000 events, 5 s to connect, 60 s a request |
| Audio conversion | 8 kHz or more, 64 MiB at most; satellite microphones 16-bit, 8 to 48 kHz |
| Spoken answers | kept 10 minutes, 64 at most, 64 MiB |
| Questions | a minute to answer, 5 waiting per person, 100 in all |
| Changes | more than 20 asks first, more than 200 is refused |
| Timers | 1 s to 24 hours, 20 per satellite, in memory |
| Local AI | 5 to 120 s a sentence (30 by default), 2 sentences at once, 4 rounds, 8 commands of 200 characters, 1 MiB answers, 600 characters spoken |

These were checked by an independent review ([v0.4 voice review](reviews/v0.4-review-voice.md)).

## How it was built

Each step was a release; the changelog has the details.

1. The design.
2. The conversation agent, its API and Say in quick actions (v0.4.16–v0.4.18).
3. The `conversation` trigger, and "are you sure?" with locks and alarm panels (v0.4.19–v0.4.20).
4. Wyoming services: the client, Settings › Voice, Try it, and a CI job against real
   faster-whisper and Piper containers (v0.4.21–v0.4.23).
5. Pipelines, running them, spoken answers in quick actions and `tts.speak` (v0.4.23–v0.4.25).
6. Satellites: speech in, connecting them, timers, and "by voice, on Kitchen" (v0.4.26–v0.4.29).
7. Push-to-talk: speech over the WebSocket, and the button in quick actions (v0.4.30–v0.4.31).
8. The independent review and its fixes (v0.4.32), then this guide (v0.4.33), then the list of
   what voice can use in Settings › Voice (v0.4.34).

Tests run against pretend Wyoming servers and satellites written in Rust, so CI needs no speech
engine; `.github/workflows/voice.yml` also runs the real faster-whisper and Piper containers.

## Not yet, and not planned

- **Not yet:** languages other than English, whose state and domain words would come from the common
  dictionary ([localization](localization.md)), leaving only sentence patterns to write; a CI job
  with the real wyoming-satellite.
- **Not planned:** a speech engine inside Runewatt (the engines people prefer change faster than
  its releases); a cloud voice service or relay; wake words heard on the server (satellites hear
  their own, so audio leaves a room only after it; openWakeWord could do it for microphones that
  can't).
