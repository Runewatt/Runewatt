import { afterEach, describe, expect, it, vi } from 'vitest'
import { createApp, nextTick, reactive, type App } from 'vue'
import { createPinia, setActivePinia } from 'pinia'
import type { HassEntities, HassEntity } from '@/ha/types'
// The card reads the store's entities, which only a connection fills: a stand-in here.
const fakeHass = reactive({ entities: {} as HassEntities, config: null as null | { unit_system: { length: string } } })
vi.mock('@/stores/hass', () => ({ useHass: () => fakeHass }))
import { useUi } from '@/stores/ui'
import MapCard from './cards/MapCard.vue'
import { FAR_M, PAD_PX, distanceM, formatDistance, initials, layout, placesOf, scaleBar } from './map'
import { validateDashboard } from './model'

const ent = (entity_id: string, state: string, attributes: Record<string, unknown> = {}): HassEntity =>
  ({ entity_id, state, attributes, last_changed: '', last_updated: '', context: { id: '', parent_id: null, user_id: null } }) as HassEntity
const house = (...es: HassEntity[]): HassEntities => Object.fromEntries(es.map((e) => [e.entity_id, e]))

const HOME = { latitude: 45.5, longitude: -73.57 }
const home = ent('zone.home', '1', { friendly_name: 'Home', ...HOME, radius: 100 })
const work = ent('zone.work', '0', { friendly_name: 'Work', latitude: 45.5048, longitude: -73.5772, radius: 150 })
const sam = ent('person.sam', 'not_home', { friendly_name: 'Sam Rivera', latitude: 45.5023, longitude: -73.5598, gps_accuracy: 25 })
const alex = ent('person.alex', 'Work', { friendly_name: 'Alex' })
const jordan = ent('person.jordan', 'not_home', { friendly_name: 'Jordan' })
const far = ent('device_tracker.van', 'not_home', { friendly_name: 'Van', latitude: 43.65, longitude: -79.38 })

describe('what goes on the map', () => {
  it('places zones, people with coordinates, and people in a zone without any', () => {
    const { zones, markers, unplaced } = placesOf(['zone.home', 'zone.work', 'person.sam', 'person.alex', 'person.jordan', 'light.nope'], house(home, work, sam, alex, jordan))
    expect(zones.map((z) => [z.id, z.radius, z.home])).toEqual([['zone.home', 100, true], ['zone.work', 150, false]])
    expect(markers.find((m) => m.id === 'person.sam')).toMatchObject({ kind: 'person', accuracy: 25, inZone: false, where: 'Away' })
    // Alex's state names the Work zone: they're shown there.
    expect(markers.find((m) => m.id === 'person.alex')).toMatchObject({ lat: 45.5048, lon: -73.5772, inZone: true })
    // Jordan is away with no location: listed, not drawn.
    expect(unplaced).toEqual([{ id: 'person.jordan', name: 'Jordan', where: 'Away' }])
  })

  it('takes only pictures the home serves', () => {
    const a = ent('person.a', 'home', { friendly_name: 'A', ...HOME, entity_picture: '/api/image/serve/a/512x512' })
    const b = ent('person.b', 'home', { friendly_name: 'B', ...HOME, entity_picture: 'https://tracker.example/b.png' })
    const { markers } = placesOf(['person.a', 'person.b'], house(a, b))
    expect(markers.map((m) => m.picture)).toEqual(['/api/image/serve/a/512x512', undefined])
  })

  it('reads a path that leads to another site as no picture', () => {
    const odd = ['//tracker.example/a.png', '/\\tracker.example/a.png', '/\t/tracker.example/a.png']
    const people = odd.map((p, i) => ent(`person.p${i}`, 'home', { friendly_name: `P${i}`, ...HOME, entity_picture: p }))
    const { markers } = placesOf(people.map((e) => e.entity_id), house(...people))
    expect(markers.map((m) => m.picture)).toEqual([undefined, undefined, undefined])
  })
})

