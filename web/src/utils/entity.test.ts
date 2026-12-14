import { describe, expect, it } from 'vitest'
import { tileCode } from './entity'

describe('tileCode', () => {
  it('is the domain letter and two digits that stay put', () => {
    expect(tileCode('light.ceiling')).toBe('L-05')
    expect(tileCode('light.ceiling')).toBe(tileCode('light.ceiling'))
    expect(tileCode('climate.living_room')).toMatch(/^C-\d\d$/)
  })
  it('copes with an id without a domain', () => {
    expect(tileCode('ceiling')).toMatch(/^X-\d\d$/)
    expect(tileCode('.x')).toMatch(/^X-\d\d$/)
  })
})
