import { describe, expect, it } from 'vitest'
import { frame, pcm16 } from './listen'

describe('push-to-talk audio', () => {
  it('is 16-bit little-endian PCM, clipped, and averaged down from a fast microphone', () => {
    const pcm = pcm16(new Float32Array([0, 1, -1, 2, 0.5]))
    const v = new DataView(pcm.buffer)
    expect([0, 1, 2, 3, 4].map((i) => v.getInt16(i * 2, true))).toEqual([0, 32767, -32768, 32767, 16384])
    const half = pcm16(new Float32Array([0.5, 0.5, -0.5, -0.5, 1]), 2)
    expect(half.length).toBe(4)
    expect(new DataView(half.buffer).getInt16(2, true)).toBe(-16384)
  })

  it('goes in frames that start with the stream id; one with only the id ends it', () => {
    expect([...frame(7, new Uint8Array([1, 2]))]).toEqual([7, 1, 2])
    expect([...frame(7)]).toEqual([7])
  })
})
