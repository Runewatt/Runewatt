import { afterEach, describe, expect, it } from 'vitest'
import { createApp, nextTick, type App } from 'vue'
import { createPinia } from 'pinia'
import ConfigForm from './ConfigForm.vue'
import type { JsonSchema } from '@/plugins/types'

let app: App | null = null
afterEach(() => {
  app?.unmount()
  app = null
  document.body.innerHTML = ''
})

const schema: JsonSchema = {
  type: 'object',
  properties: {
    hosts: { type: 'array', items: { type: 'string' }, title: 'Addresses' },
    units: { type: 'array', items: { type: 'integer' }, default: [1] },
    password: { type: 'string', format: 'password', title: 'Password' },
    keys: { type: 'array', items: { type: 'string', format: 'password' }, title: 'Keys' },
    api_token: { type: 'string', title: 'Token' },
    poll_seconds: { type: 'integer', default: 10, minimum: 2 },
    notes: { type: 'string', format: 'multiline' },
  },
}

function mount(value: Record<string, unknown>, secrets?: Record<string, boolean>) {
  const saved: Record<string, unknown>[] = []
  const el = document.createElement('div')
  document.body.appendChild(el)
  app = createApp(ConfigForm, { schema, value, secrets, onSave: (c: Record<string, unknown>) => saved.push(c) })
  app.mount(el)
  return { el, saved }
}

function field(el: HTMLElement, id: string) {
  return el.querySelector<HTMLInputElement | HTMLTextAreaElement>(`[data-testid="cfg-${id}"]`)!
}

function type(el: HTMLElement, id: string, text: string) {
  const f = field(el, id)
  f.value = text
  f.dispatchEvent(new Event('input'))
}

async function submit(el: HTMLElement) {
  await nextTick()
  el.querySelector('form')!.dispatchEvent(new Event('submit'))
  await nextTick()
}

describe('ConfigForm', () => {
  it('edits lists one per line', async () => {
    const { el, saved } = mount({ hosts: ['192.168.1.20', '192.168.1.21'] })
    expect(field(el, 'hosts').tagName).toBe('TEXTAREA')
    expect(field(el, 'hosts').value).toBe('192.168.1.20\n192.168.1.21')
    expect(field(el, 'units').value).toBe('1')
    expect(field(el, 'notes').tagName).toBe('TEXTAREA')

    type(el, 'hosts', ' 192.168.1.20 \n\n192.168.1.30\n')
    type(el, 'units', '1\n126')
    type(el, 'notes', 'line one\nline two')
    await submit(el)
    expect(saved).toEqual([{ hosts: ['192.168.1.20', '192.168.1.30'], units: [1, 126], poll_seconds: 10, notes: 'line one\nline two' }])
  })

  it("won't save a list of numbers with something else in it", async () => {
    const { el } = mount({})
    type(el, 'units', '1\nseven')
    await nextTick()
    expect(el.textContent).toContain("Line 2 isn't a whole number")
    expect(el.querySelector<HTMLButtonElement>('button[type="submit"]')!.disabled).toBe(true)
  })

  it('keeps saved lists of keys, and secrets the server names, unless new ones are typed', async () => {
    const { el, saved } = mount({ hosts: [] }, { password: false, keys: true, api_token: true })
    expect(field(el, 'keys').value).toBe('')
    expect(el.textContent).toContain('type them all again to change them, or leave empty to keep them')
    expect((field(el, 'api_token') as HTMLInputElement).type).toBe('password')
    await submit(el)
    expect(saved[0]).not.toHaveProperty('keys')
    expect(saved[0]).not.toHaveProperty('api_token')
    type(el, 'keys', 'aa:bb 0123\ncc:dd 4567')
    await submit(el)
    expect(saved[1]?.keys).toEqual(['aa:bb 0123', 'cc:dd 4567'])
  })

  it('keeps a saved password unless a new one is typed', async () => {
    const { el, saved } = mount({ hosts: [] }, { password: true })
    const pw = field(el, 'password') as HTMLInputElement
    expect(pw.type).toBe('password')
    expect(pw.value).toBe('')
    expect(el.textContent).toContain('Saved; leave empty to keep it.')
    await submit(el)
    expect(saved[0]).not.toHaveProperty('password')
    type(el, 'password', 'n3w')
    await submit(el)
    expect(saved[1]).toMatchObject({ password: 'n3w' })
  })

  it('offers addresses found on the network under address fields until they are in them', async () => {
    const saved: Record<string, unknown>[] = []
    const el = document.createElement('div')
    document.body.appendChild(el)
    const one: JsonSchema = { type: 'object', required: ['host'], properties: { host: { type: 'string' }, api_token: { type: 'string' } } }
    app = createApp(ConfigForm, { schema: one, value: {}, found: ['192.168.1.51', '192.168.1.52'], onSave: (c: Record<string, unknown>) => saved.push(c) })
    app.use(createPinia()).mount(el)
    await nextTick()
    expect(el.querySelector('[data-testid="cfg-api_token-found"]')).toBeNull()
    const chips = el.querySelectorAll<HTMLButtonElement>('[data-testid="cfg-host-found"] button')
    expect(chips).toHaveLength(2)
    chips[1]!.click()
    await nextTick()
    expect(field(el, 'host').value).toBe('192.168.1.52')
    expect(el.querySelectorAll('[data-testid="cfg-host-found"] button')).toHaveLength(1)
    await submit(el)
    expect(saved[0]).toEqual({ host: '192.168.1.52' })
  })

  it('adds found addresses to a list of hosts', async () => {
    const el = document.createElement('div')
    document.body.appendChild(el)
    app = createApp(ConfigForm, { schema, value: { hosts: ['10.0.0.2'] }, found: ['10.0.0.2', '10.0.0.3'] })
    app.use(createPinia()).mount(el)
    await nextTick()
    const chips = el.querySelectorAll<HTMLButtonElement>('[data-testid="cfg-hosts-found"] button')
    expect([...chips].map((b) => b.textContent?.trim())).toEqual(['10.0.0.3'])
    chips[0]!.click()
    await nextTick()
    expect(field(el, 'hosts').value).toBe('10.0.0.2' + String.fromCharCode(10) + '10.0.0.3')
    expect(el.querySelector('[data-testid="cfg-hosts-found"]')).toBeNull()
  })
})
