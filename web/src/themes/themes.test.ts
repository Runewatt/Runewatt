import { describe, expect, it } from 'vitest'
import { BUILTIN_THEMES, DEFAULT_DARK, DEFAULT_LIGHT } from './builtin'
import { auditTheme, contrastRatio, readableInk, resolveTokens, validateTheme, EXTRA_TOKEN_KEYS, TOKEN_KEYS } from './schema'
import { themeVars } from './apply'
import { migrate, resolveActive } from '@/stores/theme'
import { MOVED_THEMES } from './moved'

describe('built-in themes', () => {
  it('ships twenty-seven light and twenty-eight dark palettes with unique ids', () => {
    expect(BUILTIN_THEMES.filter((t) => t.scheme === 'light')).toHaveLength(27)
    expect(BUILTIN_THEMES.filter((t) => t.scheme === 'dark')).toHaveLength(28)
    expect(new Set(BUILTIN_THEMES.map((t) => t.id)).size).toBe(55)
    // The era styles ship as theme packs now (themes/moved.ts).
    for (const id of Object.keys(MOVED_THEMES)) expect(BUILTIN_THEMES.some((t) => t.id === id), id).toBe(false)
  })

  it('defaults point at a light and a dark theme', () => {
    expect(BUILTIN_THEMES.find((t) => t.id === DEFAULT_LIGHT)?.scheme).toBe('light')
    expect(BUILTIN_THEMES.find((t) => t.id === DEFAULT_DARK)?.scheme).toBe('dark')
  })

  for (const t of BUILTIN_THEMES) {
    it(`${t.name} validates and passes every WCAG AA contrast check`, () => {
      const r = validateTheme(t)
      expect(r.ok, r.ok ? '' : r.errors.join('; ')).toBe(true)
      const failing = auditTheme(t).filter((row) => !row.pass)
      expect(failing.map((f) => `${f.fg} on ${f.bg}: ${f.ratio?.toFixed(2)} < ${f.min}`)).toEqual([])
    })
    it(`${t.name} defines every token and has a description`, () => {
      for (const k of [...TOKEN_KEYS, ...EXTRA_TOKEN_KEYS]) expect(t.tokens[k], k).toBeTruthy()
      expect(t.description?.length).toBeGreaterThan(10)
    })
  }
})

