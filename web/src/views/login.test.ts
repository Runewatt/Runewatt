import { afterEach, describe, expect, it, vi } from 'vitest'
import { createApp, nextTick, type App } from 'vue'
import { createPinia } from 'pinia'

// The demo site build sets VITE_DEMO_SITE; here each test picks.
const site = vi.hoisted(() => ({ demo: false }))
vi.mock('@/utils/demoSite', () => ({
  get demoSite() {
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
  it('asks for a username and password, or a token instead', async () => {
    site.demo = false
    const el = await mount()
    expect(el.querySelector('[data-testid="sign-in"] input[autocomplete="username"]')).not.toBeNull()
    expect(el.querySelector('[data-testid="sign-in"] input[type="password"][autocomplete="current-password"]')).not.toBeNull()
    expect(el.textContent).toContain('Explore the demo house')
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
    set('input[autocomplete="username"]', ' sam ')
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
})
