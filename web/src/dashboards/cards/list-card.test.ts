import { afterEach, describe, expect, it, vi } from 'vitest'
import { createApp, h, nextTick, reactive, type App } from 'vue'
import type { Card } from '../types'
import type { HassEntity } from '@/ha/types'
import ListCard from './ListCard.vue'

const state = vi.hoisted(() => ({ callService: vi.fn(), fetchHistories: vi.fn(), entities: {} as Record<string, HassEntity> }))
vi.mock('@/stores/hass', () => ({ useHass: () => state }))
vi.mock('@/stores/ui', () => ({ useUi: () => ({ openEntity: vi.fn() }) }))
vi.mock('@/components/Icon.vue', () => ({ default: { render: () => null } }))
vi.mock('@/components/NewPip.vue', () => ({ default: { render: () => null } }))

let app: App | undefined
afterEach(() => { app?.unmount(); app = undefined; document.body.innerHTML = '' })

const ago = (min: number) => new Date(Date.now() - min * 60_000).toISOString()
const ent = (entity_id: string, s: string, min: number, name: string): HassEntity =>
  ({ entity_id, state: s, attributes: { friendly_name: name, device_class: 'door' }, last_changed: ago(min), last_updated: ago(min), context: { id: '', parent_id: null, user_id: null } })

async function mount(c: Card) {
  const el = document.createElement('div'); document.body.appendChild(el)
  app = createApp({ render: () => h(ListCard, reactive({ card: c })) })
  app.mount(el); await nextTick(); await Promise.resolve(); await nextTick()
  return el
}

describe('list card', () => {
  const ids = ['binary_sensor.front', 'binary_sensor.back', 'binary_sensor.garage', 'binary_sensor.gone']
  const card = (recent?: number): Card => ({ id: 'now', type: 'list', w: 4, h: 2, entities: ids, options: { filter: 'active', empty: 'All quiet', recent } })

  it('says what changed lately when nothing is happening, newest first, without restarts', async () => {
    state.entities = {
      'binary_sensor.front': ent('binary_sensor.front', 'off', 600, 'Front Door'),
      'binary_sensor.back': ent('binary_sensor.back', 'off', 600, 'Back Door'),
      'binary_sensor.garage': ent('binary_sensor.garage', 'off', 600, 'Garage Door'),
      'binary_sensor.gone': ent('binary_sensor.gone', 'unavailable', 1, 'Shed Door'),
    }
    const t = (min: number) => Date.now() - min * 60_000
    state.fetchHistories.mockResolvedValue({
      // Opened and closed an hour ago, then restarted 10 minutes ago: the restart isn't news.
      'binary_sensor.front': [{ t: t(1440), v: 'off' }, { t: t(62), v: 'on' }, { t: t(60), v: 'off' }, { t: t(10), v: 'unavailable' }, { t: t(9.5), v: 'off' }],
      'binary_sensor.back': [{ t: t(1440), v: 'off' }, { t: t(5), v: 'on' }, { t: t(3), v: 'off' }],
      'binary_sensor.garage': [{ t: t(1440), v: 'off' }, { t: t(10), v: 'unavailable' }, { t: t(9.5), v: 'off' }],
      'binary_sensor.gone': [{ t: t(1440), v: 'off' }, { t: t(1), v: 'unavailable' }],
    })
    const el = await mount(card(2))
    expect(state.fetchHistories).toHaveBeenCalledWith(ids, 24)
    expect(el.querySelector('.quiet')!.textContent).toBe('All quiet')
    expect([...el.querySelectorAll('.lately .name')].map((b) => b.textContent)).toEqual(['Back Door', 'Back Door'])
    expect([...el.querySelectorAll('.lately .st')].map((b) => b.textContent!.split(',')[0])).toEqual(['Closed', 'Open'])
    app!.unmount(); app = undefined
    const all = await mount(card(10))
    expect([...all.querySelectorAll('.lately .name')].map((b) => b.textContent)).toEqual(['Back Door', 'Back Door', 'Front Door', 'Front Door'])
  })

  it('shows only what is happening when something is, and just the empty text without recent', async () => {
    state.entities = { 'binary_sensor.front': ent('binary_sensor.front', 'on', 1, 'Front Door'), 'binary_sensor.back': ent('binary_sensor.back', 'off', 3, 'Back Door') }
    state.fetchHistories.mockResolvedValue({})
    let el = await mount(card(4))
    expect([...el.querySelectorAll('.name')].map((b) => b.textContent)).toEqual(['Front Door'])
    expect(el.querySelector('.lately')).toBeNull()
    app!.unmount(); app = undefined
    state.entities['binary_sensor.front'] = ent('binary_sensor.front', 'off', 1, 'Front Door')
    el = await mount(card())
    expect(el.querySelector('.empty')!.textContent).toBe('All quiet')
    expect(el.querySelector('.lately')).toBeNull()
  })
})
