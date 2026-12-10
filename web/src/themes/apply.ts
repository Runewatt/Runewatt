import { contrastRatio, mixOver, readableInk, resolveTokens, type FontChoice, type Theme } from './schema'

export const FONT_STACKS: Record<FontChoice, string> = {
  bricolage: "'Bricolage Grotesque Variable', 'Bricolage Grotesque', ui-sans-serif, system-ui, sans-serif",
  hyperlegible: "'Atkinson Hyperlegible', ui-sans-serif, system-ui, sans-serif",
  system: "ui-sans-serif, system-ui, -apple-system, 'Segoe UI', Roboto, sans-serif",
  serif: "ui-serif, 'Iowan Old Style', 'Palatino Linotype', Georgia, serif",
  mono: "ui-monospace, 'Cascadia Code', 'SF Mono', Menlo, Consolas, 'Liberation Mono', monospace",
  rounded: "ui-rounded, 'SF Pro Rounded', Nunito, 'Varela Round', Quicksand, ui-sans-serif, system-ui, sans-serif",
  comic: "'Comic Sans MS', 'Comic Neue', 'Chalkboard SE', 'Comic Sans', cursive",
}

/** Shadow stacks for elevation 0 (flat), 1 (soft) and 2 (lifted), tinted by the theme's shadow color. */
function elevationVars(level: number, dark: boolean): Record<string, string> {
  const k = Math.max(0, Math.min(2, level))
  const a = (n: number) => `${Math.round(n * (dark ? 1.6 : 1) * 100) / 100}`
  const mix = (pct: number) => `color-mix(in oklab, var(--shadow) ${Math.min(90, Math.round(pct * (dark ? 1.6 : 1)))}%, transparent)`
  if (k === 0) return { '--elev-1': 'none', '--elev-2': 'none', '--elev-k': '0' }
  return {
    '--elev-1': `0 1px 2px ${mix(6 * k)}, 0 ${2 * k}px ${8 * k}px ${mix(5 * k)}`,
    '--elev-2': `0 2px 4px ${mix(8 * k)}, 0 ${10 * k}px ${28 * k}px ${mix(10 * k)}`,
    '--elev-k': a(k / 2),
  }
}

/** Default spacing, in px, of each repeating backdrop. */
const PATTERN_SIZE = { grid: 32, dots: 22, stripes: 24, checker: 32, stars: 140, sunset: 48, mesh: 0 } as const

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
  }
  return { image: layers.map((l) => l[0]).join(', '), size: layers.map((l) => l[1]).join(', ') }
}

/** Card edges and shadows for a border style. */
function borderVars(theme: Theme): Record<string, string> {
  const style = theme.effects?.border ?? (theme.effects?.outline ? 'line' : null)
  if (style === 'bevel') return { '--outline-w': '2px', '--outline': '3px outset var(--line)' }
  if (style === 'brutal') {
    return { '--outline-w': '2.5px', '--outline': '2.5px solid var(--line)', '--elev-1': '4px 4px 0 var(--line)', '--elev-2': '7px 7px 0 var(--line)' }
  }
  if (style === 'line') return { '--outline-w': '1.5px', '--outline': '1.5px solid var(--line)' }
  return { '--outline-w': '0px', '--outline': '0px solid var(--line)' }
}

/**
 * A picked accent, readable on this theme: it's text too (links, category names, the Signed
 * badge), so one that doesn't reach 4.5:1 on the surfaces is moved toward the theme's ink in
 * small steps, keeping its hue. The same cobalt reads as itself on a light theme and as a
 * lighter cobalt on a dark one.
 */
export function readableAccent(accent: string, tokens: { bg: string; surface: string; ink: string }): string {
  const ok = (c: string) => Math.min(contrastRatio(c, tokens.surface) ?? 21, contrastRatio(c, tokens.bg) ?? 21) >= 4.5
  if (ok(accent)) return accent
  for (let i = 1; i <= 10; i++) {
    const c = mixOver(tokens.ink, accent, i / 10)
    if (!c) break
    if (ok(c)) return c
  }
  return tokens.ink
}

