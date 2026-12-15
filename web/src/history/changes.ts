// The changes of state in a history series, for the cards that list what happened. It follows
// the server's logbook (crates/runewatt-server/src/logbook.rs): a restart, where something is gone
// for a few minutes and comes back as it was, isn't a change; a real outage still is.

export interface Point {
  t: number
  v: string
}

export interface Change {
  id: string
  t: number
  s: string
}

/** How long something may be gone and still count as a restart rather than an outage. */
export const BLIP_MS = 5 * 60_000

export const gone = (s: string) => s === 'unavailable' || s === 'unknown'

/** The changes in `pts`, oldest first. The first point is where the window starts, not a change. */
export function changesIn(id: string, pts: Point[]): Change[] {
  const out: Change[] = []
  let i = 1
  while (i < pts.length) {
    const before = pts[i - 1]!.v
    const p = pts[i]!
    if (p.v === before) {
      i++
      continue
    }
    if (gone(p.v) && !gone(before)) {
      let j = i
      while (j < pts.length && gone(pts[j]!.v)) j++
      const back = pts[j]
      if (back && back.v === before && back.t - p.t <= BLIP_MS) {
        i = j + 1
        continue
      }
    }
    out.push({ id, t: p.t, s: p.v })
    i++
  }
  return out
}
