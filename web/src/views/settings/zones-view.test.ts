import { afterEach, describe, expect, it, vi } from 'vitest'
import { createApp, nextTick, type App } from 'vue'
import { createPinia } from 'pinia'
import { createRouter, createMemoryHistory } from 'vue-router'
import ZonesView from './ZonesView.vue'
import { useHass } from '@/stores/hass'
import type { HassEntity } from '@/ha/types'
import { clampRadius, fields, fitScale, peopleWithLocation, problem, project, radiusAt, radiusKey, type ZoneDraft } from '@/utils/zones'

let app: App | null = null
afterEach(() => {
  app?.unmount()
  app = null
  document.body.innerHTML = ''
  vi.unstubAllGlobals()
})
const settle = async () => {
  for (let i = 0; i < 6; i++) await nextTick()
}
const entity = (entity_id: string, state: string, attributes: Record<string, unknown>): HassEntity =>
  ({ entity_id, state, attributes, last_changed: '', last_updated: '', context: { id: '', parent_id: null, user_id: null } }) as HassEntity
const draft = (over: Partial<ZoneDraft> = {}): ZoneDraft => ({ name: 'Work', icon: '', latitude: '52.1', longitude: '4.3', radius: 150, passive: false, ...over })

describe('zone drafts', () => {
  it('checks what the server checks', () => {
    expect(problem(draft(), [])).toBeNull()
    expect(problem(draft({ name: '  ' }), [])).toBe('name')
    expect(problem(draft({ name: 'x'.repeat(65) }), [])).toBe('name')
    expect(problem(draft({ name: 'Home' }), [])).toBe('name_reserved')
    expect(problem(draft({ name: 'work' }), ['Work'])).toBe('name_taken')
    expect(problem(draft({ latitude: '' }), [])).toBe('latitude')
    expect(problem(draft({ latitude: '91' }), [])).toBe('latitude')
    expect(problem(draft({ longitude: 'east' }), [])).toBe('longitude')
    expect(problem(draft({ radius: 0 }), [])).toBe('radius')
    expect(problem(draft({ radius: 100_001 }), [])).toBe('radius')
  })
  it('sends numbers, a trimmed name and no empty icon', () => {
    expect(fields(draft({ name: ' Work ', radius: 150.4 }))).toEqual({ name: 'Work', icon: null, latitude: 52.1, longitude: 4.3, radius: 150, passive: false })
  })
})

describe('the zone sketch', () => {
  it('projects north up and east right, to scale', () => {
    const c = { lat: 52, lon: 4 }
    const n = project(c, { lat: 52.001, lon: 4 }, 1)
    expect(n.x).toBeCloseTo(0)
    expect(n.y).toBeCloseTo(-110.574, 2)
    const e = project(c, { lat: 52, lon: 4.001 }, 2)
    expect(e.x).toBeGreaterThan(30)
    expect(e.y).toBeCloseTo(0)
  })
  it('turns a drag and keys into a radius within bounds', () => {
    expect(radiusAt(30, 40, 2)).toBe(100)
    expect(radiusAt(0, 0, 2)).toBe(1)
    expect(radiusAt(1e9, 0, 1)).toBe(100_000)
    expect(radiusKey('ArrowRight', 100)).toBe(110)
    expect(radiusKey('ArrowLeft', 100)).toBe(90)
    expect(radiusKey('PageUp', 100)).toBe(200)
    expect(radiusKey('End', 100)).toBe(100_000)
    expect(radiusKey('a', 100)).toBeNull()
    expect(clampRadius(Number.NaN)).toBe(100)
    // The circle fills a bit over half of the sketch's half-width.
    expect(100 / fitScale(100, 160)).toBeCloseTo(88)
  })
  it('lists people with coordinates of their own', () => {
    const list = peopleWithLocation({
      'person.bo': entity('person.bo', 'not_home', { friendly_name: 'Bo', latitude: 52.2, longitude: 4.4 }),
      'person.al': entity('person.al', 'home', { friendly_name: 'Al' }),
      'person.cy': entity('person.cy', 'not_home', { friendly_name: 'Cy', latitude: '52.3', longitude: '4.5' }),
    })
    expect(list.map((p) => [p.name, p.lat])).toEqual([['Bo', 52.2], ['Cy', 52.3]])
  })
})

