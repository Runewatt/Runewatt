import { contrastRatio, mixOver, photoNavPairs, readableInk, resolveTokens, DEFAULT_PHOTO_SHADE, MAX_NAV_BLOCKS, MIN_MARK_CONTRAST, NAV_MUTED, NAV_SELECTION, type CornerShape, type EdgeColor, type FontChoice, type LitStyle, type ShadowStyle, type Theme } from './schema'

export const FONT_STACKS: Record<FontChoice, string> = {
  bricolage: "'Bricolage Grotesque Variable', 'Bricolage Grotesque', ui-sans-serif, system-ui, sans-serif",
  hyperlegible: "'Atkinson Hyperlegible', ui-sans-serif, system-ui, sans-serif",
  system: "ui-sans-serif, system-ui, -apple-system, 'Segoe UI', Roboto, sans-serif",
  serif: "ui-serif, 'Iowan Old Style', 'Palatino Linotype', Georgia, serif",
  mono: "ui-monospace, 'Cascadia Code', 'SF Mono', Menlo, Consolas, 'Liberation Mono', monospace",
  rounded: "ui-rounded, 'SF Pro Rounded', Nunito, 'Varela Round', Quicksand, ui-sans-serif, system-ui, sans-serif",
  comic: "'Comic Sans MS', 'Comic Neue', 'Chalkboard SE', 'Comic Sans', cursive",
  deco: "'Poiret One', 'Josefin Sans', 'Century Gothic', ui-sans-serif, sans-serif",
  slab: "'Zilla Slab', 'Rockwell', 'Roboto Slab', 'Courier New', serif",
  pixel: "'VT323', ui-monospace, 'Cascadia Code', Consolas, monospace",
  typewriter: "'Courier Prime', 'Courier New', Courier, ui-monospace, monospace",
  condensed: "'Oswald Variable', 'Oswald', 'Arial Narrow', 'Roboto Condensed', ui-sans-serif, sans-serif",
  geometric: "'Jost Variable', 'Jost', 'Futura', 'Century Gothic', ui-sans-serif, sans-serif",
  oldstyle: "'Fraunces Variable', 'Fraunces', ui-serif, 'Iowan Old Style', Georgia, serif",
  wide: "'Orbitron Variable', 'Orbitron', 'Eurostile', ui-sans-serif, sans-serif",
  grotesk: "'Inter Tight Variable', 'Inter Tight', 'Helvetica Neue', Helvetica, Arial, ui-sans-serif, sans-serif",
  script: "'Lobster Figures', 'Lobster', 'Brush Script MT', 'Segoe Script', cursive",
  humanist: "'Arima Variable', 'Arima', 'Optima', 'Candara', ui-sans-serif, sans-serif",
}

/**
 * Display faces that read small at small sizes. Small numbers are set in the display face (a
 * tile's "80%", a run's time), and the pixel face's one-pixel strokes made them hard to read next
 * to the body text, so they are set a size up (`font-size-adjust`, base.css). Headings keep the
 * face as drawn.
 */
const SMALL_FACES: Partial<Record<FontChoice, string>> = {
  pixel: 'cap-height 0.8',
}

/**
 * The CSS family a pack face is loaded under for one theme (themes/packFonts.ts): named per
 * theme, so two packs' fonts of the same name never stand in for each other, and a theme
 * exported without its pack names a face nothing provides and falls back to its built-in choice.
 */
export function faceFamily(themeId: string, family: string): string {
  return `Runewatt ${themeId} ${family}`
}

/**
 * `--font-display`, `--font-body`, `--font-num` (numbers), `--font-mono` (eyebrows, captions and
 * code tags; `initial` when the theme has no mono face, so they keep their own) and
 * `--num-size-adjust`.
 */
export function fontVars(theme: Theme): Record<string, string> {
  const choice = theme.font?.display ?? 'bricolage'
  const faces = theme.font?.faces ?? {}
  const withFace = (face: string | undefined, stack: string) => (face ? `'${faceFamily(theme.id, face)}', ${stack}` : stack)
  const display = withFace(faces.display, FONT_STACKS[choice])
  const body = withFace(faces.body, FONT_STACKS[theme.font?.body ?? 'hyperlegible'])
  const mono = theme.font?.mono || faces.mono ? withFace(faces.mono, FONT_STACKS[theme.font?.mono ?? 'mono']) : 'initial'
  return {
    '--font-display': display,
    '--font-body': body,
    '--font-num': withFace(faces.numbers, display),
    '--font-mono': mono,
    // A pack face is drawn at its own size: the size-up is for the built-in pixel face.
    '--num-size-adjust': (faces.numbers ?? faces.display) ? 'none' : (SMALL_FACES[choice] ?? 'none'),
  }
}

/**
 * The form of tile widgets (`widgets`) and readout windows (`readout`). Components read each with
 * a fallback to their usual look, so a setting left out is `initial` (the fallback applies), and
 * dashboard themes, which have none of these, call this with no theme. `v` holds the theme's
 * font and caption variables, which banked keys and readouts take.
 */
