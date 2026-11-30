// Push-to-talk (docs/voice.md, step 7): the microphone, heard as 16-bit mono PCM at the
// browser's own rate. Runewatt hears it at 16 kHz and decides when the command has ended.

/** Samples per frame sent: about a fiftieth of a second at 48 kHz. */
export const FRAME_SAMPLES = 1024
/** The fastest rate Runewatt takes; a faster microphone is heard at a half or a third of it. */
export const MAX_RATE = 48_000

/** Float samples (-1..1) as 16-bit little-endian PCM, averaging each `step` samples into one. */
export function pcm16(samples: Float32Array, step = 1): Uint8Array {
  const n = Math.floor(samples.length / step)
  const out = new Uint8Array(n * 2)
  const view = new DataView(out.buffer)
  for (let i = 0; i < n; i++) {
    let sum = 0
    for (let j = 0; j < step; j++) sum += samples[i * step + j]!
    const s = Math.max(-1, Math.min(1, sum / step))
    view.setInt16(i * 2, Math.round(s < 0 ? s * 0x8000 : s * 0x7fff), true)
  }
  return out
}

/** A binary frame for stream `id`; with no audio, the frame that ends the stream. */
export function frame(id: number, audio: Uint8Array = new Uint8Array()): Uint8Array {
  const out = new Uint8Array(audio.length + 1)
  out[0] = id
  out.set(audio, 1)
  return out
}

/** Whether this browser can listen: a microphone needs a secure page (https or localhost). */
export function canListen(): boolean {
  return (
    typeof window !== 'undefined' &&
    window.isSecureContext &&
    !!navigator.mediaDevices?.getUserMedia &&
    typeof AudioContext !== 'undefined' &&
    typeof AudioWorkletNode !== 'undefined'
  )
}

export interface Mic {
  /** Samples a second of the PCM handed over. */
  sampleRate: number
  stop(): void
}
export type OpenMic = (onAudio: (pcm: Uint8Array) => void) => Promise<Mic>

// Gathers the microphone into frames off the main thread.
const CHUNKER = `class Chunker extends AudioWorkletProcessor {
  constructor() { super(); this.buf = new Float32Array(${FRAME_SAMPLES}); this.n = 0 }
  process(inputs) {
    const ch = inputs[0] && inputs[0][0]
    if (ch) for (let i = 0; i < ch.length; i++) {
      this.buf[this.n++] = ch[i]
      if (this.n === this.buf.length) {
        this.port.postMessage(this.buf)
        this.buf = new Float32Array(${FRAME_SAMPLES})
        this.n = 0
      }
    }
    return true
  }
}
registerProcessor('runewatt-chunker', Chunker)`

/** Open the microphone (the browser asks the first time); throws when it can't. */
export const openMic: OpenMic = async (onAudio) => {
  const stream = await navigator.mediaDevices.getUserMedia({
    audio: { channelCount: 1, echoCancellation: true, noiseSuppression: true, autoGainControl: true },
  })
  const ctx = new AudioContext()
  const url = URL.createObjectURL(new Blob([CHUNKER], { type: 'application/javascript' }))
  try {
    await ctx.audioWorklet.addModule(url)
  } catch (e) {
    stream.getTracks().forEach((t) => t.stop())
    void ctx.close()
    throw e
  } finally {
    URL.revokeObjectURL(url)
  }
  const step = Math.ceil(ctx.sampleRate / MAX_RATE)
  const source = ctx.createMediaStreamSource(stream)
  const node = new AudioWorkletNode(ctx, 'runewatt-chunker')
  node.port.onmessage = (e: MessageEvent<Float32Array>) => onAudio(pcm16(e.data, step))
  source.connect(node)
  // Its output is silence; joined to the speakers so every browser keeps it running.
  node.connect(ctx.destination)
  let stopped = false
  return {
    sampleRate: Math.round(ctx.sampleRate / step),
    stop() {
      if (stopped) return
      stopped = true
      node.port.onmessage = null
      source.disconnect()
      node.disconnect()
      stream.getTracks().forEach((t) => t.stop())
      void ctx.close()
    },
  }
}
