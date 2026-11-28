import { describe, expect, it } from 'vitest'
import { compileSectionOverride, compileTheme, safeValue, validAssetRef, validateDashboardTheme, validateOverride } from './theme'
import type { DashboardTheme } from './types'

// The same JSON vectors the Rust validator runs (crates/runewatt-pkg/src/dashboard_theme.rs).
const validFiles = import.meta.glob('../../../crates/runewatt-pkg/tests/fixtures/dashboard-themes/valid/*.json', { eager: true, import: 'default' })
const invalidFiles = import.meta.glob('../../../crates/runewatt-pkg/tests/fixtures/dashboard-themes/invalid/*.json', { eager: true, import: 'default' })
const load = (kind: 'valid' | 'invalid') =>
  Object.entries(kind === 'valid' ? validFiles : invalidFiles)
    .map(([path, v]) => [path.split('/').pop()!, v] as const)
    .sort((a, b) => a[0].localeCompare(b[0]))

const packFiles = ['assets/bg.png']

describe('shared vectors (agree with the Rust validator)', () => {
  it('found the shared vectors', () => {
    expect(load('valid').length).toBeGreaterThanOrEqual(4)
    expect(load('invalid').length).toBeGreaterThanOrEqual(20)
  })
  for (const [name, v] of load('valid')) {
    it(`accepts ${name}`, () => {
      const r = validateDashboardTheme(v, packFiles)
      expect(r.ok ? [] : r.errors).toEqual([])
    })
  }
  for (const [name, v] of load('invalid')) {
    it(`rejects ${name}`, () => {
      expect(validateDashboardTheme(v, packFiles).ok).toBe(false)
    })
  }
})

const valid = (): DashboardTheme => {
  const r = validateDashboardTheme(load('valid').find(([n]) => n === 'full.json')![1], packFiles)
  if (!r.ok) throw new Error(r.errors.join('; '))
  return r.value
}

describe('compiler', () => {
  it('compiles a theme to scoped variables, incl. re-derived ones', () => {
    const c = compileTheme(valid())
    expect(c.vars['--bg']).toBe('#0f1b2d')
    expect(c.vars['--ink-faint']).toContain('#eef3fb')
    expect(c.vars['--t-m']).toBe('1.1rem')
    expect(c.vars['--dash-bg']).toMatch(/^linear-gradient\(160deg, #0f1b2d 0%/)
    expect(c.vars['--title-transform']).toBe('uppercase')
    const gauge = c.card('gauge')
    expect(gauge['--surface']).toBe('#10233b')
    expect(gauge['--radius-m']).toBe('18px')
    expect(gauge['--elev-1']).toContain('#00000066')
  })

  it('never emits unescaped input, whatever an (unvalidated) theme object contains', () => {
    const evil = [
      '#000;} body{display:none}',
      'red; background:url(//evil.example/x)',
      'url(https://evil.example/pixel.png)',
      'expression(alert(1))',
      '"><script>alert(1)</script>',
      'var(--x)',
      '#fff\\3b',
      '</style><img src=x onerror=alert(1)>',
    ]
    for (const bad of evil) {
      // Bypass validation entirely: the compiler must still not pass the text through.
      const t = valid()
      const theme = {
        ...t,
        palette: { ...t.palette, bg: bad, accent: bad },
        cards: { default: { surface: bad, border: bad, shadow: [{ x: 0, y: 1, blur: 2, spread: 0, color: bad }] } },
        background: { kind: 'gradient', angle: 10, stops: [{ color: bad, at: 0 }, { color: '#000000', at: 100 }] },
      } as unknown as DashboardTheme
      let out: string[] = []
      try {
        const c = compileTheme(theme)
        out = [...Object.values(c.vars), ...Object.values(c.card('tile'))]
      } catch {
        out = []
      }
      for (const v of out) {
        expect(v).not.toContain(bad)
        expect(v).not.toMatch(/[;{}<>"\\]|url\(|expression\(/i)
      }
    }
  })

  it('only lets Runewatt-created blob URLs through for images', () => {
    const t: DashboardTheme = { ...valid(), background: { kind: 'image', asset: 'asset:' + 'a'.repeat(64), fit: 'cover', dim: 0.5 } }
    const ok = compileTheme(t, () => 'blob:http://localhost/1234-5678')
    expect(ok.vars['--dash-bg-image']).toBe('url("blob:http://localhost/1234-5678")')
    const bad = compileTheme(t, () => 'https://evil.example/x.png")')
    expect(bad.vars['--dash-bg-image']).toBeUndefined()
    const bad2 = compileTheme(t, () => 'blob:x") ; background: url("//evil')
    expect(bad2.vars['--dash-bg-image']).toBeUndefined()
  })

  it('drops overrides that would break a contrast floor', () => {
    const c = compileTheme(valid(), undefined, { palette: { ink: '#10202f' } })
    expect(c.vars['--ink']).toBe('#eef3fb')
    expect(c.dropped.length).toBe(1)
    const card = c.card('tile', { card: { surface: '#ffffff', ink: '#fefefe' } })
    expect(card['--surface']).toBeUndefined()
    // A readable override is applied.
    const ok = c.card('tile', { card: { surface: '#ffffff', ink: '#111111' } })
    expect(ok['--surface']).toBe('#ffffff')
  })

  it('section overrides compile to safe variables', () => {
    const v = compileSectionOverride(valid(), { background: { kind: 'solid', color: '#122033' }, scale: 1.2 })
    expect(v['--section-bg']).toBe('#122033')
    expect(v['--t-m']).toBe('1.2rem')
    expect(validateOverride({ css: 'x' }).ok).toBe(false)
    expect(validateOverride({ background: { kind: 'image', asset: 'assets/x.png' } }).ok).toBe(false)
  })

  it('value grammar', () => {
    expect(safeValue('#aabbcc')).toBe(true)
    expect(safeValue('color-mix(in oklab, #aabbcc 42%, transparent)')).toBe(true)
    for (const bad of ['a;b', 'x}', 'url(x)', '<b>', '"x"', 'a\\b', 'expression(1)']) expect(safeValue(bad)).toBe(false)
    expect(validAssetRef('assets/bg.png')).toBe(true)
    expect(validAssetRef('https://x/y.png')).toBe(false)
    expect(validAssetRef('assets/../x.png')).toBe(false)
  })
})