export function widgetVars(theme: Pick<Theme, 'widgets' | 'readout'> | undefined, v: Record<string, string>): Record<string, string> {
  const w = theme?.widgets ?? {}
  const unset = 'initial'
  const ticks = w.gauge === 'ticks'
  const bank = w.keys === 'bank'
  const rounded = w.keys === 'rounded'
  const joined = bank || rounded
  const bar = w.slider === 'bar'
  const chart = w.chart ?? 'line'
  const r = theme?.readout
  return {
    // Gauges: the arc and its knob, or a ruled dial with a pointer and a target notch.
    '--gauge-arc': ticks ? 'none' : 'inline',
    '--gauge-ticks': ticks ? 'inline' : 'none',
    // Key rows: a bank is keys joined by 2px of line color, squared, lettered like captions. A
    // rounded row sets bare keys in one pill-shaped track, the selected key a raised surface pill.
    '--keys-gap': bank ? '2px' : rounded ? '2px' : unset,
    '--keys-pad': bank ? '2px' : rounded ? '3px' : unset,
    '--keys-bg': bank ? 'var(--line)' : rounded ? 'var(--surface-2)' : unset,
    '--keys-radius': rounded ? 'var(--radius-pill)' : unset,
    '--keys-ring': rounded ? 'inset 0 0 0 1px var(--line)' : unset,
    '--keys-width': joined ? 'fit-content' : unset,
    '--keys-align': joined ? 'stretch' : unset,
    '--key-grow': joined ? '1' : unset,
    '--key-radius': bank ? '0px' : rounded ? 'var(--radius-pill)' : unset,
    '--key-bg': bank ? 'var(--surface)' : rounded ? 'transparent' : unset,
    '--key-chosen-bg': rounded ? 'var(--surface)' : unset,
    '--key-chosen-ink': rounded ? 'var(--ink)' : unset,
    '--key-chosen-shadow': rounded ? '0 1px 4px color-mix(in oklab, var(--shadow, #000) 22%, transparent)' : unset,
    '--key-font': bank ? (v['--label-font'] ?? unset) : unset,
    '--key-transform': bank ? (v['--label-transform'] ?? unset) : unset,
    '--key-tracking': bank ? (v['--label-tracking'] ?? unset) : unset,
    // Sliders: a flat bar thumb on a thicker track cut into ten steps.
    '--thumb-w': bar ? '10px' : unset,
    '--thumb-h': bar ? '24px' : unset,
    '--thumb-radius': bar ? '1px' : unset,
    '--range-track': bar ? '10px' : unset,
    '--range-track-radius': bar ? '0px' : unset,
    '--range-marks': bar ? 'repeating-linear-gradient(to right, transparent 0 calc(10% - 2px), var(--surface) calc(10% - 2px) 10%)' : unset,
    // Tile history charts.
    '--chart-line': chart === 'line' ? 'inline' : 'none',
    '--chart-steps': chart === 'steps' ? 'inline' : 'none',
    '--chart-bars': chart === 'bars' ? 'inline' : 'none',
    '--tile-tag': w.tag === 'code' ? 'inline-block' : 'none',
    // Hero pictures: a HUD over the artwork (a fine grid, a veil, a vignette, corner brackets).
    '--picture-hud': w.picture === 'hud' ? 'block' : 'none',
    // Readout windows: digits in the numbers face, a little smaller since that face is wider.
    '--readout-bg': r ? r.bg : unset,
    '--readout-ink': r ? r.ink : unset,
    '--readout-font': r ? (v['--font-num'] ?? unset) : unset,
    '--readout-pad': r ? '0.1em 0.3em' : unset,
    '--readout-edge': r ? 'inset 0 0 0 1.5px var(--line)' : unset,
    '--readout-scale': r ? '0.8' : unset,
    '--readout-tracking': r ? '0' : unset,
  }
}

/**
 * Shadow stacks for elevation 0 (flat), 1 and 2 (lifted), tinted by the theme's shadow color, in
 * one of the SHADOW_STYLES. `--elev-1` is for cards, `--elev-2` for what floats over them.
 */
function elevationVars(level: number, dark: boolean, style: ShadowStyle = 'soft'): Record<string, string> {
  const k = Math.max(0, Math.min(2, level))
  const a = (n: number) => `${Math.round(n * (dark ? 1.6 : 1) * 100) / 100}`
  const mix = (pct: number) => `color-mix(in oklab, var(--shadow) ${Math.min(90, Math.round(pct * (dark ? 1.6 : 1)))}%, transparent)`
  if (k === 0) return { '--elev-1': 'none', '--elev-2': 'none', '--elev-k': '0' }
  const soft1 = `0 1px 2px ${mix(6 * k)}, 0 ${2 * k}px ${8 * k}px ${mix(5 * k)}`
  const soft2 = `0 2px 4px ${mix(8 * k)}, 0 ${10 * k}px ${28 * k}px ${mix(10 * k)}`
  const px = (n: number) => `${Math.round(n * 10) / 10}px`
  switch (style) {
    case 'hard':
      return { '--elev-1': `${px(3 * k)} ${px(3 * k)} 0 var(--shadow)`, '--elev-2': `${px(5 * k)} ${px(5 * k)} 0 var(--shadow)`, '--elev-k': a(k / 2) }
    case 'long': {
      // Stacked one-pixel steps: where they overlap near the card the shadow is deepest.
      const steps = (n: number) => Array.from({ length: n }, (_, i) => `${i + 1}px ${i + 1}px 0 ${mix(dark ? 10 : 6)}`).join(', ')
      return { '--elev-1': steps(8 * k), '--elev-2': steps(12 * k), '--elev-k': a(k / 2) }
    }
    case 'pressed':
      // Cards sit pressed into the page; menus and sheets still float over it.
      return { '--elev-1': `inset 0 ${px(1.5 * k)} ${px(3 * k)} ${mix(14 * k)}, inset 0 0 0 1px ${mix(5 * k)}`, '--elev-2': soft2, '--elev-k': '0' }
    case 'gloss': {
      const sheen = `inset 0 ${px(14 * k)} ${px(14 * k)} ${px(-10 * k)} color-mix(in srgb, #ffffff ${dark ? 24 : 55}%, transparent)`
      const rim = `inset 0 1px 0 color-mix(in srgb, #ffffff ${dark ? 30 : 80}%, transparent), inset 0 -1px 0 ${mix(10)}`
      return { '--elev-1': `${sheen}, ${rim}, ${soft1}`, '--elev-2': `${rim}, ${soft2}`, '--elev-k': a(k / 2) }
    }
    default:
      return { '--elev-1': soft1, '--elev-2': soft2, '--elev-k': a(k / 2) }
  }
}

