// Settings › Code cards: writing a card, and asking before it may see or do more.
import { afterEach, describe, expect, it, vi } from 'vitest'
import { createApp, nextTick, reactive, type App } from 'vue'
import { createPinia } from 'pinia'
import { createMemoryHistory, createRouter } from 'vue-router'
import CodeCardsView from './CodeCardsView.vue'
import type { CodeCard } from '@/codecards/model'

const send = vi.fn()
const fakeHass = reactive({
  mode: 'live' as 'live' | 'demo',
  conn: { sendMessagePromise: send } as unknown,
  entityList: [{ entity_id: 'light.kitchen' }, { entity_id: 'light.hall' }, { entity_id: 'sensor.temp' }],
  httpSession: () => null,
})
vi.mock('@/stores/hass', () => ({ useHass: () => fakeHass }))

let app: App | null = null
afterEach(() => {
  app?.unmount()
  app = null
  document.body.innerHTML = ''
  send.mockReset()
  fakeHass.mode = 'live'
})

const lamp: CodeCard = { id: 'lamp', name: 'Lamp', source: 'function card(rw) {}', reads: ['light.*'], calls: ['light.toggle'], height: 2 }

function server(cards: CodeCard[], on = true) {
  const saved: CodeCard[] = []
  send.mockImplementation(async (m: { type: string; card?: CodeCard }) => {
    if (m.type === 'runewatt/code_cards/list') return cards
    if (m.type === 'runewatt/settings/get') return { pages: [], settings: [{ key: 'code_cards', value: on }], restart_pending: [], startup: [] }
    if (m.type === 'runewatt/code_cards/save') return saved.push(m.card!), m.card
    if (m.type === 'runewatt/code_cards/token') throw { code: 'not_allowed', message: 'Code cards are off: Settings › Server › Code cards' }
    throw new Error(m.type)
  })
  return saved
}

async function mount() {
  const el = document.createElement('div')
  document.body.appendChild(el)
  const router = createRouter({ history: createMemoryHistory(), routes: [{ path: '/:p(.*)', component: { template: '<div />' } }] })
  app = createApp(CodeCardsView).use(createPinia()).use(router)
  app.mount(el)
  await settle()
  return el
}
async function settle() {
  for (let i = 0; i < 6; i++) await nextTick()
}
function type(el: Element | null, value: string) {
  const input = el as HTMLInputElement | HTMLTextAreaElement
  input.value = value
  input.dispatchEvent(new Event('input'))
}
const q = (sel: string) => document.querySelector(sel)

describe('the code cards page', () => {
  it('says the demo doesn’t have them', async () => {
    fakeHass.mode = 'demo'
    const el = await mount()
    expect(el.querySelector('[data-testid="code-cards-demo"]')).not.toBeNull()
    expect(send).not.toHaveBeenCalled()
  })

  it('says when code cards are off', async () => {
    server([lamp], false)
    const el = await mount()
    expect(el.querySelector('[data-testid="code-cards-off"]')!.textContent).toContain('Settings › Server › Code cards')
    expect(el.textContent).toContain('Lamp')
  })

  it('asks before saving a new card, then saves it', async () => {
    const saved = server([])
    const el = await mount()
    ;(el.querySelector('[data-testid="code-card-new"]') as HTMLButtonElement).click()
    await settle()
    // The starter is a card that checks out.
    expect(q('[data-testid="code-card-errors"]')).toBeNull()
    ;(q('[data-testid="code-card-save"]') as HTMLButtonElement).click()
    await settle()
    const consent = q('[data-testid="code-card-consent"]')!
    expect(consent.textContent).toContain('light.*')
    expect(consent.textContent).toContain('2 now')
    expect(consent.textContent).toContain('light.turn_off')
    expect(saved).toEqual([])
    ;(q('[data-testid="code-card-allow"]') as HTMLButtonElement).click()
    await settle()
    expect(saved).toHaveLength(1)
    expect(saved[0]).toMatchObject({ id: 'lights-on', reads: ['light.*'], calls: ['light.turn_off'] })
  })

  it('starts from an example, with an id of its own', async () => {
    server([{ ...lamp, id: 'floor-plan' }])
    const el = await mount()
    ;(el.querySelector('[data-example="floor-plan"]') as HTMLButtonElement).click()
    await settle()
    expect((q('[data-testid="code-card-name"]') as HTMLInputElement).value).toBe('Floor plan')
    expect((q('input.mono[maxlength="40"]') as HTMLInputElement).value).toBe('floor-plan-2')
    expect((q('[data-testid="code-card-calls"]') as HTMLTextAreaElement).value).toBe('light.toggle')
  })

  it('saves a narrower card without asking, and asks when it widens', async () => {
    const saved = server([lamp])
    const el = await mount()
    ;(el.querySelector('[data-card="lamp"] .pick') as HTMLButtonElement).click()
    await settle()
    type(q('[data-testid="code-card-reads"]'), 'light.kitchen')
    await settle()
    ;(q('[data-testid="code-card-save"]') as HTMLButtonElement).click()
    await settle()
    expect(q('[data-testid="code-card-consent"]')).toBeNull()
    expect(saved[0]).toMatchObject({ id: 'lamp', reads: ['light.kitchen'] })

    type(q('[data-testid="code-card-calls"]'), 'light.toggle\nlight.turn_on')
    await settle()
    ;(q('[data-testid="code-card-save"]') as HTMLButtonElement).click()
    await settle()
    expect(q('[data-testid="code-card-consent"]')!.textContent).toContain('light.turn_on')
    expect(saved).toHaveLength(1)
  })

  it('shows what’s wrong and won’t save a card that doesn’t check out', async () => {
    server([])
    const el = await mount()
    ;(el.querySelector('[data-testid="code-card-new"]') as HTMLButtonElement).click()
    await settle()
    type(q('[data-testid="code-card-calls"]'), 'lock.unlock')
    await settle()
    expect(q('[data-testid="code-card-errors"]')!.textContent).toContain("lock.unlock can't be called from code")
    expect((q('[data-testid="code-card-save"]') as HTMLButtonElement).disabled).toBe(true)
  })
})
