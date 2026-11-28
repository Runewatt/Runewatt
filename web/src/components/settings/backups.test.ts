import { afterEach, describe, expect, it, vi } from 'vitest'
import { createApp, nextTick, type App } from 'vue'
import { createPinia } from 'pinia'
import BackupsPanel from './BackupsPanel.vue'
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
  vi.unstubAllGlobals()
})

/** The panel in the demo house, with `restore` answering the restore command. */
async function mount(restore: (msg: Record<string, unknown>) => Promise<unknown>) {
  const el = document.createElement('div')
  document.body.appendChild(el)
  app = createApp(BackupsPanel).use(createPinia())
  const hass = useHass()
  await hass.connectDemo()
  const conn = hass.conn!
  const real = conn.sendMessagePromise.bind(conn)
  const sent: Record<string, unknown>[] = []
  vi.spyOn(conn, 'sendMessagePromise').mockImplementation(((msg: Record<string, unknown> & { type: string }) => {
    sent.push(msg)
    return msg.type === 'runewatt/backups/restore' ? restore(msg) : real(msg)
  }) as typeof conn.sendMessagePromise)
  app.mount(el)
  await until(() => !!el.querySelector('[aria-label="Backups"] li'))
  return { el, sent }
}

const q = <T extends HTMLElement = HTMLElement>(sel: string) => document.body.querySelector<T>(sel)

describe('restoring a backup from the web app', () => {
  it('asks for the backup key, says why it didn’t work, and waits for the restart', async () => {
    let refuse = true
    const { el, sent } = await mount(async () => {
      if (refuse) throw new Error('invalid: that key doesn’t open this backup: it needs the key 5e1f0a2b')
      return { restarting: true }
    })
    q<HTMLButtonElement>('[data-testid^="restore-runewatt-"]')!.click()
    await nextTick()
    expect(q('[data-testid="restore-confirm"]')?.textContent).toContain('Restore the backup from')

    // No key: asked for, nothing sent.
    q<HTMLButtonElement>('[data-testid="restore-now"]')!.click()
    await nextTick()
    expect(q('[role="alert"]')?.textContent).toContain('backup key')
    expect(sent.some((m) => m.type === 'runewatt/backups/restore')).toBe(false)

    const key = q<HTMLInputElement>('[data-testid="restore-key"]')!
    key.value = ' ABCD-EFGH '
    key.dispatchEvent(new Event('input'))
    q<HTMLButtonElement>('[data-testid="restore-now"]')!.click()
    await until(() => !!q('[role="alert"]')?.textContent?.includes('doesn’t open'))
    expect(sent.find((m) => m.type === 'runewatt/backups/restore')).toMatchObject({ key: 'ABCD-EFGH' })

    // The server goes away and comes back: the page reloads into the restored house.
    refuse = false
    let up = true
    const fetch = vi.fn(async () => {
      if (!up) throw new TypeError('Failed to fetch')
      return new Response('', { status: 401 })
    })
    vi.stubGlobal('fetch', fetch)
    const reload = vi.fn()
    vi.stubGlobal('location', { ...location, origin: location.origin, reload })
    up = false
    q<HTMLButtonElement>('[data-testid="restore-now"]')!.click()
    await until(() => !!el.querySelector('[data-testid="restarting"]'))
    await until(() => fetch.mock.calls.length > 0, 3000)
    expect(reload).not.toHaveBeenCalled()
    up = true
    await until(() => reload.mock.calls.length > 0, 4000)
  })
})
