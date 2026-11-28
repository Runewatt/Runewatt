import { describe, expect, it } from 'vitest'
import demo from './demo-settings.json'
import { fold, matchesAll, parse, queryWords, sections, type SettingsView } from './model'

const view = demo as unknown as SettingsView

describe('settings model', () => {
  it('groups a page into its sections in order', () => {
    const s = sections(view, 'network')
    expect(s.length).toBeGreaterThan(1)
    expect(s.flatMap((x) => x.settings).every((x) => x.page === 'network')).toBe(true)
    expect(s.flatMap((x) => x.settings.map((y) => y.key))).toContain('lan_advertise_ip')
  })

  it('every setting belongs to a declared page', () => {
    const pages = new Set(view.pages.map((p) => p.id))
    for (const s of view.settings) expect(pages.has(s.page), s.key).toBe(true)
  })

  it('search folds case and accents and needs every word', () => {
    expect(fold('Résumé ÉCRAN')).toBe('resume ecran')
    const w = queryWords('  announce   ADDRESS ')
    expect(w).toEqual(['announce', 'address'])
    expect(matchesAll('Announce address — the address plugins announce over mDNS', w)).toBe(true)
    expect(matchesAll('Announce only', w)).toBe(false)
  })

  it('checks values before sending them', () => {
    expect(parse('12', { type: 'int', min: 1, max: 20 })).toEqual({ ok: true, value: 12 })
    expect(parse('1.5', { type: 'int', min: 1, max: 20 }).ok).toBe(false)
    expect(parse('40', { type: 'int', min: 1, max: 20 }).ok).toBe(false)
    expect(parse('', { type: 'ip' })).toEqual({ ok: true, value: '' })
    expect(parse('192.168.1.300', { type: 'ip' }).ok).toBe(false)
    expect(parse('fe80::1', { type: 'ip' }).ok).toBe(true)
    expect(parse('a.lan, b.lan\na.lan', { type: 'host_list' })).toEqual({ ok: true, value: ['a.lan', 'b.lan'] })
    expect(parse('bad host', { type: 'host_list' }).ok).toBe(false)
    expect(parse('ftp://x', { type: 'text', min_len: 0, max_len: 99, format: 'url' }).ok).toBe(false)
    expect(parse(' ', { type: 'text', min_len: 1, max_len: 99, format: null }).ok).toBe(false)
  })

  it('default values pass the client-side checks', () => {
    for (const s of view.settings) {
      const raw = Array.isArray(s.default) ? s.default.join('\n') : typeof s.default === 'boolean' ? s.default : String(s.default)
      expect(parse(raw, s.kind).ok, s.key).toBe(true)
    }
  })
})
