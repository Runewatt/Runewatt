/**
 * Bringing a Home Assistant setup over, from the browser: pick HA's config folder, and only the
 * few files an import reads are sent to the server (never HA's database, secrets or logs).
 * The server keeps the same list (`ha_import::wanted_files`) and ignores anything else.
 */
import { t } from '@/i18n'

const HELPERS = ['input_boolean', 'input_button', 'input_number', 'input_select', 'input_text', 'input_datetime', 'counter', 'timer', 'schedule']

/** The files read, by their path in HA's config folder. */
export const WANTED: readonly string[] = [
  ...['core.floor_registry', 'core.label_registry', 'core.area_registry', 'core.device_registry', 'core.entity_registry', 'core.restore_state', ...HELPERS, 'energy'].map((f) => `.storage/${f}`),
  'automations.yaml',
  'scripts.yaml',
  'scenes.yaml',
]

/** The most of any one file that's sent. HA's registries are a few megabytes even in big homes. */
export const MAX_FILE_BYTES = 64 << 20

/** A picked file: its path under the chosen folder (`config/.storage/core.entity_registry`). */
export interface Picked {
  path: string
  size: number
  text: () => Promise<string>
}

/**
 * Which of the picked files to send, by their path in HA's folder. The chosen folder may be HA's
 * config folder itself or one holding it (a backup's `data/` or a copy's parent). Files are taken
 * from one folder only: the shallowest that has any, and of those the one with the most.
 */
export function choose(picked: Picked[]): { send: Map<string, Picked>; tooBig: string[] } {
  const roots = new Map<string, { depth: number; files: Map<string, Picked> }>()
  for (const p of picked) {
    const parts = p.path.replace(/\\/g, '/').split('/').filter(Boolean)
    for (let depth = 0; depth < parts.length; depth++) {
      const rel = parts.slice(depth).join('/')
      if (!WANTED.includes(rel)) continue
      const root = parts.slice(0, depth).join('/')
      const r = roots.get(root) ?? { depth, files: new Map<string, Picked>() }
      r.files.set(rel, p)
      roots.set(root, r)
    }
  }
  const best = [...roots.values()].sort((a, b) => a.depth - b.depth || b.files.size - a.files.size)[0]
  const send = new Map<string, Picked>()
  const tooBig: string[] = []
  for (const [rel, p] of best?.files ?? []) {
    if (p.size > MAX_FILE_BYTES) tooBig.push(rel)
    else send.set(rel, p)
  }
  return { send, tooBig }
}

/** What the server says came over, or would (`ha_import::Report::to_json`). */
export interface ImportReport {
  /** Older servers leave out floors and labels. */
  found: { areas: number; devices: number; entities: number; floors?: number; labels?: number }
  floors?: string[]
  labels?: string[]
  areas: string[]
  devices: string[]
  entities: string[]
  states: number
  states_from_ha: number
  platforms: [string, number][]
  found_helpers: number
  helpers: string[]
  found_automations: number
  automations: string[]
  automation_drafts: string[]
  found_scripts: number
  scripts: string[]
  found_scenes: number
  scenes: string[]
  /** Servers before v0.3.71 leave these out. */
  found_energy?: number
  energy?: number
  skipped: { kind: string; what: string; why: string }[]
}

/** One line per kind of thing, for the summary. */
export function summary(r: ImportReport): { label: string; n: number; of: number }[] {
  return [
    { label: 'Floors', n: r.floors?.length ?? 0, of: r.found.floors ?? 0 },
    { label: 'Labels', n: r.labels?.length ?? 0, of: r.found.labels ?? 0 },
    { label: 'Areas', n: r.areas.length, of: r.found.areas },
    { label: 'Devices', n: r.devices.length, of: r.found.devices },
    { label: 'Entities', n: r.entities.length, of: r.found.entities },
    { label: 'Helpers', n: r.helpers.length, of: r.found_helpers },
    { label: 'Automations', n: r.automations.length, of: r.found_automations },
    { label: 'Scripts', n: r.scripts.length, of: r.found_scripts },
    { label: 'Scenes', n: r.scenes.length, of: r.found_scenes },
    { label: 'Energy settings', n: r.energy ?? 0, of: r.found_energy ?? 0 },
  ].filter((l) => l.of > 0 || l.n > 0)
}

export const nothingNew = (r: ImportReport) => summary(r).every((l) => l.n === 0)

/** Send the files to the server: a preview (`apply` false) or the import itself. */
export async function sendImport(
  session: { baseUrl: string; token: string },
  send: Map<string, Picked>,
  apply: boolean,
): Promise<ImportReport> {
  const files: Record<string, string> = {}
  for (const [rel, p] of send) files[rel] = await p.text()
  return post(session, { files, apply })
}

/** A running Home Assistant: its address and an administrator's long-lived token, or the bridge's. */
export type RunningHa = { url: string; token: string } | 'bridge'

/**
 * Preview (`apply` false) or apply an import from a running Home Assistant: the server asks it
 * for the same things it would read from the folder, over its WebSocket API.
 */
export async function sendImportFrom(session: { baseUrl: string; token: string }, from: RunningHa, apply: boolean): Promise<ImportReport> {
  return post(session, { from, apply }, true)
}

async function post(session: { baseUrl: string; token: string }, req: object, running = false): Promise<ImportReport> {
  const res = await fetch(`${session.baseUrl}/api/runewatt/import_ha`, {
    method: 'POST',
    headers: { Authorization: `Bearer ${session.token}`, 'Content-Type': 'application/json' },
    body: JSON.stringify(req),
  })
  const body = (await res.json().catch(() => null)) as { report?: ImportReport; message?: string } | null
  if (res.status === 404) throw new Error(t('hi.too_old'))
  if (!res.ok || !body?.report) {
    // Servers before v0.3.63 read no `from`, and find nothing to import.
    throw new Error(body?.message ?? t('hi.answered', { status: res.status }))
  }
  if (running && body.report.found.areas + body.report.found.devices + body.report.found.entities === 0 && !body.report.found_automations)
    throw new Error(t('hi.nothing'))
  return body.report
}
