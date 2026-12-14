import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { computed, createApp, h, nextTick, reactive, type App } from 'vue'
import type { Card, Dashboard } from '../types'
import { validateDashboard } from '../model'
import { ACTION_LAYOUT, themeActionLayout } from '../actionLayout'
import ButtonRowCard from './ButtonRowCard.vue'

const state = vi.hoisted(() => ({ callService: vi.fn(), push: vi.fn() }))
vi.mock('@/stores/hass', () => ({ useHass: () => state }))
vi.mock('@/stores/toasts', () => ({ useToasts: () => state }))
vi.mock('@/components/Icon.vue', () => ({ default: { render: () => null } }))
vi.mock('../ConfirmActionSheet.vue', () => ({ default: { render: () => null } }))

let app: App | undefined
beforeEach(() => { vi.clearAllMocks(); state.callService.mockResolvedValue(null) })
afterEach(() => { app?.unmount(); app = undefined; document.body.innerHTML = '' })

const card = (options?: Card['options']): Card => ({
  id: 'scenes', type: 'button-row', w: 6, h: 1, options,
  actions: [
    { label: 'Morning', subtitle: 'Soft light to wake up to', icon: 'sun', service: 'scene.turn_on', target: { entity_id: ['scene.morning'] } },
    { label: 'Night', icon: 'moon', service: 'scene.turn_on', target: { entity_id: ['scene.night'] } },
  ],
})
async function mount(c: Card, themeDefault?: 'chips' | 'tiles') {
  const el = document.createElement('div'); document.body.appendChild(el)
  const props = reactive({ card: c })
  app = createApp({ render: () => h(ButtonRowCard, props) })
  if (themeDefault) app.provide(ACTION_LAYOUT, computed(() => themeDefault))
  app.mount(el); await nextTick()
  return el
}

describe('button-row tiles', () => {
  it('draws chips by default and hides subtitles', async () => {
    const el = await mount(card())
    expect(el.querySelectorAll('.row .act')).toHaveLength(2)
    expect(el.querySelector('.grid')).toBeNull()
    expect(el.textContent).not.toContain('Soft light')
  })

  it('draws big tiles with the subtitle as plain text', async () => {
    const c = card({ layout: 'tiles' })
    c.actions![0]!.subtitle = '<img src=x onerror=alert(1)>'
    const el = await mount(c)
    const tiles = el.querySelectorAll('.grid .big')
    expect(tiles).toHaveLength(2)
    expect(tiles[0]!.querySelector('strong')!.textContent).toBe('Morning')
    expect(tiles[0]!.querySelector('small')!.textContent).toBe('<img src=x onerror=alert(1)>')
    expect(el.querySelector('img')).toBeNull()
    expect(tiles[1]!.querySelector('small')).toBeNull()
    ;(tiles[0] as HTMLButtonElement).click(); await nextTick()
    expect(state.callService).toHaveBeenCalledWith('scene', 'turn_on', undefined, { entity_id: ['scene.morning'] })
  })

  it('follows the theme unless the card picks', async () => {
    expect((await mount(card(), 'tiles')).querySelector('.grid')).not.toBeNull()
    app!.unmount(); app = undefined
    expect((await mount(card({ layout: 'chips' }), 'tiles')).querySelector('.grid')).toBeNull()
  })

  it('takes the default from an app theme, never under a dashboard theme', () => {
    expect(themeActionLayout({ widgets: { actions: 'tiles' } }, false)).toBe('tiles')
    expect(themeActionLayout({ widgets: { actions: 'tiles' } }, true)).toBe('chips')
    expect(themeActionLayout({}, false)).toBe('chips')
    expect(themeActionLayout(undefined, false)).toBe('chips')
  })

  it('validates the layout and subtitles like the server', () => {
    const wrap = (c: unknown): Dashboard => ({ format: 1, id: 'd', title: 'D', sections: [{ id: 's', columns: 6, cards: [c as Card] }] })
    expect(validateDashboard(wrap(card({ layout: 'tiles' }))).ok).toBe(true)
    for (const bad of [{ layout: 'hero' }, { layout: 'grid' }, { subtitle: 'x' }]) expect(validateDashboard(wrap(card(bad as Card['options']))).ok, JSON.stringify(bad)).toBe(false)
    for (const sub of ['', ' ', 'x'.repeat(41), 'a\u0007b', 3]) {
      const c = card()
      ;(c.actions![0] as unknown as Record<string, unknown>).subtitle = sub
      expect(validateDashboard(wrap(c)).ok, JSON.stringify(sub)).toBe(false)
    }
  })
})
