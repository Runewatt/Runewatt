import { afterEach, describe, expect, it, vi } from 'vitest'
import { createApp, nextTick, reactive, type App } from 'vue'
import { createPinia } from 'pinia'
import ConfigForm from './ConfigForm.vue'
import type { ConfigChoice, ConfigSecrets, JsonSchema } from '@/plugins/types'

vi.mock('@/components/NewPip.vue', () => ({ default: { render: () => null } }))

let app: App | null = null
afterEach(() => {
  app?.unmount()
  app = null
  document.body.innerHTML = ''
})

const schema: JsonSchema = {
  type: 'object',
  properties: {
    host: { type: 'string', title: 'Machine address' },
    hosts: { type: 'array', items: { type: 'string' }, title: 'Addresses' },
    units: { type: 'array', items: { type: 'integer' }, default: [1] },
    password: { type: 'string', format: 'password', title: 'Password' },
    keys: { type: 'array', items: { type: 'string', format: 'password' }, title: 'Keys' },
    api_token: { type: 'string', title: 'Token' },
    poll_seconds: { type: 'integer', default: 10, minimum: 2 },
    notes: { type: 'string', format: 'multiline' },
  },
}

function mount(value: Record<string, unknown>, secrets?: Record<string, boolean>, choices?: Record<string, ConfigChoice[]>) {
  const saved: Record<string, unknown>[] = []
  const el = document.createElement('div')
  document.body.appendChild(el)
  app = createApp(ConfigForm, { schema, value, secrets, choices, onSave: (c: Record<string, unknown>) => saved.push(c) })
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
  it('uses named discovery choices only in the draft and keeps manual entry', async () => {
    const choices = reactive({ host: [{ value: '192.168.1.25', label: 'P2S cutter', description: 'Identity checked' }],
      hosts: [{ value: '192.168.1.25', label: 'P2S cutter' }] })
    const { el, saved } = mount({ host: 'manual.local', hosts: [] }, undefined, choices)
    const picker = el.querySelector<HTMLSelectElement>('[data-testid="cfg-host-choices"]')!
    expect(picker.textContent).toContain('P2S cutter')
    picker.value = '192.168.1.25'; picker.dispatchEvent(new Event('change')); await nextTick()
    expect(field(el, 'host').value).toBe('192.168.1.25')
    expect(el.querySelector('[data-testid="cfg-host-selected"]')?.textContent).toContain('P2S cutter · Identity checked')
    expect(saved).toEqual([])
    type(el, 'host', 'another.local')
    choices.host = [{ value: '192.168.1.26', label: 'Another cutter', description: 'Pairing required' }]
    await nextTick()
    expect(field(el, 'host').value).toBe('another.local')
    const listPicker = el.querySelector<HTMLSelectElement>('[data-testid="cfg-hosts-choices"]')!
    for (let i=0;i<2;i++) { listPicker.value='192.168.1.25'; listPicker.dispatchEvent(new Event('change')); await nextTick() }
    await submit(el)
    expect(saved[0]).toMatchObject({ host:'another.local', hosts:['192.168.1.25'] })
  })

  it('never offers discovered values for secrets or numeric lists', () => {
    const option = [{ value:'do-not-copy', label:'Untrusted option' }]
    const { el } = mount({}, { api_token:true }, { password:option, keys:option, api_token:option, units:option })
    expect(el.querySelector('[data-testid$="-choices"]')).toBeNull()
    expect(el.textContent).not.toContain('Untrusted option')
  })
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

  it('shows settings in the declared order with tuning under Advanced, and names untitled ones', async () => {
    const el = document.createElement('div')
    document.body.appendChild(el)
    const ecobee: JsonSchema = { type: 'object', required: ['username'], properties: {
      username: { type: 'string', title: 'ecobee account e-mail' },
      password: { type: 'string', format: 'password' },
      refresh_token: { type: 'string', format: 'password', title: 'Refresh token' },
      poll_seconds: { type: 'integer', default: 180, minimum: 60 },
    } }
    const saved: Record<string, unknown>[] = []
    app = createApp(ConfigForm, { schema: ecobee, value: {}, onSave: (c: Record<string, unknown>) => saved.push(c) })
    app.use(createPinia()).mount(el)
    await nextTick()
    const labels = () => [...el.querySelectorAll('.lbl')].map((l) => l.textContent?.replace(' *', '').trim())
    expect(labels()).toEqual(['ecobee account e-mail', 'Password', 'Refresh token'])
    const toggle = el.querySelector<HTMLButtonElement>('[data-testid="cfg-advanced"]')!
    expect(toggle.getAttribute('aria-expanded')).toBe('false')
    toggle.click()
    await nextTick()
    expect(labels()).toEqual(['ecobee account e-mail', 'Password', 'Refresh token', 'Poll every (seconds)'])
    type(el, 'username', 'me@example.com')
    await submit(el)
    expect(saved).toEqual([{ username: 'me@example.com', poll_seconds: 180 }])
  })

  it('opens Advanced when a setting in it has a problem', async () => {
    const el = document.createElement('div')
    document.body.appendChild(el)
    app = createApp(ConfigForm, { schema, value: { poll_seconds: 1 } })
    app.use(createPinia()).mount(el)
    await nextTick()
    expect(el.querySelector('[data-testid="cfg-advanced"]')!.getAttribute('aria-expanded')).toBe('true')
    expect(el.querySelector('#cfg-poll_seconds-err')!.textContent).toBe('At least 2')
  })

  it('shows on/off settings as a labeled switch with its help underneath', async () => {
    const el = document.createElement('div')
    document.body.appendChild(el)
    const streams: JsonSchema = { type: 'object', properties: {
      turn_on_streams: { type: 'boolean', title: 'Turn on video streams as needed', default: true, description: 'Live video needs the stream.' },
    } }
    const saved: Record<string, unknown>[] = []
    app = createApp(ConfigForm, { schema: streams, value: {}, onSave: (c: Record<string, unknown>) => saved.push(c) })
    app.use(createPinia()).mount(el)
    await nextTick()
    const input = field(el, 'turn_on_streams') as HTMLInputElement
    expect(input.type).toBe('checkbox')
    expect(input.getAttribute('role')).toBe('switch')
    expect(input.checked).toBe(true)
    // The switch, its track and its name share one label, so clicking the name flips it.
    const label = input.closest('label')!
    expect(label.textContent?.trim()).toBe('Turn on video streams as needed')
    expect(label.querySelector('.track')).not.toBeNull()
    const help = el.querySelector('#cfg-turn_on_streams-help')!
    expect(input.getAttribute('aria-describedby')).toBe('cfg-turn_on_streams-help')
    expect(label.contains(help)).toBe(false)
    input.click()
    await submit(el)
    expect(saved).toEqual([{ turn_on_streams: false }])
  })

  it('keeps a required setting\'s help in view while it is empty, and names it by Save', async () => {
    const el = document.createElement('div')
    document.body.appendChild(el)
    const protect: JsonSchema = { type: 'object', required: ['api_key'], properties: {
      api_key: { type: 'string', format: 'password', title: 'Protect API key', description: 'Create one in Settings > Integrations.' },
    } }
    app = createApp(ConfigForm, { schema: protect, value: {} })
    app.use(createPinia()).mount(el)
    await nextTick()
    expect(el.querySelector('#cfg-api_key-help')!.textContent).toBe('Create one in Settings > Integrations.')
    expect(el.querySelector('#cfg-api_key-err')).toBeNull()
    expect(field(el, 'api_key').getAttribute('aria-invalid')).toBe('false')
    expect(el.querySelector('[data-testid="cfg-still-needed"]')!.textContent).toBe('Still needed before saving: Protect API key')
    expect(el.querySelector<HTMLButtonElement>('button[type="submit"]')!.disabled).toBe(true)
    type(el, 'api_key', 'k3y')
    await nextTick()
    expect(el.querySelector('[data-testid="cfg-still-needed"]')).toBeNull()
    expect(el.querySelector('#cfg-api_key-help')!.textContent).toBe('Create one in Settings > Integrations.')
  })

  describe('lists of entries', () => {
    const bmcs: JsonSchema = { type: 'object', properties: {
      bmcs: { type: 'array', title: 'BMCs', maxItems: 2, items: { type: 'object', title: 'BMC', required: ['address', 'username', 'password'], properties: {
        address: { type: 'string', title: 'Address' },
        username: { type: 'string', title: 'User name' },
        password: { type: 'string', title: 'Password', format: 'password' },
        cert_sha256: { type: 'string', title: 'Fingerprint' },
      } } },
      hosts: { type: 'array', items: { type: 'string' }, title: 'Older addresses', deprecated: true },
      password: { type: 'string', format: 'password', title: 'Older password', deprecated: true },
    } }

    function mountEntries(value: Record<string, unknown>, secrets?: ConfigSecrets, found?: string[]) {
      const saved: Record<string, unknown>[] = []
      const el = document.createElement('div')
      document.body.appendChild(el)
      app = createApp(ConfigForm, { schema: bmcs, value, secrets, found, onSave: (c: Record<string, unknown>) => saved.push(c) })
      app.use(createPinia()).mount(el)
      return { el, saved }
    }

    it('keeps each entry\'s saved password while its address and user stay', async () => {
      const { el, saved } = mountEntries(
        { bmcs: [{ address: '10.0.0.2', username: 'ADMIN' }, { address: '10.0.0.3', username: 'ops' }] },
        { bmcs: [{ password: true }, { password: true }] },
      )
      await nextTick()
      expect(field(el, 'bmcs-0-address').value).toBe('10.0.0.2')
      expect(field(el, 'bmcs-0-password').value).toBe('')
      expect(field(el, 'bmcs-0-password').placeholder).toBe('••••••••')
      expect(el.querySelector('[data-testid="cfg-bmcs-0"]')!.textContent).toContain('Saved; leave empty to keep it.')
      // A new user on the second BMC needs its password again.
      type(el, 'bmcs-1-username', 'operator')
      await nextTick()
      expect(field(el, 'bmcs-1-password').placeholder).toBe('')
      expect(el.querySelector('#cfg-bmcs-err')!.textContent).toBe('BMC 2 still needs: Password')
      expect(el.querySelector<HTMLButtonElement>('button[type="submit"]')!.disabled).toBe(true)
      type(el, 'bmcs-1-password', 'n3w')
      await submit(el)
      expect(saved[0]!.bmcs).toEqual([
        { address: '10.0.0.2', username: 'ADMIN' },
        { address: '10.0.0.3', username: 'operator', password: 'n3w' },
      ])
    })

    it('adds and removes entries, up to the limit, and drops blank ones', async () => {
      const { el, saved } = mountEntries({}, undefined, ['10.0.0.9'])
      await nextTick()
      const add = el.querySelector<HTMLButtonElement>('[data-testid="cfg-bmcs-add"]')!
      expect(add.textContent).toContain('BMC')
      el.querySelector<HTMLButtonElement>('[data-testid="cfg-bmcs-found"] button')!.click()
      await nextTick()
      expect(field(el, 'bmcs-0-address').value).toBe('10.0.0.9')
      expect(el.querySelector('[data-testid="cfg-bmcs-found"]')).toBeNull()
      add.click()
      await nextTick()
      expect(add.disabled).toBe(true)
      type(el, 'bmcs-0-username', ' ADMIN ')
      type(el, 'bmcs-0-password', 'pw')
      await submit(el)
      expect(saved[0]!.bmcs).toEqual([{ address: '10.0.0.9', username: 'ADMIN', password: 'pw' }])
      el.querySelector<HTMLButtonElement>('[data-testid="cfg-bmcs-0-remove"]')!.click()
      await nextTick()
      expect(field(el, 'bmcs-0-address').value).toBe('')
      expect(add.disabled).toBe(false)
    })

    it('shows older settings only while they hold something, and saves them back', async () => {
      const fresh = mountEntries({})
      await nextTick()
      expect(fresh.el.querySelector('[data-testid="cfg-hosts"]')).toBeNull()
      expect(fresh.el.querySelector('[data-testid="cfg-password"]')).toBeNull()
      app!.unmount()
      document.body.innerHTML = ''
      const { el, saved } = mountEntries({ hosts: ['10.0.0.2'] }, { password: true })
      await nextTick()
      expect(field(el, 'hosts').value).toBe('10.0.0.2')
      expect(field(el, 'password')).not.toBeNull()
      await submit(el)
      expect(saved[0]).toMatchObject({ hosts: ['10.0.0.2'], bmcs: [] })
      expect(saved[0]).not.toHaveProperty('password')
    })
  })
})