const wait = (ms: number) => new Promise((r) => setTimeout(r, ms))
async function until(cond: () => boolean, ms = 10_000) {
  const end = Date.now() + ms
  while (!cond()) {
    if (Date.now() > end) throw new Error('timed out')
    await wait(20)
  }
}
async function mount(): Promise<HTMLElement> {
  const el = document.createElement('div')
  document.body.appendChild(el)
  const router = createRouter({ history: createMemoryHistory(), routes: [{ path: '/:any(.*)*', component: { template: '<div />' } }] })
  app = createApp(ZonesView).use(createPinia()).use(router)
  await useHass().connectDemo()
  app.mount(el)
  await until(() => !!el.querySelector('[data-zone=home]') && !!el.querySelector('[data-testid=zone-add]'))
  await settle()
  return el
}
function fill(el: HTMLElement, sel: string, value: string, event = 'input') {
  const input = el.querySelector(sel) as HTMLInputElement | HTMLSelectElement
  input.value = value
  input.dispatchEvent(new Event(event))
}

describe('the zones page', () => {
  it('lists zones, takes a person\'s location and saves a new zone', async () => {
    const el = await mount()
    await until(() => !!el.querySelector('[data-zone=work]'))
    expect(el.querySelector('[data-zone=home]')!.textContent).toContain('1 person here')
    expect(el.querySelector('[data-zone=work]')!.textContent).toContain('0 people here')

    ;(el.querySelector('[data-testid=zone-add]') as HTMLButtonElement).click()
    await settle()
    fill(el, '[data-testid=zone-name]', 'Gym')
    fill(el, '[data-testid=zone-use-person]', 'person.alex', 'change')
    await settle()
    expect((el.querySelector('[data-testid=zone-lat]') as HTMLInputElement).value).toBe('45.50021')
    expect((el.querySelector('[data-testid=zone-lon]') as HTMLInputElement).value).toBe('-73.57034')

    // The handle is a slider: keys change the radius.
    const handle = el.querySelector('[data-testid=zone-handle]')!
    expect(handle.getAttribute('aria-valuenow')).toBe('100')
    handle.dispatchEvent(new KeyboardEvent('keydown', { key: 'PageUp', bubbles: true }))
    await settle()
    expect(handle.getAttribute('aria-valuenow')).toBe('200')

    ;(el.querySelector('[data-testid=zone-save]') as HTMLButtonElement).click()
    await until(() => !el.querySelector('[data-testid=zone-editor]'))
    const hass = useHass()
    await until(() => hass.entities['zone.gym']?.attributes.radius === 200)
    expect(hass.entities['zone.gym']!.attributes.latitude).toBe(45.50021)
    await until(() => [...el.querySelectorAll('[data-zone]')].some((li) => li.textContent?.includes('Gym')))
  })

  it('renames and deletes a zone', async () => {
    vi.stubGlobal('confirm', () => true)
    const el = await mount()
    await until(() => !!el.querySelector('[data-zone=work]'))
    ;(el.querySelector('[data-zone=work] [data-testid=zone-edit]') as HTMLButtonElement).click()
    await settle()
    expect((el.querySelector('[data-testid=zone-lat]') as HTMLInputElement).value).toBe('45.5048')
    fill(el, '[data-testid=zone-name]', 'Office')
    ;(el.querySelector('[data-testid=zone-save]') as HTMLButtonElement).click()
    const hass = useHass()
    await until(() => hass.entities['zone.work']?.attributes.friendly_name === 'Office')
    await until(() => el.querySelector('[data-zone=work]')!.textContent!.includes('Office'))
    ;(el.querySelector('[data-zone=work] [data-testid=zone-delete]') as HTMLButtonElement).click()
    await until(() => !el.querySelector('[data-zone=work]'))
    expect(hass.entities['zone.work']).toBeUndefined()
  })

  it('names the problem instead of saving a bad zone', async () => {
    const el = await mount()
    ;(el.querySelector('[data-testid=zone-add]') as HTMLButtonElement).click()
    await settle()
    fill(el, '[data-testid=zone-name]', 'not_home')
    ;(el.querySelector('[data-testid=zone-save]') as HTMLButtonElement).click()
    await settle()
    expect(el.querySelector('[data-testid=zone-problem]')!.textContent).toMatch(/home/i)
    expect(useHass().entities['zone.not_home']).toBeUndefined()
  })
})
