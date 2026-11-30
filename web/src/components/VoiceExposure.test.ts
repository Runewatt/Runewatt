// Settings › Voice: the list of what voice can use, and its switches.
import { afterEach, describe, expect, it, vi } from 'vitest'
import { createApp, nextTick, reactive, type App } from 'vue'
import { createPinia } from 'pinia'
import VoiceExposure from './VoiceExposure.vue'

const send = vi.fn()
const fakeHass = reactive({
  mode: 'live' as const,
  conn: { sendMessagePromise: send } as unknown,
  entities: {
    'light.lamp': { entity_id: 'light.lamp', state: 'on', attributes: { friendly_name: 'Den lamp' } },
    'light.porch': { entity_id: 'light.porch', state: 'off', attributes: { friendly_name: 'Porch' } },
    'lock.front': { entity_id: 'lock.front', state: 'locked', attributes: { friendly_name: 'Front door' } },
    'switch.hidden': { entity_id: 'switch.hidden', state: 'off', attributes: { friendly_name: 'Hidden plug' } },
  } as Record<string, { entity_id: string; state: string; attributes: Record<string, unknown> }>,
  areaName: (id: string) => (id === 'light.lamp' ? 'Den' : undefined),
})
vi.mock('@/stores/hass', () => ({ useHass: () => fakeHass }))
const push = vi.fn()
vi.mock('@/stores/toasts', () => ({ useToasts: () => ({ push }) }))

let app: App | null = null
afterEach(() => {
  app?.unmount()
  app = null
  document.body.innerHTML = ''
  send.mockReset()
  push.mockReset()
})

async function mount() {
  const el = document.createElement('div')
  document.body.appendChild(el)
  app = createApp(VoiceExposure).use(createPinia())
  app.mount(el)
  await settle()
  return el
}
async function settle() {
  for (let i = 0; i < 6; i++) await nextTick()
}
const shown = () => [...document.querySelectorAll('[data-entity]')].map((li) => li.getAttribute('data-entity'))
const search = async (text: string) => {
  const input = document.querySelector('[data-testid="exposure-search"]') as HTMLInputElement
  input.value = text
  input.dispatchEvent(new Event('input'))
  await settle()
}
const flip = async (id: string) => {
  ;(document.querySelector(`[data-entity="${id}"] input`) as HTMLInputElement).click()
  await settle()
}

describe('what voice can use', () => {
  it('lists what voice can use, finds the rest, and lets voice use them', async () => {
    const on: Record<string, boolean> = { 'light.lamp': true, 'light.porch': true, 'lock.front': false, 'switch.hidden': false }
    send.mockImplementation(async (m: { type: string; entity_ids?: string[]; should_expose?: boolean }) => {
      if (m.type === 'homeassistant/expose_entity/list') return { exposed_entities: Object.fromEntries(Object.entries(on).map(([id, c]) => [id, { conversation: c }])) }
      if (m.type === 'homeassistant/expose_entity') {
        // A hidden entity keeps the choice, but stays unseen.
        for (const id of m.entity_ids!) if (id !== 'switch.hidden') on[id] = m.should_expose!
        return null
      }
      throw new Error(m.type)
    })
    const el = await mount()
    // Rooms first, then the rest by name.
    expect(shown()).toEqual(['light.lamp', 'light.porch'])
    expect(el.textContent).toContain('Lamp')
    expect(el.textContent).toContain('Den · light.lamp')
    expect(q('[data-testid="exposure-count"]')?.textContent).toBe('2 of 4')

    // Searching finds what voice can't use yet; a lock says it asks first.
    await search('front')
    expect(shown()).toEqual(['lock.front'])
    expect(el.textContent).not.toContain('Asks first')
    await flip('lock.front')
    expect(send).toHaveBeenCalledWith({ type: 'homeassistant/expose_entity', assistants: ['conversation'], entity_ids: ['lock.front'], should_expose: true })
    expect(el.textContent).toContain('Asks first')
    expect(push).not.toHaveBeenCalled()

    // One that can't be seen says so.
    await search('hidden')
    await flip('switch.hidden')
    expect(push).toHaveBeenCalledWith(expect.stringContaining('hidden or disabled'), 'error')

    // Without a search, the list is back, with the lock.
    await search('')
    expect(shown()).toEqual(['light.lamp', 'lock.front', 'light.porch'])
    await flip('light.porch')
    expect(shown()).toEqual(['light.lamp', 'lock.front'])
  })

  it('says why it could not change one', async () => {
    send.mockImplementation(async (m: { type: string }) => {
      if (m.type === 'homeassistant/expose_entity/list') return { exposed_entities: { 'light.lamp': { conversation: true } } }
      throw new Error("light.lamp has no unique id, so voice's choice for it can't be kept")
    })
    await mount()
    await flip('light.lamp')
    expect(push).toHaveBeenCalledWith(expect.stringContaining('no unique id'), 'error')
    expect(shown()).toEqual(['light.lamp'])
  })

  it('shows the error when the list is refused', async () => {
    send.mockRejectedValue(new Error('Unauthorized'))
    const el = await mount()
    expect(el.querySelector('[role="alert"]')?.textContent).toBe('Unauthorized')
  })
})

const q = (sel: string) => document.querySelector(sel)