describe('optional tokens', () => {
  it('keeps selection colors tied to each palette even with a saved blue accent override', () => {
    for (const theme of BUILTIN_THEMES) {
      const vars = themeVars(theme, '#2747D6')
      // A picked accent is kept where it reads, and moved toward the ink where it doesn't.
      // (It must read on the page as well as on cards: Webring-style tiles are darker than their cards.)
      if (theme.scheme === 'light' && Math.min(contrastRatio('#2747D6', theme.tokens.surface) ?? 0, contrastRatio('#2747D6', theme.tokens.bg) ?? 0) >= 4.5) expect(vars['--accent']).toBe('#2747D6')
      expect(Math.min(contrastRatio(vars['--accent']!, theme.tokens.surface) ?? 21, contrastRatio(vars['--accent']!, theme.tokens.bg) ?? 21), theme.id).toBeGreaterThanOrEqual(4.5)
      expect(vars['--selection']).toBe(theme.tokens.selection)
      expect(vars['--selection-ink']).toBe(theme.tokens['selection-ink'])
      expect(vars['--selection-soft']).toContain(theme.tokens.selection!)
    }
    const phosphor = BUILTIN_THEMES.find((t) => t.id === 'phosphor')!
    expect(themeVars(phosphor, '#2747D6')['--selection']).toBe('#86FF93')
  })

  it('lightens a dark picked accent on a dark gray theme rather than drawing cobalt on charcoal', () => {
    const graphite = BUILTIN_THEMES.find((t) => t.id === 'nocturne-graphite')!
    const vars = themeVars(graphite, '#2747D6')
    expect(vars['--accent']).not.toBe('#2747D6')
    expect(vars['--on']).toBe(vars['--accent'])
    expect(contrastRatio(vars['--accent']!, graphite.tokens.surface)).toBeGreaterThanOrEqual(4.5)
    // Its links are the ink, not a tint of the blue.
    expect(vars['--link']).toBe(graphite.tokens.ink)
  })

  it('derives readable selection colors for older and imported themes', () => {
    const theme = { ...BUILTIN_THEMES[0]!, tokens: { ...BUILTIN_THEMES[0]!.tokens } }
    delete theme.tokens.selection
    delete theme.tokens['selection-ink']
    expect(resolveTokens(theme).selection).toBe(theme.tokens.accent)
    theme.tokens.selection = '#FFFF00'
    expect(resolveTokens(theme)['selection-ink']).toBe(readableInk('#FFFF00'))
  })
  it('supports independent notice colors and readable fallback text in imported themes', () => {
    const theme = { ...BUILTIN_THEMES[0]!, tokens: { ...BUILTIN_THEMES[0]!.tokens, notice: '#FFFF00' } }
    delete theme.tokens['notice-ink']
    const validated = validateTheme(theme)
    expect(validated.ok).toBe(true)
    expect(themeVars(theme)['--notice']).toBe('#FFFF00')
    expect(resolveTokens(theme)['notice-ink']).toBe(readableInk('#FFFF00'))
  })
  const minimal = { id: 'old-theme', name: 'Old', scheme: 'dark' as const, tokens: { ...BUILTIN_THEMES[5]!.tokens } }
  for (const k of EXTRA_TOKEN_KEYS) delete (minimal.tokens as Record<string, string>)[k]

  it('a v0.2 theme without the new tokens still validates', () => {
    expect(validateTheme(minimal).ok).toBe(true)
  })
  it('missing tokens are derived from core tokens', () => {
    const t = resolveTokens(minimal)
    expect(t.focus).toBe(minimal.tokens.accent)
    expect(t['state-alarm']).toBe(minimal.tokens.danger)
    expect(t['state-light']).toBe(minimal.tokens.glow)
  })
  it('rejects a non-color value in an optional token', () => {
    const r = validateTheme({ ...minimal, tokens: { ...minimal.tokens, 'state-heat': 'url(https://evil.example/x)' } })
    expect(r.ok).toBe(false)
  })
  it('compiles to plain custom properties only', () => {
    const vars = themeVars(BUILTIN_THEMES[0]!)
    for (const [k, v] of Object.entries(vars)) {
      expect(k.startsWith('--')).toBe(true)
      expect(v).not.toMatch(/url\(|@import|expression\(|[{};]/)
    }
  })
  it('rejects out-of-range elevation', () => {
    expect(validateTheme({ ...minimal, effects: { elevation: 3 } }).ok).toBe(false)
  })
})

describe('light / dark / system resolution', () => {
  it('pins light and dark modes', () => {
    expect(resolveActive('light', 'meadow', 'arcade', true)).toBe('meadow')
    expect(resolveActive('dark', 'meadow', 'arcade', false)).toBe('arcade')
  })
  it('system mode follows the device', () => {
    expect(resolveActive('system', 'meadow', 'arcade', true)).toBe('arcade')
    expect(resolveActive('system', 'meadow', 'arcade', false)).toBe('meadow')
  })
  it('migrates v0.2 settings', () => {
    expect(migrate({ mode: 'auto', light: 'risograph', dark: 'sodium' }, BUILTIN_THEMES)).toEqual({ mode: 'system', light: 'risograph', dark: 'sodium' })
    expect(migrate({ mode: 'terrarium', light: 'porcelain', dark: 'dusk' }, BUILTIN_THEMES)).toEqual({ mode: 'dark', light: 'porcelain', dark: 'terrarium' })
    expect(migrate({ mode: 'lido' }, BUILTIN_THEMES)).toEqual({ mode: 'light', light: 'lido', dark: DEFAULT_DARK })
  })
  it('falls back when a saved slot holds the wrong scheme or a missing theme', () => {
    expect(migrate({ mode: 'system', light: 'dusk', dark: 'gone' }, BUILTIN_THEMES)).toEqual({ mode: 'system', light: DEFAULT_LIGHT, dark: DEFAULT_DARK })
  })
  it('keeps a saved style that moved into a theme pack, in its own scheme only', () => {
    expect(migrate({ mode: 'system', light: 'bauhaus', dark: 'deco' }, BUILTIN_THEMES)).toEqual({ mode: 'system', light: 'bauhaus', dark: 'deco' })
    expect(migrate({ mode: 'system', light: 'deco', dark: 'bauhaus' }, BUILTIN_THEMES)).toEqual({ mode: 'system', light: DEFAULT_LIGHT, dark: DEFAULT_DARK })
    // v0.2 pinned one theme in `mode`.
    expect(migrate({ mode: 'teletext' }, BUILTIN_THEMES)).toEqual({ mode: 'dark', light: DEFAULT_LIGHT, dark: 'teletext' })
  })
})
