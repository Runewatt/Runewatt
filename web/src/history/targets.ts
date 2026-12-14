// What the History and Logbook pages' pickers offer: areas, devices and entities matching what's
// typed, best first.
import { fuzzyScore } from '@/utils/fuzzy'

export type TargetKind = 'area' | 'device' | 'entity'
export interface Target {
  kind: TargetKind
  id: string
  label: string
  /** Where it is or what it is, shown after the name. */
  hint?: string
}

/** Matches for `query` among `all`, best first, at most `max`. An empty query offers areas, then devices. */
export function matches(query: string, all: Target[], chosen: (t: Target) => boolean, max = 30): Target[] {
  const q = query.trim()
  const open = all.filter((t) => !chosen(t))
  if (!q) return open.filter((t) => t.kind !== 'entity').slice(0, max)
  const order: Record<TargetKind, number> = { area: 2, device: 1, entity: 0 }
  return open
    .map((t) => ({ t, s: Math.max(fuzzyScore(q, t.label), fuzzyScore(q, t.id) * 0.9) }))
    .filter((x) => x.s > 0)
    .sort((a, b) => b.s - a.s || order[b.t.kind] - order[a.t.kind] || a.t.label.localeCompare(b.t.label))
    .slice(0, max)
    .map((x) => x.t)
}
