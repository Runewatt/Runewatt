// A camera's sound on the WebSocket stream (docs/cameras.md). The server sends a text
// `{"type":"audio",codec,sample_rate,channels,description}` message, then binary frames with
// flags bit 1 set. G.711 is decoded here; AAC and Opus go through WebCodecs' AudioDecoder.
// Nothing is decoded and no AudioContext exists until the person unmutes (browsers only let
// sound start from a click anyway). Sound plays as it comes, a moment behind, so it stays in
// step with the picture, which is also drawn as it comes.

export interface AudioParams {
  /** WebCodecs names: mp4a.40.2, opus, ulaw or alaw. */
  codec: string
  sample_rate: number
  channels: number
  /** AAC's AudioSpecificConfig, base64. */
  description?: string
}

/** How far ahead sound is scheduled, and how far it may fall behind before skipping ahead (seconds). */
export const LEAD = 0.08
export const MAX_LAG = 0.5

/** G.711 μ-law to -1..1 (ITU-T G.711). */
export function ulawToFloat(u: number): number {
  u = ~u & 0xff
  const sign = u & 0x80
  const exp = (u >> 4) & 7
  const mant = u & 0x0f
  const mag = (((mant << 3) + 0x84) << exp) - 0x84
  return (sign ? -mag : mag) / 32768
}

/** G.711 A-law to -1..1 (ITU-T G.711). */
export function alawToFloat(a: number): number {
  a ^= 0x55
  const sign = a & 0x80
  const exp = (a >> 4) & 7
  const mant = a & 0x0f
  const mag = exp === 0 ? (mant << 4) + 8 : ((mant << 4) + 0x108) << (exp - 1)
  return (sign ? mag : -mag) / 32768
}

/** When the next piece of sound starts: right after the last, unless that's past or too far ahead. */
export function nextStart(playhead: number, now: number): number {
  if (playhead < now + 0.01 || playhead > now + MAX_LAG) return now + LEAD
  return playhead
}

function fromBase64(s: string): Uint8Array {
  const bin = atob(s)
  const out = new Uint8Array(bin.length)
  for (let i = 0; i < bin.length; i++) out[i] = bin.charCodeAt(i)
  return out
}

/** The sound of one stream: fed by playWebSocket, muted until `setMuted(false)`. */
export class StreamSound {
  private params: AudioParams | null = null
  private ctx: AudioContext | null = null
  private decoder: AudioDecoder | null = null
  private playhead = 0
  private muted = true
  private closed = false

  /** `onAvailable` runs once, when the camera's sound first arrives. */
  constructor(private onAvailable: () => void = () => {}) {}

  get available(): boolean {
    return this.params !== null
  }

  configure(p: AudioParams) {
    const first = !this.params
    this.params = p
    this.closeDecoder()
    if (first) this.onAvailable()
    if (!this.muted) this.open()
  }

  /** Turn the sound on or off. Turn it on from a click: that's when browsers allow it. */
  setMuted(muted: boolean) {
    this.muted = muted
    if (muted) {
      void this.ctx?.suspend().catch(() => {})
      this.closeDecoder()
      return
    }
    if (!this.ctx && typeof AudioContext !== 'undefined') this.ctx = new AudioContext({ latencyHint: 'interactive' })
    void this.ctx?.resume().catch(() => {})
    this.playhead = 0
    this.open()
  }

  /** One frame from the stream (`ts`: 90 kHz). */
  frame(ts: number, data: Uint8Array) {
    if (this.muted || this.closed || !this.params || !this.ctx) return
    const c = this.params.codec
    if (c === 'ulaw' || c === 'alaw') {
      const f = c === 'ulaw' ? ulawToFloat : alawToFloat
      const ch = Math.max(1, this.params.channels)
      const n = Math.floor(data.length / ch)
      const planes = Array.from({ length: ch }, () => new Float32Array(n))
      planes.forEach((plane, k) => {
        for (let i = 0; i < n; i++) plane[i] = f(data[i * ch + k] ?? 0)
      })
      this.play(planes, this.params.sample_rate)
      return
    }
    if (!this.decoder || this.decoder.state !== 'configured') return
    // Too much waiting to be decoded: skip rather than fall behind.
    if (this.decoder.decodeQueueSize > 20) return
    try {
      this.decoder.decode(new EncodedAudioChunk({ type: 'key', timestamp: Math.round((ts * 100) / 9), data }))
    } catch {
      this.closeDecoder()
    }
  }

  close() {
    this.closed = true
    this.closeDecoder()
    void this.ctx?.close().catch(() => {})
    this.ctx = null
  }

  private open() {
    const p = this.params
    if (!p || this.closed || p.codec === 'ulaw' || p.codec === 'alaw' || this.decoder) return
    if (typeof AudioDecoder === 'undefined') return
    const config: AudioDecoderConfig = { codec: p.codec, sampleRate: p.sample_rate, numberOfChannels: p.channels }
    if (p.description) config.description = fromBase64(p.description)
    const decoder = new AudioDecoder({
      output: (d) => {
        try {
          const planes = Array.from({ length: d.numberOfChannels }, (_, i) => {
            const plane = new Float32Array(d.numberOfFrames)
            d.copyTo(plane, { planeIndex: i, format: 'f32-planar' })
            return plane
          })
          this.play(planes, d.sampleRate)
        } finally {
          d.close()
        }
      },
      // A broken frame: start the decoder again with the next one.
      error: () => {
        if (this.decoder === decoder) this.decoder = null
        queueMicrotask(() => !this.muted && this.open())
      },
    })
    this.decoder = decoder
    AudioDecoder.isConfigSupported(config)
      .then((r) => {
        if (this.decoder !== decoder) return
        if (!r.supported) {
          decoder.close()
          return
        }
        decoder.configure(config)
      })
      .catch(() => {})
  }

  private closeDecoder() {
    if (this.decoder && this.decoder.state !== 'closed') this.decoder.close()
    this.decoder = null
  }

  private play(planes: Float32Array[], rate: number) {
    const ctx = this.ctx
    const frames = planes[0]?.length ?? 0
    if (!ctx || this.muted || !frames) return
    const buf = ctx.createBuffer(planes.length, frames, rate)
    planes.forEach((p, i) => buf.copyToChannel(p as Float32Array<ArrayBuffer>, i))
    const src = ctx.createBufferSource()
    src.buffer = buf
    src.connect(ctx.destination)
    const at = nextStart(this.playhead, ctx.currentTime)
    src.start(at)
    this.playhead = at + buf.duration
  }
}
