import { afterEach, describe, expect, it, vi } from 'vitest'
import { createApp, type App } from 'vue'
import { createPinia } from 'pinia'
import { createMemoryHistory, createRouter } from 'vue-router'
import UpdatesStatus from './UpdatesStatus.vue'
import type { UpdatesView } from '@/settings/updates'
import { useHass } from '@/stores/hass'
import { useServerSettings } from '@/stores/settings'
import { useToasts } from '@/stores/toasts'

const wait = (ms: number) => new Promise((r) => setTimeout(r, ms))
async function until(cond: () => boolean, ms = 10_000) {
  const end = Date.now() + ms
  while (!cond()) {
    if (Date.now() > end) throw new Error(`timed out: ${document.body.textContent}`)
    await wait(20)
  }
}

let app: App | null = null
afterEach(() => {
  app?.unmount()
  app = null
  document.body.innerHTML = ''
  vi.restoreAllMocks()
})

const base: UpdatesView = {
  running: '0.8.88', supported: true, mode: 'nightly', hour: 4, newest: '0.8.88', newer: false,
  downloaded: null, download_failed: null, checked_at: Math.floor(Date.now() / 1000) - 3 * 3600, problem: null,
}

/** The status in the demo house, with the server answering `status`, then `check` with what a check found, and
 * `install` with `installed` (or refusing it). */
async function mount(status: UpdatesView | null, checked?: UpdatesView, installed?: UpdatesView | Error) {
  const el = document.createElement('div')
  document.body.appendChild(el)
  const router = createRouter({ history: createMemoryHistory(), routes: [{ path: '/:any(.*)*', component: { template: '<div />' } }] })
  app = createApp(UpdatesStatus).use(createPinia()).use(router)
  app.directive('roving', {})
  const hass = useHass()
  await hass.connectDemo()
  await useServerSettings().refresh()
  const conn = hass.conn!
  const real = conn.sendMessagePromise.bind(conn)
  const sent: string[] = []
  const changes: Record<string, unknown>[] = []
  vi.spyOn(conn, 'sendMessagePromise').mockImplementation(((msg: { type: string; changes?: Record<string, unknown> }) => {
    sent.push(msg.type)
    if (msg.changes) changes.push(msg.changes)
    if (msg.type === 'runewatt/updates/status') return status ? Promise.resolve(status) : Promise.reject(new Error('Unknown command.'))
    if (msg.type === 'runewatt/updates/check') return Promise.resolve(checked ?? status)
    if (msg.type === 'runewatt/updates/install') return installed instanceof Error ? Promise.reject(installed) : Promise.resolve(installed ?? status)
    return real(msg)
  }) as typeof conn.sendMessagePromise)
  app.mount(el)
  return { el, sent, changes }
}

const text = () => document.querySelector('[data-testid="updates-state"]')?.textContent ?? ''

