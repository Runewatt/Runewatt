// Settings › Health: what `runewatt/health` answers, and what on it needs a look.
import type { LogRecord } from './serverLog'

export interface PluginProblem { id: string; name: string; status: string; needs_setup: boolean; last_error: string | null }
/** A device (or a lone entity) unavailable for a while; `entity_id` is one of its unavailable entities. */
export interface NotAnswering { device_id: string | null; name: string; entities: number; since: string; entity_id: string }
export interface HealthReport {
  version: string
  started_at: string
  uptime_secs: number
  now: string
  time_zone: string
  clock_synced: boolean | null
  databases: { name: string; bytes: number }[]
  disk: { mount: string; available: number; total: number } | null
  backups: {
    count: number
    last_good: { name: string; created: string; size: number } | null
    last_run: { at: string; scheduled: boolean; name?: string; error?: string } | null
  }
  plugins: { enabled: boolean; installed: number; problems: PluginProblem[] }
  /** Missing from servers before 0.9.74. */
  not_answering?: { count: number; devices: NotAnswering[]; after_minutes: number }
  updates: { running: string; newest: string | null; newer: boolean; downloaded: string | null; download_failed: string | null; mode: string; problem: string | null }
  mqtt: { enabled: boolean; listening: string | null; clients: number }
  lan_agent: { configured: boolean; address?: string; reachable?: boolean; ip?: string | null; error?: string }
  counts: { entities: number; automations: number; automations_on: number }
  recent_problems: LogRecord[]
}

/** Below this much free space, or this share of the disk, the disk needs a look. */
export const LOW_DISK_BYTES = 1024 ** 3
export const LOW_DISK_SHARE = 0.05
/** A backup older than this needs a look. */
export const STALE_BACKUP_DAYS = 8
/** Server and browser clocks further apart than this need a look. */
export const CLOCK_SKEW_SECS = 60

export type Concern = 'plugins' | 'devices' | 'disk' | 'backup' | 'update' | 'lan_agent' | 'clock' | 'errors'

/** What needs a look, most pressing first. `skew` is how far the browser's clock is from the server's, in seconds. */
export function concerns(h: HealthReport, skew: number, now = Date.now()): Concern[] {
  const out: Concern[] = []
  if (h.plugins.problems.length) out.push('plugins')
  if (h.not_answering?.count) out.push('devices')
  if (h.disk && (h.disk.available < LOW_DISK_BYTES || h.disk.available < h.disk.total * LOW_DISK_SHARE)) out.push('disk')
  const last = h.backups.last_good?.created
  if (!last || now - Date.parse(last) > STALE_BACKUP_DAYS * 86_400_000 || h.backups.last_run?.error) out.push('backup')
  if (h.lan_agent.configured && !h.lan_agent.reachable) out.push('lan_agent')
  if (h.clock_synced === false || Math.abs(skew) > CLOCK_SKEW_SECS) out.push('clock')
  if (h.recent_problems.some((r) => r.level === 'error')) out.push('errors')
  if (h.updates.newer || h.updates.download_failed) out.push('update')
  return out
}

/** Seconds as days, hours and minutes ("3 d 4 h", "5 h 12 min", "42 min"). */
export function duration(secs: number): string {
  const d = Math.floor(secs / 86_400)
  const h = Math.floor((secs % 86_400) / 3600)
  const m = Math.floor((secs % 3600) / 60)
  if (d) return `${d} d ${h} h`
  if (h) return `${h} h ${m} min`
  return `${m} min`
}

export function bytes(n: number): string {
  if (n >= 1024 ** 4) return `${(n / 1024 ** 4).toFixed(1)} TiB`
  if (n >= 1024 ** 3) return `${(n / 1024 ** 3).toFixed(1)} GiB`
  if (n >= 1024 ** 2) return `${(n / 1024 ** 2).toFixed(1)} MiB`
  if (n >= 1024) return `${Math.round(n / 1024)} KiB`
  return `${n} B`
}
