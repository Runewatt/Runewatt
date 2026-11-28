import { describe, expect, it } from 'vitest'
import { formatCoordinates, parseCoordinates } from './coordinates'
import examples from './coordinates-examples.json'

describe('coordinates', () => {
  // The same examples the server's reader checks (crates/runewatt-server/src/coordinates.rs).
  it.each(examples.map((e) => [e.paste, e.reads] as const))('reads %j', (paste, reads) => {
    expect(parseCoordinates(paste)).toEqual(reads)
  })

  it('reads back what it shows', () => {
    for (const [lat, lon] of [[52.3731339, 4.8903147], [-33.8688, 151.2093], [0, -0.5], [90, -180]] as const)
      expect(parseCoordinates(formatCoordinates(lat, lon))).toEqual([lat, lon])
  })
})
