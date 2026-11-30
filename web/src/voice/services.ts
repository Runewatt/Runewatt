// Wyoming speech services (docs/voice.md, step 4): what the server's runewatt/voice/services/*
// commands send, and how a service's offer reads.

export interface Artifact {
  name: string
  description?: string | null
  version?: string | null
  installed?: boolean
  languages?: string[]
  speakers?: { name: string }[]
}

export interface Program extends Artifact {
  models?: Artifact[]
  voices?: Artifact[]
  supports_transcript_streaming?: boolean
  supports_synthesize_streaming?: boolean
}

export interface Info {
  asr: Program[]
  tts: Program[]
  wake: Program[]
  handle: Program[]
  intent: Program[]
  mic: Program[]
  snd: Program[]
  satellite?: Record<string, unknown>
}

export interface VoiceService {
  id: string
  name: string
  host: string
  port: number
  info: Info
  checked_at: string | null
  problem: string | null
  /** The entities it has, which pipelines name: `stt.whisper`, `tts.piper`. A satellite has its
   *  own: `assist_satellite.kitchen`, its Mute switch, its Assistant select and its busy sensor. */
  entities?: { stt?: string; tts?: string; wake_word?: string; satellite?: string; mute?: string; pipeline?: string; assist_in_progress?: string }
}

/** A voice pipeline, as HA's assist_pipeline has it. */
export interface Pipeline {
  id: string
  name: string
  language: string
  conversation_engine: string
  conversation_language: string
  stt_engine: string | null
  stt_language: string | null
  tts_engine: string | null
  tts_language: string | null
  tts_voice: string | null
  wake_word_entity: string | null
  wake_word_id: string | null
  prefer_local_intents: boolean
}

export interface FoundService {
  name: string
  host: string
  port: number
  added: boolean
}

export interface Tried {
  said: string
  heard: string
  seconds: number
  /** The audio, a base64 WAV. */
  wav: string
}

/** The ports Wyoming services usually listen on. */
export const USUAL_PORTS: { port: number; what: string }[] = [
  { port: 10300, what: 'speech to text (faster-whisper)' },
  { port: 10200, what: 'text to speech (Piper)' },
  { port: 10400, what: 'wake words (openWakeWord)' },
  { port: 10700, what: 'voice satellites (wyoming-satellite)' },
]

const KINDS: { key: keyof Info; label: string; items: 'models' | 'voices' }[] = [
  { key: 'asr', label: 'Speech to text', items: 'models' },
  { key: 'tts', label: 'Text to speech', items: 'voices' },
  { key: 'wake', label: 'Wake words', items: 'models' },
  { key: 'handle', label: 'Answers', items: 'models' },
  { key: 'intent', label: 'Intents', items: 'models' },
]

/** A list for reading: up to `max` items, then "and N more". */
function some(items: string[], max = 3): string {
  if (items.length <= max) return items.join(', ')
  return `${items.slice(0, max).join(', ')} and ${items.length - max} more`
}

/** Each thing a service offers, a line apiece: "Speech to text: faster-whisper, 2 models (en, de)". */
export function offers(info: Info | undefined): { label: string; text: string }[] {
  if (!info) return []
  const out: { label: string; text: string }[] = []
  for (const k of KINDS) {
    for (const p of (info[k.key] as Program[] | undefined) ?? []) {
      const items = p[k.items] ?? []
      const langs = [...new Set(items.flatMap((m) => m.languages ?? []))].sort()
      const noun = k.items === 'voices' ? 'voice' : 'model'
      const count = items.length ? `, ${items.length} ${noun}${items.length === 1 ? '' : 's'}` : ''
      const where = langs.length ? ` (${some(langs, 6)})` : ''
      out.push({ label: k.label, text: `${p.name || 'unnamed'}${count}${where}` })
    }
  }
  if (info.satellite) out.push({ label: 'Satellite', text: 'a microphone and speaker; Runewatt keeps it connected, and it answers with its assistant' })
  return out
}

/** Whether a service can take part in a try: it speaks, or it listens. */
export const speaks = (s: VoiceService) => (s.info?.tts?.length ?? 0) > 0
export const listens = (s: VoiceService) => (s.info?.asr?.length ?? 0) > 0

/** A port as typed, or null when it isn't one. */
export function portOf(text: string | number): number | null {
  const n = typeof text === 'number' ? text : Number(String(text).trim())
  return Number.isInteger(n) && n >= 1 && n <= 65535 ? n : null
}

/** The voices of the service behind a `tts.*` entity. */
export function voicesFor(services: VoiceService[], ttsEntity: string | null): string[] {
  const s = services.find((x) => x.entities?.tts && x.entities.tts === ttsEntity)
  return (s?.info.tts ?? []).flatMap((p) => (p.voices ?? []).map((v) => v.name))
}

/** A pipeline in a line: "faster-whisper → agent → piper (en_US-lessac-medium)". */
export function pipelineLine(p: Pipeline, services: VoiceService[]): string {
  const name = (entity: string | null, kind: 'stt' | 'tts') => services.find((s) => s.entities?.[kind] === entity)?.name ?? entity
  const parts = [p.stt_engine ? name(p.stt_engine, 'stt') : 'typed', 'the agent', p.tts_engine ? `${name(p.tts_engine, 'tts')}${p.tts_voice ? ` (${p.tts_voice})` : ''}` : 'text']
  return parts.join(' → ')
}

/** A satellite's state, for reading: from its `assist_satellite` entity and its Mute switch. */
export function satelliteState(state: string | undefined, muted: boolean): string {
  if (muted) return 'Muted'
  switch (state) {
    case 'idle': return 'Waiting for its wake word'
    case 'listening': return 'Listening'
    case 'processing': return 'Thinking'
    case 'responding': return 'Answering'
    case 'unavailable': return 'Can’t be reached; trying again every 10 seconds'
    default: return 'Connecting'
  }
}
