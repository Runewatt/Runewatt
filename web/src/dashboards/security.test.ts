// Security-critical UI (consent sheets, token reveal, login, sensitive confirmations) must
// render in the APP theme even when opened from inside a dashboard whose theme sets every
// variable. A dashboard theme spans all cards, so these must not be restylable by it.
import { afterEach, beforeEach, describe, expect, it } from 'vitest'
import { createApp, h, nextTick, type Component } from 'vue'
import { createPinia, setActivePinia } from 'pinia'
import { useThemeStore } from '@/stores/theme'
import { themeVars } from '@/themes/apply'
import ConfirmActionSheet from './ConfirmActionSheet.vue'
import CapabilitySheet from '@/components/plugins/CapabilitySheet.vue'
import TokenBuilder from '@/components/settings/TokenBuilder.vue'
import LoginView from '@/views/LoginView.vue'
import LockTile from '@/components/cards/LockTile.vue'
import { compileTheme } from './theme'
import type { DashboardTheme } from './types'

// A hostile-looking (but valid) dashboard theme: magenta everything.
const hostile: DashboardTheme = {
  format: 1,
  id: 'hostile',
  name: 'Hostile',
  scheme: 'dark',
  palette: {
    bg: '#000000', surface: '#000000', 'surface-2': '#000000', 'surface-3': '#000000', ink: '#ff00ff', 'ink-muted': '#ff00ff', line: '#ff00ff',
    accent: '#ff00ff', 'accent-ink': '#000000', on: '#ff00ff', warn: '#ff00ff', danger: '#ff00ff', glow: '#ff00ff',
  },
}

let host: HTMLElement
let pinia: ReturnType<typeof createPinia>
beforeEach(() => {
  document.body.innerHTML = ''
  pinia = createPinia()
  setActivePinia(pinia)
})
afterEach(() => {
  document.body.innerHTML = ''
})

/** Mount `comp` inside an element carrying the hostile dashboard theme's variables. */
async function mountInDashboard(comp: Component, props: Record<string, unknown>) {
  host = document.createElement('div')
  host.setAttribute('data-dashboard-scope', '')
  for (const [k, v] of Object.entries(compileTheme(hostile).vars)) host.style.setProperty(k, v)
  document.body.appendChild(host)
  const app = createApp({ render: () => h(comp, props) })
  app.use(pinia)
  app.mount(host)
  await nextTick()
  await nextTick()
  return app
}

function expectAppTheme(el: Element | null) {
  expect(el, 'security-critical element rendered').not.toBeNull()
  const appSurface = themeVars(useThemeStore().active)['--surface']!
  const style = (el as HTMLElement).style
  expect(style.getPropertyValue('--surface')).toBe(appSurface)
  expect(style.getPropertyValue('--ink')).not.toBe('#ff00ff')
  expect(el!.hasAttribute('data-app-theme')).toBe(true)
}

describe('security-critical UI ignores dashboard theme variables', () => {
  it('sensitive action confirmation: teleported out of the dashboard, pinned to the app theme', async () => {
    await mountInDashboard(ConfirmActionSheet, { action: { label: 'Unlock', service: 'lock.unlock', target: { entity_id: ['lock.front_door'] }, confirm: true } })
    const sheet = document.querySelector('.sheet-root')
    expect(host.contains(sheet)).toBe(false)
    expectAppTheme(sheet)
  })

  it('plugin and theme-pack consent sheet', async () => {
    const plugin = {
      ref: 'x', id: 'x.y', name: 'Neon', version: '1.0.0', publisher: 'p', summary: 's', category: 'theme', kind: 'theme', capabilities: [],
      provenance: { tier: 'signed', verified: false, signed: true, digest: 'a' }, size_bytes: 1, updated: '',
      theme_pack: { themes: [], templates: [], actions: [{ service: 'lock.unlock', sensitive: true }], images: 0 },
    }
    await mountInDashboard(CapabilitySheet, { plugin, mode: 'install' })
    const sheet = document.querySelector('.sheet-root')
    expect(host.contains(sheet)).toBe(false)
    expectAppTheme(sheet)
    expect(sheet!.textContent).toContain('Changes appearance only')
  })

  it('token builder and one-time token reveal', async () => {
    await mountInDashboard(TokenBuilder, { open: true })
    const sheet = document.querySelector('.sheet-root')
    expect(host.contains(sheet)).toBe(false)
    expectAppTheme(sheet)
  })

  it('login', async () => {
    await mountInDashboard(LoginView, {})
    expectAppTheme(host.querySelector('.login'))
  })

  it('unlock confirmation on a lock tile inside a themed dashboard', async () => {
    const entity = { entity_id: 'lock.front_door', state: 'locked', attributes: { friendly_name: 'Front door' }, last_changed: '', last_updated: '', context: { id: 'c', parent_id: null, user_id: null } }
    await mountInDashboard(LockTile, { entity })
    const tile = host.querySelector('.tile.lock') as HTMLElement
    expect(tile.hasAttribute('data-app-theme')).toBe(false)
    ;(tile.querySelector('.tile-main') as HTMLButtonElement).click()
    await nextTick()
    expectAppTheme(host.querySelector('.tile.lock.arming'))
  })
})

// v0.3 review L7: the server refuses to save a sensitive action without `confirm`, but a
// button card must not trust the stored flag alone.
describe('button row card', () => {
  async function click(action: Record<string, unknown>) {
    const { useHass } = await import('@/stores/hass')
    const ButtonRowCard = (await import('./cards/ButtonRowCard.vue')).default
    const hass = useHass()
    const calls: string[] = []
    hass.callService = (async (d: string, s: string) => void calls.push(`${d}.${s}`)) as typeof hass.callService
    await mountInDashboard(ButtonRowCard, { card: { type: 'buttons', actions: [action] } })
    ;(host.querySelector('button.act') as HTMLButtonElement).click()
    await nextTick()
    await nextTick()
    return { calls, sheet: document.querySelector('#confirm-title') }
  }

  it('asks before a sensitive action even when the stored flag is missing', async () => {
    const r = await click({ label: 'Unlock', service: 'lock.unlock', target: { entity_id: ['lock.front_door'] }, confirm: false })
    expect(r.calls).toEqual([])
    expect(r.sheet?.textContent).toContain('Unlock')
  })

  it('asks before a harmless service aimed at a sensitive entity', async () => {
    const r = await click({ label: 'Open', service: 'homeassistant.turn_on', target: { entity_id: ['lock.front_door'] } })
    expect(r.calls).toEqual([])
    expect(r.sheet).not.toBeNull()
  })

  it('runs a harmless action right away', async () => {
    const r = await click({ label: 'Lights', service: 'light.turn_on', target: { entity_id: ['light.den'] } })
    expect(r.calls).toEqual(['light.turn_on'])
    expect(r.sheet).toBeNull()
  })
})
