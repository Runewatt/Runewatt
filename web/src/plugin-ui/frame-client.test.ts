import { describe, it, expect, vi } from 'vitest'
import { GalleryClient as FrameClient, encode } from './gallery-client'

function adapt(send: (msg: Record<string, unknown>) => Promise<any>) { return {call: async (action: string, data: Record<string, unknown>) => (await send({target:{entity_id:'media_player.frame'}, service:action.split('.')[1], service_data:data})).response} }

const bindings = Object.fromEntries(['art_request','art_job','art_upload_begin','art_upload_chunk'].map(s=>[s,`samsung_tv.${s}`]))

describe('Frame local transfer client', () => {
  it('assembles results split inside a multibyte character and targets exactly one TV', async () => {
    const bytes = new TextEncoder().encode(JSON.stringify({ name: 'Sunset ☀' }))
    let offset = 0
    const sendMessagePromise = vi.fn(async (msg: Record<string, unknown>) => {
      expect(msg.target).toEqual({ entity_id: 'media_player.frame' })
      if (msg.service === 'art_request') return { response: { job_id: 'j' } }
      const next = Math.min(offset + 1, bytes.length)
      const response = { status: 'done', bytes: encode(bytes.slice(offset, next)), next, total: bytes.length }
      offset = next
      return { response }
    })
    const client = new FrameClient(adapt(sendMessagePromise) as never, 'media_player.frame', new AbortController().signal, bindings)
    expect(await client.request('list')).toEqual({ name: 'Sunset ☀' })
  })
  it('splits photo uploads below host limits, checks offsets, then commits once', async () => {
    const image = new Uint8Array(50_000).fill(7)
    let received = 0
    const sendMessagePromise = vi.fn(async (msg: Record<string, unknown>) => {
      const data = msg.service_data as Record<string, unknown>
      if (msg.service === 'art_upload_begin') return { response: { upload_id: 'u' } }
      if (msg.service === 'art_upload_chunk') {
        expect(data.offset).toBe(received)
        expect(String(data.bytes).length).toBeLessThanOrEqual(32_768)
        received += atob(String(data.bytes)).length
        return { response: { offset: received } }
      }
      if (msg.service === 'art_request') { expect(received).toBe(image.length); expect(data.upload_id).toBe('u'); return { response: { job_id: 'j' } } }
      const bytes = new TextEncoder().encode('{"content_id":"MY_F1"}')
      return { response: { status: 'done', bytes: encode(bytes), next: bytes.length, total: bytes.length } }
    })
    const client = new FrameClient(adapt(sendMessagePromise) as never, 'media_player.frame', new AbortController().signal, bindings)
    expect(await client.upload(image, () => {})).toEqual({ content_id: 'MY_F1' })
    expect(sendMessagePromise.mock.calls.filter(([m]) => m.service === 'art_upload_chunk')).toHaveLength(3)
  })
  it('reports TV errors and rejects oversized replies', async () => {
    for (const response of [{ status: 'error', error: 'Pair this TV first' }, { status: 'done', bytes: 'e30=', next: 2, total: 10_000_000 }]) {
      const sendMessagePromise = vi.fn().mockResolvedValueOnce({ response: { job_id: 'j' } }).mockResolvedValue({ response })
      const client = new FrameClient(adapt(sendMessagePromise) as never, 'media_player.frame', new AbortController().signal, bindings)
      await expect(client.request('list')).rejects.toThrow(response.status === 'error' ? 'Pair this TV first' : 'Invalid job response')
    }
  })
  it('stops before sending when the view has been left', async () => {
    const controller = new AbortController()
    controller.abort()
    const sendMessagePromise = vi.fn()
    const client = new FrameClient(adapt(sendMessagePromise) as never, 'media_player.frame', controller.signal, bindings)
    await expect(client.request('list')).rejects.toThrow()
    expect(sendMessagePromise).not.toHaveBeenCalled()
  })
})