describe('the layout', () => {
  const { zones, markers } = placesOf(['zone.home', 'zone.work', 'person.sam', 'device_tracker.van'], house(home, work, sam, far))
  const view = layout(zones, markers, 400, 300)!

  it('fits every zone and everyone nearby inside the box', () => {
    for (const z of view.zones) {
      expect(z.x - z.r).toBeGreaterThanOrEqual(PAD_PX - 0.5)
      expect(z.x + z.r).toBeLessThanOrEqual(400 - PAD_PX + 0.5)
      expect(z.y - z.r).toBeGreaterThanOrEqual(PAD_PX - 0.5)
      expect(z.y + z.r).toBeLessThanOrEqual(300 - PAD_PX + 0.5)
    }
    expect(view.markers.map((m) => m.item.id)).toEqual(['person.sam'])
    // North is up and east is right: work is northwest of home, Sam east of it.
    const [h, w] = view.zones
    expect(w!.x).toBeLessThan(h!.x)
    expect(w!.y).toBeLessThan(h!.y)
    expect(view.markers[0]!.x).toBeGreaterThan(h!.x)
  })

  it('keeps to scale: pixels apart match meters apart', () => {
    const [h, w] = view.zones
    const px = Math.hypot(w!.x - h!.x, w!.y - h!.y)
    const m = distanceM({ lat: 45.5, lon: -73.57 }, { lat: 45.5048, lon: -73.5772 })
    expect(Math.abs(px * view.scale - m) / m).toBeLessThan(0.01)
  })

  it('puts someone far away at the edge, toward them, with how far', () => {
    expect(distanceM({ lat: 45.5, lon: -73.57 }, { lat: 43.65, lon: -79.38 })).toBeGreaterThan(FAR_M)
    expect(view.far).toHaveLength(1)
    const f = view.far[0]!
    expect(f.away).toMatch(/^5\d\d km west$/)
    expect(f.x).toBeCloseTo(PAD_PX, 0)
  })

  it('fans out markers on top of each other', () => {
    const a = ent('person.a', 'home', { friendly_name: 'A', ...HOME })
    const b = ent('person.b', 'home', { friendly_name: 'B', ...HOME })
    const p = placesOf(['zone.home', 'person.a', 'person.b'], house(home, a, b))
    const v = layout(p.zones, p.markers, 300, 200)!
    const [m1, m2] = v.markers
    expect(Math.hypot(m1!.x - m2!.x, m1!.y - m2!.y)).toBeGreaterThanOrEqual(25)
  })

  it('has nothing to draw without locations', () => {
    expect(layout([], [], 300, 200)).toBeNull()
  })

})

describe('words and numbers', () => {
  it('says distances in the home’s units', () => {
    expect(formatDistance(240, false)).toBe('240 m')
    expect(formatDistance(1234, false)).toBe('1.2 km')
    expect(formatDistance(523_000, false)).toBe('523 km')
    expect(formatDistance(100, true)).toBe('330 ft')
    expect(formatDistance(3218.7, true)).toBe('2 mi')
  })
  it('picks a round scale', () => {
    expect(scaleBar(730, false)).toEqual({ m: 500, label: '500 m' })
    expect(scaleBar(2600, false)).toEqual({ m: 2000, label: '2 km' })
    expect(scaleBar(400, true).label).toBe('1000 ft')
    expect(scaleBar(9000, true)).toEqual({ m: 5 * 1609.344, label: '5 mi' })
  })
  it('initials', () => {
    expect(initials('Sam Rivera')).toBe('SR')
    expect(initials('alex')).toBe('A')
    expect(initials('  ')).toBe('?')
  })
})

describe('the map card', () => {
  let mounted: App | null = null
  afterEach(() => {
    mounted?.unmount()
    mounted = null
    document.body.innerHTML = ''
  })

  async function mount(entities: string[], states: HassEntities) {
    const el = document.createElement('div')
    document.body.appendChild(el)
    const pinia = createPinia()
    setActivePinia(pinia)
    fakeHass.entities = states
    mounted = createApp(MapCard, { card: { id: 'm', type: 'map', title: 'Where everyone is', entities } }).use(pinia)
    mounted.mount(el)
    await nextTick()
    return el
  }

  it('draws zones and markers, and a marker opens its details', async () => {
    const el = await mount(['zone.home', 'zone.work', 'person.sam', 'person.alex', 'person.jordan'], house(home, work, sam, alex, jordan))
    expect([...el.querySelectorAll('.zone text')].map((t) => t.textContent)).toEqual(['Home', 'Work'])
    const marker = el.querySelector<HTMLButtonElement>('[data-marker="person.sam"]')!
    expect(marker.getAttribute('aria-label')).toBe('Sam Rivera: Away, to within 30 m')
    expect(marker.textContent).toContain('SR')
    expect(el.querySelector('[data-marker="person.alex"]')!.getAttribute('aria-label')).toBe('Alex: Work, no exact location')
    expect(el.querySelector('[data-testid="map-unplaced"]')!.textContent).toBe('Jordan: Away')
    marker.click()
    expect(useUi().drawerEntity).toBe('person.sam')
  })

  it('says when nothing has a location', async () => {
    const el = await mount(['person.jordan'], house(jordan))
    expect(el.querySelector('[data-testid="map-empty"]')).not.toBeNull()
  })

  it('is checked the same way as on the server', () => {
    const dash = (entities: string[]) => ({ format: 1, id: 'p', title: 'P', sections: [{ id: 's', cards: [{ id: 'm', type: 'map', entities }] }] })
    expect(validateDashboard(dash(['person.sam', 'zone.home'])).ok).toBe(true)
    const bad = validateDashboard(dash(['light.kitchen']))
    expect(bad.ok ? '' : bad.errors.join(' ')).toMatch(/a map card can't show a light entity/)
  })
})