/** Default spacing, in px, of each repeating backdrop. */
const PATTERN_SIZE = {
  grid: 32, dots: 22, stripes: 24, checker: 32, stars: 140, sunset: 48, mesh: 0,
  grain: 10, halftone: 14, shapes: 160, terrazzo: 120, sunburst: 0, waves: 32, columns: 96, cells: 48,
  bands: 14, skyscape: 0,
} as const

/**
 * A backdrop as `background-image` and `background-size` lists, built only from gradients and the
 * theme's (validated) colors, over `--bg`. Which colors fill areas and which only draw thin marks is
 * `backdropFields` in schema.ts, which the contrast checks use.
 */
export function pageArt(b: NonNullable<Theme['backdrop']>): { image: string; size: string } {
  const c = b.colors
  const s = b.size ?? PATTERN_SIZE[b.pattern]
  // One size per gradient: background-size lists repeat to match, so they must line up.
  const layers: [string, string][] = []
  const add = (size: string, ...gradients: string[]) => gradients.forEach((g) => layers.push([g, size]))
  const full = '100% 100%'
  switch (b.pattern) {
    case 'mesh': {
      const at = ['12% 18%', '88% 12%', '78% 88%', '18% 92%']
      c.forEach((col, i) => add(full, `radial-gradient(ellipse at ${at[i]}, ${col} 0%, color-mix(in srgb, ${col} 90%, transparent) 10%, color-mix(in srgb, ${col} 65%, transparent) 25%, color-mix(in srgb, ${col} 25%, transparent) 45%, color-mix(in srgb, ${col} 4%, transparent) 60%, transparent 70%)`))
      break
    }
    case 'stars': {
      const star = c[0]!
      const dots = (pts: [number, number, number][]) => pts.map(([x, y, r]) => `radial-gradient(${r}px ${r}px at ${x}% ${y}%, ${star} 50%, transparent 100%)`)
      add(`${s}px ${s}px`, ...dots([[12, 18, 1.2], [38, 72, 1], [64, 30, 1.6], [86, 84, 1], [52, 52, 0.8]]))
      const big = Math.round(s * 1.7)
      add(`${big}px ${big}px`, ...dots([[22, 60, 1], [70, 12, 1.4], [90, 44, 0.8]]))
      c.slice(1).forEach((col, i) => add(full, `radial-gradient(ellipse at ${i ? '20% 85%' : '75% 15%'}, ${col} 0, transparent 60%)`))
      break
    }
    case 'grid':
      add(`${s}px ${s}px`, `linear-gradient(${c[0]} 1px, transparent 1px)`, `linear-gradient(90deg, ${c[0]} 1px, transparent 1px)`)
      c.slice(1).forEach((col, i) => add(full, `radial-gradient(ellipse at ${i % 2 ? '15% 90%' : '85% 10%'}, ${col} 0, transparent 65%)`))
      break
    case 'dots':
      add(`${s}px ${s}px`, `radial-gradient(${c[0]} 1.5px, transparent 2px)`)
      c.slice(1).forEach((col, i) => add(full, `radial-gradient(ellipse at ${i % 2 ? '15% 90%' : '85% 10%'}, ${col} 0, transparent 65%)`))
      break
    case 'stripes': {
      const stops = c.length > 1 ? c : [c[0]!, 'transparent']
      const w = s / stops.length
      const list = stops.map((col, i) => `${col} ${Math.round(i * w)}px ${Math.round((i + 1) * w)}px`).join(', ')
      add(full, `repeating-linear-gradient(135deg, ${list})`)
      break
    }
    case 'checker': {
      const a = c[0]!
      const z = c[1] ?? 'transparent'
      add(`${s}px ${s}px`, `conic-gradient(${a} 0 25%, ${z} 0 50%, ${a} 0 75%, ${z} 0)`)
      break
    }
    case 'sunset': {
      // Sky above the horizon (62% down), a glow on it, and a grid on the ground below.
      const fields = c.length > 1 ? c.slice(0, -1) : c
      const line = c.length > 1 ? c[c.length - 1]! : null
      const sky = fields.map((col, i) => `${col} ${Math.round((i / Math.max(1, fields.length - 1)) * 62)}%`).join(', ')
      add(full, `radial-gradient(ellipse 60% 22% at 50% 62%, ${fields[fields.length - 1]} 0, transparent 70%)`)
      add(full, `linear-gradient(to bottom, ${fields.length > 1 ? sky : `${fields[0]} 0`}, ${fields[fields.length - 1]} 62%, transparent 62%)`)
      if (line) add(`${s}px ${s}px`, `linear-gradient(${line} 1px, transparent 1px)`, `linear-gradient(90deg, ${line} 1px, transparent 1px)`)
      break
    }
    case 'grain': {
      // Specks on tiles whose sizes share no factor, so the repeat doesn't show.
      const specks: [number, number, number, number][] = [[7, 20, 30, 0.7], [11, 70, 60, 0.6], [13, 40, 85, 0.8], [17, 85, 15, 0.6], [19, 10, 55, 0.7], [23, 55, 40, 0.9]]
      specks.forEach(([tile, x, y, r], i) => {
        const col = c[i % c.length]!
        const t = Math.max(3, Math.round((tile * s) / 10))
        add(`${t}px ${t}px`, `radial-gradient(${r}px ${r}px at ${x}% ${y}%, ${col} 60%, transparent 100%)`)
      })
      break
    }
    case 'halftone': {
      // Two dot screens, offset by half a cell, fading out from the top right.
      const fade = 'radial-gradient(ellipse 90% 80% at 100% 0%, transparent 0, transparent 30%, var(--bg) 85%)'
      add(full, fade)
      add(`${s}px ${s}px`, `radial-gradient(circle at 50% 50%, ${c[0]} 0, ${c[0]} 22%, transparent 26%)`, `radial-gradient(circle at 0 0, ${c[0]} 0, ${c[0]} 14%, transparent 18%)`, `radial-gradient(circle at 100% 100%, ${c[0]} 0, ${c[0]} 14%, transparent 18%)`)
      c.slice(1).forEach((col, i) => add(full, `radial-gradient(ellipse at ${i % 2 ? '15% 90%' : '85% 10%'}, ${col} 0, transparent 65%)`))
      break
    }
    case 'shapes': {
      // A circle top right, a quarter disc bottom left and a wedge rising from the bottom.
      const a = c[0]!
      const z = c[1] ?? a
      const w = c[2] ?? z
      add(full, `radial-gradient(circle at 88% 14%, ${a} 0 ${s}px, transparent ${s + 1}px)`)
      add(full, `radial-gradient(circle at 0% 100%, ${z} 0 ${Math.round(s * 1.6)}px, transparent ${Math.round(s * 1.6) + 1}px)`)
      add(full, `conic-gradient(from -16deg at 72% 100%, ${w} 0 32deg, transparent 32deg)`)
      if (c[3]) add(full, `linear-gradient(to right, transparent 0 46%, ${c[3]} 46% calc(46% + ${Math.round(s / 8)}px), transparent 0)`)
      break
    }
    case 'terrazzo': {
      // Chips of each color, scattered on tiles of different sizes.
      const chips: [number, number, number, number][] = [[12, 18, 6, 2.5], [58, 44, 3.5, 3.5], [84, 82, 2.5, 6]]
      c.forEach((col, i) => {
        const t = Math.round(s * (1.3 + i * 0.41))
        add(`${t}px ${t}px`, ...chips.map(([x, y, rx, ry], j) => {
          const [px, py] = [(x + i * 23) % 100, (y + i * 41) % 100]
          return j % 2 ? `radial-gradient(${ry}px ${rx}px at ${px}% ${py}%, ${col} 92%, transparent 100%)` : `radial-gradient(${rx}px ${ry}px at ${px}% ${py}%, ${col} 92%, transparent 100%)`
        }))
      })
      break
    }
    case 'sunburst': {
      // Rays from below the bottom edge, and fields of light at their source.
      add(full, `repeating-conic-gradient(from -90deg at 50% 118%, ${c[0]} 0deg 0.5deg, transparent 0.5deg 6deg)`)
      c.slice(1).forEach((col, i) => add(full, `radial-gradient(ellipse ${70 - i * 18}% ${46 - i * 12}% at 50% 118%, ${col} 0 98%, transparent 100%)`))
      break
    }
    case 'waves': {
      // Scallops: rows of arcs, each row half a scallop across from the one above.
      const r = s / 2
      const arc = (at: string) => `radial-gradient(circle at ${at}, transparent 0 ${r - 2.5}px, ${c[0]} ${r - 2}px ${r}px, transparent ${r + 0.5}px)`
      add(`${s}px ${s}px`, arc('50% 100%'), arc('0 50%'), arc('100% 50%'))
      c.slice(1).forEach((col, i) => add(full, `radial-gradient(ellipse at ${i % 2 ? '15% 90%' : '85% 10%'}, ${col} 0, transparent 65%)`))
      break
    }
    case 'columns': {
      // Columns `size` px apart with a gutter after each, ruled in the first color; the second
      // tints every other column; the rest are faint glows.
      const g = Math.max(4, Math.round(s / 6))
      const col = s - g
      if (c[1]) add(`${2 * s}px 100%`, `linear-gradient(90deg, ${c[1]} 0 ${col}px, transparent ${col}px)`)
      add(`${s}px 100%`, `linear-gradient(90deg, ${c[0]} 0 1px, transparent 1px ${col - 1}px, ${c[0]} ${col - 1}px ${col}px, transparent ${col}px)`)
      c.slice(2).forEach((glow, i) => add(full, `radial-gradient(ellipse at ${i % 2 ? '15% 90%' : '85% 10%'}, ${glow} 0, transparent 65%)`))
      break
    }
    case 'cells': {
      // Round cells packed like a honeycomb, `size` px apart: outlined in the first color and
      // filled with the second. A tile holds one cell in the middle and a quarter at each corner,
      // so every other row sits half a cell across with no offsets needed.
      const r = s / 2 - 2
      const fill = c[1] ?? 'transparent'
      const cell = (at: string) => `radial-gradient(circle at ${at}, ${fill} 0 ${r - 1.5}px, ${c[0]} ${r - 1}px ${r}px, transparent ${r + 0.5}px)`
      add(`${s}px ${Math.round(s * Math.sqrt(3))}px`, ...['50% 50%', '0 0', '100% 0', '0 100%', '100% 100%'].map(cell))
      c.slice(2).forEach((glow, i) => add(full, `radial-gradient(ellipse at ${i % 2 ? '15% 90%' : '85% 10%'}, ${glow} 0, transparent 65%)`))
      break
    }
    case 'bands': {
      // Racing stripes: a band of each color, `size` px tall, stacked across the page a little
      // below the middle. Every band is a field text can sit on.
      const stops = c.map((col, i) => `${col} calc(58% + ${i * s}px) calc(58% + ${(i + 1) * s}px)`).join(', ')
      add(full, `linear-gradient(180deg, transparent 0 58%, ${stops}, transparent calc(58% + ${c.length * s}px))`)
      break
    }
    case 'skyscape': {
      // The live sky is drawn over this by the app (src/skyscape); this is what shows before it
      // starts and in theme previews: night above, the brightest glow at the horizon, the land.
      const [night, glow = night, land = glow] = c
      add(full, `linear-gradient(180deg, ${night} 0%, ${glow} 68%, ${land} 71%, ${land} 100%)`)
      break
    }
  }
  return { image: layers.map((l) => l[0]).join(', '), size: layers.map((l) => l[1]).join(', ') }
}

