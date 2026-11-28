import { readableInk, resolveTokens, type FontChoice, type Theme } from './schema'

export const FONT_STACKS: Record<FontChoice, string> = {
  bricolage: "'Bricolage Grotesque Variable', 'Bricolage Grotesque', ui-sans-serif, system-ui, sans-serif",
  hyperlegible: "'Atkinson Hyperlegible', ui-sans-serif, system-ui, sans-serif",
  system: "ui-sans-serif, system-ui, -apple-system, 'Segoe UI', Roboto, sans-serif",
  serif: "ui-serif, 'Iowan Old Style', 'Palatino Linotype', Georgia, serif",
}

/** Shadow stacks for elevation 0 (flat), 1 (soft) and 2 (lifted), tinted by the theme's shadow colour. */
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

/**
 * The CSS custom properties a theme compiles to. Pure data in, plain values out: no selectors and
 * no CSS text from the theme ever reach the page. Used for <html> (the app theme) and, later, for
 * per-dashboard scopes.
 */
export function themeVars(theme: Theme, accentOverride?: string | null): Record<string, string> {
  const v: Record<string, string> = {}
  for (const [k, val] of Object.entries(resolveTokens(theme))) v[`--${k}`] = val
  if (accentOverride) {
    v['--accent'] = accentOverride
    v['--accent-ink'] = readableInk(accentOverride)
    if (theme.tokens.on === theme.tokens.accent) v['--on'] = accentOverride
    if ((theme.tokens.focus ?? theme.tokens.accent) === theme.tokens.accent) v['--focus'] = accentOverride
  }
  v['--radius-s'] = `${theme.radius?.s ?? 8}px`
  v['--radius-m'] = `${theme.radius?.m ?? 16}px`
  v['--radius-l'] = `${theme.radius?.l ?? 26}px`
  v['--font-display'] = FONT_STACKS[theme.font?.display ?? 'bricolage']
  v['--font-body'] = FONT_STACKS[theme.font?.body ?? 'hyperlegible']
  v['--glow-k'] = String(theme.effects?.glow ?? 1)
  v['--outline-w'] = theme.effects?.outline ? '1.5px' : '0px'
  Object.assign(v, elevationVars(theme.effects?.elevation ?? 1, theme.scheme === 'dark'))
  return v
}

/** Write a theme's tokens to CSS custom properties on <html>. */
export function applyTheme(theme: Theme, accentOverride?: string | null, root: HTMLElement = document.documentElement) {
  const s = root.style
  for (const [k, val] of Object.entries(themeVars(theme, accentOverride))) s.setProperty(k, val)
  s.setProperty('color-scheme', theme.scheme)
  root.dataset.scheme = theme.scheme
  root.dataset.theme = theme.id
  const meta = document.querySelector('meta[name="theme-color"]')
  meta?.setAttribute('content', theme.tokens.bg)
}