/**
 * The CSS custom properties a theme compiles to. Pure data in, plain values out: no selectors and
 * no CSS text from the theme ever reach the page. Used for <html> (the app theme) and for theme
 * previews. `glass: false` draws glass themes with solid surfaces (reduced transparency).
 */
export function themeVars(theme: Theme, accentOverride?: string | null, opts: { glass?: boolean } = {}): Record<string, string> {
  const v: Record<string, string> = {}
  const tokens = resolveTokens(theme)
  for (const [k, val] of Object.entries(tokens)) v[`--${k}`] = val
  v['--surface-solid'] = tokens.surface
  v['--selection-soft'] = `color-mix(in oklab, ${tokens.selection} 18%, transparent)`
  if (accentOverride) {
    const accent = readableAccent(accentOverride, tokens)
    v['--accent'] = accent
    v['--accent-ink'] = readableInk(accent)
    if (theme.tokens.on === theme.tokens.accent) v['--on'] = accent
    if ((theme.tokens.focus ?? theme.tokens.accent) === theme.tokens.accent) v['--focus'] = accent
  }
  v['--radius-s'] = `${theme.radius?.s ?? 8}px`
  v['--radius-m'] = `${theme.radius?.m ?? 16}px`
  v['--radius-l'] = `${theme.radius?.l ?? 26}px`
  v['--font-display'] = FONT_STACKS[theme.font?.display ?? 'bricolage']
  v['--font-body'] = FONT_STACKS[theme.font?.body ?? 'hyperlegible']
  v['--glow-k'] = String(theme.effects?.glow ?? 1)
  Object.assign(v, elevationVars(theme.effects?.elevation ?? 1, theme.scheme === 'dark'))
  Object.assign(v, borderVars(theme))

  const art = theme.backdrop ? pageArt(theme.backdrop) : null
  v['--page-art'] = art?.image ?? 'none'
  v['--page-art-size'] = art?.size ?? 'auto'

  const glass = theme.glass && opts.glass !== false ? theme.glass : null
  if (glass) {
    v['--surface'] = `color-mix(in srgb, ${tokens.surface} ${Math.round(glass.opacity * 100)}%, transparent)`
    v['--surface-filter'] = glass.blur > 0 ? `blur(${glass.blur}px) saturate(1.4)` : 'none'
    v['--card-blur'] = `${glass.blur}px`
    // Light catching the inside edge gives the translucent surface a visible boundary.
    for (const elevation of ['--elev-1', '--elev-2']) {
      const shadow = v[elevation]
      const edge = 'inset 0 0 0 1px color-mix(in srgb, var(--ink) 16%, transparent)'
      v[elevation] = shadow && shadow !== 'none' ? `${edge}, ${shadow}` : edge
    }
  } else {
    v['--surface-filter'] = 'none'
    v['--card-blur'] = '0px'
  }

  const tg = theme.effects?.textGlow ?? 0
  v['--text-glow'] = tg > 0 ? `0 0 ${Math.round(tg * 8)}px color-mix(in srgb, ${v['--accent']} ${Math.round(tg * 70)}%, transparent)` : 'none'
  v['--scanlines'] = theme.effects?.scanlines ? '1' : '0'
  return v
}

/** Whether this device asks for less see-through UI (glass themes draw solid surfaces then). */
function prefersSolid(): boolean {
  return typeof matchMedia === 'function' && matchMedia('(prefers-reduced-transparency: reduce)').matches
}

/** Write a theme's tokens to CSS custom properties on <html>. */
export function applyTheme(theme: Theme, accentOverride?: string | null, root: HTMLElement = document.documentElement) {
  const s = root.style
  for (const [k, val] of Object.entries(themeVars(theme, accentOverride, { glass: !prefersSolid() }))) s.setProperty(k, val)
  s.setProperty('color-scheme', theme.scheme)
  root.dataset.scheme = theme.scheme
  root.dataset.theme = theme.id
  const meta = document.querySelector('meta[name="theme-color"]')
  meta?.setAttribute('content', theme.tokens.bg)
}
