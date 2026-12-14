// Reading history for many entities at once: raw states in batches of 100 (one request each, in
// parallel), and for numeric entities whose raw history doesn't reach back far enough, one batched
// request for hourly long-term statistics (mean, min, max) to stand in for the rest.
import type { StatePoint, StatRow, Range } from './model'
import { reachesStart } from './model'

/** What `history/history_during_period` and `recorder/statistics_during_period` need from a connection. */
export interface Sender {
  sendMessagePromise<T>(msg: Record<string, unknown>): Promise<T>
}

/** The most ids one history request takes (the server's limit). */
export const HISTORY_BATCH = 100
/** The most ids one statistics request takes (the server's limit). */
export const STATS_BATCH = 500

const chunks = <T>(xs: T[], n: number): T[][] => {
  const out: T[][] = []
  for (let i = 0; i < xs.length; i += n) out.push(xs.slice(i, i + n))
  return out
}

/** Raw states for `ids` over `r`, each beginning with the state held at its start (when known). */
export async function loadHistory(c: Sender, ids: string[], r: Range): Promise<Map<string, StatePoint[]>> {
  const out = new Map<string, StatePoint[]>()
  const parts = await Promise.all(
    chunks(ids, HISTORY_BATCH).map((batch) =>
      c
        .sendMessagePromise<Record<string, { s: string; lu: number }[]>>({
          type: 'history/history_during_period',
          start_time: new Date(r.start).toISOString(),
          end_time: new Date(r.end).toISOString(),
          entity_ids: batch,
          minimal_response: true,
          no_attributes: true,
          significant_changes_only: false,
        })
        .catch(() => ({}) as Record<string, { s: string; lu: number }[]>),
    ),
  )
  for (const part of parts) for (const [id, pts] of Object.entries(part)) out.set(id, pts.map((p) => ({ t: p.lu * 1000, v: p.s })))
  return out
}

/** Hourly mean, min and max for `ids` over `r`. Ids without statistics are left out. */
export async function loadStats(c: Sender, ids: string[], r: Range): Promise<Map<string, StatRow[]>> {
  const out = new Map<string, StatRow[]>()
  const parts = await Promise.all(
    chunks(ids, STATS_BATCH).map((batch) =>
      c
        .sendMessagePromise<Record<string, StatRow[]>>({
          type: 'recorder/statistics_during_period',
          start_time: new Date(r.start).toISOString(),
          end_time: new Date(r.end).toISOString(),
          statistic_ids: batch,
          period: 'hour',
          types: ['mean', 'min', 'max'],
        })
        .catch(() => ({}) as Record<string, StatRow[]>),
    ),
  )
  for (const part of parts) for (const [id, rows] of Object.entries(part)) if (rows.length) out.set(id, rows)
  return out
}

export interface Loaded {
  raw: Map<string, StatePoint[]>
  stats: Map<string, StatRow[]>
}

/**
 * Raw history for every id, then statistics for those `numeric` ones whose raw history starts
 * after the window does. Two round trips at most, however many entities.
 */
export async function load(c: Sender, ids: string[], numeric: (id: string, pts: StatePoint[]) => boolean, r: Range): Promise<Loaded> {
  if (!ids.length) return { raw: new Map(), stats: new Map() }
  const raw = await loadHistory(c, ids, r)
  const short = ids.filter((id) => {
    const pts = raw.get(id) ?? []
    return numeric(id, pts) && !reachesStart(pts, r)
  })
  const stats = short.length ? await loadStats(c, short, r) : new Map<string, StatRow[]>()
  return { raw, stats }
}