describe('the Updates status', () => {
  it('says what runs, that it is the newest, and when the catalog was last checked', async () => {
    const { el } = await mount(base)
    await until(() => !!el.querySelector('[data-testid="updates-status"]'))
    expect(el.textContent).toContain('Running 0.8.88 · checked 3 hr. ago')
    expect(text()).toBe("It's the newest release.")
  })

  it('checks now and says a downloaded release starts at the hour set', async () => {
    const { el, sent } = await mount(base, { ...base, newest: '0.8.124', newer: true, downloaded: '0.8.124', checked_at: Math.floor(Date.now() / 1000) })
    await until(() => !!el.querySelector('[data-testid="check-updates"]'))
    el.querySelector<HTMLButtonElement>('[data-testid="check-updates"]')!.click()
    await until(() => text().includes('0.8.124'))
    expect(sent).toContain('runewatt/updates/check')
    expect(text()).toBe('Runewatt 0.8.124 is downloaded and starts at 04:00.')
    expect(el.textContent).toContain('checked just now')
  })

  it('offers Update now for a release that is out, and says it restarts into it', async () => {
    const out = { ...base, mode: 'off' as const, newest: '0.8.124', newer: true }
    const { el, sent } = await mount(out, undefined, { ...out, downloaded: '0.8.124', installing: '0.8.124' })
    await until(() => !!el.querySelector('[data-testid="install-update"]'))
    expect(text()).toBe('Runewatt 0.8.124 is out.')
    const button = el.querySelector<HTMLButtonElement>('[data-testid="install-update"]')!
    expect(button.textContent?.trim()).toBe('Update now')
    button.click()
    await until(() => text().includes('restarting'))
    expect(sent).toContain('runewatt/updates/install')
    expect(text()).toBe('Runewatt 0.8.124 is downloaded; restarting into it now.')
    expect(el.querySelector('[data-testid="install-update"]')).toBeNull()
  })

  it('offers Update now for a release waiting for its hour', async () => {
    const { el } = await mount({ ...base, newest: '0.8.124', newer: true, downloaded: '0.8.124' })
    await until(() => !!el.querySelector('[data-testid="install-update"]'))
    expect(text()).toBe('Runewatt 0.8.124 is downloaded and starts at 04:00.')
  })

  it('has no Update now when nothing is newer, or where Runewatt cannot update itself', async () => {
    const { el } = await mount(base)
    await until(() => !!el.querySelector('[data-testid="updates-status"]'))
    expect(el.querySelector('[data-testid="install-update"]')).toBeNull()
    app?.unmount()
    document.body.innerHTML = ''
    const other = await mount({ ...base, supported: false, newest: '0.8.124', newer: true })
    await until(() => !!other.el.querySelector('[data-testid="updates-status"]'))
    expect(text()).toBe('Runewatt 0.8.124 is out.')
    expect(other.el.querySelector('[data-testid="install-update"]')).toBeNull()
  })

  it('says why Update now failed and keeps the button', async () => {
    const out = { ...base, newest: '0.8.124', newer: true }
    const { el } = await mount(out, undefined, new Error('downloading Runewatt 0.8.124: timed out'))
    await until(() => !!el.querySelector('[data-testid="install-update"]'))
    el.querySelector<HTMLButtonElement>('[data-testid="install-update"]')!.click()
    await until(() => useToasts().items.some((m) => m.message.includes('timed out')))
    expect(el.querySelector('[data-testid="install-update"]')).not.toBeNull()
    expect(text()).toBe('Runewatt 0.8.124 is out and downloads at the next check.')
  })

  it('says what the last check did with each plugin, and links a review', async () => {
    const plugins = { at: base.checked_at!, plugins: [
      { id: 'runewatt.hue', from: '0.7.0', to: '0.7.1', outcome: 'updated' as const },
      { id: 'runewatt.samsung_tv', from: '0.2.4', to: '0.2.5', outcome: 'review' as const, reason: 'it asks for new capability lan:wol (Medium)' },
      { id: 'runewatt.sonos', from: '0.1.0', to: '0.1.2', outcome: 'failed' as const, reason: 'the download failed' },
      { id: 'runewatt.awair', from: '1.0.0', to: '1.1.0', outcome: 'available' as const },
    ] }
    const { el } = await mount({ ...base, plugins })
    await until(() => !!el.querySelector('[data-testid="plugin-outcomes"]'))
    const items = [...el.querySelectorAll('[data-testid="plugin-outcomes"] li')].map((li) => li.textContent?.trim())
    expect(items[0]).toMatch(/ updated from 0\.7\.0 to 0\.7\.1\.$/)
    expect(items[1]).toMatch(/ 0\.2\.5 waits for your review: it asks for new capability lan:wol \(Medium\)\.\s*Review it$/)
    expect(items[2]).toMatch(/ 0\.1\.2 didn't update: the download failed\.$/)
    expect(items[3]).toMatch(/ 1\.1\.0 is ready to install; automatic plugin updates are off\.\s*Update it$/)
    // Each link opens that plugin's update on the Plugins page.
    const links = [...el.querySelectorAll<HTMLAnchorElement>('[data-testid="plugin-outcomes"] a')].map((a) => a.getAttribute('href'))
    expect(links).toEqual(['/plugins?update=runewatt.samsung_tv', '/plugins?update=runewatt.awair'])
  })

  it('sets when Runewatt updates itself and whether plugins do, in one place', async () => {
    const { el, changes } = await mount(base)
    await until(() => !!el.querySelector('[data-testid="update-mode"]'))
    const radios = [...el.querySelectorAll<HTMLButtonElement>('[data-testid="update-mode"] [role="radio"]')]
    // No "Right away": Update now does that.
    expect(radios.map((r) => r.textContent?.trim())).toEqual(['Off', 'Nightly'])
    const checkedMode = () => radios.find((r) => r.getAttribute('aria-checked') === 'true')?.textContent?.trim()
    expect(checkedMode()).toBe('Off')
    expect(el.querySelector('[data-testid="update-hour"]')).toBeNull()
    radios[1]!.click()
    await until(() => checkedMode() === 'Nightly')
    expect(changes).toContainEqual({ server_updates: 'nightly' })
    expect(el.querySelector('[data-testid="update-hour"]')).not.toBeNull()
    const plugins = el.querySelector<HTMLInputElement>('[data-testid="update-plugins"]')!
    const was = plugins.checked
    plugins.click()
    await until(() => changes.some((c) => 'plugin_auto_update' in c))
    expect(changes).toContainEqual({ plugin_auto_update: !was })
    // The two settings it shows aren't listed again as fields.
    expect(el.textContent).not.toContain('At the hour below')
  })

  it("shows the controls without a status on a server that can't check", async () => {
    const { el, sent } = await mount(null)
    await until(() => sent.includes('runewatt/updates/status'))
    await wait(30)
    expect(el.querySelector('[data-testid="updates-state"]')).toBeNull()
    expect(el.querySelector('[data-testid="check-updates"]')).toBeNull()
    expect(el.querySelector('[data-testid="update-mode"]')).not.toBeNull()
  })
})