/** Card edges and shadows for a border style, in one edge color. */
function borderVars(theme: Theme, edge: EdgeColor): Record<string, string> {
  const c = `var(--${edge})`
  const style = theme.effects?.border ?? (theme.effects?.outline ? 'line' : null)
  if (style === 'double') return { '--outline-w': '4px', '--outline': `4px double ${c}` }
  if (style === 'dashed') return { '--outline-w': '2px', '--outline': `2px dashed ${c}` }
  if (style === 'engraved') return { '--outline-w': '3px', '--outline': `3px groove ${c}` }
  if (style === 'bevel') return { '--outline-w': '2px', '--outline': `3px outset ${c}` }
  if (style === 'brutal') {
    return { '--outline-w': '2.5px', '--outline': `2.5px solid ${c}`, '--elev-1': `4px 4px 0 ${c}`, '--elev-2': `7px 7px 0 ${c}` }
  }
  if (style === 'line') return { '--outline-w': '1.5px', '--outline': `1.5px solid ${c}` }
  // `rule` is drawn as an inset shadow (themeVars), so the edge itself stays empty.
  return { '--outline-w': '0px', '--outline': `0px solid ${c}` }
}

/**
 * Everything a card's edge color shows in: the border style's edge (borderVars), the heavy
 * `rule` across the top and the hairline round what floats over cards, and glass's inner edge.
 */
