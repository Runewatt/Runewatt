import { describe, expect, it } from 'vitest'
import { fitWidth, kindOf, minCols } from './fit'

describe('card widths in a narrower section', () => {
  it('keeps what was laid out when the section is as wide as it was laid out for', () => {
    expect(fitWidth(2, 6, 6, 'tile')).toBe(2)
    expect(fitWidth(4, 6, 6, 'media')).toBe(4)
    expect(fitWidth(8, 6, 6, 'tile')).toBe(6)
  })

  it('keeps a row of tiles even: each tile its share, rounded to a width that divides the row', () => {
    // A section beside another: three columns of six.
    expect(fitWidth(2, 6, 3, 'tile')).toBe(1) // three to a row, as laid out
    expect(fitWidth(3, 6, 3, 'tile')).toBe(1) // two to a row would leave a gap; three fit
    expect(fitWidth(6, 6, 3, 'button-row')).toBe(3)
    // A tablet: four of six.
    expect(fitWidth(2, 6, 4, 'tile')).toBe(1)
    expect(fitWidth(3, 6, 4, 'tile')).toBe(2)
    // A phone: two.
    expect(fitWidth(2, 6, 2, 'tile')).toBe(1)
    expect(fitWidth(1, 3, 2, 'image')).toBe(1)
  })

  it('never makes a card narrower than it reads well at', () => {
    expect(fitWidth(4, 6, 2, 'media')).toBe(2)
    expect(fitWidth(2, 6, 2, 'weather')).toBe(2)
    expect(fitWidth(4, 6, 3, 'climate')).toBe(3)
    expect(fitWidth(4, 6, 4, 'media')).toBe(2)
    expect(minCols('media', 1)).toBe(1)
  })

  it('sizes a tile by what its entity is', () => {
    expect(kindOf('tile', 'media_player.den')).toBe('media')
    expect(kindOf('tile', 'climate.upstairs')).toBe('climate')
    expect(kindOf('tile', 'cover.kitchen')).toBe('tile')
    expect(kindOf('chart')).toBe('chart')
  })
})
