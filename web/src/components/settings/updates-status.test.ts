import { afterEach, describe, expect, it, vi } from 'vitest'
import { createApp, type App } from 'vue'
import { createPinia } from 'pinia'
import { createMemoryHistory, createRouter } from 'vue-router'
import UpdatesStatus, { type UpdatesView } from './UpdatesStatus.vue'
import { useHass } from '@/stores/hass'

const wait = (ms: number) => new Promise((r) => setTimeout(r, ms))
async function until(cond: () => boolean, ms = 3000) {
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

/** The status in the demo house, with the server answering `status`, then `check` with what a check found. */
async function mount(status: UpdatesView | null, checked?: UpdatesView) {
  const el = document.createElement('div')
  document.body.appendChild(el)
  const router = createRouter({ history: createMemoryHistory(), routes: [{ path: '/:any(.*)*', component: { template: '<div />' } }] })
  app = createApp(UpdatesStatus).use(createPinia()).use(router)
  const hass = useHass()
  await hass.connectDemo()
  const conn = hass.conn!
  const real = conn.sendMessagePromise.bind(conn)
  const sent: string[] = []
  vi.spyOn(conn, 'sendMessagePromise').mockImplementation(((msg: { type: string }) => {
    sent.push(msg.type)
    if (msg.type === 'runewatt/updates/status') return status ? Promise.resolve(status) : Promise.reject(new Error('Unknown command.'))
    if (msg.type === 'runewatt/updates/check') return Promise.resolve(checked ?? status)
    return real(msg)
  }) as typeof conn.sendMessagePromise)
  app.mount(el)
  return { el, sent }
}

const text = () => document.querySelector('[data-testid="updates-state"]')?.textContent ?? ''

describe('the Updates status', () => {
  it('says what runs, that it is the newest, and when the catalog was last checked', async () => {
    const { el } = await mount(base)
    await until(() => !!el.querySelector('[data-testid="updates-status"]'))
    expect(el.textContent).toContain('Running Runewatt 0.8.88.')
    expect(text()).toBe("It's the newest release.")
    expect(el.textContent).toMatch(/Last checked 3 hr\. ago\. Runewatt checks once a day\./)
  })

  it('checks now and says a downloaded release starts at the hour set', async () => {
    const { el, sent } = await mount(base, { ...base, newest: '0.8.124', newer: true, downloaded: '0.8.124', checked_at: Math.floor(Date.now() / 1000) })
    await until(() => !!el.querySelector('[data-testid="check-updates"]'))
    el.querySelector<HTMLButtonElement>('[data-testid="check-updates"]')!.click()
    await until(() => text().includes('0.8.124'))
    expect(sent).toContain('runewatt/updates/check')
    expect(text()).toBe('Runewatt 0.8.124 is downloaded and starts at 04:00.')
    expect(el.textContent).toContain('Last checked just now.')
  })

  it('points to the image when updates are off', async () => {
    const { el } = await mount({ ...base, mode: 'off', newest: '0.8.124', newer: true })
    await until(() => !!el.querySelector('[data-testid="updates-status"]'))
    expect(text()).toBe('Runewatt 0.8.124 is out. Turn on updates above, or update the image or package.')
  })

  it('says what the last check did with each plugin, and links a review', async () => {
    const plugins = { at: base.checked_at!, plugins: [
      { id: 'runewatt.hue', from: '0.7.0', to: '0.7.1', outcome: 'updated' as const },
      { id: 'runewatt.samsung_tv', from: '0.2.4', to: '0.2.5', outcome: 'review' as const, reason: 'it asks for new capability lan:wol (Medium)' },
      { id: 'runewatt.sonos', from: '0.1.0', to: '0.1.2', outcome: 'failed' as const, reason: 'the download failed' },
    ] }
    const { el } = await mount({ ...base, plugins })
    await until(() => !!el.querySelector('[data-testid="plugin-outcomes"]'))
    const items = [...el.querySelectorAll('[data-testid="plugin-outcomes"] li')].map((li) => li.textContent?.trim())
    expect(items[0]).toMatch(/ updated from 0\.7\.0 to 0\.7\.1\.$/)
    expect(items[1]).toMatch(/ 0\.2\.5 waits for your review: it asks for new capability lan:wol \(Medium\)\.\s*Review it$/)
    expect(items[2]).toMatch(/ 0\.1\.2 didn't update: the download failed\.$/)
    expect(el.querySelector<HTMLAnchorElement>('[data-testid="plugin-outcomes"] a')!.getAttribute('href')).toBe('/plugins')
  })

  it("shows nothing on a server that can't check", async () => {
    const { el, sent } = await mount(null)
    await until(() => sent.includes('runewatt/updates/status'))
    await wait(30)
    expect(el.querySelector('[data-testid="updates-status"]')).toBeNull()
  })
})