function edgeLook(theme: Theme, edge: EdgeColor, glass: boolean): Record<string, string> {
  const v: Record<string, string> = { ...elevationVars(theme.effects?.elevation ?? 1, theme.scheme === 'dark', theme.effects?.shadow), ...borderVars(theme, edge) }
  if (theme.effects?.border === 'rule') {
    // A heavy rule across the top of cards; what floats over them also gets a hairline edge.
    const rule = `inset 0 5px 0 var(--${edge})`
    const withRule = (shadow: string | undefined, extra = '') => [rule, extra, shadow && shadow !== 'none' ? shadow : ''].filter(Boolean).join(', ')
    v['--elev-1'] = withRule(v['--elev-1'])
    v['--elev-2'] = withRule(v['--elev-2'], `0 0 0 1px var(--${edge})`)
  }
  if (glass) {
    // Light catching the inside edge gives the translucent surface a visible boundary.
    for (const elevation of ['--elev-1', '--elev-2']) {
      const shadow = v[elevation]
      const inner = 'inset 0 0 0 1px color-mix(in srgb, var(--ink) 16%, transparent)'
      v[elevation] = shadow && shadow !== 'none' ? `${inner}, ${shadow}` : inner
    }
  }
  return v
}

/**
 * How many places the per-card edge colors (`effects.edges`) are laid out over: a multiple of
 * every list length (2 to MAX_EDGE_CYCLE), so tiles.css can pick a card's place with
 * `:nth-child(12n + k)` whatever the theme's list.
 */
export const EDGE_SLOTS = 12

/**
 * Per-card edges: `--edge-outline-<k>` and `--edge-elev-<k>` (k = 1 to EDGE_SLOTS) for the k-th
 * card or tile in a row of them, cycling through `effects.edges`; tiles.css hands them to the
 * card as `--card-outline` and `--card-elev`. Without a list every one is `initial`, so cards fall
 * back to the theme's own `--outline` and `--elev-1`, including inside a scope (a dashboard canvas)
 * whose theme has no list while the page's does.
 */
export function edgeSlotVars(theme: Theme, glass: boolean): Record<string, string> {
  const edges = theme.effects?.edges
  const v: Record<string, string> = {}
  const looks = new Map<EdgeColor, Record<string, string>>()
  for (let k = 1; k <= EDGE_SLOTS; k++) {
    const edge = edges && edges.length >= 2 ? edges[(k - 1) % edges.length] : undefined
    let look = edge ? looks.get(edge) : undefined
    if (edge && !look) looks.set(edge, (look = edgeLook(theme, edge, glass)))
    v[`--edge-outline-${k}`] = look?.['--outline'] ?? 'initial'
    v[`--edge-elev-${k}`] = look?.['--elev-1'] ?? 'initial'
  }
  return v
}

/**
 * How much of a corner's radius a browser that can't draw the shape keeps (1 - cut): the corner
 * shape is the first choice, and these are the nearest round corners to it. A bevel or a notch
 * looks closest to a small radius, a scoop to an almost square corner.
 */
const CORNER_CUT: Record<CornerShape, number> = { round: 0, squircle: 0, leaf: 0, bevel: 0.6, notch: 0.75, scoop: 0.75, chamfer: 1, staggered: 1 }

/**
 * Corner shapes for the theme's radii, pills and dots (corner-shapes.ts draws them): the shape
 * itself, and how far each radius shrinks where the browser can't draw it (`--*-cut`, and
 * `--*-odd-cut` for top right and bottom left, which a leaf keeps square and a chamfer cuts).
 */
