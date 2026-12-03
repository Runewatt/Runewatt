import { describe, expect, it } from 'vitest'
import { auditTheme, backdropFields, contrastRatio, isColor, mixOver, validateTheme } from './schema'
import { BUILTIN_THEMES } from './builtin'
import { pageArt, themeVars } from './apply'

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

  it('rejects CSS injection in color values', () => {
    const t = base()
    t.tokens.bg = 'red; background: url(https://evil.example/x)'
    const r = validateTheme(t)
    expect(r.ok).toBe(false)
    expect(isColor('#fff}body{display:none')).toBe(false)
    expect(isColor('url(x)')).toBe(false)
  })

  it('accepts hex, rgb(), hsl() and oklch() colors', () => {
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
    const r = validateTheme({ ...base(), radius: { s: -1 }, font: { display: 'papyrus' }, effects: { glow: 9, outline: 'yes' } })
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

describe('backdrops, glass and border styles', () => {
  it('accepts a backdrop and glass, and draws them only from gradients and the theme’s colors', () => {
    const r = validateTheme({ ...base(), backdrop: { pattern: 'mesh', colors: ['#3b1d6e', '#0f4a6e'] }, glass: { opacity: 0.6, blur: 18 } })
    expect(r.ok, !r.ok ? r.errors.join('; ') : '').toBe(true)
    if (!r.ok) return
    const v = themeVars(r.theme)
    expect(v['--page-art']).toContain('radial-gradient(ellipse at 12% 18%, #3b1d6e 0%')
    expect(v['--page-art']).toContain('color-mix(in srgb, #3b1d6e 4%, transparent) 60%, transparent 70%')
    expect(v['--surface']).toBe('color-mix(in srgb, #252944 60%, transparent)')
    expect(v['--surface-solid']).toBe('#252944')
    expect(v['--surface-filter']).toBe('blur(18px) saturate(1.4)')
    for (const val of Object.values(v)) expect(val).not.toMatch(/url\(|@import|expression\(|[{};]/)
  })

  it('draws glass themes solid when the device asks for less transparency', () => {
    const glassy = BUILTIN_THEMES.find((t) => t.glass)!
    const v = themeVars(glassy, null, { glass: false })
    expect(v['--surface']).toBe(glassy.tokens.surface)
    expect(v['--surface-filter']).toBe('none')
  })

  it('every pattern compiles to gradients only', () => {
    for (const pattern of ['mesh', 'stars', 'grid', 'dots', 'stripes', 'checker', 'sunset'] as const) {
      for (const colors of [['#112233'], ['#112233', '#445566', '#778899', '#aabbcc']]) {
        const art = pageArt({ pattern, colors })
        expect(art.image.split(/,\s*(?=(?:radial|linear|repeating-linear|conic)-gradient)/).length).toBe(art.size.split(',').length)
        expect(art.image).not.toMatch(/url\(|[{};]/)
      }
    }
  })

  it('rejects bad backdrops and glass with readable errors', () => {
    const r = validateTheme({
      ...base(),
      backdrop: { pattern: 'marquee', colors: ['url(x)'], size: 999 },
      glass: { opacity: 0.1, blur: 90 },
      effects: { border: 'dashed', textGlow: 4, scanlines: 'on' },
    })
    expect(r.ok).toBe(false)
    if (!r.ok) expect(r.errors).toHaveLength(8)
  })

  it('refuses a backdrop or glass that makes text unreadable', () => {
    // Light ink on a pale backdrop.
    const pale = validateTheme({ ...base(), backdrop: { pattern: 'mesh', colors: ['#f4f0ff'] } })
    expect(pale.ok).toBe(false)
    if (!pale.ok) expect(pale.errors[0]).toMatch(/backdrop color #f4f0ff/)
    // Thin marks (grid lines) needn't contrast with text; the fields they sit on must.
    expect(validateTheme({ ...base(), backdrop: { pattern: 'grid', colors: ['#f4f0ff'] } }).ok).toBe(true)
    expect(backdropFields({ pattern: 'sunset', colors: ['#000', '#111', '#f0f'] })).toEqual(['#000', '#111'])
  })

  it('checks muted text on glass over each backdrop color', () => {
    const t = { ...base(), scheme: 'dark' as const, backdrop: { pattern: 'mesh' as const, colors: ['#6a6a9a'] }, glass: { opacity: 0.4, blur: 10 } }
    const rows = auditTheme(t as Parameters<typeof auditTheme>[0]).filter((r) => r.bg.startsWith('glass over'))
    expect(rows.map((r) => r.bg)).toContain('glass over #6a6a9a')
    expect(mixOver('#ffffff', '#000000', 0.5)).toBe('#808080')
  })

  it('compiles border styles to edges and shadows', () => {
    const brutal = themeVars({ ...(base() as Parameters<typeof themeVars>[0]), effects: { border: 'brutal' } })
    expect(brutal['--outline']).toBe('2.5px solid var(--line)')
    expect(brutal['--elev-1']).toBe('4px 4px 0 var(--line)')
    expect(themeVars({ ...(base() as Parameters<typeof themeVars>[0]), effects: { border: 'bevel' } })['--outline']).toBe('3px outset var(--line)')
    expect(themeVars({ ...(base() as Parameters<typeof themeVars>[0]), effects: { outline: true } })['--outline-w']).toBe('1.5px')
  })
})
