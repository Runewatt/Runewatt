import { afterEach, describe, expect, it, vi } from 'vitest'
import { createApp, h, nextTick, reactive, type App } from 'vue'
import type { Card } from '../types'
import type { HassEntity } from '@/ha/types'
import PeopleCard from './PeopleCard.vue'

const ui = vi.hoisted(() => ({ openEntity: vi.fn() }))
const state = vi.hoisted(() => ({ mode: 'live' as string, entities: {} as Record<string, HassEntity> }))
vi.mock('@/stores/hass', () => ({ useHass: () => state }))
vi.mock('@/stores/ui', () => ({ useUi: () => ui }))

let app: App | undefined
afterEach(() => {
  app?.unmount()
  app = undefined
  document.body.innerHTML = ''
  vi.clearAllMocks()
})

const ago = (min: number) => new Date(Date.now() - min * 60_000).toISOString()
const ent = (entity_id: string, s: string, attributes: Record<string, unknown> = {}): HassEntity => ({
  entity_id,
  state: s,
  attributes,
  last_changed: ago(120),
  last_updated: '',
  context: { id: '', parent_id: null, user_id: null },
})

function mount(entities: string[]) {
  const card = reactive<Card>({ id: 'p', type: 'people', entities })
  const el = document.createElement('div')
  document.body.append(el)
  app = createApp({ render: () => h(PeopleCard, { card }) })
  app.mount(el)
  return el
}

describe('PeopleCard', () => {
  it('shows who is home, who is out and where, with initials and a count', async () => {
    state.mode = 'live'
    state.entities = {
      'person.alex_kim': ent('person.alex_kim', 'home', { friendly_name: 'Alex Kim' }),
      'person.sam': ent('person.sam', 'work', { friendly_name: 'Sam' }),
      'person.jo': ent('person.jo', 'not_home', { friendly_name: 'Jo' }),
      'zone.work': ent('zone.work', '1', { friendly_name: 'Work' }),
    }
    const el = mount(['person.alex_kim', 'person.sam', 'person.jo', 'person.gone'])
    await nextTick()
    const who = [...el.querySelectorAll('.who')]
    expect(who.map((w) => w.querySelector('.face')!.textContent!.trim())).toEqual(['AK', 'S', 'J', '?'])
    expect(who[0]!.classList.contains('home')).toBe(true)
    expect(who[1]!.querySelector('.st')!.textContent).toContain('Work')
    expect(who[2]!.classList.contains('away')).toBe(true)
    expect(who[3]!.classList.contains('missing')).toBe(true)
    expect(el.querySelector('.count')!.textContent).toContain('1')
    ;(who[1] as HTMLElement).click()
    expect(ui.openEntity).toHaveBeenCalledWith('person.sam')
  })

  it('loads pictures only from this server, and opens no history on a share link', async () => {
    state.mode = 'share'
    state.entities = {
      'person.a': ent('person.a', 'home', { friendly_name: 'A', entity_picture: '/api/image/serve/a/512x512' }),
      'person.b': ent('person.b', 'home', { friendly_name: 'B', entity_picture: 'https://tracker.example/pixel.png' }),
      'person.c': ent('person.c', 'home', { friendly_name: 'C', entity_picture: '//elsewhere.example/x.png' }),
    }
    const el = mount(['person.a', 'person.b', 'person.c'])
    await nextTick()
    const imgs = [...el.querySelectorAll('img')]
    expect(imgs.map((i) => i.getAttribute('src'))).toEqual(['/api/image/serve/a/512x512'])
    expect(el.querySelectorAll('button')).toHaveLength(0)
    ;(el.querySelector('.who') as HTMLElement).click()
    expect(ui.openEntity).not.toHaveBeenCalled()
  })
})
