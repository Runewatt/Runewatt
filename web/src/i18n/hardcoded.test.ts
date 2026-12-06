import { describe, expect, it } from 'vitest'

// Every template, as text: what a screen reader announces has to come from t() like everything else.
const sources = import.meta.glob(['../**/*.vue', '!../dev/**'], { eager: true, query: '?raw', import: 'default' }) as Record<string, string>

const ATTRS = 'aria-label|aria-description|aria-roledescription|aria-valuetext|aria-placeholder|title|alt|placeholder'
// Names that read the same in every language, and example values for a field.
const SAME_EVERYWHERE = new Set(['Zigbee', 'Z-Wave', 'Esc', 'JSON', 'CPU', 'WebSocket', 'Runewatt'])
const words = (s: string) => /[A-Za-z]{2,}\s+[A-Za-z]{2,}/.test(s) || /^[A-Z][a-z]{2,}/.test(s)
const literal = (s: string) => !SAME_EVERYWHERE.has(s.trim()) && words(s)

function findings(files: Record<string, string>): string[] {
  const out: string[] = []
  for (const [file, src] of Object.entries(files)) {
    const tpl = src.match(/<template>([\s\S]*)<\/template>/)?.[1]
    if (!tpl) continue
    const line = (i: number) => tpl.slice(0, i).split('\n').length
    for (const m of tpl.matchAll(new RegExp(`(?<![:\w-])(${ATTRS})="([^"]*)"`, 'g'))) {
      if (literal(m[2]!)) out.push(`${file}:${line(m.index)} ${m[0]}`)
    }
    // A bound one that builds English around a value: :aria-label="`${name} target`".
    for (const m of tpl.matchAll(new RegExp(`:(${ATTRS})="([^"]*)"`, 'g'))) {
      const expr = m[2]!
      if (/\b(t|tr)\(/.test(expr)) continue
      const strings = [...expr.matchAll(/'([^']*)'|`([^`]*)`/g)].map((s) => (s[1] ?? s[2]!).replace(/\$\{[^}]*\}/g, ' '))
      if (strings.some(literal)) out.push(`${file}:${line(m.index)} ${m[0]}`)
    }
  }
  return out
}

describe('accessible names', () => {
  it('are never English written into a template', () => {
    expect(Object.keys(sources).length).toBeGreaterThan(100)
    expect(findings(sources)).toEqual([])
  })

  it('catches the ways English slips in', () => {
    const bad = `<template>
  <button aria-label="Close logs" />
  <input placeholder="Search icons" />
  <g :aria-label="\`\${name} target temperature\`" />
  <b :aria-label="on ? 'Hide token' : 'Reveal token'" />
  <ok :aria-label="t('dr.close')" placeholder="light.porch" aria-label="Zigbee" title="ghcr.io" />
</template>`
    expect(findings({ 'Bad.vue': bad }).map((f) => f.split(' ')[0])).toEqual(['Bad.vue:2', 'Bad.vue:3', 'Bad.vue:4', 'Bad.vue:5'])
  })
})
