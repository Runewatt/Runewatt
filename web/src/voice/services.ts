// Wyoming speech services (docs/voice.md, step 4): what the server's runewatt/voice/services/*
// commands send, and how a service's offer reads.

import { t, type Key } from '@/i18n'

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
  bundled?: boolean
  voices?: { id: string; license: string; attribution: string; url: string }[]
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
  heard: string | null
  seconds: number
  /** The audio, a base64 WAV. */
  wav: string
}

/** The ports Wyoming services usually listen on. */
export const USUAL_PORTS: { port: number; readonly what: string }[] = (
  [
    [10300, 'vo.p_asr'],
    [10200, 'vo.p_tts'],
    [10400, 'vo.p_wake'],
    [10700, 'vo.p_sat'],
  ] as const
).map(([port, key]) => ({
  port,
  get what() {
    return t(key)
  },
}))

const KINDS: { key: keyof Info; label: Key; items: 'models' | 'voices' }[] = [
  { key: 'asr', label: 'vo.k_asr', items: 'models' },
  { key: 'tts', label: 'vo.k_tts', items: 'voices' },
  { key: 'wake', label: 'vo.k_wake', items: 'models' },
  { key: 'handle', label: 'vo.k_handle', items: 'models' },
  { key: 'intent', label: 'vo.k_intent', items: 'models' },
]

/** A list for reading: up to `max` items, then "and N more". */
function some(items: string[], max = 3): string {
  if (items.length <= max) return items.join(', ')
  return t('vo.and_more', { list: items.slice(0, max).join(', '), count: items.length - max })
}

/** Each thing a service offers, a line apiece: "Speech to text: faster-whisper, 2 models (en, de)". */
export function offers(info: Info | undefined): { label: string; text: string }[] {
  if (!info) return []
  const out: { label: string; text: string }[] = []
  for (const k of KINDS) {
    for (const p of (info[k.key] as Program[] | undefined) ?? []) {
      const items = p[k.items] ?? []
      const langs = [...new Set(items.flatMap((m) => m.languages ?? []))].sort()
      const count = items.length ? `, ${t(k.items === 'voices' ? 'vo.n_voices' : 'vo.n_models', { count: items.length })}` : ''
      const where = langs.length ? ` (${some(langs, 6)})` : ''
      out.push({ label: t(k.label), text: `${p.name || t('vo.unnamed')}${count}${where}` })
    }
  }
  if (info.satellite) out.push({ label: t('vo.k_sat'), text: t('vo.sat_text') })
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
  const parts = [p.stt_engine ? name(p.stt_engine, 'stt') : t('vo.typed'), t('vo.agent'), p.tts_engine ? `${name(p.tts_engine, 'tts')}${p.tts_voice ? ` (${p.tts_voice})` : ''}` : t('vo.text')]
  return parts.join(' → ')
}

/** A satellite's state, for reading: from its `assist_satellite` entity and its Mute switch. */
export function satelliteState(state: string | undefined, muted: boolean): string {
  if (muted) return t('vo.s_muted')
  switch (state) {
    case 'idle': return t('vo.s_idle')
    case 'listening': return t('vo.s_listening')
    case 'processing': return t('vo.s_processing')
    case 'responding': return t('vo.s_responding')
    case 'unavailable': return t('vo.s_unavailable')
    default: return t('vo.s_connecting')
  }
}
