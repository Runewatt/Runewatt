import { describe, expect, it } from 'vitest'
import { readFileSync } from 'node:fs'
import { ROUTE_TITLES, routeTitle } from './routeTitle'

const source = readFileSync('src/router.ts', 'utf8')
const titles = [...source.matchAll(/title: '([^']+)'/g)].map((m) => m[1]!)

describe('route titles', () => {
  it('has a translation for every route', () => {
    expect(titles.length).toBeGreaterThan(20)
    expect(titles.filter((title) => !(title in ROUTE_TITLES))).toEqual([])
  })

  it('reads the same as written in English', () => {
    for (const title of titles) expect(routeTitle({ title })).toBe(title)
    expect(routeTitle({})).toBe('')
  })
})
