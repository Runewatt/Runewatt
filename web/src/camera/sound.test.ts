import { afterEach, describe, expect, it, vi } from 'vitest'
import { LEAD, MAX_LAG, StreamSound, alawToFloat, nextStart, ulawToFloat } from './sound'

describe('G.711', () => {
  it('decodes the reference points', () => {
    expect(ulawToFloat(0xff)).toBe(0)
    expect(ulawToFloat(0x7f)).toBe(-0)
    expect(ulawToFloat(0x80)).toBeCloseTo(32124 / 32768, 5)
    expect(ulawToFloat(0x00)).toBeCloseTo(-32124 / 32768, 5)
    expect(alawToFloat(0xd5)).toBeCloseTo(8 / 32768, 6)
    expect(alawToFloat(0xaa)).toBeCloseTo(32256 / 32768, 5)
    expect(alawToFloat(0x2a)).toBeCloseTo(-32256 / 32768, 5)
  })
  it('is monotonic across each half', () => {
    // μ-law codes 0x80..0xff run from the loudest positive down to zero.
    for (let u = 0x81; u <= 0xff; u++) expect(ulawToFloat(u)).toBeLessThanOrEqual(ulawToFloat(u - 1))
  })
})

describe('scheduling', () => {
  it('plays back to back, starting a moment ahead, and skips ahead when far behind or ahead', () => {
    expect(nextStart(0, 10)).toBe(10 + LEAD)
    expect(nextStart(10.2, 10)).toBe(10.2)
    expect(nextStart(10 + MAX_LAG + 0.1, 10)).toBe(10 + LEAD)
    expect(nextStart(9.9, 10)).toBe(10 + LEAD)
  })
})

/** Just enough Web Audio to see what gets played. */
class FakeContext {
  static made: FakeContext[] = []
  currentTime = 1
  started: { at: number; data: number[]; rate: number }[] = []
  state = 'running'
  constructor() {
    FakeContext.made.push(this)
  }
  createBuffer(ch: number, n: number, rate: number) {
    const planes = Array.from({ length: ch }, () => new Float32Array(n))
    return { duration: n / rate, rate, planes, copyToChannel: (p: Float32Array, i: number) => planes[i]!.set(p) }
  }
  createBufferSource() {
    const src = {
      buffer: null as null | { planes: Float32Array[]; rate: number },
      connect() {},
      start: (at: number) => this.started.push({ at, data: [...src.buffer!.planes[0]!], rate: src.buffer!.rate }),
    }
    return src
  }
  get destination() {
    return {}
  }
  resume() {
    return Promise.resolve()
  }
  suspend() {
    return Promise.resolve()
  }
  close() {
    return Promise.resolve()
  }
}

describe('stream sound', () => {
  afterEach(() => {
    vi.unstubAllGlobals()
    FakeContext.made = []
  })
  it('stays silent (no audio context at all) until unmuted, then plays G.711 back to back', () => {
    vi.stubGlobal('AudioContext', FakeContext)
    const available = vi.fn()
    const s = new StreamSound(available)
    s.configure({ codec: 'ulaw', sample_rate: 8000, channels: 1 })
    expect(available).toHaveBeenCalledTimes(1)
    expect(s.available).toBe(true)
    s.frame(0, new Uint8Array(160).fill(0xff))
    expect(FakeContext.made).toHaveLength(0)
    s.setMuted(false)
    const ctx = FakeContext.made[0]!
    s.frame(1800, new Uint8Array(160).fill(0x80))
    s.frame(3600, new Uint8Array(160).fill(0x80))
    expect(ctx.started).toHaveLength(2)
    expect(ctx.started[0]!.at).toBeCloseTo(1 + LEAD)
    expect(ctx.started[1]!.at).toBeCloseTo(1 + LEAD + 0.02)
    expect(ctx.started[0]!.rate).toBe(8000)
    expect(ctx.started[0]!.data[0]).toBeCloseTo(32124 / 32768, 5)
    s.setMuted(true)
    s.frame(5400, new Uint8Array(160))
    expect(ctx.started).toHaveLength(2)
    // A new codec isn't news: available was said once.
    s.configure({ codec: 'alaw', sample_rate: 8000, channels: 1 })
    expect(available).toHaveBeenCalledTimes(1)
  })
  it('decodes AAC with WebCodecs and its config as the description', async () => {
    vi.stubGlobal('AudioContext', FakeContext)
    const decoders: { config?: { description?: Uint8Array }; chunks: unknown[] }[] = []
    vi.stubGlobal(
      'AudioDecoder',
      class {
        state = 'unconfigured'
        decodeQueueSize = 0
        config?: { description?: Uint8Array }
        chunks: unknown[] = []
        constructor() {
          decoders.push(this)
        }
        static isConfigSupported() {
          return Promise.resolve({ supported: true })
        }
        configure(c: { description?: Uint8Array }) {
          this.config = c
          this.state = 'configured'
        }
        decode(c: unknown) {
          this.chunks.push(c)
        }
        close() {
          this.state = 'closed'
        }
      },
    )
    vi.stubGlobal(
      'EncodedAudioChunk',
      class {
        constructor(public init: { timestamp: number }) {}
      },
    )
    const s = new StreamSound()
    s.configure({ codec: 'mp4a.40.2', sample_rate: 16000, channels: 1, description: 'FAg=' })
    expect(decoders).toHaveLength(0) // muted: nothing decodes
    s.setMuted(false)
    await new Promise((r) => setTimeout(r, 0))
    expect([...decoders[0]!.config!.description!]).toEqual([0x14, 0x08])
    s.frame(90_000, new Uint8Array([1, 2]))
    expect(decoders[0]!.chunks).toHaveLength(1)
    expect((decoders[0]!.chunks[0] as { init: { timestamp: number } }).init.timestamp).toBe(1_000_000)
    s.close()
  })
})