export function shapeVars(theme: Theme): Record<string, string> {
  const corners = theme.effects?.corners ?? 'round'
  // Corner shapes per corner, top left and bottom right first: a leaf rounds those and squares
  // the others, a chamfer squares those and cuts the others. Staggered cuts the same corners,
  // and every other card (styles/tiles.css) takes `--corner-shape-alt`, cut at the other two.
  const chamfer = corners === 'chamfer' || corners === 'staggered'
  const shape = corners === 'leaf' ? 'round square' : chamfer ? 'square bevel' : corners
  const alt = corners === 'staggered' ? 'bevel square' : shape
  const cut = String(CORNER_CUT[corners])
  const odd = corners === 'leaf' ? '1' : chamfer ? String(CORNER_CUT.bevel) : cut
  const s = theme.radius?.s ?? 8
  const v: Record<string, string> = { '--corner-shape': shape, '--corner-shape-alt': alt, '--corner-cut': cut, '--corner-odd-cut': odd }
  if (theme.effects?.pills === 'corners') Object.assign(v, { '--radius-pill': `${s}px`, '--pill-shape': shape, '--pill-cut': cut, '--pill-odd-cut': odd })
  else Object.assign(v, { '--radius-pill': '999px', '--pill-shape': 'round', '--pill-cut': '0', '--pill-odd-cut': '0' })
  // A square dot keeps a little of the theme's rounding, but never so much that a small one turns round again.
  if (theme.effects?.dots === 'square') Object.assign(v, { '--radius-dot': `min(${s}px, 22%)`, '--dot-shape': shape })
  else Object.assign(v, { '--radius-dot': '50%', '--dot-shape': 'round' })
  return v
}

/**
 * How switches, boxes, radios, sliders, gauges and progress bars draw (`controls` and the control
 * tokens, resolved): literal colors only, so a dashboard's scope can re-declare them.
 * - `--switch-on-bg`, `--switch-on-knob`, `--switch-on-edge`: a switch that is on (and a ticked
 *   box: `--check-bg`, `--check-mark`). Solid fills with control-on under control-on-ink; a tint
 *   lays a little control-on over control-off and draws the knob, tick and outline in control-on.
 * - `--control-edge-w`, `--box-edge-w`: outline widths of tracks, and of boxes and radios.
 * - `--control-glow`, `--knob-glow`: a halo of control-on around on controls and their knobs.
 * - `--gauge-cap`, `--bar-radius`: round or square ends of gauge arcs and bars.
 */
export function controlVars(controls: Theme['controls'], tokens: Record<string, string>): Record<string, string> {
  const c = controls ?? {}
  const on = tokens['control-on']!
  const off = tokens['control-off']!
  const tint = c.fill === 'tint'
  const onBg = tint ? mix(on, off, 0.24) : on
  const onInk = tint ? on : tokens['control-on-ink']!
  const glow = c.glow ?? 0
  const halo = (r: number, pct: number) => `0 0 ${Math.round(r * glow * 10) / 10}px color-mix(in srgb, ${on} ${Math.round(pct * glow)}%, transparent)`
  const edge = c.edge ?? 0
  const square = c.caps === 'square'
  return {
    '--switch-on-bg': onBg,
    '--switch-on-knob': onInk,
    '--switch-on-edge': on,
    '--check-bg': onBg,
    '--check-mark': onInk,
    '--control-edge-w': `${edge}px`,
    '--box-edge-w': `${Math.max(1.5, edge)}px`,
    '--control-glow': glow > 0 ? halo(12, 75) : '0 0 transparent',
    '--knob-glow': glow > 0 ? halo(8, 90) : 'none',
    '--gauge-cap': square ? 'butt' : 'round',
    '--bar-radius': square ? '0px' : '999px',
  }
}

