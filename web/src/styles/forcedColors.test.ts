import { describe, expect, it } from 'vitest'
import { readFileSync } from 'node:fs'
import main from '../main.ts?raw'

// Vitest hands stylesheets over empty, so read this one from disk (tests run from web/).
const css = readFileSync('src/styles/forced-colors.css', 'utf8')

// jsdom can't turn on a contrast theme, so these check the stylesheet is there and covers what the app draws.
describe('forced colors (contrast themes)', () => {
  it('is loaded with the app', () => {
    expect(main).toMatch(/import '\.\/styles\/forced-colors\.css'/)
    expect(css).toMatch(/@media \(forced-colors: active\)/)
  })

  it('shows focus, the current choice, switches and sliders in system colors', () => {
    for (const rule of [
      /:focus-visible \{\s*outline: 2px solid Highlight !important/,
      /\[role='tab'\]\[aria-selected='true'\]/,
      /\[role='radio'\]\[aria-checked='true'\]/,
      /\[aria-current='page'\]/,
      /input\[role='switch'\]:checked \+ \.track/,
      /\[role='switch'\]\[aria-checked='true'\]:not\(input\)/,
      /\.range::-webkit-slider-runnable-track/,
    ]) expect(css).toMatch(rule)
    // Only system colors: a theme's own colors would ignore the person's contrast theme.
    const block = css.slice(css.indexOf('@media (forced-colors: active)'))
    expect(block).not.toMatch(/var\(--(?!pct)/)
    expect(block).not.toMatch(/#[0-9a-f]{3,8}\b/i)
  })

  const files = import.meta.glob(['../**/*.vue', '!../dev/**'], { eager: true, query: '?raw', import: 'default' }) as Record<string, string>

  it('every switch is one the stylesheet draws', () => {
    // A checkbox switch is drawn by the track after it; a button switch by its own edge and the knob inside it.
    const odd: string[] = []
    for (const [path, src] of Object.entries(files)) {
      for (const m of src.matchAll(/<input\b[^>]*role="switch"[^>]*\/?>\s*(<[^>]*>)?/g)) {
        if (!/^<span class="track"/.test(m[1] ?? '')) odd.push(`${path}:${src.slice(0, m.index).split('\n').length}`)
      }
    }
    expect(Object.keys(files).length).toBeGreaterThan(100)
    expect(odd).toEqual([])
  })
})
