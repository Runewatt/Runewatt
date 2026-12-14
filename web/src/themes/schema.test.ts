import { describe, expect, it } from 'vitest'
import { auditTheme, backdropFields, contrastRatio, isColor, mixOver, validateTheme, BACKDROP_PATTERNS, FONT_CHOICES } from './schema'
import { BUILTIN_THEMES } from './builtin'
import { EDGE_SLOTS, FONT_STACKS, pageArt, photoVars, themeVars } from './apply'
import { compileTheme } from '@/dashboards/theme'
import { readFileSync } from 'node:fs'

const tilesCss = readFileSync('src/styles/tiles.css', 'utf8').replace(/\r\n/g, '\n')
const cardCss = readFileSync('src/dashboards/cards/card.css', 'utf8').replace(/\r\n/g, '\n')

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
    for (const pattern of BACKDROP_PATTERNS) {
      for (const colors of [['#112233'], ['#112233', '#445566', '#778899', '#aabbcc']]) {
        const art = pageArt({ pattern, colors })
        expect(art.image.split(/,\s*(?=(?:repeating-)?(?:radial|linear|conic)-gradient)/).length, pattern).toBe(art.size.split(',').length)
        expect(art.image).not.toMatch(/url\(|[{};]/)
      }
    }
  })

  it('rejects bad backdrops and glass with readable errors', () => {
    const r = validateTheme({
      ...base(),
      backdrop: { pattern: 'marquee', colors: ['url(x)'], size: 999 },
      glass: { opacity: 0.1, blur: 90 },
      effects: { border: 'wavy', textGlow: 4, scanlines: 'on' },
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

describe('style levers: corners, shadows, headings and new faces', () => {
  const vars = (extra: Record<string, unknown>) => {
    const r = validateTheme({ ...base(), ...extra })
    if (!r.ok) throw new Error(r.errors.join('; '))
    return themeVars(r.theme)
  }

  it('accepts corner shapes, shadow styles, heading treatments and the new borders and faces', () => {
    const r = validateTheme({
      ...base(),
      font: { display: 'deco', body: 'typewriter' },
      headings: { case: 'small-caps', tracking: 0.12, weight: 400 },
      effects: { corners: 'scoop', shadow: 'hard', border: 'double' },
      backdrop: { pattern: 'sunburst', colors: ['#3a3f60', '#1c1f33'] },
    })
    expect(r.ok, !r.ok ? r.errors.join('; ') : '').toBe(true)
    if (!r.ok) return
    expect(r.warnings).toEqual([])
    expect(r.theme.headings).toEqual({ case: 'small-caps', tracking: 0.12, weight: 400 })
    expect(r.theme.effects).toEqual({ corners: 'scoop', shadow: 'hard', border: 'double' })
    const v = themeVars(r.theme)
    expect(v['--corner-shape']).toBe('scoop')
    expect(v['--title-caps']).toBe('small-caps')
    expect(v['--title-transform']).toBe('none')
    expect(v['--tracking']).toBe('0.12em')
    expect(v['--display-weight']).toBe('400')
    expect(v['--outline']).toBe('4px double var(--line)')
    expect(v['--elev-1']).toBe('3px 3px 0 var(--shadow)')
    expect(v['--font-display']).toContain('Poiret One')
    expect(v['--font-body']).toContain('Courier Prime')
  })

  it('rejects unknown corner shapes, shadow styles and heading settings with errors naming the field', () => {
    const r = validateTheme({
      ...base(),
      font: { display: 'blackletter' },
      headings: { case: 'italic', tracking: 1, weight: 1000 },
      effects: { corners: 'star', shadow: 'neon' },
    })
    expect(r.ok).toBe(false)
    if (r.ok) return
    expect(r.errors).toHaveLength(6)
    for (const key of ['font.display', 'headings.case', 'headings.tracking', 'headings.weight', 'effects.corners', 'effects.shadow']) {
      expect(r.errors.some((e) => e.startsWith(key)), key).toBe(true)
    }
    expect(r.errors.find((e) => e.startsWith('effects.corners'))).toBe('effects.corners must be one of round, bevel, notch, scoop, squircle, leaf, chamfer, staggered.')
    expect(r.errors.find((e) => e.startsWith('headings.weight'))).toBe('headings.weight must be a number from 300 to 900.')
    const notObject = validateTheme({ ...base(), headings: 'loud' })
    expect(!notObject.ok && notObject.errors[0]).toMatch(/^"headings" must be an object like/)
  })

  it('ignores unknown heading settings with a warning', () => {
    const r = validateTheme({ ...base(), headings: { case: 'upper', italic: true } })
    expect(r.ok && r.warnings).toEqual(['headings.italic is not a known setting and was ignored.'])
    expect(r.ok && r.theme.headings).toEqual({ case: 'upper' })
  })

  it('keeps older themes looking as they did', () => {
    const v = vars({})
    expect(v['--corner-shape']).toBe('round')
    expect(v['--display-weight']).toBe('650')
    expect(v['--tracking']).toBe('0em')
    expect(v['--title-transform']).toBe('none')
    expect(v['--title-caps']).toBe('normal')
    expect(v['--elev-1']).toBe(vars({ effects: { shadow: 'soft' } })['--elev-1'])
  })

  it('compiles each shadow style and border, and flat stays flat', () => {
    expect(vars({ effects: { shadow: 'long' } })['--elev-1']!.split('px 0 ')).toHaveLength(9)
    expect(vars({ effects: { shadow: 'pressed' } })['--elev-1']).toMatch(/^inset /)
    expect(vars({ effects: { shadow: 'gloss' } })['--elev-1']).toMatch(/^inset .*#ffffff/)
    expect(vars({ effects: { shadow: 'hard', elevation: 0 } })['--elev-1']).toBe('none')
    expect(vars({ effects: { border: 'dashed' } })['--outline']).toBe('2px dashed var(--line)')
    expect(vars({ effects: { border: 'engraved' } })['--outline']).toBe('3px groove var(--line)')
  })

  it('has a font stack for every font choice', () => {
    for (const f of FONT_CHOICES) expect(FONT_STACKS[f], f).toBeTruthy()
  })

  it('treats specks, rays and scallops as marks and the rest as fields', () => {
    expect(backdropFields({ pattern: 'grain', colors: ['#111', '#222'] })).toEqual([])
    expect(backdropFields({ pattern: 'terrazzo', colors: ['#111', '#222'] })).toEqual([])
    for (const pattern of ['halftone', 'sunburst', 'waves'] as const) expect(backdropFields({ pattern, colors: ['#111', '#222'] })).toEqual(['#222'])
    expect(backdropFields({ pattern: 'shapes', colors: ['#111', '#222'] })).toEqual(['#111', '#222'])
    // A bold shape behind text must still let it read.
    const loud = validateTheme({ ...base(), backdrop: { pattern: 'shapes', colors: ['#f4f0ff'] } })
    expect(!loud.ok && loud.errors[0]).toMatch(/backdrop color #f4f0ff/)
  })
})

describe('second-wave levers: rules, leaves, focus rings, icon weight, columns and cells', () => {
  const vars = (extra: Record<string, unknown>) => {
    const r = validateTheme({ ...base(), ...extra })
    if (!r.ok) throw new Error(r.errors.join('; '))
    return themeVars(r.theme)
  }

  it('accepts the new settings and compiles them to plain values', () => {
    const r = validateTheme({
      ...base(),
      font: { display: 'script', body: 'grotesk' },
      effects: { border: 'rule', corners: 'leaf', focusRing: 'double', iconStroke: 2.5 },
    })
    expect(r.ok, !r.ok ? r.errors.join('; ') : '').toBe(true)
    if (!r.ok) return
    expect(r.warnings).toEqual([])
    const v = themeVars(r.theme)
    expect(v['--corner-shape']).toBe('round square')
    expect(v['--focus-style']).toBe('double')
    expect(v['--focus-w']).toBe('4.5px')
    expect(v['--icon-stroke']).toBe('2.5')
    expect(v['--outline-w']).toBe('0px')
    expect(v['--elev-1']).toMatch(/^inset 0 5px 0 var\(--line\), /)
    expect(v['--elev-2']).toContain('0 0 0 1px var(--line)')
    expect(v['--font-display']).toContain('Lobster')
    expect(v['--font-body']).toContain('Inter Tight')
    // A flat ruled card is only the rule.
    expect(vars({ effects: { border: 'rule', elevation: 0 } })['--elev-1']).toBe('inset 0 5px 0 var(--line)')
  })

  it('keeps older themes on a solid ring and the usual icon weight', () => {
    const v = vars({})
    expect(v['--focus-style']).toBe('solid')
    expect(v['--focus-w']).toBe('2.5px')
    expect(v['--icon-stroke']).toBe('1.75')
  })

  it('rejects unknown focus rings and out-of-range icon weights with errors naming the field', () => {
    const r = validateTheme({ ...base(), effects: { focusRing: 'glow', iconStroke: 5 } })
    expect(r.ok).toBe(false)
    if (r.ok) return
    expect(r.errors).toEqual(['effects.focusRing must be one of solid, double, dashed, dotted.', 'effects.iconStroke must be a number from 1 to 3.'])
    expect(validateTheme({ ...base(), effects: { iconStroke: '2' } }).ok).toBe(false)
  })

  it('keeps pills and dots round by default, and squares them for themes that ask', () => {
    const v = vars({ radius: { s: 3 }, effects: { corners: 'bevel' } })
    expect([v['--radius-pill'], v['--pill-shape'], v['--pill-cut']]).toEqual(['999px', 'round', '0'])
    expect([v['--radius-dot'], v['--dot-shape']]).toEqual(['50%', 'round'])
    const r = validateTheme({ ...base(), radius: { s: 3 }, effects: { corners: 'bevel', pills: 'corners', dots: 'square' } })
    expect(r.ok, !r.ok ? r.errors.join('; ') : '').toBe(true)
    if (!r.ok) return
    expect(r.theme.effects).toEqual({ corners: 'bevel', pills: 'corners', dots: 'square' })
    const sq = themeVars(r.theme)
    expect([sq['--radius-pill'], sq['--pill-shape'], sq['--pill-cut']]).toEqual(['3px', 'bevel', '0.6'])
    expect([sq['--radius-dot'], sq['--dot-shape']]).toEqual(['min(3px, 22%)', 'bevel'])
    // Pills follow a round theme's corners too, at its small radius.
    expect(vars({ effects: { pills: 'corners' } })['--radius-pill']).toBe('8px')
  })

  it('shrinks cut and stepped corners where the browser draws only round ones, and keeps a leaf square', () => {
    const cut = (corners: string) => vars({ effects: { corners } })
    expect([cut('bevel')['--corner-cut'], cut('notch')['--corner-cut'], cut('scoop')['--corner-cut']]).toEqual(['0.6', '0.75', '0.75'])
    expect([cut('round')['--corner-cut'], cut('squircle')['--corner-cut']]).toEqual(['0', '0'])
    expect([cut('leaf')['--corner-cut'], cut('leaf')['--corner-odd-cut']]).toEqual(['0', '1'])
    // A chamfer: top left and bottom right square, the other two cut, and square where it can't be drawn.
    expect([cut('chamfer')['--corner-shape'], cut('chamfer')['--corner-cut'], cut('chamfer')['--corner-odd-cut']]).toEqual(['square bevel', '1', '0.6'])
    expect(vars({ effects: { corners: 'chamfer', pills: 'corners' } })['--pill-shape']).toBe('square bevel')
    expect(cut('bevel')['--corner-odd-cut']).toBe('0.6')
  })

  it('draws card edges in the edge color, and in the hairline color by default', () => {
    expect(vars({ effects: { border: 'line' } })['--outline']).toBe('1.5px solid var(--line)')
    expect(vars({ effects: { border: 'line', edge: 'accent' } })['--outline']).toBe('1.5px solid var(--accent)')
    const brutal = vars({ effects: { border: 'brutal', edge: 'on' } })
    expect([brutal['--outline'], brutal['--elev-1']]).toEqual(['2.5px solid var(--on)', '4px 4px 0 var(--on)'])
    expect(vars({ effects: { border: 'rule', edge: 'glow' } })['--elev-1']).toMatch(/^inset 0 5px 0 var\(--glow\)/)
    expect(vars({ effects: { border: 'rule' } })['--elev-1']).toMatch(/^inset 0 5px 0 var\(--line\)/)
    const bad = validateTheme({ ...base(), effects: { edge: '#ff00ff' } })
    expect(!bad.ok && bad.errors[0]).toBe('effects.edge must be one of line, accent, glow, on, selection.')
    expect(vars({ effects: { border: 'line', edge: 'selection' } })['--outline']).toBe('1.5px solid var(--selection)')
  })

  it('gives cards their edge colors in turn, for every border style', () => {
    const slots = (v: Record<string, string>, key: 'outline' | 'elev') => Array.from({ length: EDGE_SLOTS }, (_, i) => v[`--edge-${key}-${i + 1}`])
    // Without a list, every place is empty and cards keep the theme's own edge.
    const plain = vars({ effects: { border: 'line', edge: 'glow' } })
    expect(new Set([...slots(plain, 'outline'), ...slots(plain, 'elev')])).toEqual(new Set(['initial']))
    // Twelve places fit 2, 3 and 4 colors alike.
    for (const edges of [['accent', 'glow'], ['glow', 'accent', 'on'], ['line', 'accent', 'glow', 'selection']]) {
      const v = vars({ effects: { border: 'line', edges } })
      expect(slots(v, 'outline')).toEqual(Array.from({ length: EDGE_SLOTS }, (_, i) => `1.5px solid var(--${edges[i % edges.length]})`))
    }
    const styles: [string, string, string][] = [
      ['line', '1.5px solid var(--on)', ''],
      ['bevel', '3px outset var(--on)', ''],
      ['double', '4px double var(--on)', ''],
      ['dashed', '2px dashed var(--on)', ''],
      ['engraved', '3px groove var(--on)', ''],
      ['brutal', '2.5px solid var(--on)', '4px 4px 0 var(--on)'],
      ['rule', '0px solid var(--on)', 'inset 0 5px 0 var(--on)'],
    ]
    for (const [border, outline, elev] of styles) {
      const v = vars({ effects: { border, edge: 'line', edges: ['accent', 'on'], elevation: 0 } })
      expect([v['--edge-outline-2'], v['--edge-outline-4']], border).toEqual([outline, outline])
      expect(v['--edge-outline-1'], border).toBe(outline.replace('--on', '--accent'))
      if (elev) expect(v['--edge-elev-2'], border).toBe(elev)
      else expect(v['--edge-elev-2'], border).toBe(v['--elev-1'])
      // `edge` still draws the theme's own outline.
      expect(v['--outline'], border).toBe(outline.replace('--on', '--line'))
    }
    // Glass keeps its inner hairline on each card.
    const glass = validateTheme({ ...base(), glass: { opacity: 0.7, blur: 12 }, effects: { border: 'rule', edges: ['accent', 'glow'], elevation: 0 } })
    if (!glass.ok) throw new Error(glass.errors.join('; '))
    expect(themeVars(glass.theme)['--edge-elev-1']).toMatch(/^inset 0 0 0 1px color-mix\(.*\), inset 0 5px 0 var\(--accent\)$/)
    expect(themeVars(glass.theme, null, { glass: false })['--edge-elev-1']).toBe('inset 0 5px 0 var(--accent)')
  })

  it('refuses an edge list that is too short, too long or not edge colors', () => {
    for (const edges of [[], ['glow'], ['accent', 'glow', 'on', 'line', 'accent'], ['glow', '#ff00ff'], ['glow', 'var(--x)'], 'glow']) {
      const r = validateTheme({ ...base(), effects: { edges } })
      expect(!r.ok && r.errors[0], JSON.stringify(edges)).toBe('effects.edges must be a list of 2 to 4 of line, accent, glow, on, selection.')
    }
  })

  it('hands each card and tile its place, and lets a dashboard theme keep its own edges', () => {
    for (let k = 1; k <= EDGE_SLOTS; k++) {
      const rule = tilesCss.slice(tilesCss.indexOf(`:nth-child(12n + ${k})`))
      expect(rule.slice(0, rule.indexOf('}')), `place ${k}`).toContain(`--card-outline: var(--edge-outline-${k});\n  --card-elev: var(--edge-elev-${k});`)
    }
    expect(tilesCss).not.toContain(`:nth-child(12n + ${EDGE_SLOTS + 1})`)
    for (const css of [tilesCss, cardCss]) {
      expect(css).toContain('border: var(--card-outline, var(--outline));')
      expect(css).toContain('box-shadow: var(--card-elev, var(--elev-1));')
    }
    const d = compileTheme({ format: 1, id: 'plain', name: 'Plain', scheme: 'dark', palette: {} } as never).vars
    for (let k = 1; k <= EDGE_SLOTS; k++) expect([d[`--edge-outline-${k}`], d[`--edge-elev-${k}`]]).toEqual(['initial', 'initial'])
  })

  it('rejects unknown pill and dot shapes with errors naming the field', () => {
    const r = validateTheme({ ...base(), effects: { pills: 'square', dots: 'diamond' } })
    expect(r.ok).toBe(false)
    if (r.ok) return
    expect(r.errors).toEqual(['effects.pills must be one of round, corners.', 'effects.dots must be one of round, square.'])
  })

  it('packs cells in a honeycomb: a tile one cell wide and two rows of half cells high', () => {
    const cells = pageArt({ pattern: 'cells', colors: ['#112233', '#445566'], size: 40 })
    expect(cells.size.split(', ')).toEqual(Array(5).fill('40px 69px'))
    expect(cells.image).toContain('circle at 50% 50%, #445566 0 16.5px, #112233 17px 18px')
  })

  it('stacks racing stripes below the middle, each band a field text can sit on', () => {
    const bands = pageArt({ pattern: 'bands', colors: ['#d9702c', '#9c5a2e', '#e0b98a'], size: 12 })
    expect(bands.size).toBe('100% 100%')
    expect(bands.image).toContain('#d9702c calc(58% + 0px) calc(58% + 12px), #9c5a2e calc(58% + 12px) calc(58% + 24px)')
    expect(bands.image).toContain('transparent calc(58% + 36px)')
    expect(backdropFields({ pattern: 'bands', colors: ['#111', '#222'] })).toEqual(['#111', '#222'])
    const dark = validateTheme({ ...base(), backdrop: { pattern: 'bands', colors: ['#f0eeff', '#101010'] } })
    expect(!dark.ok && dark.errors.join(' ')).toMatch(/backdrop color #101010|backdrop color #f0eeff/)
  })

  it('treats column rules and cell outlines as marks, and tinted columns and cell fills as fields', () => {
    expect(backdropFields({ pattern: 'columns', colors: ['#111', '#222'] })).toEqual(['#222'])
    expect(backdropFields({ pattern: 'cells', colors: ['#111', '#222'] })).toEqual(['#222'])
    const pale = validateTheme({ ...base(), backdrop: { pattern: 'cells', colors: ['#111111', '#f0eeff'] } })
    expect(!pale.ok && pale.errors[0]).toMatch(/backdrop color #f0eeff/)
  })
})

describe('area photos and nav colors', () => {
  const light = () => ({ ...base(), scheme: 'light', tokens: { ...BUILTIN_THEMES.find((t) => t.scheme === 'light')!.tokens } })

  it('keeps photos behind the text under a shade, and the rail in the page colors, by default', () => {
    const r = validateTheme(base())
    if (!r.ok) throw new Error(r.errors.join('; '))
    const v = themeVars(r.theme)
    expect([v['--photo-display'], v['--photo-cover'], v['--photo-position'], v['--photo-h']]).toEqual(['block', '1', 'absolute', '100%'])
    expect([v['--photo-shade'], v['--photo-overlay-color'], v['--photo-ink'], v['--photo-fallback-display']]).toEqual(['0.62', '#000000', '#ffffff', 'none'])
    expect(v['--nav-ink']).toBe(v['--ink'])
    expect(v['--nav-selection-soft']).toBe(v['--selection-soft'])
    // Plain values only: the card mixes them with its own scope's colors and corners.
    for (const [k, val] of Object.entries(v)) if (k.startsWith('--photo-') || k.startsWith('--nav-')) expect(val, k).not.toContain('var(')
  })

  it('compiles a top band, its frame and its fallback', () => {
    const r = validateTheme({ ...light(), photos: { layout: 'top', frame: 'arch', height: 150, fallback: 'tint' } })
    expect(r.ok, !r.ok ? r.errors.join('; ') : '').toBe(true)
    if (!r.ok) return
    const v = themeVars(r.theme)
    expect([v['--photo-cover'], v['--photo-position'], v['--photo-h'], v['--photo-inset'], v['--photo-arch'], v['--photo-fallback-display']]).toEqual(['0', 'relative', '150px', '1', '1', 'grid'])
    const hidden = validateTheme({ ...light(), photos: { layout: 'hidden', fallback: 'tint' } })
    expect(hidden.ok && themeVars(hidden.theme)['--photo-display']).toBe('none')
    expect(hidden.ok && themeVars(hidden.theme)['--photo-fallback-display']).toBe('none')
  })

  it('tints with the accent only while its ink reads over any photo', () => {
    const deep = { ...light(), tokens: { ...light().tokens, accent: '#4c5944', 'accent-ink': '#fcfcf7' } }
    const r = validateTheme({ ...deep, photos: { overlay: 'tint', shade: 0.85 } })
    expect(r.ok, !r.ok ? r.errors.join('; ') : '').toBe(true)
    if (!r.ok) return
    expect([themeVars(r.theme)['--photo-overlay-color'], themeVars(r.theme)['--photo-ink']]).toEqual(['#4c5944', '#fcfcf7'])
    // A picked pale accent falls back to the black shade.
    expect(themeVars(r.theme, '#f0d060')['--photo-overlay-color']).toBe('#000000')
    const pale = validateTheme({ ...deep, tokens: { ...deep.tokens, accent: '#c8d4b8', 'accent-ink': '#202020' }, photos: { overlay: 'tint', shade: 0.6 } })
    expect(!pale.ok && pale.errors.join(' ')).toMatch(/photo tint over #/)
  })

  it('rejects bad photo settings with errors naming the field', () => {
    const r = validateTheme({ ...base(), photos: { layout: 'behind', shade: 0.2, height: 900 } })
    expect(r.ok).toBe(false)
    if (r.ok) return
    expect(r.errors).toEqual([
      'photos.layout must be one of cover, top, hidden.',
      'photos.height must be a number of pixels from 72 to 240.',
      'photos.shade must be a number from 0.55 to 0.85.',
    ])
  })

  it('colors the nav and checks its text, muted text and selected item', () => {
    const r = validateTheme({ ...light(), nav: { bg: '#434e3d', ink: '#f6f5eb' } })
    expect(r.ok, !r.ok ? r.errors.join('; ') : '').toBe(true)
    if (!r.ok) return
    const v = themeVars(r.theme)
    expect([v['--nav-bg'], v['--nav-menu-bg'], v['--nav-ink'], v['--nav-selection'], v['--nav-focus']]).toEqual(['#434e3d', '#434e3d', '#f6f5eb', '#f6f5eb', '#f6f5eb'])
    expect(v['--nav-ink-muted']).toMatch(/^#[0-9a-f]{6}$/)
    expect(auditTheme(r.theme).filter((row) => row.fg.startsWith('nav')).every((row) => row.pass)).toBe(true)
    const dim = validateTheme({ ...light(), nav: { bg: '#434e3d', ink: '#7a8470' } })
    expect(!dim.ok && dim.errors[0]).toMatch(/nav\.ink/)
    expect(validateTheme({ ...light(), nav: { bg: 'var(--x)', ink: '#ffffff' } }).ok).toBe(false)
  })

  it('fills the selected nav item with nav.selected, held to the same floor', () => {
    const r = validateTheme({ ...base(), nav: { bg: '#1a1f19', ink: '#efeee3', selected: '#3b4832' } })
    if (!r.ok) throw new Error(r.errors.join('; '))
    expect(themeVars(r.theme)['--nav-selection-soft']).toBe('#3b4832')
    expect(auditTheme(r.theme).some((row) => row.bg === 'the selected nav item' && row.pass)).toBe(true)
    const pale = validateTheme({ ...base(), nav: { bg: '#1a1f19', ink: '#efeee3', selected: '#a0a890' } })
    expect(!pale.ok && pale.errors[0]).toMatch(/selected nav item/)
    expect(validateTheme({ ...base(), nav: { bg: '#1a1f19', ink: '#efeee3', selected: 'olive' } }).ok).toBe(false)
  })

  it('frames the rail with color blocks the nav text reads on', () => {
    const nav = { bg: '#ffbc80', ink: '#000000', selected: '#f2decd', frame: 'elbow', blocks: ['#c2a2e7', '#9aaee8'] }
    const r = validateTheme({ ...base(), nav })
    if (!r.ok) throw new Error(r.errors.join('; '))
    expect(r.theme.nav).toEqual(nav)
    const v = themeVars(r.theme)
    // The blocks repeat to fill all six.
    expect([1, 2, 3, 4, 5, 6].map((i) => v[`--nav-block-${i}`])).toEqual(['#c2a2e7', '#9aaee8', '#c2a2e7', '#9aaee8', '#c2a2e7', '#9aaee8'])
    expect(auditTheme(r.theme).filter((row) => row.bg.startsWith('nav.blocks')).map((row) => row.pass)).toEqual([true, true])
    // Without blocks, the frame fills its links with the nav background.
    const plain = validateTheme({ ...base(), nav: { bg: '#ffbc80', ink: '#000000', frame: 'elbow' } })
    expect(plain.ok && themeVars(plain.theme)['--nav-block-4']).toBe('#ffbc80')
    const dark = validateTheme({ ...base(), nav: { ...nav, blocks: ['#c2a2e7', '#3a3247'] } })
    expect(!dark.ok && dark.errors[0]).toMatch(/nav\.blocks\[1\]/)
    expect(validateTheme({ ...base(), nav: { ...nav, frame: 'corner' } }).ok).toBe(false)
    expect(validateTheme({ ...base(), nav: { ...nav, blocks: [] } }).ok).toBe(false)
    expect(validateTheme({ ...base(), nav: { ...nav, blocks: Array(7).fill('#c2a2e7') } }).ok).toBe(false)
  })

  it('writes the selected nav item in nav.selectedInk, which must read on its fill', () => {
    const r = validateTheme({ ...base(), nav: { bg: '#0c111b', ink: '#f1f5f4', selected: '#e1ff47', selectedInk: '#101a0b' } })
    if (!r.ok) throw new Error(r.errors.join('; '))
    const v = themeVars(r.theme)
    expect([v['--nav-selection-soft'], v['--nav-selection'], v['--nav-ink']]).toEqual(['#e1ff47', '#101a0b', '#f1f5f4'])
    expect(auditTheme(r.theme).some((row) => row.fg === 'nav.selectedInk' && row.bg === 'the selected nav item' && row.pass)).toBe(true)
    // Light nav ink on the bright block fails; dark ink on the default dark wash fails too.
    const bright = validateTheme({ ...base(), nav: { bg: '#0c111b', ink: '#f1f5f4', selected: '#e1ff47' } })
    expect(!bright.ok && bright.errors[0]).toMatch(/selected nav item/)
    const dark = validateTheme({ ...base(), nav: { bg: '#0c111b', ink: '#f1f5f4', selectedInk: '#101a0b' } })
    expect(!dark.ok && dark.errors[0]).toMatch(/nav\.selectedInk/)
    expect(validateTheme({ ...base(), nav: { bg: '#0c111b', ink: '#f1f5f4', selectedInk: 'black' } }).ok).toBe(false)
  })
})

describe('pack textures', () => {
  const id = `asset:${'ab'.repeat(32)}`

  it('accepts a served texture and tiles it over the backdrop once it is fetched', () => {
    const r = validateTheme({ ...base(), texture: { image: id, size: 200 }, backdrop: { pattern: 'mesh', colors: ['#1c1f2b'] }, photos: { layout: 'top', fallback: 'texture' } })
    expect(r.ok, !r.ok ? r.errors.join('; ') : '').toBe(true)
    if (!r.ok) return
    expect(r.theme.texture).toEqual({ image: id, size: 200 })
    // Not fetched yet: no texture, and the band is tinted.
    const before = themeVars(r.theme)
    expect(before['--page-art']).not.toContain('url(')
    expect([before['--photo-fallback-image'], before['--photo-fallback-tint']]).toEqual(['none', '1'])
    const v = themeVars(r.theme, null, { texture: 'blob:http://localhost/1234-abcd' })
    expect(v['--page-art']).toMatch(/^url\("blob:http:\/\/localhost\/1234-abcd"\), radial-gradient/)
    expect(v['--page-art-size']?.startsWith('200px, ')).toBe(true)
    expect([v['--photo-fallback-image'], v['--photo-fallback-tint']]).toEqual(['url("blob:http://localhost/1234-abcd")', '0'])
    // Only a blob: URL made here is ever drawn.
    for (const bad of ['https://evil.example/x.png', 'blob:x") , url(https://evil.example/y', 'data:image/png;base64,AAAA'])
      expect(themeVars(r.theme, null, { texture: bad })['--page-art']).not.toContain('url(')
  })

  it('lays cover artwork under the backdrop, centered, beneath a veil of the page color', () => {
    const r = validateTheme({ ...base(), texture: { image: id, fit: 'cover', veil: 0.6 }, backdrop: { pattern: 'grid', colors: ['#1c1f2b'] }, photos: { layout: 'top', fallback: 'texture' } })
    if (!r.ok) throw new Error(r.errors.join('; '))
    expect(r.theme.texture).toEqual({ image: id, fit: 'cover', veil: 0.6 })
    const v = themeVars(r.theme, null, { texture: 'blob:http://localhost/1234-abcd' })
    const veil = `linear-gradient(color-mix(in srgb, ${r.theme.tokens.bg} 60%, transparent), color-mix(in srgb, ${r.theme.tokens.bg} 60%, transparent))`
    expect(v['--page-art']).toMatch(new RegExp(`^linear-gradient\\(.*, ${veil.replace(/[()]/g, '\\$&')}, url\\("blob:http://localhost/1234-abcd"\\)$`))
    expect(v['--page-art-size']?.endsWith(', auto, cover')).toBe(true)
    expect(v['--page-art-position']?.endsWith(', 0 0, center')).toBe(true)
    expect([v['--page-texture-size'], v['--page-texture-position']]).toEqual(['cover', 'center'])
    // Without a backdrop it's the veil over the image; a tiled texture keeps its old layers.
    const alone = validateTheme({ ...base(), texture: { image: id, fit: 'cover', veil: 0.6 } })
    if (!alone.ok) throw new Error(alone.errors.join('; '))
    expect(themeVars(alone.theme, null, { texture: 'blob:http://localhost/1' })['--page-art-size']).toBe('auto, cover')
    const tiled = validateTheme({ ...base(), texture: { image: id } })
    if (!tiled.ok) throw new Error(tiled.errors.join('; '))
    const t = themeVars(tiled.theme, null, { texture: 'blob:http://localhost/1' })
    expect([t['--page-art'], t['--page-art-size'], t['--page-art-position']]).toEqual(['url("blob:http://localhost/1")', '256px', '0 0'])
  })

  it('refuses a texture that isn’t a served image, and a texture band without one', () => {
    for (const texture of [{ image: 'assets/plaster.png' }, { image: 'https://example.com/x.png' }, { image: id, size: 2 }, 'plaster', { image: id, fit: 'stretch' }, { image: id, veil: 1 }])
      expect(validateTheme({ ...base(), texture }).ok, JSON.stringify(texture)).toBe(false)
    const r = validateTheme({ ...base(), photos: { layout: 'top', fallback: 'texture' } })
    expect(!r.ok && r.errors[0]).toMatch(/photos\.fallback/)
  })
})

describe('text weights, heading icons and selected fills', () => {
  it('keeps the usual weights, icons and ink fills by default', () => {
    const r = validateTheme(base())
    if (!r.ok) throw new Error(r.errors.join('; '))
    const v = themeVars(r.theme)
    expect([v['--weight-body'], v['--weight-label'], v['--weight-strong'], v['--heading-icon'], v['--heading-bar']]).toEqual(['400', '600', '700', 'inline-flex', 'none'])
    expect([v['--chosen'], v['--chosen-ink']]).toEqual([v['--ink'], v['--bg']])
  })

  it('compiles light weights, no heading icons and selection fills', () => {
    const r = validateTheme({ ...base(), weights: { body: 400, label: 500, strong: 500 }, headings: { icons: false, bar: true }, effects: { selected: 'selection' } })
    if (!r.ok) throw new Error(r.errors.join('; '))
    const v = themeVars(r.theme)
    expect([v['--weight-label'], v['--weight-strong'], v['--heading-icon'], v['--heading-bar']]).toEqual(['500', '500', 'none', 'block'])
    expect([v['--chosen'], v['--chosen-ink']]).toEqual([v['--selection'], v['--selection-ink']])
  })

  it('refuses weights out of range and unknown fills', () => {
    for (const bad of [{ weights: { body: 200 } }, { weights: { strong: 900 } }, { weights: 500 }, { headings: { icons: 'no' } }, { headings: { bar: 'yes' } }, { effects: { selected: 'accent' } }]) {
      expect(validateTheme({ ...base(), ...bad }).ok, JSON.stringify(bad)).toBe(false)
    }
    const r = validateTheme({ ...base(), weights: { bold: 600 } })
    expect(r.ok && r.warnings.length).toBe(1)
  })
})

describe('caption labels', () => {
  it('sets captions in the body face, as written, by default', () => {
    const r = validateTheme(base())
    if (!r.ok) throw new Error(r.errors.join('; '))
    const v = themeVars(r.theme)
    expect([v['--label-font'], v['--label-transform'], v['--label-caps'], v['--label-tracking']]).toEqual([v['--font-body'], 'none', 'normal', '0em'])
  })

  it('compiles a face, case and spacing for captions', () => {
    const r = validateTheme({ ...base(), labels: { case: 'upper', tracking: 0.12, font: 'numbers' } })
    if (!r.ok) throw new Error(r.errors.join('; '))
    expect(r.theme.labels).toEqual({ case: 'upper', tracking: 0.12, font: 'numbers' })
    const v = themeVars(r.theme)
    expect([v['--label-font'], v['--label-transform'], v['--label-tracking']]).toEqual([v['--font-num'], 'uppercase', '0.12em'])
    expect(themeVars({ ...r.theme, labels: { case: 'small-caps', font: 'display' } })['--label-caps']).toBe('small-caps')
  })

  it('refuses unknown cases, faces and spacing out of range', () => {
    for (const bad of [{ labels: { case: 'lower' } }, { labels: { tracking: 0.5 } }, { labels: { font: 'code' } }, { labels: 'upper' }])
      expect(validateTheme({ ...base(), ...bad }).ok, JSON.stringify(bad)).toBe(false)
    const r = validateTheme({ ...base(), labels: { size: 12 } })
    expect(r.ok && r.warnings.length).toBe(1)
  })
})

describe('widget forms and readouts', () => {
  it('keeps the usual widgets by default', () => {
    const r = validateTheme(base())
    if (!r.ok) throw new Error(r.errors.join('; '))
    const v = themeVars(r.theme)
    expect([v['--gauge-arc'], v['--gauge-ticks'], v['--chart-line'], v['--chart-steps'], v['--chart-bars'], v['--tile-tag']]).toEqual(['inline', 'none', 'inline', 'none', 'none', 'none'])
    // Everything else falls back to the components' own look.
    for (const k of ['--keys-gap', '--keys-radius', '--key-chosen-bg', '--key-grow', '--key-radius', '--key-font', '--thumb-w', '--range-marks', '--readout-bg', '--readout-ink', '--readout-font', '--readout-edge']) expect(v[k], k).toBe('initial')
  })

  it('compiles ticks, banked keys, bar sliders, step charts, tags and readouts', () => {
    const widgets = { gauge: 'ticks', keys: 'bank', slider: 'bar', chart: 'steps', tag: 'code', actions: 'tiles' }
    const r = validateTheme({ ...base(), widgets, readout: { bg: '#1a120b', ink: '#f4bc62' }, labels: { case: 'upper', font: 'numbers' } })
    if (!r.ok) throw new Error(r.errors.join('; '))
    expect(r.theme.widgets).toEqual(widgets)
    const v = themeVars(r.theme)
    expect([v['--gauge-arc'], v['--gauge-ticks'], v['--chart-line'], v['--chart-steps'], v['--tile-tag']]).toEqual(['none', 'inline', 'none', 'inline', 'inline-block'])
    expect([v['--key-radius'], v['--key-font'], v['--key-transform']]).toEqual(['0px', v['--font-num'], 'uppercase'])
    expect([v['--thumb-w'], v['--thumb-h']]).toEqual(['10px', '24px'])
    expect([v['--readout-bg'], v['--readout-ink'], v['--readout-font']]).toEqual(['#1a120b', '#f4bc62', v['--font-num']])
    expect(themeVars({ ...r.theme, widgets: { chart: 'bars' } })['--chart-bars']).toBe('inline')
  })

  it('sets rounded keys in one pill track with the selected key raised', () => {
    const r = validateTheme({ ...base(), widgets: { keys: 'rounded' } })
    if (!r.ok) throw new Error(r.errors.join('; '))
    expect(r.theme.widgets).toEqual({ keys: 'rounded' })
    const v = themeVars(r.theme)
    expect([v['--keys-bg'], v['--keys-radius'], v['--key-radius'], v['--key-bg']]).toEqual(['var(--surface-2)', 'var(--radius-pill)', 'var(--radius-pill)', 'transparent'])
    expect([v['--key-chosen-bg'], v['--key-chosen-ink']]).toEqual(['var(--surface)', 'var(--ink)'])
    expect(v['--key-chosen-shadow']).toMatch(/^0 1px 4px color-mix/)
    // Keys keep their usual lettering, unlike a bank's.
    expect([v['--key-font'], v['--key-transform']]).toEqual(['initial', 'initial'])
    // Other forms leave the track and the selected key alone.
    const bank = themeVars({ ...r.theme, widgets: { keys: 'bank' } })
    for (const k of ['--keys-radius', '--keys-ring', '--key-chosen-bg', '--key-chosen-ink', '--key-chosen-shadow']) expect(bank[k], k).toBe('initial')
  })

  it('refuses unknown forms and unreadable readouts', () => {
    for (const bad of [{ widgets: { gauge: 'needle' } }, { widgets: { keys: 'pills' } }, { widgets: { slider: 'square' } }, { widgets: { chart: 'area' } }, { widgets: { tag: 'id' } }, { widgets: { actions: 'cards' } }, { widgets: 'ticks' }, { readout: { bg: '#1a120b' } }, { readout: { bg: '#1a120b', ink: 'amber' } }])
      expect(validateTheme({ ...base(), ...bad }).ok, JSON.stringify(bad)).toBe(false)
    const dim = validateTheme({ ...base(), readout: { bg: '#1a120b', ink: '#3a2a1c' } })
    expect(!dim.ok && dim.errors[0]).toMatch(/readout\.ink/)
    const r = validateTheme({ ...base(), widgets: { knobs: 'bar' } })
    expect(r.ok && r.warnings.length).toBe(1)
  })
})

describe('theme text', () => {
  it('takes a brand, a subtitle and a headline mark color', () => {
    const text = { brand: 'hana home', subtitle: '\u304a\u304b\u3048\u308a\u306a\u3055\u3044', mark: 'warn' }
    const r = validateTheme({ ...base(), text })
    if (!r.ok) throw new Error(r.errors.join('; '))
    expect(r.theme.text).toEqual(text)
    const v = themeVars(r.theme)
    expect(v['--title-mark']).toBe(v['--warn'])
    // Without a mark the accent colors it, as long as it reads on the page.
    const plain = themeVars({ ...r.theme, text: undefined })
    expect(plain['--title-mark']).toBe(plain['--accent'])
    const dim = themeVars({ ...r.theme, text: undefined, tokens: { ...r.theme.tokens, accent: r.theme.tokens.bg } })
    expect(dim['--title-mark']).toBe('inherit')
  })

  it('refuses hidden, long or multi-line text and unknown or faint marks', () => {
    for (const bad of [{ brand: '\u202eAdmin' }, { brand: 'x'.repeat(25) }, { subtitle: 'two\nlines' }, { subtitle: ' padded' }, { subtitle: '' }, { subtitle: 'y'.repeat(81) }, { mark: 'ink' }, { mark: '#ff0000' }])
      expect(validateTheme({ ...base(), text: bad }).ok, JSON.stringify(bad)).toBe(false)
    expect(validateTheme({ ...base(), text: 'hana home' }).ok).toBe(false)
    const b = base()
    const faint = validateTheme({ ...b, tokens: { ...b.tokens, glow: b.tokens.bg }, text: { mark: 'glow' } })
    expect(!faint.ok && faint.errors.join('; ')).toMatch(/text\.mark \(glow\)/)
    const extra = validateTheme({ ...base(), text: { tagline: 'hi' } })
    expect(extra.ok && extra.warnings.length).toBe(1)
  })
})

describe('lit controls and photo badges', () => {
  it('fills lit controls with the light color by default', () => {
    const r = validateTheme(base())
    if (!r.ok) throw new Error(r.errors.join('; '))
    const v = themeVars(r.theme)
    expect([v['--lit'], v['--lit-ink']]).toEqual([v['--state-light'], '#1b1405'])
  })

  it('tints lit controls with readable light-colored text, on every built-in theme', () => {
    for (const theme of BUILTIN_THEMES) {
      const v = themeVars({ ...theme, effects: { ...theme.effects, lit: 'tint' } })
      expect(v['--lit'], theme.id).not.toBe(v['--state-light'])
      expect(contrastRatio(v['--lit-ink']!, v['--lit']!) ?? 0, theme.id).toBeGreaterThanOrEqual(4.5)
    }
  })

  it('puts the reading on a top band as a badge only when asked', () => {
    expect(photoVars({ layout: 'top' })['--photo-badge']).toBe('none')
    expect(photoVars({ layout: 'cover', reading: 'badge' })['--photo-badge']).toBe('none')
    const badge = photoVars({ layout: 'top', reading: 'badge' })
    expect([badge['--photo-badge'], badge['--photo-line'], badge['--photo-badge-bare']]).toEqual(['inline-flex', 'none', 'none'])
    const fallback = photoVars({ layout: 'top', reading: 'badge', fallback: 'tint' })
    expect([fallback['--photo-badge-bare'], fallback['--photo-line-bare']]).toEqual(['inline-flex', 'none'])
  })

  it('refuses unknown lit styles and readings', () => {
    for (const bad of [{ effects: { lit: 'glow' } }, { photos: { reading: 'corner' } }]) {
      expect(validateTheme({ ...base(), ...bad }).ok, JSON.stringify(bad)).toBe(false)
    }
  })
})

describe('staggered corners, heading rules and HUD pictures', () => {
  const compiled = (extra: Record<string, unknown>) => {
    const r = validateTheme({ ...base(), ...extra })
    if (!r.ok) throw new Error(r.errors.join('; '))
    return themeVars(r.theme)
  }

  it('cuts every other card at the opposite two corners', () => {
    const v = compiled({ effects: { corners: 'staggered' } })
    expect([v['--corner-shape'], v['--corner-shape-alt'], v['--corner-cut'], v['--corner-odd-cut']]).toEqual(['square bevel', 'bevel square', '1', '0.6'])
    // Any other shape is the same on every card.
    expect(compiled({ effects: { corners: 'chamfer' } })['--corner-shape-alt']).toBe('square bevel')
    expect(compiled({})['--corner-shape-alt']).toBe('round')
    // tiles.css hands the even cards the other shape.
    expect(tilesCss).toMatch(/:nth-child\(even\) \{\n {2}--corner-shape: var\(--corner-shape-alt\);/)
  })

  it('rules section headings only for themes that ask', () => {
    expect(compiled({})['--heading-rule']).toBe('none')
    expect(compiled({ headings: { rule: true } })['--heading-rule']).toBe('block')
    expect(compiled({ headings: { rule: false } })['--heading-rule']).toBe('none')
    expect(validateTheme({ ...base(), headings: { rule: 'yes' } }).ok).toBe(false)
    // A dashboard theme never inherits the app theme's rule.
    const d = compileTheme({ format: 1, id: 'plain', name: 'Plain', scheme: 'dark', palette: {} } as never).vars
    expect(d['--heading-rule']).toBe('none')
  })

  it('frames hero pictures like a heads-up display for themes that ask', () => {
    expect(compiled({})['--picture-hud']).toBe('none')
    expect(compiled({ widgets: { picture: 'plain' } })['--picture-hud']).toBe('none')
    expect(compiled({ widgets: { picture: 'hud' } })['--picture-hud']).toBe('block')
    const bad = validateTheme({ ...base(), widgets: { picture: 'neon' } })
    expect(!bad.ok && bad.errors[0]).toBe('widgets.picture must be one of plain, hud.')
    // The overlay is decoration: hidden by default and never in the way of a tap.
    const hud = cardCss.slice(cardCss.indexOf('.dcard.image.hero .frame::before'))
    expect(hud).toMatch(/display: var\(--picture-hud, none\);/)
    expect(hud).toMatch(/pointer-events: none;/)
  })
})
