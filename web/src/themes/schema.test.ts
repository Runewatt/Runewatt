import { describe, expect, it } from 'vitest'
import { contrastRatio, isColor, validateTheme } from './schema'
import { BUILTIN_THEMES } from './builtin'

const base = () => ({
  id: 'my-theme',
  name: 'Mine',
  scheme: 'dark',
  tokens: { ...BUILTIN_THEMES.find((t) => t.id === 'dusk')!.tokens },
})

describe('theme validation', () => {
  it('accepts every built-in theme without contrast errors', () => {
    for (const t of BUILTIN_THEMES) {
      const r = validateTheme(t)
      expect(r.ok, `${t.id}: ${!r.ok ? r.errors.join('; ') : ''}`).toBe(true)
    }
  })

  it('accepts a minimal valid theme', () => {
    const r = validateTheme(base())
    expect(r.ok).toBe(true)
  })

  it('rejects non-objects and missing fields with readable errors', () => {
    expect(validateTheme('nope')).toEqual({ ok: false, errors: ['A theme must be a JSON object.'] })
    const r = validateTheme({ name: '', scheme: 'sepia' })
    expect(r.ok).toBe(false)
    if (!r.ok) {
      expect(r.errors.some((e) => e.includes('"id"'))).toBe(true)
      expect(r.errors.some((e) => e.includes('"scheme"'))).toBe(true)
      expect(r.errors.some((e) => e.includes('"tokens"'))).toBe(true)
    }
  })

  it('rejects CSS injection in colour values', () => {
    const t = base()
    t.tokens.bg = 'red; background: url(https://evil.example/x)'
    const r = validateTheme(t)
    expect(r.ok).toBe(false)
    expect(isColor('#fff}body{display:none')).toBe(false)
    expect(isColor('url(x)')).toBe(false)
  })

  it('accepts hex, rgb(), hsl() and oklch() colours', () => {
    for (const c of ['#abc', '#aabbcc', '#aabbcc80', 'rgb(1, 2, 3)', 'rgb(1 2 3 / 50%)', 'hsl(210 40% 50%)', 'oklch(70% 0.1 250)']) expect(isColor(c), c).toBe(true)
  })

  it('fails low text contrast and warns on muted contrast', () => {
    const t = base()
    t.tokens.ink = '#3a3f60'
    const r = validateTheme(t)
    expect(r.ok).toBe(false)
    if (!r.ok) expect(r.errors[0]).toMatch(/contrast/)

    const t2 = base()
    t2.tokens['ink-muted'] = '#3b4066'
    const r2 = validateTheme(t2)
    expect(r2.ok).toBe(true)
    if (r2.ok) expect(r2.warnings.some((w) => w.startsWith('ink-muted'))).toBe(true)
  })

  it('validates optional radius, font and effects', () => {
    const r = validateTheme({ ...base(), radius: { s: -1 }, font: { display: 'comic' }, effects: { glow: 9, outline: 'yes' } })
    expect(r.ok).toBe(false)
    if (!r.ok) expect(r.errors).toHaveLength(4)
    const ok = validateTheme({ ...base(), radius: { s: 2, m: 4 }, font: { body: 'serif' }, effects: { glow: 0 } })
    expect(ok.ok && ok.theme.radius).toEqual({ s: 2, m: 4 })
  })

  it('ignores unknown tokens with a warning', () => {
    const t = base() as ReturnType<typeof base> & { tokens: Record<string, string> }
    t.tokens.sparkle = '#fff'
    const r = validateTheme(t)
    expect(r.ok && r.warnings[0]).toMatch(/sparkle/)
    expect(r.ok && 'sparkle' in r.theme.tokens).toBe(false)
  })

  it('computes WCAG contrast', () => {
    expect(contrastRatio('#000', '#fff')!.toFixed(1)).toBe('21.0')
    expect(contrastRatio('oklch(50% 0.1 10)', '#fff')).toBeNull()
  })
})
