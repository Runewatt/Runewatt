import { describe, expect, it } from 'vitest'
import { BLIP_MS, changesIn } from './changes'

const at = (min: number) => min * 60_000
const series = (...pts: [number, string][]) => pts.map(([m, v]) => ({ t: at(m), v }))

describe('changesIn', () => {
  it('lists changes of state, not the window start or repeats', () => {
    expect(changesIn('x', series([0, 'off'], [5, 'on'], [6, 'on'], [9, 'off']))).toEqual([
      { id: 'x', t: at(5), s: 'on' },
      { id: 'x', t: at(9), s: 'off' },
    ])
  })

  it('leaves out a restart but keeps a real outage and a return in another state', () => {
    // Gone for under a minute, through unavailable and unknown, and back as before.
    expect(changesIn('x', series([0, 'off'], [10, 'unavailable'], [10.2, 'unknown'], [10.5, 'off']))).toEqual([])
    // Gone longer than a restart takes.
    expect(changesIn('x', series([0, 'off'], [10, 'unavailable'], [10 + BLIP_MS / 60_000 + 1, 'off'])).map((c) => c.s)).toEqual(['unavailable', 'off'])
    // Back, but not as it was.
    expect(changesIn('x', series([0, 'off'], [10, 'unavailable'], [10.5, 'on'])).map((c) => c.s)).toEqual(['unavailable', 'on'])
    // Still gone at the end of the window.
    expect(changesIn('x', series([0, 'off'], [10, 'unavailable'])).map((c) => c.s)).toEqual(['unavailable'])
  })
})
