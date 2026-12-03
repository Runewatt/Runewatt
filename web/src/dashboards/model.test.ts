import { describe, expect, it } from 'vitest'
import type { HassEntities, HassEntity } from '@/ha/types'
import { cardEntities, dashboardActions, generateHome, parseTemplate, renderTemplate, validateDashboard, validIconName } from './model'
import type { Dashboard } from './types'

const ent = (id: string, state: string, attributes: Record<string, unknown> = {}): HassEntity => ({
  entity_id: id,
  state,
  attributes,
  last_changed: '',
  last_updated: '',
  context: { id: 'x', parent_id: null, user_id: null },
})

const base = (): Dashboard => ({
  format: 1,
  id: 'home',
  title: 'Home',
  sections: [
    {
      id: 'living',
      title: 'Living room',
      cards: [
        { id: 'c1', type: 'tile', entity: 'light.ceiling' },
        { id: 'c2', type: 'value-text', w: 2, options: { template: 'It is {{ state(sensor.temp) | round(1) }}° in {{ name(sensor.temp) | lower }}' } },
        { id: 'c3', type: 'button-row', actions: [{ label: 'All off', service: 'light.turn_off', target: { entity_id: ['light.ceiling'] } }] },
      ],
    },
  ],
})

describe('dashboard validation (mirrors the Rust rules)', () => {
  it('accepts a valid dashboard', () => {
    expect(validateDashboard(base()).ok).toBe(true)
    expect(dashboardActions(base())).toEqual([{ service: 'light.turn_off', sensitive: false }])
  })
  const cases: [string, (d: Dashboard) => void][] = [
    ['unknown card type', (d) => ((d.sections[0]!.cards[0] as { type: string }).type = 'iframe')],
    ['bad entity id', (d) => (d.sections[0]!.cards[0]!.entity = 'not an id')],
    ['jinja attribute access', (d) => (d.sections[0]!.cards[1]!.options!.template = '{{ states.sensor.temp }}')],
    ['unknown filter', (d) => (d.sections[0]!.cards[1]!.options!.template = '{{ state(sensor.temp) | safe }}')],
    ['statements', (d) => (d.sections[0]!.cards[1]!.options!.template = '{% for x in y %}')],
    ['unconfirmed unlock', (d) => (d.sections[0]!.cards[2]!.actions![0]!.service = 'lock.unlock')],
    ['area target', (d) => ((d.sections[0]!.cards[2]!.actions![0] as unknown as { target: unknown }).target = { area_id: ['kitchen'] })],
    ['all target', (d) => ((d.sections[0]!.cards[2]!.actions![0] as unknown as { target: unknown }).target = { entity_id: 'all' })],
    ['wide card', (d) => (d.sections[0]!.cards[0]!.w = 13)],
    ['url theme', (d) => (d.theme = 'https://evil.example/theme.json')],
    ['extra key', (d) => ((d.sections[0]!.cards[0] as unknown as Record<string, string>).html = '<script>')],
  ]
  for (const [name, mutate] of cases) {
    it(`rejects: ${name}`, () => {
      const d = base()
      mutate(d)
      expect(validateDashboard(d).ok).toBe(false)
    })
  }
  it('accepts a confirmed sensitive action', () => {
    const d = base()
    d.sections[0]!.cards[2]!.actions = [{ label: 'Unlock', service: 'lock.unlock', target: { entity_id: ['lock.front_door'] }, confirm: true }]
    expect(validateDashboard(d).ok).toBe(true)
    expect(dashboardActions(d)[0]).toEqual({ service: 'lock.unlock', sensitive: true })
  })
})

describe('templates', () => {
  const entities: HassEntities = {
    'sensor.temp': ent('sensor.temp', '21.456', { friendly_name: 'Living Room Temperature' }),
    'light.a': ent('light.a', 'on', { brightness: 128 }),
  }
  it('renders state, name, attributes and filters as plain text', () => {
    expect(renderTemplate('It is {{ state(sensor.temp) | round(1) }}° in the {{ name(sensor.temp) | lower }}.', entities)).toBe(
      'It is 21.5° in the living room temperature.',
    )
    expect(renderTemplate('{{ attr(light.a, brightness) }} / {{ state(light.a) | upper }}', entities)).toBe('128 / ON')
    expect(renderTemplate('{{ state(sensor.missing) }}', entities)).toBe('—')
    // Markup is just text: the card renders it with a text node.
    expect(renderTemplate('<b>{{ state(light.a) }}</b>', entities)).toBe('<b>on</b>')
  })
  it('rejects anything outside the subset', () => {
    for (const bad of ['{{ }}', '{{ state(x) }}', '}} oops', '{{ state(light.a) | round(9) }}', '{{ {{ }} }}', '{{ state(light.a).attributes }}'])
      expect(() => parseTemplate(bad)).toThrow()
  })
  it('collects referenced entities', () => {
    expect(cardEntities(base().sections[0]!.cards[1]!)).toEqual(['sensor.temp'])
  })
})

describe('generated home', () => {
  it('makes one section per area with wide climate and media tiles', () => {
    const living = [ent('light.lamp', 'on'), ent('climate.living', 'heat'), ent('media_player.tv', 'off'), ent('scene.night', 'x')]
    const d = generateHome({ areas: [{ area_id: 'living', name: 'Living room' }], groups: new Map([['living', living]]), ungrouped: [ent('sensor.power', '100')] })
    expect(d.generated).toBe(true)
    expect(d.sections.map((s) => s.title)).toEqual(['Living room', 'Whole home'])
    const cards = d.sections[0]!.cards
    expect(cards.map((c) => c.entity)).toEqual(['climate.living', 'media_player.tv', 'light.lamp'])
    expect(cards[0]!.w).toBe(2)
    const { generated, ...rest } = d
    void generated
    expect(validateDashboard(rest).ok).toBe(true)
  })
  it('puts cameras first, in a big picture card', () => {
    const d = generateHome({ areas: [], groups: new Map(), ungrouped: [ent('light.lamp', 'on'), ent('camera.porch', 'idle')] })
    const cam = d.sections.flatMap((s) => s.cards).find((c) => c.entity === 'camera.porch')!
    expect(d.sections[0]!.title).toBe('Cameras')
    expect(cam).toMatchObject({ type: 'image', w: 2, h: 2 })
    const { generated, ...rest } = d
    void generated
    expect(validateDashboard(rest).ok).toBe(true)
  })
  it('accepts camera_view auto or live on a camera picture card', () => {
    const doc = (camera_view: unknown) => ({ format: 1, id: 'p', title: 'P', sections: [{ id: 's', cards: [{ id: 'c', type: 'image', entity: 'camera.porch', options: { camera_view } }] }] })
    expect(validateDashboard(doc('live')).ok).toBe(true)
    expect(validateDashboard(doc('auto')).ok).toBe(true)
    expect(validateDashboard(doc('hls')).ok).toBe(false)
  })
})

it('accepts namespaced icons without accepting URLs or extra separators', () => {
  for (const name of ['home', 'mdi:account-multiple-check-outline', 'rune:home', 'garden:leaf']) expect(validIconName(name)).toBe(true)
  for (const name of ['https://example.com/icon.svg', 'mdi:foo:bar', '<svg>', '']) expect(validIconName(name)).toBe(false)
})