/** A texture URL the page may use: only a blob: URL made here from served bytes, never one from a theme. */
export function textureCss(url: string | null | undefined): string | null {
  return url && /^blob:[^\s"'()\\]+$/.test(url) ? `url("${url}")` : null
}

/**
 * The CSS custom properties a theme compiles to. Pure data in, plain values out: no selectors and
 * no CSS text from the theme ever reach the page. Used for <html> (the app theme) and for theme
 * previews. `glass: false` draws glass themes with solid surfaces (reduced transparency).
 * `texture` is the blob: URL of the theme's texture, once fetched (themes/packSync.ts).
 */
export function themeVars(theme: Theme, opts: { glass?: boolean; texture?: string | null } = {}): Record<string, string> {
  const v: Record<string, string> = {}
  const tokens = resolveTokens(theme)
  for (const [k, val] of Object.entries(tokens)) v[`--${k}`] = val
  v['--surface-solid'] = tokens.surface
  v['--selection-soft'] = `color-mix(in oklab, ${tokens.selection} 18%, transparent)`
  // A dashboard headline's marked span (themes/text.ts): the theme's mark token, else accent, as
  // long as it reads on the page (a mark the theme names but we can't measure is trusted, as
  // validateTheme warned); otherwise it takes the headline's own color.
  const markColor = v[`--${theme.text?.mark ?? 'accent'}`]
  const markRatio = markColor ? contrastRatio(markColor, tokens.bg) : null
  v['--title-mark'] = markColor && (markRatio === null ? !!theme.text?.mark : markRatio >= MIN_MARK_CONTRAST) ? markColor : 'inherit'
  v['--radius-s'] = `${theme.radius?.s ?? 8}px`
  v['--radius-m'] = `${theme.radius?.m ?? 16}px`
  v['--radius-l'] = `${theme.radius?.l ?? 26}px`
  Object.assign(v, fontVars(theme))
  v['--glow-k'] = String(theme.effects?.glow ?? 1)
  const glass = theme.glass && opts.glass !== false ? theme.glass : null
  Object.assign(v, edgeLook(theme, theme.effects?.edge ?? 'line', !!glass))
  Object.assign(v, edgeSlotVars(theme, !!glass))
  Object.assign(v, shapeVars(theme))
  const ring = theme.effects?.focusRing ?? 'solid'
  v['--focus-style'] = ring
  // A double line needs room for two strokes and a gap; dots read better a little heavier.
  v['--focus-w'] = ring === 'double' ? '4.5px' : ring === 'dotted' ? '3px' : '2.5px'
  v['--icon-stroke'] = String(theme.effects?.iconStroke ?? 1.75)
  // Heading treatment; dashboard card titles read the same variables (dashboards/theme.ts).
  const h = theme.headings ?? {}
  v['--display-weight'] = String(h.weight ?? 650)
  v['--tracking'] = `${h.tracking ?? 0}em`
  v['--title-transform'] = h.case === 'upper' ? 'uppercase' : 'none'
  v['--title-caps'] = h.case === 'small-caps' ? 'small-caps' : 'normal'
  v['--heading-icon'] = h.icons === false ? 'none' : 'inline-flex'
  v['--heading-bar'] = h.bar === true ? 'block' : 'none'
  v['--heading-rule'] = h.rule === true ? 'block' : 'none'
  // Selected tabs, chips and segments: ink with the page color on it, or the selection color.
  const sel = theme.effects?.selected === 'selection'
  v['--chosen'] = sel ? tokens.selection : tokens.ink
  v['--chosen-ink'] = sel ? tokens['selection-ink'] : tokens.bg
  Object.assign(v, litVars(theme.effects?.lit, tokens))
  // Text weights; the app's CSS reads them instead of fixed numbers.
  v['--weight-body'] = String(theme.weights?.body ?? 400)
  v['--weight-label'] = String(theme.weights?.label ?? 600)
  v['--weight-strong'] = String(theme.weights?.strong ?? 700)
  // Small captions (field labels, a card's kind, section notes): which face, case and spacing.
  const lab = theme.labels ?? {}
  // The mono face when the theme has one (and labels don't pick another), else the body face.
  const mono = v['--font-mono'] !== 'initial'
  const slot = lab.font ?? (mono ? 'mono' : 'body')
  v['--label-font'] = v[slot === 'numbers' ? '--font-num' : slot === 'display' ? '--font-display' : slot === 'mono' && mono ? '--font-mono' : '--font-body']!
  v['--label-transform'] = lab.case === 'upper' ? 'uppercase' : 'none'
  v['--label-caps'] = lab.case === 'small-caps' ? 'small-caps' : 'normal'
  v['--label-tracking'] = `${lab.tracking ?? 0}em`
  Object.assign(v, widgetVars(theme, v))
  Object.assign(v, controlVars(theme.controls, tokens))

  const art = theme.backdrop ? pageArt(theme.backdrop) : null
  v['--page-art'] = art?.image ?? 'none'
  v['--page-art-size'] = art?.size ?? 'auto'
  v['--page-art-position'] = '0 0'
  // A tiled texture lies over the backdrop (or alone over `bg`); cover artwork lies under it,
  // centered. Either way a veil of `bg` sits right over the image.
  const texture = theme.texture ? textureCss(opts.texture) : null
  const cover = theme.texture?.fit === 'cover'
  const textureSize = cover ? 'cover' : `${theme.texture?.size ?? 256}px`
  if (texture) {
    const wash = theme.texture?.veil ? `color-mix(in srgb, ${tokens.bg} ${Math.round(theme.texture.veil * 100)}%, transparent)` : null
    const veil = wash ? `linear-gradient(${wash}, ${wash})` : null
    const image: [string, string, string][] = [...(veil ? [[veil, 'auto', '0 0'] as [string, string, string]] : []), [texture, textureSize, cover ? 'center' : '0 0']]
    const layers: [string, string, string][] = art ? (cover ? [[art.image, art.size, '0 0'], ...image] : [...image, [art.image, art.size, '0 0']]) : image
    v['--page-art'] = layers.map((l) => l[0]).join(', ')
    v['--page-art-size'] = layers.map((l) => l[1]).join(', ')
    v['--page-art-position'] = layers.map((l) => l[2]).join(', ')
  }
  v['--page-texture-size'] = textureSize
  v['--page-texture-position'] = cover ? 'center' : '0 0'

  if (glass) {
    v['--surface'] = `color-mix(in srgb, ${tokens.surface} ${Math.round(glass.opacity * 100)}%, transparent)`
    v['--surface-filter'] = glass.blur > 0 ? `blur(${glass.blur}px) saturate(1.4)` : 'none'
    v['--card-blur'] = `${glass.blur}px`
  } else {
    v['--surface-filter'] = 'none'
    v['--card-blur'] = '0px'
  }

  const tg = theme.effects?.textGlow ?? 0
  v['--text-glow'] = tg > 0 ? `0 0 ${Math.round(tg * 8)}px color-mix(in srgb, ${v['--accent']} ${Math.round(tg * 70)}%, transparent)` : 'none'
  v['--scanlines'] = theme.effects?.scanlines ? '1' : '0'
  Object.assign(v, photoVars(theme.photos, v['--accent'], v['--accent-ink'], texture))
  Object.assign(v, navVars(theme, v))
  return v
}

/**
 * A light that is on, on lit controls (the area card's light chip, toggle and button icons):
 * `--lit` fills it and `--lit-ink` draws on it. `fill` is `state-light` with dark ink; `tint` is
 * `state-light` faintly over `surface-2`, with the light color as ink, moved toward the theme's
 * ink in small steps until it reaches 4.5:1 there.
 */
export function litVars(style: LitStyle | undefined, tokens: Record<string, string>): Record<string, string> {
  const light = tokens['state-light']!
  if (style !== 'tint') return { '--lit': light, '--lit-ink': '#1b1405' }
  const bg = mix(light, tokens['surface-2']!, 0.2)
  const ok = (c: string) => (contrastRatio(c, bg) ?? 0) >= 4.5
  let ink = ok(light) ? light : null
  for (let i = 1; !ink && i <= 10; i++) {
    const c = mixOver(tokens.ink!, light, i / 10)
    if (c && ok(c)) ink = c
  }
  return { '--lit': bg, '--lit-ink': ink ?? readableInk(bg) }
}

/** `a` this much over `b`: a hex color when both can be evaluated, else the same mix in CSS. */
function mix(a: string, b: string, amount: number): string {
  return mixOver(a, b, amount) ?? `color-mix(in srgb, ${a} ${Math.round(amount * 100)}%, ${b})`
}

/**
 * How area cards draw a photo (`photos`; dashboards/cards/AreaCard.vue reads these). Every value
 * is plain (numbers, lengths, keywords, colors), never a var(): the card mixes them with its own
 * scope's colors, padding and corners, so a dashboard theme's cards still frame the photo right.
 * `--photo-cover` is 1 for a photo behind the text and 0 for a band; `--photo-inset` and
 * `--photo-arch` are 1 for those frames.
 */
export function photoVars(photos: Theme['photos'], accent = '#000000', accentInk = '#ffffff', texture: string | null = null): Record<string, string> {
  const p = photos ?? {}
  const layout = p.layout ?? 'cover'
  const cover = layout === 'cover'
  const frame = p.frame ?? 'flush'
  const shade = p.shade ?? DEFAULT_PHOTO_SHADE
  // A tint whose text doesn't read on it (a dashboard palette's accent) falls back to the black shade.
  const tinted =
    p.overlay === 'tint' &&
    photoNavPairs({ photos: p, tokens: { accent, 'accent-ink': accentInk } }).every(([, , ink, under]) => (contrastRatio(ink, under) ?? 0) >= 4.5)
  const badge = layout === 'top' && p.reading === 'badge'
  const badgeBare = badge && (p.fallback ?? 'none') !== 'none'
  return {
    '--photo-display': layout === 'hidden' ? 'none' : 'block',
    '--photo-cover': cover ? '1' : '0',
    '--photo-position': cover ? 'absolute' : 'relative',
    '--photo-h': cover ? '100%' : `${p.height ?? 132}px`,
    '--photo-inset': !cover && frame !== 'flush' ? '1' : '0',
    '--photo-arch': !cover && frame === 'arch' ? '1' : '0',
    '--photo-shade': String(shade),
    '--photo-overlay-color': tinted ? accent : '#000000',
    '--photo-ink': tinted ? accentInk : '#ffffff',
    '--photo-fallback-display': !cover && layout !== 'hidden' && (p.fallback ?? 'none') !== 'none' ? 'grid' : 'none',
    // The texture band is the page's texture on the raised surface; without one it's tinted.
    '--photo-fallback-tint': p.fallback === 'texture' && texture ? '0' : '1',
    '--photo-fallback-image': p.fallback === 'texture' && texture ? texture : 'none',
    // The temperature as a badge on the band, for cards with a photo and for those showing a
    // fallback; the line under the name then counts devices instead.
    '--photo-badge': badge ? 'inline-flex' : 'none',
    '--photo-line': badge ? 'none' : 'inline',
    '--photo-badge-bare': badgeBare ? 'inline-flex' : 'none',
    '--photo-line-bare': badgeBare ? 'none' : 'inline',
  }
}

/**
 * The nav rail's and phone menu's colors (`nav`), always emitted so they can read them without a
 * fallback. A theme without `nav` gets its page colors, which is how both always looked.
 * `--nav-block-1` to `--nav-block-6` fill an `elbow` frame's links in turn (`nav.blocks` repeated,
 * or the nav background); the frame itself is `data-nav-frame` on the root (applyTheme).
 */
export function navVars(theme: Theme, v: Record<string, string>): Record<string, string> {
  const n = theme.nav
  const blocks = n?.blocks?.length ? n.blocks : [n?.bg ?? v['--surface']!]
  const out: Record<string, string> = {}
  for (let i = 0; i < MAX_NAV_BLOCKS; i++) out[`--nav-block-${i + 1}`] = blocks[i % blocks.length]!
  return { ...colorNavVars(n, v), ...out }
}

function colorNavVars(n: Theme['nav'], v: Record<string, string>): Record<string, string> {
  if (!n) {
    return {
      '--nav-bg': `color-mix(in oklab, ${v['--bg']} 70%, ${v['--surface']})`,
      '--nav-menu-bg': v['--bg']!,
      '--nav-surface': v['--surface']!,
      '--nav-ink': v['--ink']!,
      '--nav-ink-muted': v['--ink-muted']!,
      '--nav-hover': v['--surface-2']!,
      '--nav-line': v['--line']!,
      '--nav-selection': v['--selection']!,
      '--nav-selection-soft': v['--selection-soft']!,
      '--nav-focus': v['--focus']!,
    }
  }
  return {
    '--nav-bg': n.bg,
    '--nav-menu-bg': n.bg,
    '--nav-surface': mix(n.ink, n.bg, NAV_SELECTION * 0.6),
    '--nav-ink': n.ink,
    '--nav-ink-muted': mix(n.ink, n.bg, NAV_MUTED),
    '--nav-hover': mix(n.ink, n.bg, NAV_SELECTION * 0.6),
    '--nav-line': mix(n.ink, n.bg, 0.16),
    '--nav-selection': n.selectedInk ?? n.ink,
    '--nav-selection-soft': n.selected ?? mix(n.ink, n.bg, NAV_SELECTION),
    '--nav-focus': n.ink,
  }
}

/** Whether this device asks for less see-through UI (glass themes draw solid surfaces then). */
function prefersSolid(): boolean {
  return typeof matchMedia === 'function' && matchMedia('(prefers-reduced-transparency: reduce)').matches
}

/** Write a theme's tokens to CSS custom properties on <html>. */
export function applyTheme(theme: Theme, root: HTMLElement = document.documentElement, texture: string | null = null) {
  const s = root.style
  for (const [k, val] of Object.entries(themeVars(theme, { glass: !prefersSolid(), texture }))) s.setProperty(k, val)
  s.setProperty('color-scheme', theme.scheme)
  root.dataset.scheme = theme.scheme
  root.dataset.theme = theme.id
  root.dataset.navFrame = theme.nav?.frame ?? 'none'
  const meta = document.querySelector('meta[name="theme-color"]')
  meta?.setAttribute('content', theme.tokens.bg)
}
