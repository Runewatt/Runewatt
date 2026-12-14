// The server's own log (Settings › Logs): records as `runewatt/logs` sends them.

export type LogLevel = 'info' | 'warning' | 'error'
export interface LogRecord { seq: number; at: number; level: LogLevel; target: string; message: string }

/** The most records the page keeps; the server's buffer holds no more than this. */
export const MAX_RECORDS = 2000
const RANK: Record<LogLevel, number> = { info: 0, warning: 1, error: 2 }

/** Records at `level` or worse whose text contains `query` (case ignored). */
export function filterLogs(records: LogRecord[], level: 'all' | LogLevel, query: string): LogRecord[] {
  const needle = query.trim().toLowerCase()
  const floor = level === 'all' ? 0 : RANK[level]
  return records.filter((r) => RANK[r.level] >= floor && (!needle || `${r.target} ${r.message}`.toLowerCase().includes(needle)))
}

/** Adds newer records in order, skipping any already held, and keeps the newest MAX_RECORDS. */
export function mergeLogs(held: LogRecord[], incoming: LogRecord[]): LogRecord[] {
  let last = held.at(-1)?.seq ?? 0
  const out = held.slice()
  for (const r of incoming) {
    if (r.seq <= last) continue
    out.push(r)
    last = r.seq
  }
  return out.length > MAX_RECORDS ? out.slice(-MAX_RECORDS) : out
}

/** One record as a line of text, for copying and downloading. */
export function logLine(r: LogRecord): string {
  return `${new Date(r.at).toISOString()} ${r.level.toUpperCase().padEnd(7)} ${r.target}: ${r.message}`
}
