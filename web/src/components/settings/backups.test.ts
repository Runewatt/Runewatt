import { afterEach, describe, expect, it, vi } from 'vitest'
import { createApp, nextTick, type App } from 'vue'
import { createPinia } from 'pinia'
import BackupsPanel from './BackupsPanel.vue'
import { useHass } from '@/stores/hass'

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
  it('asks for the code from the log for a backup this server didn’t make', async () => {
    const codes: unknown[] = []
    const { sent } = await mount(async (msg) => {
      codes.push(msg.code)
      if (msg.code !== 'K7PQ-M2XD')
        throw Object.assign(new Error('this backup wasn’t made by this server'), { code: 'needs_code' })
      return { restarting: true }
    })
    vi.stubGlobal('fetch', vi.fn(async () => new Response('', { status: 401 })))
    q<HTMLButtonElement>('[data-testid^="restore-runewatt-"]')!.click()
    await nextTick()
    const key = q<HTMLInputElement>('[data-testid="restore-key"]')!
    key.value = 'ABCD-EFGH'
    key.dispatchEvent(new Event('input'))
    q<HTMLButtonElement>('[data-testid="restore-now"]')!.click()
    await until(() => !!q('[data-testid="restore-code"]'))
    expect(q('[data-testid="restore-needs-code"]')?.textContent).toContain('log')
    expect(q('[role="alert"]')).toBeNull()
    // A wrong code: told so, and a new one is in the log.
    const code = q<HTMLInputElement>('[data-testid="restore-code"]')!
    code.value = 'NOPE-NOPE'
    code.dispatchEvent(new Event('input'))
    q<HTMLButtonElement>('[data-testid="restore-now"]')!.click()
    await until(() => !!q('[role="alert"]')?.textContent?.includes('new one'))
    code.value = ' K7PQ-M2XD '
    code.dispatchEvent(new Event('input'))
    q<HTMLButtonElement>('[data-testid="restore-now"]')!.click()
    await until(() => !q('[data-testid="restore-confirm"]'))
    expect(codes).toEqual([undefined, 'NOPE-NOPE', 'K7PQ-M2XD'])
    expect(sent.filter((m) => m.type === 'runewatt/backups/restore')).toHaveLength(3)
    vi.unstubAllGlobals()
  })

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

describe('off-site copies', () => {
  it('shows how the last copy went, copies now, and brings one back to restore', async () => {
    const el = document.createElement('div')
    document.body.appendChild(el)
    app = createApp(BackupsPanel).use(createPinia())
    const hass = useHass()
    await hass.connectDemo()
    const conn = hass.conn!
    const real = conn.sendMessagePromise.bind(conn)
    const there = ['runewatt-20261101-030000.rwbackup']
    let failed = true
    vi.spyOn(conn, 'sendMessagePromise').mockImplementation((async (msg: Record<string, unknown> & { type: string }) => {
      if (msg.type === 'runewatt/backups/list') {
        const v = (await real(msg)) as Record<string, unknown>
        const last = failed ? { at: '2026-11-28T03:01:00Z', error: 'the storage answered 403 Forbidden' } : { at: '2026-11-28T03:01:00Z', name: there[0] }
        return { ...v, offsite: { kind: 's3', place: 'https://s3.example.com/bucket/', problem: null, keep: 7, last } }
      }
      if (msg.type === 'runewatt/backups/offsite/copy') {
        failed = false
        return { name: there[0] }
      }
      if (msg.type === 'runewatt/backups/offsite/list') return { place: 'https://s3.example.com/bucket/', backups: there }
      if (msg.type === 'runewatt/backups/offsite/fetch') throw new Error('the demo house keeps its backups in your browser')
      return real(msg)
    }) as typeof conn.sendMessagePromise)
    app.mount(el)
    await until(() => !!q('[data-testid="offsite-status"]'))
    expect(q('[data-testid="offsite-status"]')!.textContent).toContain('403')
    expect(q('[data-testid="offsite"]')!.textContent).toContain('https://s3.example.com/bucket/')

    q<HTMLButtonElement>('[data-testid="offsite-copy"]')!.click()
    await until(() => q('[data-testid="offsite-status"]')!.textContent!.includes('is there'))

    q<HTMLButtonElement>('[data-testid="offsite-see"]')!.click()
    await until(() => !!q('[data-testid="offsite-list"]'))
    expect(q('[data-testid="offsite-list"]')!.textContent).toContain('Only off-site')
    q<HTMLButtonElement>(`[data-testid="offsite-fetch-${there[0]}"]`)!.click()
    const { useToasts } = await import('@/stores/toasts')
    await until(() => useToasts().items.some((t) => t.message.includes('Bringing it back failed')))
  })

  it('names the plugin that keeps them', async () => {
    const el = document.createElement('div')
    document.body.appendChild(el)
    app = createApp(BackupsPanel).use(createPinia())
    const hass = useHass()
    await hass.connectDemo()
    const conn = hass.conn!
    const real = conn.sendMessagePromise.bind(conn)
    vi.spyOn(conn, 'sendMessagePromise').mockImplementation((async (msg: Record<string, unknown> & { type: string }) => {
      if (msg.type === 'runewatt/backups/list') {
        const v = (await real(msg)) as Record<string, unknown>
        return { ...v, offsite: { kind: 'plugin:acme.dropbox', place: 'Dropbox', problem: null, keep: 7, last: null } }
      }
      return real(msg)
    }) as typeof conn.sendMessagePromise)
    app.mount(el)
    await until(() => !!q('[data-testid="offsite-plugin"]'))
    expect(q('[data-testid="offsite-plugin"]')!.textContent).toContain('Kept by the plugin Dropbox')
    expect(q('[data-testid="offsite"] code')).toBeNull()
  })

  it('points to the settings when copies are off', async () => {
    const { el } = await mount(async () => ({}))
    expect(el.querySelector('[data-testid="offsite"]')).toBeNull()
    expect(el.querySelector('.folder')!.textContent).toContain('Off-site copies below')
  })
})
