// Form controls and gauges draw in the theme's own colors (control tokens) and looks (`controls`),
// never in a color picked outside the theme.
import { readFileSync } from 'node:fs'
import { describe, expect, it } from 'vitest'
import { BUILTIN_THEMES } from './builtin'
import { themeFamilies } from './families'
import { controlVars, themeVars } from './apply'
import { CONTROL_TOKEN_KEYS, controlTokens, resolveTokens, validateTheme, type Theme } from './schema'

const dusk = BUILTIN_THEMES.find((t) => t.id === 'dusk')!
const neon: Theme = {
  ...dusk,
  id: 'neon-test',
  tokens: { ...dusk.tokens, 'control-on': '#E1FF47', 'gauge-fill': '#37F0EC', 'control-edge': '#2A6F7A' },
  controls: { fill: 'tint', glow: 0.8, edge: 1.5, caps: 'square' },
}

describe('control colors', () => {
  it('default to the palette, so older themes draw as before', () => {
    const t = resolveTokens(dusk)
    expect(t['control-on']).toBe(dusk.tokens.on)
    expect(t['control-off']).toBe(dusk.tokens['surface-3'])
    expect(t['control-knob']).toBe(dusk.tokens.ink)
    expect(t['gauge-track']).toBe(dusk.tokens['surface-3'])
    expect(t['gauge-fill']).toBe(dusk.tokens.accent)
    expect(t['gauge-needle']).toBe(dusk.tokens.ink)
    for (const k of CONTROL_TOKEN_KEYS) expect(t[k], k).toBeTruthy()
  })

  it('pair the on color with the ink the theme already gives it', () => {
    const same = { ...dusk.tokens, on: dusk.tokens.accent }
    expect(controlTokens(same)['control-on-ink']).toBe(dusk.tokens['accent-ink'])
    // Otherwise whichever of the page and the ink reads better on it.
    expect(controlTokens({ ...dusk.tokens, on: '#ffff00' })['control-on-ink']).toBe(dusk.tokens.bg)
  })

  it('are validated like any token, and unknown control settings only warn', () => {
    const r = validateTheme({ ...neon, controls: { ...neon.controls, shape: 'x' } })
    expect(r.ok).toBe(true)
    if (!r.ok) return
    expect(r.theme.tokens['control-on']).toBe('#E1FF47')
    expect(r.theme.controls).toEqual({ fill: 'tint', glow: 0.8, edge: 1.5, caps: 'square' })
    expect(r.warnings.join(' ')).toContain('controls.shape')
    for (const bad of [{ fill: 'neon' }, { caps: 'butt' }, { glow: 2 }, { edge: 4 }, 'tint']) {
      expect(validateTheme({ ...neon, controls: bad }).ok, JSON.stringify(bad)).toBe(false)
    }
    expect(validateTheme({ ...neon, tokens: { ...neon.tokens, 'gauge-fill': 'url(x)' } }).ok).toBe(false)
  })
})

