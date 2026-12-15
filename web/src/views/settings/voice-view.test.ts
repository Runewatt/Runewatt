// Settings › Voice: adding speech services, and trying them.
import { afterEach, describe, expect, it, vi } from 'vitest'
import { createApp, nextTick, reactive, type App } from 'vue'
import { createPinia } from 'pinia'
import VoiceView from './VoiceView.vue'
import type { VoiceService } from '@/voice/services'

const send = vi.fn()
const callService = vi.fn()
const fakeHass = reactive({
  mode: 'live' as 'live' | 'demo',
  conn: { sendMessagePromise: send } as unknown,
  entities: {} as Record<string, { state: string; attributes: Record<string, unknown> }>,
  callService,
  pending: () => false,
})
vi.mock('@/stores/hass', () => ({ useHass: () => fakeHass }))

let app: App | null = null
afterEach(() => {
  app?.unmount()
  app = null
  document.body.innerHTML = ''
  send.mockReset()
  callService.mockReset()
  fakeHass.mode = 'live'
  fakeHass.entities = {}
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
// The label showing in a control that stacks all of its labels (.swap), the others hidden.
const shown = (sel: string) => {
  const el = q(sel)
  const swap = el?.classList.contains('swap') ? el : el?.querySelector('.swap')
  return [...(swap?.children ?? [])].find((c) => !c.classList.contains('off'))?.textContent?.trim()
}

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

  it('shows the tried sentence playing, then done, and says it with a chosen voice', async () => {
    const two = {
      ...piper,
      info: { ...piper.info, tts: [{ name: 'piper', voices: [{ name: 'en_US-lessac-medium', languages: ['en_US'] }, { name: 'en_GB-alba-medium', languages: ['en_GB'] }] }] },
    }
    send.mockImplementation(async (m: { type: string; text?: string }) => {
      if (m.type === 'runewatt/voice/services/list') return [two]
      if (m.type === 'runewatt/voice/services/try') return { said: m.text, heard: null, seconds: 1.8, wav: 'UklGRg==' }
      throw new Error(m.type)
    })
    const players: { fire(ev: string): void; currentTime: number; duration: number }[] = []
    vi.stubGlobal('Audio', class {
      currentTime = 0
      duration = 1.8
      handlers: Record<string, () => void> = {}
      constructor() { players.push(this) }
      addEventListener(ev: string, f: () => void) { this.handlers[ev] = f }
      fire(ev: string) { this.handlers[ev]?.() }
      play = () => Promise.resolve()
      pause() {}
    })
    vi.stubGlobal('URL', Object.assign(URL, { createObjectURL: () => 'blob:said', revokeObjectURL: () => {} }))
    await mount()
    const pick = q('[data-testid="voice-try-voice"]') as HTMLSelectElement
    pick.value = 'en_GB-alba-medium'
    pick.dispatchEvent(new Event('change'))
    ;(q('[data-testid="voice-try"]') as HTMLButtonElement).click()
    await settle()
    expect(send).toHaveBeenCalledWith({ type: 'runewatt/voice/services/try', text: 'The kitchen lights are on.', voice: 'en_GB-alba-medium' })
    expect(players).toHaveLength(1)
    expect(q('[data-testid="voice-stop"]'), 'a Stop button while it plays').not.toBeNull()
    expect(shown('[data-testid="voice-play-state"]')).toBe('Playing…')
    players[0]!.currentTime = 0.9
    players[0]!.fire('timeupdate')
    await settle()
    expect(q('[role="progressbar"]')?.getAttribute('aria-valuenow')).toBe('50')
    players[0]!.fire('ended')
    await settle()
    expect(shown('[data-testid="voice-play-state"]')).toBe('Played')
    expect(shown('[data-testid="voice-play"]')).toBe('Play again (1.8 s)')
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

  it('chooses the services a pipeline uses', async () => {
    const pipe = {
      id: 'p1', name: 'Runewatt', language: 'en', conversation_engine: 'conversation.home_assistant', conversation_language: 'en',
      stt_engine: null, stt_language: null, tts_engine: null, tts_language: null, tts_voice: null, wake_word_entity: null, wake_word_id: null,
      prefer_local_intents: false,
    }
    send.mockImplementation(async (m: { type: string; tts_engine?: string }) => {
      if (m.type === 'runewatt/voice/services/list') return [{ ...piper, entities: { tts: 'tts.piper' } }]
      if (m.type === 'assist_pipeline/pipeline/list') return { pipelines: [pipe], preferred_pipeline: 'p1' }
      if (m.type === 'assist_pipeline/language/list') return { languages: ['en'] }
      if (m.type === 'assist_pipeline/pipeline/update') return { ...pipe, tts_engine: m.tts_engine }
      throw new Error(m.type)
    })
    const el = await mount()
    expect(q('[data-testid="pipeline-preferred"]')).not.toBeNull()
    expect((q('[data-testid="voice-speak"]') as HTMLInputElement).disabled, 'nothing to speak with yet').toBe(true)
    expect(el.textContent).toContain('typed → the agent → text')
    const tts = q('[data-testid="pipeline-tts"]') as HTMLSelectElement
    tts.value = 'tts.piper'
    tts.dispatchEvent(new Event('change'))
    await settle()
    expect(send).toHaveBeenCalledWith({ type: 'assist_pipeline/pipeline/update', pipeline_id: 'p1', tts_engine: 'tts.piper', tts_voice: null })
    expect(el.textContent).toContain('typed → the agent → piper')
    expect(el.textContent).toContain('en_US-lessac-medium')
    expect((q('[data-testid="voice-speak"]') as HTMLInputElement).disabled).toBe(false)
  })

  it('shows what a satellite is doing, and mutes it or changes its pipeline', async () => {
    const kitchen: VoiceService = {
      id: 'k', name: 'Kitchen', host: '192.168.1.31', port: 10700, checked_at: null, problem: null,
      info: { ...empty, satellite: { name: 'Kitchen' } },
      entities: { satellite: 'assist_satellite.kitchen', mute: 'switch.kitchen_mute', pipeline: 'select.kitchen_pipeline' },
    }
    send.mockImplementation(async (m: { type: string }) => {
      if (m.type === 'runewatt/voice/services/list') return [kitchen]
      if (m.type === 'assist_pipeline/pipeline/list') return { pipelines: [], preferred_pipeline: null }
      if (m.type === 'assist_pipeline/language/list') return { languages: ['en'] }
      throw new Error(m.type)
    })
    fakeHass.entities = {
      'assist_satellite.kitchen': { state: 'listening', attributes: {} },
      'switch.kitchen_mute': { state: 'off', attributes: {} },
      'select.kitchen_pipeline': { state: 'preferred', attributes: { options: ['preferred', 'Kitchen Dutch'] } },
    }
    const el = await mount()
    expect(q('[data-testid="satellite-state"]')!.textContent).toContain('Listening')
    expect(el.textContent).toContain('Satellite: a microphone and speaker')

    const toggle = q('[data-satellite="k"] input[role="switch"]') as HTMLInputElement
    toggle.checked = true
    toggle.dispatchEvent(new Event('change'))
    await settle()
    expect(callService).toHaveBeenCalledWith('switch', 'turn_on', {}, { entity_id: 'switch.kitchen_mute' })
    fakeHass.entities['switch.kitchen_mute']!.state = 'on'
    await settle()
    expect(q('[data-testid="satellite-state"]')!.textContent).toContain('Muted')

    const pick = q('[data-satellite="k"] select') as HTMLSelectElement
    expect([...pick.options].map((o) => o.textContent)).toEqual(['The preferred pipeline', 'Kitchen Dutch'])
    pick.value = 'Kitchen Dutch'
    pick.dispatchEvent(new Event('change'))
    await settle()
    expect(callService).toHaveBeenCalledWith('select', 'select_option', { option: 'Kitchen Dutch' }, { entity_id: 'select.kitchen_pipeline' })
  })

  it('sets up the local AI, tests it, and never shows the key', async () => {
    let saved = { enabled: false, url: '', model: '', has_key: false, timeout: 30 }
    send.mockImplementation(async (m: Record<string, unknown> & { type: string }) => {
      if (m.type === 'runewatt/voice/brain/get') return saved
      if (m.type === 'runewatt/voice/brain/set') {
        const { type: _, api_key, ...rest } = m
        saved = { ...saved, ...rest, has_key: api_key === null ? false : api_key ? true : saved.has_key }
        return saved
      }
      if (m.type === 'runewatt/voice/brain/test') return { ms: 812, answer: 'ready', models: ['qwen3:8b', 'llama3.1:8b'] }
      if (m.type === 'runewatt/voice/services/list') return []
      if (m.type === 'assist_pipeline/pipeline/list') return { pipelines: [], preferred_pipeline: null }
      if (m.type === 'assist_pipeline/language/list') return { languages: ['en'] }
      return []
    })
    await mount()
    expect((q('[data-testid="brain-on"]') as HTMLInputElement).disabled, 'nothing to ask yet').toBe(true)
    type('[data-testid="brain-url"]', ' http://192.168.1.20:11434/v1 ')
    type('[data-testid="brain-model"]', 'qwen3:8b')
    type('[data-testid="brain-key"]', 'sk-local')
    await settle()
    ;(q('[data-testid="brain-test"]') as HTMLButtonElement).click()
    await settle()
    const set = send.mock.calls.map((c) => c[0]).find((m) => m.type === 'runewatt/voice/brain/set')
    expect(set).toMatchObject({ url: 'http://192.168.1.20:11434/v1', model: 'qwen3:8b', api_key: 'sk-local', timeout: 30 })
    expect(q('[data-testid="brain-tried"]')?.textContent).toContain('ready')
    expect([...document.querySelectorAll('#brain-models option')].map((o) => (o as HTMLOptionElement).value)).toEqual(['qwen3:8b', 'llama3.1:8b'])
    expect((q('[data-testid="brain-key"]') as HTMLInputElement).value, 'the key is cleared once saved').toBe('')
    expect(q('[data-testid="brain-key-remove"]')).not.toBeNull()

    const on = q('[data-testid="brain-on"]') as HTMLInputElement
    expect(on.disabled).toBe(false)
    on.checked = true
    on.dispatchEvent(new Event('change'))
    await settle()
    expect(saved.enabled).toBe(true)
  })
})
