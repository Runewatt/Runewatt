import { describe, expect, it } from 'vitest'
import { listens, offers, pipelineLine, portOf, satelliteState, speaks, voicesFor, type Info, type Pipeline, type VoiceService } from './services'

const empty: Info = { asr: [], tts: [], wake: [], handle: [], intent: [], mic: [], snd: [] }

describe('speech services', () => {
  it('reads what a service offers, a line per program', () => {
    const info: Info = {
      ...empty,
      asr: [{ name: 'faster-whisper', models: [{ name: 'tiny-int8', languages: ['en', 'de'] }] }],
      tts: [{ name: 'piper', voices: [{ name: 'a', languages: ['en_US'] }, { name: 'b', languages: ['en_US', 'en_GB'] }] }],
    }
    expect(offers(info)).toEqual([
      { label: 'Speech to text', text: 'faster-whisper, 1 model (de, en)' },
      { label: 'Text to speech', text: 'piper, 2 voices (en_GB, en_US)' },
    ])
    const many = { ...empty, tts: [{ name: 'piper', voices: 'abcdefgh'.split('').map((l) => ({ name: l, languages: [l] })) }] }
    expect(offers(many)[0]!.text).toBe('piper, 8 voices (a, b, c, d, e, f and 2 more)')
    expect(offers({ ...empty, satellite: {} })[0]!.label).toBe('Satellite')
    expect(offers(undefined)).toEqual([])
  })

  it('knows which services speak and which listen', () => {
    const s = (info: Partial<Info>): VoiceService => ({ id: 'x', name: 'x', host: 'h', port: 1, info: { ...empty, ...info }, checked_at: null, problem: null })
    expect(speaks(s({ tts: [{ name: 'piper' }] }))).toBe(true)
    expect(listens(s({ tts: [{ name: 'piper' }] }))).toBe(false)
    expect(listens(s({ asr: [{ name: 'whisper' }] }))).toBe(true)
  })

  it('takes only real ports', () => {
    expect(portOf('10300')).toBe(10300)
    expect(portOf(' 1 ')).toBe(1)
    expect(portOf('0')).toBeNull()
    expect(portOf('65536')).toBeNull()
    expect(portOf('10.5')).toBeNull()
    expect(portOf('')).toBeNull()
  })

  it('reads a pipeline, and the voices it can use', () => {
    const piper: VoiceService = {
      id: 'p', name: 'Piper', host: 'h', port: 10200, checked_at: null, problem: null, entities: { tts: 'tts.piper' },
      info: { ...empty, tts: [{ name: 'piper', voices: [{ name: 'en_US-lessac-medium' }, { name: 'en_GB-alan-low' }] }] },
    }
    expect(voicesFor([piper], 'tts.piper')).toEqual(['en_US-lessac-medium', 'en_GB-alan-low'])
    expect(voicesFor([piper], null)).toEqual([])
    const p: Pipeline = {
      id: '1', name: 'Kitchen', language: 'en', conversation_engine: 'conversation.home_assistant', conversation_language: 'en',
      stt_engine: 'stt.whisper', stt_language: null, tts_engine: 'tts.piper', tts_language: null, tts_voice: 'en_GB-alan-low',
      wake_word_entity: null, wake_word_id: null, prefer_local_intents: false,
    }
    expect(pipelineLine(p, [piper])).toBe('stt.whisper → the agent → Piper (en_GB-alan-low)')
    expect(pipelineLine({ ...p, stt_engine: null, tts_engine: null }, [piper])).toBe('typed → the agent → text')
  })

  it('reads a satellite’s state', () => {
    expect(satelliteState('idle', false)).toBe('Waiting for its wake word')
    expect(satelliteState('listening', true)).toBe('Muted')
    expect(satelliteState('unavailable', false)).toMatch(/^Can’t be reached/)
    expect(satelliteState(undefined, false)).toBe('Connecting')
  })
})
