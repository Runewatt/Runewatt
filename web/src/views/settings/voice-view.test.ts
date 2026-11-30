// Settings › Voice: adding speech services, and trying them.
import { afterEach, describe, expect, it, vi } from 'vitest'
import { createApp, nextTick, reactive, type App } from 'vue'
import { createPinia } from 'pinia'
import VoiceView from './VoiceView.vue'
import type { VoiceService } from '@/voice/services'

const send = vi.fn()
const fakeHass = reactive({ mode: 'live' as 'live' | 'demo', conn: { sendMessagePromise: send } as unknown })
vi.mock('@/stores/hass', () => ({ useHass: () => fakeHass }))

let app: App | null = null
afterEach(() => {
  app?.unmount()
  app = null
  document.body.innerHTML = ''
  send.mockReset()
  fakeHass.mode = 'live'
})

const empty = { asr: [], tts: [], wake: [], handle: [], intent: [], mic: [], snd: [] }
const whisper: VoiceService = {
  id: 'w', name: 'faster-whisper', host: '192.168.1.20', port: 10300, checked_at: null, problem: null,
  info: { ...empty, asr: [{ name: 'faster-whisper', models: [{ name: 'tiny-int8', languages: ['en'] }] }] },
}
const piper: VoiceService = {
  id: 'p', name: 'piper', host: '192.168.1.20', port: 10200, checked_at: null, problem: null,
  info: { ...empty, tts: [{ name: 'piper', voices: [{ name: 'en_US-lessac-medium', languages: ['en_US'] }] }] },
}

async function mount() {
  const el = document.createElement('div')
  document.body.appendChild(el)
  app = createApp(VoiceView).use(createPinia())
  app.mount(el)
  await settle()
  return el
}
async function settle() {
  for (let i = 0; i < 6; i++) await nextTick()
}
function type(sel: string, value: string) {
  const input = document.querySelector(sel) as HTMLInputElement
  input.value = value
  input.dispatchEvent(new Event('input'))
}
const q = (sel: string) => document.querySelector(sel)

describe('the voice page', () => {
  it('adds a service by its address, and then tries speech', async () => {
    send.mockImplementation(async (m: { type: string; port?: number; text?: string }) => {
      if (m.type === 'runewatt/voice/services/list') return [whisper]
      if (m.type === 'runewatt/voice/services/add') return { ...piper, port: m.port }
      if (m.type === 'runewatt/voice/services/try') return { said: m.text, heard: 'the kitchen lights are on', seconds: 1.4, wav: 'UklGRg==' }
      throw new Error(m.type)
    })
    vi.stubGlobal('Audio', class { play = () => Promise.resolve(); pause() {} })
    const el = await mount()
    expect(el.textContent).toContain('Speech to text: faster-whisper, 1 model (en)')
    expect(q('[data-testid="voice-try"]')).toBeNull()

    type('[data-testid="voice-host"]', '192.168.1.20')
    type('[data-testid="voice-port"]', '10200')
    await settle()
    ;(q('[data-testid="voice-add"]') as HTMLButtonElement).click()
    await settle()
    expect(send).toHaveBeenCalledWith({ type: 'runewatt/voice/services/add', host: '192.168.1.20', port: 10200 })
    expect(el.textContent).toContain('Text to speech: piper, 1 voice (en_US)')

    ;(q('[data-testid="voice-try"]') as HTMLButtonElement).click()
    await settle()
    expect(send).toHaveBeenCalledWith({ type: 'runewatt/voice/services/try', text: 'The kitchen lights are on.' })
    expect(q('[data-testid="voice-tried"]')?.textContent).toContain('“the kitchen lights are on”')
    vi.unstubAllGlobals()
  })

  it('says when there are none, and that the demo has none', async () => {
    send.mockResolvedValue([])
    await mount()
    expect(q('[data-testid="voice-none"]')).not.toBeNull()
    app?.unmount()
    fakeHass.mode = 'demo'
    await mount()
    expect(q('[data-testid="voice-demo"]')).not.toBeNull()
  })
})
