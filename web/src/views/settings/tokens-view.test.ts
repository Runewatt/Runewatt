import { afterEach, describe, expect, it, vi } from 'vitest'
import { createApp, nextTick, type App } from 'vue'
import { createPinia } from 'pinia'
import { createMemoryHistory, createRouter } from 'vue-router'
import TokensView from './TokensView.vue'
import { useTokens } from '@/stores/tokens'
import type { TokenRecord } from '@/tokens/model'

let app: App | null = null
afterEach(() => {
  app?.unmount()
  app = null
  document.body.innerHTML = ''
})

const record = (over: Partial<TokenRecord>): TokenRecord => ({
  id: 'tok_1',
  name: 'Kitchen tablet',
  hint: 'abcd',
  scopes: ['states:read:*'],
  created_at: new Date().toISOString(),
  created_by: 'u1',
  expires_at: null,
  last_used_at: null,
  kind: 'user',
  ...over,
})

describe('the access tokens page', () => {
  // Signing in with a password makes a session; the page must show it, not break on it.
  it('lists the devices signed in with a password', async () => {
    const el = document.createElement('div')
    document.body.appendChild(el)
    const router = createRouter({ history: createMemoryHistory(), routes: [{ path: '/settings/tokens', component: TokensView }] })
    await router.push('/settings/tokens')
    app = createApp(TokensView).use(createPinia()).use(router)
    const tokens = useTokens()
    vi.spyOn(tokens, 'refresh').mockResolvedValue()
    tokens.list = [
      record({ id: 'tok_s', name: 'Firefox on Linux', kind: 'session', scopes: ['admin'], expires_at: new Date(Date.now() + 80 * 86_400_000).toISOString() }),
      record({}),
    ]
    app.mount(el)
    await nextTick()
    expect(el.textContent).toContain('Firefox on Linux')
    expect(el.textContent).toContain('Signed in with a password')
    expect(el.textContent).toContain('Kitchen tablet')
  })
})
