import { afterEach, describe, expect, it, vi } from 'vitest'
import { createApp, nextTick, type App } from 'vue'
import { createPinia } from 'pinia'

// The demo site build sets VITE_DEMO_SITE; here each test picks.
const site = vi.hoisted(() => ({ demo: false }))
vi.mock('@/utils/demoSite', () => ({
  get demoSite() {
    return site.demo
  },
  get demoAllowed() {
    return site.demo
  },
  publicUrl: (p: string) => '/' + p,
}))

const { default: LoginView } = await import('./LoginView.vue')

let app: App | null = null
afterEach(() => {
  app?.unmount()
  app = null
  document.body.innerHTML = ''
  vi.unstubAllGlobals()
  vi.restoreAllMocks()
})

async function mount(): Promise<HTMLElement> {
  const el = document.createElement('div')
  document.body.appendChild(el)
  app = createApp(LoginView).use(createPinia())
  app.mount(el)
  await nextTick()
  return el
}

describe('sign-in', () => {
  it('returns an unfinished home to token verification before account setup', async () => {
    site.demo = false
    vi.stubGlobal('fetch', vi.fn().mockResolvedValue({ ok: true, json: async () => ({ runewatt_setup_required: true }) }))
    const el = await mount()
    await new Promise((r) => setTimeout(r, 0))
    await nextTick()
    expect(el.querySelector('[data-testid="setup-resume"]')?.textContent).toContain('initial_token')
    expect(el.querySelector('[data-testid="token-sign-in"]')).not.toBeNull()
    expect(el.querySelector('[data-testid="sign-in"]')).toBeNull()
    expect(el.textContent).toContain('Continue account setup')
  })

  it('asks for a username and password, or a token instead', async () => {
    site.demo = false
    const el = await mount()
    expect(el.querySelector('[data-testid="sign-in"] input[name="username"]')).not.toBeNull()
    expect(el.querySelector('[data-testid="sign-in"] input[type="password"][autocomplete="current-password"]')).not.toBeNull()
    // The demo house is on the demo site, not in the app people install.
    expect(el.querySelector('button.demo')).toBeNull()
    expect(el.querySelector('a[href="https://runewatt.github.io/Runewatt/"]')).not.toBeNull()
    expect(el.querySelector('[data-testid="first-time"]')?.textContent).toContain('Settings › Accounts')
    ;(el.querySelector('[data-testid="use-token"]') as HTMLButtonElement).click()
    await nextTick()
    expect(el.querySelector('[data-testid="sign-in"]')).toBeNull()
    expect(el.querySelector('[data-testid="token-sign-in"] input[type="password"]')).not.toBeNull()
    ;(el.querySelector('[data-testid="use-password"]') as HTMLButtonElement).click()
    await nextTick()
    expect(el.querySelector('[data-testid="sign-in"]')).not.toBeNull()
  })

  it('signs in through the store and says why it did not work', async () => {
    site.demo = false
    const el = await mount()
    const { useHass } = await import('@/stores/hass')
    const hass = useHass()
    const signIn = vi.spyOn(hass, 'signIn').mockRejectedValue(new Error('That username or password isn’t right.'))
    const set = (sel: string, v: string) => {
      const i = el.querySelector(sel) as HTMLInputElement
      i.value = v
      i.dispatchEvent(new Event('input'))
    }
    set('input[name="username"]', ' sam ')
    set('input[autocomplete="current-password"]', 'wrong horse')
    ;(el.querySelector('[data-testid="sign-in"]') as HTMLFormElement).dispatchEvent(new Event('submit'))
    await new Promise((r) => setTimeout(r, 0))
    await nextTick()
    expect(signIn).toHaveBeenCalledWith(expect.stringMatching(/^http/), 'sam', 'wrong horse')
    expect(el.querySelector('[role="alert"]')?.textContent).toContain('username or password')
    expect((el.querySelector('input[autocomplete="current-password"]') as HTMLInputElement).value).toBe('')
  })

  // A token typed into a page on someone else's domain is a token given away.
  it('never asks for a token on the demo site', async () => {
    site.demo = true
    const el = await mount()
    expect(el.querySelector('input')).toBeNull()
    expect(el.querySelector('form')).toBeNull()
    expect(el.textContent).toContain('Explore the demo house')
    expect(el.querySelector('a[href^="https://github.com/Runewatt/Runewatt"]')).not.toBeNull()
  })

  it('offers a passkey where the browser can use one', async () => {
    site.demo = false
    let el = await mount()
    expect(el.querySelector('[data-testid="passkey-sign-in"]')).toBeNull()
    app?.unmount()
    document.body.innerHTML = ''

    vi.stubGlobal('PublicKeyCredential', class {})
    vi.stubGlobal('navigator', { ...navigator, credentials: {} })
    el = await mount()
    const { useHass } = await import('@/stores/hass')
    const { SignInError } = await import('@/ha/signin')
    const hass = useHass()
    const withPasskey = vi.spyOn(hass, 'signInWithPasskey').mockRejectedValueOnce(new SignInError('canceled', 'canceled'))
    const button = el.querySelector('[data-testid="passkey-sign-in"]') as HTMLButtonElement
    expect(button.textContent).toContain('Sign in with a passkey')
    button.click()
    await nextTick()
    await nextTick()
    expect(withPasskey).toHaveBeenCalledWith(location.origin)
    expect(el.querySelector('[role="alert"]')).toBeNull()
    withPasskey.mockRejectedValueOnce(new Error('That passkey didn’t work. Try again.'))
    button.click()
    await nextTick()
    await nextTick()
    expect(el.querySelector('[role="alert"]')?.textContent).toContain('didn’t work')
  })

  it('lists passkeys in the username field’s autofill, and steps aside for the button', async () => {
    site.demo = false
    vi.stubGlobal('PublicKeyCredential', { isConditionalMediationAvailable: async () => true })
    vi.stubGlobal('navigator', { ...navigator, credentials: {} })
    const { useHass } = await import('@/stores/hass')
    const { SignInError } = await import('@/ha/signin')
    const pinia = createPinia()
    const hass = useHass(pinia)
    const signals: AbortSignal[] = []
    const withPasskey = vi.spyOn(hass, 'signInWithPasskey').mockImplementation(async (_url, use) => {
      if (!use) throw new SignInError('canceled', 'canceled')
      // What the autofill request is, without a browser: wait until it's ended.
      const signal = new AbortController().signal
      await new Promise((_, reject) => {
        void use({ challenge: 'AQ' }).catch(reject)
        signals.push(signal)
      })
    })
    const get = vi.fn((o: CredentialRequestOptions) => new Promise((_, reject) => o.signal?.addEventListener('abort', () => reject(new DOMException('aborted', 'AbortError')))))
    vi.stubGlobal('navigator', { ...navigator, credentials: { get } })
    const el = document.createElement('div')
    document.body.appendChild(el)
    app = createApp(LoginView).use(pinia)
    app.mount(el)
    await vi.waitFor(() => expect(get).toHaveBeenCalled())
    expect(el.querySelector('input[name="username"]')?.getAttribute('autocomplete')).toBe('username webauthn')
    expect(withPasskey).toHaveBeenCalledWith(location.origin, expect.any(Function))
    const request = get.mock.calls[0]![0]
    expect(request.mediation).toBe('conditional')

    // The button's own request needs the browser to itself: the waiting one ends first.
    ;(el.querySelector('[data-testid="passkey-sign-in"]') as HTMLButtonElement).click()
    expect(request.signal?.aborted).toBe(true)
    await vi.waitFor(() => expect(get).toHaveBeenCalledTimes(2)) // and waits again after
    expect(el.querySelector('[role="alert"]')).toBeNull()
  })
})
