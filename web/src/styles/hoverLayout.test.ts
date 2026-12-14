// Pointing at something never moves anything: a hover state changes colors, shadows, outlines,
// filters or transforms, never the size or place of a box, so the page beside it holds still in
// every theme. (Themes can't add style rules; their variables only ever reach these rules.)
import { readdirSync, readFileSync } from 'node:fs'
import { join } from 'node:path'
import { describe, expect, it } from 'vitest'

const vue = import.meta.glob('../**/*.vue', { eager: true, query: '?raw', import: 'default' }) as Record<string, string>

/** Style sheets load empty in tests, so they're read from disk. */
function cssFiles(dir: string): [string, string][] {
  return readdirSync(dir, { withFileTypes: true }).flatMap((e): [string, string][] => {
    const p = join(dir, e.name)
    if (e.isDirectory()) return cssFiles(p)
    return e.name.endsWith('.css') ? [[p, readFileSync(p, 'utf8')]] : []
  })
}

const sheets: [string, string][] = [
  ...Object.entries(vue).flatMap(([p, src]): [string, string][] => [...src.matchAll(/<style[^>]*>([\s\S]*?)<\/style>/g)].map((m) => [p, m[1]!])),
  ...cssFiles('src'),
]

/** Properties that change a box's size or place, or the size of its text. */
const LAYOUT = new RegExp(
  '^(' +
    [
      'border', 'border-(top|right|bottom|left|block|inline)(-(start|end))?', 'border(-(top|right|bottom|left|block|inline)(-(start|end))?)?-width', 'border-style',
      'padding(-.+)?', 'margin(-.+)?', 'width', 'height', '(min|max)-(width|height)', '(min-|max-)?(inline|block)-size',
      'inset(-.+)?', 'top', 'right', 'bottom', 'left', 'position', 'display', 'float', 'box-sizing',
      'font', 'font-(size|weight|family|stretch|style|variation-settings)', 'letter-spacing', 'word-spacing', 'line-height', 'text-transform', 'white-space',
      'gap', 'row-gap', 'column-gap', 'flex(-.+)?', 'grid(-.+)?', 'order', 'zoom', 'aspect-ratio', 'scrollbar-width', 'scrollbar-gutter', 'overflow(-[xy])?',
    ].join('|') +
    ')$',
)

/** Every rule that applies while something is pointed at, with what it sets. */
function hoverRules(css: string): { selector: string; props: string[] }[] {
  const out: { selector: string; props: string[] }[] = []
  const flat = css.replace(/\/\*[\s\S]*?\*\//g, '')
  for (const m of flat.matchAll(/([^{};]*)\{([^{}]*)\}/g)) {
    const selector = m[1]!.trim().replace(/\s+/g, ' ')
    if (!/:hover\b/.test(selector) || selector.startsWith('@')) continue
    const props = m[2]!.split(';').map((d) => d.split(':')[0]!.trim().toLowerCase()).filter(Boolean)
    out.push({ selector, props })
  }
  return out
}

describe('hover states', () => {
  it('are found in the app’s styles', () => {
    const all = sheets.flatMap(([, css]) => hoverRules(css))
    expect(all.length).toBeGreaterThan(80)
    expect(all.some((r) => r.selector.includes('.nav-item:hover'))).toBe(true)
    expect(all.some((r) => r.selector.includes('.link:hover'))).toBe(true)
  })

  it('never change the size or place of anything', () => {
    const moving = sheets.flatMap(([file, css]) =>
      hoverRules(css).flatMap(({ selector, props }) => {
        const bad = props.filter((p) => LAYOUT.test(p))
        return bad.length ? [`${file}: ${selector} { ${bad.join(', ')} }`] : []
      }),
    )
    expect(moving).toEqual([])
  })

  it('catch a hover that would move things', () => {
    const rules = hoverRules('.a { color: red } .nav-item:hover { font-weight: 700; background: blue } @media (hover: hover) { .b:hover { padding-left: 2px } }')
    expect(rules.map((r) => [r.selector, r.props.filter((p) => LAYOUT.test(p))])).toEqual([
      ['.nav-item:hover', ['font-weight']],
      ['.b:hover', ['padding-left']],
    ])
  })
})
