import { describe, expect, it, vi } from 'vitest'
import { readJob } from '../../../sdk/ui'

describe('plugin job response boundaries', () => {
  it('times out a poll that never settles', async () => {
    vi.useFakeTimers()
    try {
      const result = readJob(() => new Promise(() => {}), new AbortController().signal, 100)
      const assertion = expect(result).rejects.toThrow('taking too long')
      await vi.advanceTimersByTimeAsync(100)
      await assertion
      expect(vi.getTimerCount()).toBe(0)
    } finally { vi.useRealTimers() }
  })
  it('cancels a stalled poll immediately', async () => {
    const controller = new AbortController()
    const result = readJob(() => new Promise(() => {}), controller.signal)
    controller.abort(new Error('Stopped'))
    await expect(result).rejects.toThrow('Stopped')
  })
  it('rejects a changing total instead of assembling inconsistent results', async () => {
    const poll = vi.fn().mockResolvedValueOnce({status:'done',bytes:btoa('{'),next:1,total:2})
      .mockResolvedValueOnce({status:'done',bytes:btoa('} '),next:3,total:3})
    await expect(readJob(poll, new AbortController().signal)).rejects.toThrow('Invalid job response')
  })
  it('rejects oversized chunks before base64 decoding', async () => {
    const poll = vi.fn().mockResolvedValue({status:'done',bytes:'A'.repeat(32772),next:24579,total:24579})
    await expect(readJob(poll, new AbortController().signal)).rejects.toThrow('Invalid job response')
  })
  it('rejects overlapping offsets and invalid UTF-8', async () => {
    for (const response of [
      {status:'done',bytes:'e30=',next:0,total:2},
      {status:'done',bytes:'/w==',next:1,total:1},
    ]) await expect(readJob(async()=>response, new AbortController().signal)).rejects.toThrow()
  })
})
