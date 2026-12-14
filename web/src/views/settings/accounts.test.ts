import { afterEach, describe, expect, it, vi } from 'vitest'
import { createApp, nextTick, type App } from 'vue'
import { createPinia } from 'pinia'
import { createMemoryHistory, createRouter } from 'vue-router'
import AccountsView from './AccountsView.vue'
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

/** The page in the demo house, where you're Sam, its owner. `before` runs once connected, before the page asks. */
async function mount(before?: () => void | Promise<void>) {
  const el = document.createElement('div')
  document.body.appendChild(el)
  const router = createRouter({ history: createMemoryHistory(), routes: [{ path: '/settings/accounts', component: AccountsView }] })
  await router.push('/settings/accounts')
  app = createApp(AccountsView).use(createPinia()).use(router)
  await useHass().connectDemo()
  await before?.()
  app.mount(el)
  await until(() => !!el.querySelector('[aria-label="Your account"]'))
  return el
}

const q = <T extends Element = HTMLElement>(sel: string) => document.body.querySelector<T>(sel)
function fill(sel: string, v: string) {
  const i = q<HTMLInputElement>(sel)!
  i.value = v
  i.dispatchEvent(new Event('input'))
}
function submit(sel: string) {
  q<HTMLFormElement>(sel)!.dispatchEvent(new Event('submit', { cancelable: true }))
}
const row = (name: string) => [...document.body.querySelectorAll<HTMLElement>('[aria-label="People"] .people li')].find((li) => li.querySelector('strong')?.textContent === name)

