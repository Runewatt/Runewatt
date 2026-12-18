import { afterEach, describe, expect, it, vi } from 'vitest'
import { createApp, nextTick, reactive, type App } from 'vue'
import { createPinia } from 'pinia'
import type { HassEntity } from '@/ha/types'
import type { HouseSummary } from './types'

const ent = (entity_id: string, state: string, attributes: Record<string, unknown> = {}): HassEntity =>
  ({ entity_id, state, attributes, last_changed: '', last_updated: '', context: { id: '', parent_id: null, user_id: null } }) as HassEntity
const list = [
  ent('light.kitchen', 'on', { friendly_name: 'Kitchen light' }),
  ent('light.porch', 'on', { friendly_name: 'Porch light' }),
  ent('climate.hall', 'heat', { friendly_name: 'Hall', current_temperature: 70 }),
  ent('sensor.bedroom_temperature', '66', { friendly_name: 'Bedroom', device_class: 'temperature' }),
  ent('weather.home', 'sunny', { friendly_name: 'Home', temperature: 41 }),
  ent('binary_sensor.front_door', 'on', { friendly_name: 'Front door', device_class: 'door' }),
  ent('lock.back_door', 'unlocked', { friendly_name: 'Back door' }),
  ent('scene.movie', 'scening', { friendly_name: 'Movie night' }),
]
const fakeHass = reactive({
  entityList: list,
  entities: Object.fromEntries(list.map((e) => [e.entity_id, e])),
  hiddenEntities: new Set<string>(),
  entityDevice: {} as Record<string, string>,
  config: { location_name: 'Home', unit_system: { temperature: '°F' } },
  areaName: () => '',
  pending: () => false,
  callService: () => Promise.resolve(),
})
vi.mock('@/stores/hass', () => ({ useHass: () => fakeHass }))
import HomeHero from './HomeHero.vue'

describe('the house summary headline', () => {
  let mounted: App | null = null
  afterEach(() => {
    mounted?.unmount()
    mounted = null
    document.body.innerHTML = ''
  })
  async function mount(options?: HouseSummary) {
    const el = document.createElement('div')
    document.body.appendChild(el)
    mounted = createApp(HomeHero, { options }).use(createPinia())
    mounted.mount(el)
    await nextTick()
    return el
  }

  it('says everything with no settings', async () => {
    const el = await mount()
    const text = el.querySelector('.summary')!.textContent!
    expect(text).toContain('2 lights')
    expect(text).toMatch(/\b70(\.0)?°/)
    expect(text).toMatch(/\b41(\.0)?°/)
    expect(text.toLowerCase()).toContain('front door')
    expect(text.toLowerCase()).toContain('back door')
    expect(el.querySelector('.scenes')).not.toBeNull()
  })

  it('says only the parts it is given, leaves out what it ignores and reads the named temperatures', async () => {
    const el = await mount({ parts: ['lights', 'temperature'], ignore: ['light.porch'], inside: 'sensor.bedroom_temperature' })
    const text = el.querySelector('.summary')!.textContent!
    expect(text).toContain('1 light')
    expect(text).not.toContain('2 lights')
    expect(text).toMatch(/\b66(\.0)?°/)
    expect(text).not.toMatch(/\b70(\.0)?°/)
    expect(text.toLowerCase()).not.toContain('front door')
    expect(text.toLowerCase()).not.toContain('back door')
    expect(el.querySelector('.scenes')).toBeNull()
  })
})