describe('control looks', () => {
  it('fill on controls solidly by default, with the knob in the paired ink', () => {
    const v = themeVars(dusk)
    expect(v['--switch-on-bg']).toBe(dusk.tokens.on)
    expect(v['--check-bg']).toBe(dusk.tokens.on)
    expect(v['--switch-on-knob']).toBe(resolveTokens(dusk)['control-on-ink'])
    expect([v['--control-edge-w'], v['--knob-glow'], v['--gauge-cap'], v['--bar-radius']]).toEqual(['0px', 'none', 'round', '999px'])
  })

  it('light a tinted control in its own color, with an outline, a glow and square ends', () => {
    const v = themeVars(neon)
    expect(v['--control-on']).toBe('#E1FF47')
    expect(v['--switch-on-knob']).toBe('#E1FF47')
    expect(v['--check-mark']).toBe('#E1FF47')
    expect(v['--switch-on-bg']).toMatch(/^#[0-9a-f]{6}$/)
    expect(v['--switch-on-bg']).not.toBe('#E1FF47')
    expect(v['--gauge-fill']).toBe('#37F0EC')
    expect([v['--control-edge-w'], v['--box-edge-w'], v['--gauge-cap'], v['--bar-radius']]).toEqual(['1.5px', '1.5px', 'butt', '0px'])
    expect(v['--control-glow']).toContain('#E1FF47')
    // Plain values only, like every theme variable.
    for (const val of Object.values(controlVars(neon.controls, resolveTokens(neon)))) expect(val).not.toMatch(/url\(|[{};]/)
  })
})

describe('the app’s controls use the theme’s control colors', () => {
  const files = import.meta.glob('../**/*.vue', { eager: true, query: '?raw', import: 'default' }) as Record<string, string>
  // Style sheets load empty in tests, so read them from disk.
  for (const f of ['base.css', 'forced-colors.css']) files[`../styles/${f}`] = readFileSync(`src/styles/${f}`, 'utf8')
  const css = (path: string) => {
    const src = files[path]!
    return path.endsWith('.css') ? src : src.slice(src.indexOf('<style'))
  }

  it('draws switches in the control colors, not the accent', () => {
    const switches = Object.keys(files).filter((p) => p.endsWith('.vue') && /role="switch"/.test(files[p]!) && /\.track|\.knob|\.switch \{/.test(css(p)))
    expect(switches.length).toBeGreaterThanOrEqual(8)
    for (const p of switches) {
      const style = css(p)
      if (!/switch-on-bg/.test(style)) continue
      expect(style, p).toContain('var(--control-off)')
      expect(style, p).toContain('var(--switch-on-knob)')
      expect(style, p).not.toMatch(/checked[^{]*\{[^}]*var\(--accent\)/)
    }
    expect(switches.filter((p) => /switch-on-bg/.test(css(p))).length).toBeGreaterThanOrEqual(8)
  })

  it('draws check boxes and radios itself, and nothing hands them to the browser’s colors', () => {
    const base = css('../styles/base.css')
    expect(base).toMatch(/input\[type='checkbox'\][^{]*\{[^}]*appearance: none/)
    expect(base).toContain('background: var(--check-bg)')
    expect(base).toContain('scrollbar-color: var(--scrollbar)')
    for (const [p, src] of Object.entries(files)) expect(src, p).not.toMatch(/accent-color\s*:/)
  })

  it('draws gauges in the gauge colors', () => {
    expect(css('../dashboards/cards/GaugeCard.vue')).toContain('var(--gauge-track)')
    expect(css('../components/cards/ClimateCard.vue')).toContain('var(--gauge-needle)')
    expect(css('../components/cards/ClimateCard.vue')).not.toContain('var(--surface-3)')
  })
})

describe('palettes of a pack theme', () => {
  it('join the theme they name, in its scheme only', () => {
    const head = { ...dusk, id: 'pack-head', family: undefined }
    const alt = { ...dusk, id: 'pack-alt', family: 'pack-head' }
    const stray = { ...dusk, id: 'pack-stray', family: 'gone' }
    const light = { ...BUILTIN_THEMES.find((t) => t.scheme === 'light')!, id: 'pack-light', family: 'pack-head' }
    const families = themeFamilies([head, alt, stray, light])
    expect(families.find((f) => f.id === 'pack-head')?.palettes.map((p) => p.id)).toEqual(['pack-head', 'pack-alt'])
    expect(families.find((f) => f.id === 'pack-stray')?.palettes.map((p) => p.id)).toEqual(['pack-stray'])
    expect(families.find((f) => f.id === 'pack-light')?.palettes.map((p) => p.id)).toEqual(['pack-light'])
    expect(validateTheme({ ...alt, family: 'Not An Id' }).ok).toBe(false)
    const ok = validateTheme(alt)
    expect(ok.ok && ok.theme.family).toBe('pack-head')
  })
})