describe('the accounts page', () => {
  it('lists everyone, and adds someone with a username and password', async () => {
    const el = await mount()
    await until(() => !!row('Jordan'))
    expect(row('Sam Rivera')?.textContent).toContain('Owner')
    expect(row('Riley')?.textContent).toContain('No password yet')
    expect(row('Riley')?.textContent).toContain('Turned off')
    expect(el.querySelector('[data-testid="change-password"]')).not.toBeNull()

    q<HTMLButtonElement>('[data-testid="add-person"]')!.click()
    await nextTick()
    fill('[data-testid="add-form"] input[maxlength="64"]', 'Casey')
    const [user, pass, again] = [...document.body.querySelectorAll<HTMLInputElement>('[data-testid="add-form"] input:not([type="checkbox"])')].slice(1)
    user!.value = 'Casey'
    user!.dispatchEvent(new Event('input'))
    pass!.value = 'short'
    pass!.dispatchEvent(new Event('input'))
    again!.value = 'short'
    again!.dispatchEvent(new Event('input'))
    submit('[data-testid="add-form"]')
    await nextTick()
    expect(q('[data-testid="add-form"] [role="alert"]')?.textContent).toContain('at least 8')

    pass!.value = again!.value = 'correct horse'
    pass!.dispatchEvent(new Event('input'))
    again!.dispatchEvent(new Event('input'))
    submit('[data-testid="add-form"]')
    await until(() => !!row('Casey'))
    expect(row('Casey')?.textContent).toContain('casey')
    expect(row('Casey')?.textContent).toContain('Member')
    await until(() => q('[data-testid="add-form"]') === null)

    // A taken username is said so, and leaves no account behind.
    q<HTMLButtonElement>('[data-testid="add-person"]')!.click()
    await nextTick()
    const inputs = [...document.body.querySelectorAll<HTMLInputElement>('[data-testid="add-form"] input:not([type="checkbox"])')]
    for (const [i, v] of ['Casey Two', 'casey', 'correct horse', 'correct horse'].entries()) {
      inputs[i]!.value = v
      inputs[i]!.dispatchEvent(new Event('input'))
    }
    submit('[data-testid="add-form"]')
    await until(() => !!q('[data-testid="add-form"] [role="alert"]'))
    expect(q('[data-testid="add-form"] [role="alert"]')?.textContent).toContain('That username is taken.')
    expect(row('Casey Two')).toBeUndefined()
  })

  it('makes someone an admin, turns them off, resets their password and removes them', async () => {
    await mount()
    await until(() => !!row('Jordan'))
    row('Jordan')!.querySelector<HTMLButtonElement>('button')!.click()
    await nextTick()
    q<HTMLInputElement>('[data-testid="edit-details"] input[type="radio"][value="true"]')
    const admin = [...document.body.querySelectorAll<HTMLInputElement>('[data-testid="edit-details"] input[type="radio"]')][0]!
    admin.checked = true
    admin.dispatchEvent(new Event('change'))
    const active = q<HTMLInputElement>('[data-testid="active"]')!
    active.checked = false
    active.dispatchEvent(new Event('change'))
    submit('[data-testid="edit-details"]')
    await until(() => !!row('Jordan')?.textContent?.includes('Turned off'))
    expect(row('Jordan')?.textContent).toContain('Admin')

    const [pw, again] = [...document.body.querySelectorAll<HTMLInputElement>('[data-testid="edit-password"] input')]
    pw!.value = again!.value = 'a new password'
    pw!.dispatchEvent(new Event('input'))
    again!.dispatchEvent(new Event('input'))
    submit('[data-testid="edit-password"]')
    await until(() => document.body.textContent!.includes('signed out everywhere'))

    fill('[data-testid="edit-username"] input', 'Jo')
    submit('[data-testid="edit-username"]')
    await until(() => !!row('Jordan')?.textContent?.includes('jo') && !row('Jordan')?.textContent?.includes('jordan'))

    q<HTMLButtonElement>('[data-testid="remove"]')!.click()
    await nextTick()
    q<HTMLButtonElement>('[data-testid="remove-confirm"]')!.click()
    await until(() => !row('Jordan'))
  })

  it('gives someone without a password a username and password', async () => {
    await mount()
    await until(() => !!row('Riley'))
    row('Riley')!.querySelector<HTMLButtonElement>('button')!.click()
    await nextTick()
    expect(q('[data-testid="edit-username"]')).toBeNull()
    const [user, pw, again] = [...document.body.querySelectorAll<HTMLInputElement>('[data-testid="edit-password"] input')]
    for (const [i, v] of [[user, 'riley'], [pw, 'riley horse'], [again, 'riley horse']] as const) {
      i!.value = v
      i!.dispatchEvent(new Event('input'))
    }
    submit('[data-testid="edit-password"]')
    await until(() => !!row('Riley')?.querySelector('small')?.textContent?.includes('riley'))
  })

  it('never lets the owner lose their access', async () => {
    await mount()
    await until(() => !!row('Sam Rivera'))
    row('Sam Rivera')!.querySelector<HTMLButtonElement>('button')!.click()
    await nextTick()
    expect(q<HTMLFieldSetElement>('[data-testid="edit-details"] fieldset')!.disabled).toBe(true)
    expect(q<HTMLInputElement>('[data-testid="active"]')!.disabled).toBe(true)
    expect(q('[data-testid="remove"]')).toBeNull()
    expect(q('[data-testid="edit-sheet"]')?.textContent).toContain('The owner is always an admin')
  })

  it('changes your own password, after checking the current one', async () => {
    await mount()
    const set = (cur: string, next: string, again = next) => {
      const [a, b, c] = [...document.body.querySelectorAll<HTMLInputElement>('[data-testid="change-password"] input')]
      for (const [i, v] of [[a, cur], [b, next], [c, again]] as const) {
        i!.value = v
        i!.dispatchEvent(new Event('input'))
      }
      submit('[data-testid="change-password"]')
    }
    set('demo-house', 'one horse', 'another horse')
    await nextTick()
    expect(q('[aria-label="Your account"] [role="alert"]')?.textContent).toContain('aren’t the same')
    set('wrong', 'a fine password')
    await until(() => !!q('[aria-label="Your account"] [role="alert"]')?.textContent?.includes('current password isn’t right'))
    set('demo-house', 'a fine password')
    await until(() => !!q('[aria-label="Your account"] [role="status"]'))
    expect(q('[aria-label="Your account"] [role="status"]')?.textContent).toContain('signed out everywhere else')
    // Tokens made while signed in stay; it says where to look.
    expect(q('[data-testid="tokens-stay"] a')?.getAttribute('href')).toBe('/settings/tokens')
    // Back as it was, for the other tests in this demo house.
    set('a fine password', 'demo-house')
    await until(() => q<HTMLInputElement>('[data-testid="change-password"] input')!.value === '')
  })

  it('a member sees only their own account', async () => {
    const el = await mount(() => {
      const conn = useHass().conn!
      const real = conn.sendMessagePromise.bind(conn)
      vi.spyOn(conn, 'sendMessagePromise').mockImplementation(((msg: { type: string }) =>
        msg.type === 'auth/current_user'
          ? Promise.resolve({ id: 'u2', name: 'Jordan', is_owner: false, is_admin: false, credentials: [] })
          : real(msg)) as typeof conn.sendMessagePromise)
    })
    await nextTick()
    expect(el.querySelector('[aria-label="People"]')).toBeNull()
    expect(el.textContent).toContain('An admin can give you a username and password')
  })

  it('offers the owner with a password to revoke the first-run token', async () => {
    const revoked: unknown[] = []
    const firstRun = { id: 'tok_first', name: 'initial owner token', hint: 'abcd', scopes: ['admin'], created_at: new Date().toISOString(), created_by: 'u1', expires_at: null, last_used_at: null, kind: 'user' }
    // Someone else's token with the same name isn't it.
    const lookalike = { ...firstRun, id: 'tok_other', created_by: 'u2' }
    let list = [lookalike, firstRun]
    const el = await mount(() => {
      const conn = useHass().conn!
      const real = conn.sendMessagePromise.bind(conn)
      vi.spyOn(conn, 'sendMessagePromise').mockImplementation(((msg: Record<string, unknown> & { type: string }) => {
        if (msg.type === 'runewatt/tokens/list') return Promise.resolve(list)
        if (msg.type === 'runewatt/tokens/revoke') {
          revoked.push(msg.token_id)
          list = list.filter((t) => t.id !== msg.token_id)
          return Promise.resolve({})
        }
        return real(msg)
      }) as typeof conn.sendMessagePromise)
    })
    await until(() => !!el.querySelector('[data-testid="first-run-token"]'))
    q<HTMLButtonElement>('[data-testid="revoke-first-run"]')!.click()
    await until(() => !!q('[data-testid="revoke-first-run-confirm"]'))
    q<HTMLButtonElement>('[data-testid="revoke-first-run-confirm"]')!.click()
    await until(() => !el.querySelector('[data-testid="first-run-token"]'))
    expect(revoked).toEqual(['tok_first'])
  })

  // The owner starts with only the token printed on first start.
  it('the owner gives themself a username and password', async () => {
    const sent: Record<string, unknown>[] = []
    const el = await mount(() => {
      const conn = useHass().conn!
      const real = conn.sendMessagePromise.bind(conn)
      vi.spyOn(conn, 'sendMessagePromise').mockImplementation(((msg: Record<string, unknown> & { type: string }) => {
        sent.push(msg)
        if (msg.type === 'auth/current_user') return Promise.resolve({ id: 'u1', name: 'Sam Rivera', is_owner: true, is_admin: true, credentials: [] })
        if (msg.type === 'config/auth_provider/homeassistant/create') return Promise.resolve(null)
        if (msg.type === 'config/auth/list')
          return real(msg).then((l) => (l as { id: string }[]).map((a) => (a.id === 'u1' ? { ...a, username: null } : a)))
        return real(msg)
      }) as typeof conn.sendMessagePromise)
    })
    await until(() => !!el.querySelector('[data-testid="give-myself"]'))
    const [u, p, a] = [...el.querySelectorAll<HTMLInputElement>('[data-testid="give-myself"] input')]
    for (const [i, v] of [[u, 'Sam'], [p, 'correct horse'], [a, 'correct horse']] as const) {
      i!.value = v
      i!.dispatchEvent(new Event('input'))
    }
    submit('[data-testid="give-myself"]')
    await until(() => !!el.querySelector('[aria-label="Your account"] [role="status"]'))
    expect(el.querySelector('[aria-label="Your account"] [role="status"]')?.textContent).toContain('Sign in as sam')
    expect(sent.find((m) => m.type === 'config/auth_provider/homeassistant/create')).toMatchObject({ user_id: 'u1', username: 'Sam', password: 'correct horse' })
  })

  it('lists your passkeys, renames and removes them', async () => {
    const el = await mount()
    await until(() => !!el.querySelector('[data-passkey="pk-demo-phone"]'))
    const key = () => el.querySelector<HTMLElement>('[data-passkey="pk-demo-phone"]')
    expect(key()!.textContent).toContain('Safari on iPhone')
    expect(key()!.textContent).toContain('runewatt.github.io')
    // This test browser has no passkeys: it says so instead of offering to add one.
    expect(el.querySelector('[data-testid="passkey-why-not"]')?.textContent).toContain('doesn’t support passkeys')
    expect(el.querySelector('[data-testid="add-passkey"]')).toBeNull()

    key()!.querySelector<HTMLButtonElement>('[aria-label="Rename Safari on iPhone"]')!.click()
    await nextTick()
    fill('[data-testid="rename-passkey"] input', 'My phone')
    submit('[data-testid="rename-passkey"]')
    await until(() => !!key()?.textContent?.includes('My phone') && !q('[data-testid="rename-passkey"]'))

    key()!.querySelector<HTMLButtonElement>('[aria-label="Remove My phone"]')!.click()
    await nextTick()
    q<HTMLButtonElement>('[data-testid="remove-passkey-confirm"]')!.click()
    await until(() => !key())
  })

  it('adds a passkey made on this device', async () => {
    vi.stubGlobal('PublicKeyCredential', class {})
    const buf = (...b: number[]) => new Uint8Array(b).buffer
    const create = vi.fn(async () => ({ id: 'AQ', rawId: buf(1), type: 'public-key', response: { clientDataJSON: buf(2), attestationObject: buf(3) } }))
    vi.stubGlobal('navigator', { ...navigator, userAgent: 'Mozilla/5.0 (X11; Linux x86_64; rv:133.0) Gecko/20100101 Firefox/133.0', credentials: { create } })
    const sent: Record<string, unknown>[] = []
    const kept: Record<string, unknown>[] = []
    const el = await mount(() => {
      const conn = useHass().conn!
      const real = conn.sendMessagePromise.bind(conn)
      vi.spyOn(conn, 'sendMessagePromise').mockImplementation(((msg: Record<string, unknown> & { type: string }) => {
        sent.push(msg)
        if (msg.type === 'runewatt/passkeys/add/start')
          return Promise.resolve({ challenge: 'AQID', rp: { id: 'localhost', name: 'Runewatt' }, user: { id: 'dTE', name: 'sam', displayName: 'Sam' }, pubKeyCredParams: [] })
        if (msg.type === 'runewatt/passkeys/add/finish') {
          kept.push({ id: 'AQ', name: msg.name, rp_id: 'localhost', created_at: '2026-11-28T12:00:00Z', last_used_at: null })
          return Promise.resolve(kept[0])
        }
        if (msg.type === 'runewatt/passkeys/list') return Promise.resolve(kept)
        return real(msg)
      }) as typeof conn.sendMessagePromise)
    })
    await until(() => !!el.querySelector('[data-testid="add-passkey"]'))
    q<HTMLButtonElement>('[data-testid="add-passkey"]')!.click()
    await until(() => !!el.querySelector('[data-passkey="AQ"]'))
    expect(sent.find((m) => m.type === 'runewatt/passkeys/add/start')).toMatchObject({ origin: location.origin })
    expect(sent.find((m) => m.type === 'runewatt/passkeys/add/finish')).toMatchObject({
      name: 'Firefox on Linux',
      credential: { id: 'AQ', rawId: 'AQ', type: 'public-key', response: { clientDataJSON: 'Ag', attestationObject: 'Aw' } },
    })
    expect(create).toHaveBeenCalledOnce()
    expect(el.querySelector('[data-passkey="AQ"]')?.textContent).toContain('Firefox on Linux')
  })

  it('shows who’s home, and adds, changes and removes people', async () => {
    const el = await mount()
    await until(() => !!el.querySelector('[data-person="p-alex"]'))
    expect(el.querySelector('[data-person="p-alex"]')!.textContent).toContain('Home')
    const sam = el.querySelector('[data-person="p-sam"]')!.textContent!
    expect(sam).toContain('Pixel 8')
    expect(sam).toContain('Sam Rivera')

    ;(el.querySelector('[data-testid="add-someone"]') as HTMLButtonElement).click()
    await until(() => !!q('[data-testid="person-form"]'))
    const accounts = [...q<HTMLSelectElement>('[data-testid="person-account"]')!.options].map((o) => o.textContent)
    expect(accounts, 'only accounts no one else has').toEqual(['None', 'Riley'])
    fill('[data-testid="person-form"] input.input', 'Robin')
    q<HTMLFormElement>('[data-testid="person-form"]')!.requestSubmit()
    await until(() => el.textContent!.includes('Robin'))
    const robin = [...el.querySelectorAll<HTMLElement>('[data-person]')].find((li) => li.textContent!.includes('Robin'))!
    expect(robin.textContent).toContain('No trackers')

    ;(robin.querySelector('button') as HTMLButtonElement).click()
    await until(() => !!q('[data-testid="remove-person"]'))
    q<HTMLButtonElement>('[data-testid="remove-person"]')!.click()
    await nextTick()
    expect(q('[data-testid="remove-person"]')!.textContent).toContain('Remove Robin?')
    q<HTMLButtonElement>('[data-testid="remove-person"]')!.click()
    await until(() => !el.querySelector('[data-testid="person-list"]')!.textContent!.includes('Robin'))
  })
})
