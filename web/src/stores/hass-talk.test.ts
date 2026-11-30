// Push-to-talk (docs/voice.md, step 7): the microphone's audio goes over the WebSocket as binary
// frames for the run's stream, and the run's events become what was heard and answered.
import { afterEach, describe, expect, it, vi } from 'vitest'
import { createPinia, setActivePinia } from 'pinia'
import { useHass } from './hass'
import type { HassConnection } from '@/ha/client'
import type { Mic } from '@/voice/listen'

type Event = { type: string; data?: unknown }

/** A connection that records what's sent and lets the test play the server. */
function fakeConn() {
  const c = {
    binary: [] as number[][],
    cmd: null as Record<string, unknown> | null,
    emit: (_e: Event) => {},
    lost: undefined as (() => void) | undefined,
    unsubscribed: 0,
    sendBinary(d: Uint8Array) {
      c.binary.push([...d])
      return true
    },
    async subscribeMessage(cb: (e: Event) => void, cmd: Record<string, unknown>, lost?: () => void) {
      c.cmd = cmd
      c.emit = cb
      c.lost = lost
      return async () => void c.unsubscribed++
    },
  }
  return c
}

/** A microphone the test speaks into. */
function fakeMic() {
  const m = { said: (_pcm: Uint8Array) => {}, stopped: false }
  const open = async (onAudio: (pcm: Uint8Array) => void): Promise<Mic> => {
    m.said = onAudio
    return { sampleRate: 44_100, stop: () => void (m.stopped = true) }
  }
  return { m, open }
}

function store() {
  setActivePinia(createPinia())
  const m = new Map<string, string>([['runewatt.session.v1', JSON.stringify({ mode: 'live', url: 'http://h:8123/', token: 't' })]])
  vi.stubGlobal('localStorage', { getItem: (k: string) => m.get(k) ?? null, setItem: (k: string, v: string) => void m.set(k, v), removeItem: (k: string) => void m.delete(k) })
  const hass = useHass()
  hass.mode = 'live'
  const conn = fakeConn()
  hass.conn = conn as unknown as HassConnection
  return { hass, conn }
}

afterEach(() => vi.unstubAllGlobals())

describe('push-to-talk', () => {
  it('streams what the microphone hears and gives back what was heard and answered', async () => {
    const { hass, conn } = store()
    const { m, open } = fakeMic()
    const heard: string[] = []
    const t = await hass.talk(open, { speak: true, heard: (s) => heard.push(s) })
    expect(conn.cmd).toEqual({ type: 'assist_pipeline/run', start_stage: 'stt', end_stage: 'tts', input: { sample_rate: 44_100 } })

    // Audio heard before the run says which stream to use waits for it.
    m.said(new Uint8Array([1, 2]))
    expect(conn.binary).toEqual([])
    conn.emit({ type: 'run-start', data: { runner_data: { stt_binary_handler_id: 7, timeout: 300 } } })
    m.said(new Uint8Array([3, 4]))
    expect(conn.binary).toEqual([[7, 1, 2], [7, 3, 4]])

    // Runewatt hears the end of the command: the microphone closes and the stream ends.
    conn.emit({ type: 'stt-vad-end', data: { timestamp: 900 } })
    expect(m.stopped).toBe(true)
    expect(conn.binary.at(-1)).toEqual([7])
    m.said(new Uint8Array([5, 6]))
    expect(conn.binary).toHaveLength(3)

    conn.emit({ type: 'stt-end', data: { stt_output: { text: 'turn on the lamp' } } })
    conn.emit({ type: 'intent-end', data: { intent_output: { response: { response_type: 'action_done', speech: { plain: { speech: 'Turned on the lamp.' } } } } } })
    conn.emit({ type: 'tts-end', data: { tts_output: { url: '/api/tts_proxy/abc.wav' } } })
    conn.emit({ type: 'run-end' })
    expect(await t.answer).toEqual({ heard: 'turn on the lamp', speech: 'Turned on the lamp.', ok: true, conversationId: undefined, audio: 'http://h:8123/api/tts_proxy/abc.wav' })
    expect(heard).toEqual(['turn on the lamp'])
    expect(conn.binary.filter((f) => f.length === 1)).toHaveLength(1)
    expect(conn.unsubscribed).toBe(1)
  })

  it('ends sooner when asked, even before the stream opens', async () => {
    const { hass, conn } = store()
    const { m, open } = fakeMic()
    const t = await hass.talk(open, { speak: false })
    expect(conn.cmd?.end_stage).toBe('intent')
    m.said(new Uint8Array([1]))
    t.stop()
    expect(m.stopped).toBe(true)
    conn.emit({ type: 'run-start', data: { runner_data: { stt_binary_handler_id: 3 } } })
    expect(conn.binary).toEqual([[3, 1], [3]])
  })

  it('passes on a question to answer, and an error', async () => {
    const { hass, conn } = store()
    const t = await hass.talk(fakeMic().open, { speak: false })
    conn.emit({ type: 'run-start', data: { runner_data: { stt_binary_handler_id: 1 } } })
    conn.emit({ type: 'intent-end', data: { intent_output: { response: { response_type: 'query_answer', speech: { plain: { speech: 'Unlock Front door?' } } }, conversation_id: 'c1', continue_conversation: true } } })
    conn.emit({ type: 'run-end' })
    expect(await t.answer).toMatchObject({ speech: 'Unlock Front door?', conversationId: 'c1' })

    const { hass: h2, conn: c2 } = store()
    const t2 = await h2.talk(fakeMic().open, { speak: false })
    c2.emit({ type: 'error', data: { code: 'stt-no-text-recognized', message: 'Nothing was heard.' } })
    expect(await t2.answer).toMatchObject({ speech: 'Nothing was heard.', ok: false })
  })

  it('is never sent again after a reconnect', async () => {
    const { hass, conn } = store()
    const { m, open } = fakeMic()
    const t = await hass.talk(open, { speak: true })
    conn.lost?.()
    expect(await t.answer).toMatchObject({ speech: 'The connection dropped before it answered.', ok: false })
    expect(m.stopped).toBe(true)
  })
})
