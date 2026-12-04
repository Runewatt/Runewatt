import { afterEach, describe, expect, it, vi } from 'vitest'
import { openRadioPage } from './radioPage'

const session = { freshHttpSession: async () => ({ baseUrl: 'https://runewatt.example', token: 'admin-token' }) }
afterEach(() => { vi.restoreAllMocks(); vi.unstubAllGlobals() })

describe('openRadioPage', () => {
  it('bootstraps with the admin token and browser cookies before navigating', async () => {
    const tab = { opener: {} as unknown, location: { href: 'about:blank' }, close: vi.fn() }
    vi.spyOn(window, 'open').mockReturnValue(tab as unknown as Window)
    const fetch = vi.fn(async () => ({ ok: true, json: async () => ({ path: '/api/radios/zigbee/ui/abc/' }) }))
    vi.stubGlobal('fetch', fetch)
    expect(await openRadioPage(session, 'zigbee')).toBeNull()
    expect(fetch).toHaveBeenCalledWith(new URL('https://runewatt.example/api/radios/zigbee/session'), {
      method: 'POST', credentials: 'include', headers: { Authorization: 'Bearer admin-token' },
    })
    expect(tab.location.href).toBe('https://runewatt.example/api/radios/zigbee/ui/abc/')
    expect(tab.opener).toBeNull()
    expect(tab.location.href).not.toContain('admin-token')
  })

  it('returns a same-browser fallback link when popups are blocked', async () => {
    vi.spyOn(window, 'open').mockReturnValue(null)
    vi.stubGlobal('fetch', vi.fn(async () => ({ ok: true, json: async () => ({ path: '/api/radios/zwave/ui/x/' }) })))
    expect(await openRadioPage(session, 'zwave')).toBe('https://runewatt.example/api/radios/zwave/ui/x/')
  })

  it('refuses insecure transport or a refused admin session and closes the blank tab', async () => {
    const tab = { opener: {}, location: { href: '' }, close: vi.fn() }
    vi.spyOn(window, 'open').mockReturnValue(tab as unknown as Window)
    const fetch = vi.fn(async () => ({ ok: false, status: 403 }))
    vi.stubGlobal('fetch', fetch)
    await expect(openRadioPage({ freshHttpSession: async () => ({ baseUrl: 'http://house.local', token: 'token' }) }, 'zigbee')).rejects.toThrow('HTTPS')
    expect(fetch).not.toHaveBeenCalled()
    await expect(openRadioPage(session, 'zigbee')).rejects.toThrow('administrator')
    expect(tab.close).toHaveBeenCalledTimes(2)
  })
})
