import { describe, expect, it } from 'vitest'
import { listens, offers, portOf, speaks, type Info, type VoiceService } from './services'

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
})
