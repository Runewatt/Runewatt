// The app's side of a code card (cards/CodeCard.vue): it fetches the card and its token, embeds
// the sandboxed frame, and talks to that frame only.
import { afterEach, describe, expect, it, vi } from 'vitest'
import { createApp, nextTick, reactive, type App } from 'vue'
import { createPinia, setActivePinia } from 'pinia'
import CodeCard from './cards/CodeCard.vue'

const send = vi.fn()
const fakeHass = reactive({
  mode: 'live' as 'live' | 'demo' | 'share',
  conn: { sendMessagePromise: send } as unknown,
  httpSession: () => null as null | { baseUrl: string; token: string },
})
vi.mock('@/stores/hass', () => ({ useHass: () => fakeHass }))

let mounted: App | null = null
afterEach(() => {
  mounted?.unmount()
  mounted = null
  document.body.innerHTML = ''
  send.mockReset()
  fakeHass.mode = 'live'
})

async function mount() {
  const el = document.createElement('div')
  document.body.appendChild(el)
  const pinia = createPinia()
  setActivePinia(pinia)
  mounted = createApp(CodeCard, { card: { id: 'c', type: 'code', title: 'Plan', options: { card: 'plan', config: { room: 'kitchen' } } } }).use(pinia)
  mounted.mount(el)
  for (let i = 0; i < 5; i++) await nextTick()
  return el
}

function answers(token: unknown = { token: 'card-token', expires_at: new Date(Date.now() + 3600_000).toISOString() }) {
  send.mockImplementation(async (m: { type: string }) => {
    if (m.type === 'runewatt/code_cards/get') return { id: 'plan', name: 'Floor plan', source: 'function card(rw) {}' }
    if (m.type === 'runewatt/code_cards/token') {
      if (token instanceof Error) throw { code: 'not_allowed', message: token.message }
      return token
    }
    throw new Error(m.type)
  })
}

describe('a code card in the app', () => {
  it('runs in a sandboxed frame that gets the card and its token, and nothing else', async () => {
    answers()
    const el = await mount()
    const frame = el.querySelector('iframe')!
    expect(frame.getAttribute('sandbox')).toBe('allow-scripts')
    expect(frame.getAttribute('src')).toBe('/api/code_cards/frame')
    expect(frame.getAttribute('referrerpolicy')).toBe('no-referrer')
    expect(send).toHaveBeenCalledWith({ type: 'runewatt/code_cards/token', card_id: 'plan' })

    const post = vi.spyOn(frame.contentWindow!, 'postMessage')
    // A message from anywhere but the frame is ignored.
    window.dispatchEvent(new MessageEvent('message', { data: { rw: 'ready' }, source: window }))
    expect(post).not.toHaveBeenCalled()
    window.dispatchEvent(new MessageEvent('message', { data: { rw: 'ready' }, source: frame.contentWindow }))
    expect(post).toHaveBeenCalledTimes(1)
    const [msg, target] = post.mock.calls[0]!
    expect(target).toBe('*')
    expect(msg).toMatchObject({ rw: 'start', source: 'function card(rw) {}', token: 'card-token', config: { room: 'kitchen' } })
  })

  it('says why when the card can’t run', async () => {
    answers(new Error('Code cards are off: Settings › Server › Code cards'))
    const el = await mount()
    expect(el.querySelector('iframe')).toBeNull()
    expect(el.querySelector('[data-testid="code-card-problem"]')!.textContent).toBe('Code cards are off: Settings › Server › Code cards')
  })

  it('doesn’t run in the demo or on a share link', async () => {
    for (const [mode, text] of [
      ['demo', 'Code cards run on your Runewatt server, not in the demo.'],
      ['share', 'Code cards aren’t shared.'],
    ] as const) {
      fakeHass.mode = mode
      const el = await mount()
      expect(el.querySelector('iframe')).toBeNull()
      expect(el.querySelector('[data-testid="code-card-problem"]')!.textContent).toBe(text)
      expect(send).not.toHaveBeenCalled()
      mounted!.unmount()
      mounted = null
    }
  })
})
