import { afterEach, describe, expect, it, vi } from 'vitest'
import { createApp, h, nextTick, reactive, type App } from 'vue'
import { createPinia, setActivePinia } from 'pinia'
import type { HassEntities } from '@/ha/types'
// The section reads entity names from the store: a stand-in here.
const fakeHass = reactive({ entities: {} as HassEntities, mode: 'normal' })
vi.mock('@/stores/hass', () => ({ useHass: () => fakeHass }))
import { useDashboards } from './store'
import DashSection from './DashSection.vue'
import type { Dashboard } from './types'

const dash = (): Dashboard => ({
  format: 1,
  id: 'test',
  title: 'Test',
  sections: [
    {
      id: 'a',
      title: 'Kitchen',
      columns: 6,
      cards: [
        { id: 'c1', type: 'markdown', title: 'Notes', options: { text: 'hi' } },
        { id: 'c2', type: 'markdown', title: 'List', options: { text: 'milk' } },
      ],
    },
    { id: 'b', title: 'Hall', columns: 6, cards: [] },
  ],
})

describe('moving a card from the keyboard', () => {
  let mounted: App | null = null
  afterEach(() => {
    mounted?.unmount()
    mounted = null
    document.body.innerHTML = ''
  })

  async function mount() {
    const el = document.createElement('div')
    document.body.appendChild(el)
    const pinia = createPinia()
    setActivePinia(pinia)
    const store = useDashboards()
    store.stored = dash()
    store.beginEdit()
    mounted = createApp({
      render: () => store.current!.sections.map((section, index) => h(DashSection, { key: section.id, section, compiled: null, theme: null, editing: true, index, total: 2 })),
    }).use(pinia)
    mounted.mount(el)
    await nextTick()
    return { el, store }
  }
  const grip = (id: string) => document.querySelector<HTMLButtonElement>(`[data-card-id="${id}"] .grip`)!
  const press = async (b: HTMLElement, key: string) => {
    b.dispatchEvent(new KeyboardEvent('keydown', { key, bubbles: true, cancelable: true }))
    await nextTick()
    await nextTick()
  }
  const said = () => document.getElementById('announcer')?.textContent

  it('moves with the arrow keys, says where to, and keeps the grip focused', async () => {
    const { store } = await mount()
    expect(grip('c1').getAttribute('title')).toBe('Drag to move, or use the arrow keys')
    grip('c1').focus()
    await press(grip('c1'), 'ArrowRight')
    expect(store.draft!.sections[0]!.cards.map((c) => c.id)).toEqual(['c2', 'c1'])
    expect(said()).toBe('Notes: 2 of 2 in Kitchen')
    expect(document.activeElement).toBe(grip('c1'))
    // On into the next section, a new card on screen: focus follows it there.
    await press(grip('c1'), 'ArrowDown')
    expect(store.draft!.sections[1]!.cards.map((c) => c.id)).toEqual(['c1'])
    expect(said()).toBe('Notes: 1 of 1 in Hall')
    expect(document.activeElement).toBe(grip('c1'))
  })

  it('goes to either end with Home and End, and leaves other keys alone', async () => {
    const { store } = await mount()
    await press(grip('c2'), 'Home')
    expect(store.draft!.sections[0]!.cards.map((c) => c.id)).toEqual(['c2', 'c1'])
    expect(said()).toBe('List: 1 of 2 in Kitchen')
    await press(grip('c2'), 'Enter')
    await press(grip('c2'), 'ArrowLeft')
    expect(store.draft!.sections[0]!.cards.map((c) => c.id)).toEqual(['c2', 'c1'])
  })
})
