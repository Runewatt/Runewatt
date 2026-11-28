import { describe, expect, it } from 'vitest'
import { buildShareUrl, parseShareScope, readShareHash, sharedDashboards, sharePath, shareScope, shareVerdict, type ShareInfo } from './link'

const TOKEN = 'runewatt_abcDEF123_-xyz789'

describe('share links', () => {
  it('round-trips the scope', () => {
    expect(shareScope('guest', false)).toBe('dashboard:guest')
    expect(parseShareScope(shareScope('guest', true))).toEqual({ dashboardId: 'guest', control: true })
    expect(parseShareScope('states:read:*')).toBeNull()
    expect(sharedDashboards(['dashboard:guest', 'dashboard:kitchen:control'])).toEqual([
      { dashboardId: 'guest', control: false },
      { dashboardId: 'kitchen', control: true },
    ])
  })

  it('opens the first dashboard at /share and the others by id', () => {
    const info = { dashboards: [{ id: 'guest', control: false }, { id: 'kitchen', control: true }] } as ShareInfo
    expect(sharePath(info, 'guest')).toBe('/share')
    expect(sharePath(info, 'kitchen')).toBe('/share/kitchen')
  })

  it('keeps the token in the fragment and adds the server only when it differs', () => {
    const same = buildShareUrl('http://runewatt.local/', TOKEN, 'http://runewatt.local')
    expect(same).toBe(`http://runewatt.local/share#k=${TOKEN}`)
    const dev = buildShareUrl('http://localhost:5173', TOKEN, 'http://127.0.0.1:8123')
    expect(readShareHash(new URL(dev).hash)).toEqual({ token: TOKEN, server: 'http://127.0.0.1:8123' })
  })

  it('refuses malformed fragments and odd servers', () => {
    expect(readShareHash('#k=nope')).toBeNull()
    expect(readShareHash('')).toBeNull()
    expect(readShareHash(`#k=${TOKEN}&s=javascript:alert(1)`)).toEqual({ token: TOKEN, server: null })
  })

  it('mirrors the server verdict', () => {
    const info: ShareInfo = {
      dashboards: [{ id: 'guest', control: true }], control: true, pin: true, name: 'Guests', expires_at: null,
      calls: [
        { service: 'light.toggle', entity_id: 'light.lamp', pin: false },
        { service: 'lock.unlock', entity_id: 'lock.door', pin: true },
      ],
    }
    expect(shareVerdict(info, 'light.toggle', ['light.lamp'])).toBe('ok')
    expect(shareVerdict(info, 'lock.unlock', ['lock.door'])).toBe('pin')
    expect(shareVerdict(info, 'light.toggle', ['light.lamp', 'light.other'])).toBe('no')
    expect(shareVerdict(info, 'light.toggle', [])).toBe('no')
    expect(shareVerdict(null, 'light.toggle', ['light.lamp'])).toBe('no')
  })
})
