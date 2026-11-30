// Code cards (docs/code-cards.md): the same rules as crates/runewatt-pkg/src/code_card.rs, for
// instant feedback in the editor. The server is the authority. Both run
// crates/runewatt-pkg/tests/fixtures/code-cards/parity.json.
import { isSensitiveService } from '@/dashboards/model'
import type { Checked } from '@/dashboards/theme'

export const MAX_SOURCE = 64 * 1024
export const MAX_GRANTS = 32
export const DEFAULT_HEIGHT = 2
/** Most bytes of the `config` a dashboard hands a code card, as JSON. */
export const MAX_CONFIG = 4096

export interface CodeCard {
  id: string
  name: string
  source: string
  /** Entity globs the card reads (`light.*`, `sensor.kitchen_*`). */
  reads: string[]
  /** Services it calls, as `domain.service`. Never a sensitive one. */
  calls: string[]
  /** Rows tall, 1–6. */
  height: number
}

const KEYS = ['id', 'name', 'source', 'reads', 'calls', 'height']

/** Domains whose services act beyond the entity they name (runewatt-pkg's `INDIRECT_DOMAINS`). */
export const INDIRECT_DOMAINS = ['automation', 'script', 'scene', 'input_button', 'notify', 'tts', 'conversation', 'assist_satellite', 'mqtt', 'rest_command', 'shell_command', 'downloader', 'python_script', 'pyscript', 'webhook']
/** Single services that do the same. */
export const INDIRECT_SERVICES = [
  'media_player.play_media',
  'media_player.join',
  'remote.send_command',
  'remote.learn_command',
  'calendar.create_event',
  'todo.add_item',
  'todo.update_item',
  'update.install',
]
export const actsBeyondTarget = (s: string) => INDIRECT_SERVICES.includes(s) || INDIRECT_DOMAINS.includes(s.split('.')[0]!)

export const validId = (s: string) => /^[a-z0-9][a-z0-9_-]{0,39}$/.test(s)
const validGlob = (s: string) => s.length >= 1 && s.length <= 255 && /^[a-z0-9_.]*\*?$/.test(s)
const validService = (s: string) => s.length <= 255 && /^[a-z0-9_]+\.[a-z0-9_]+$/.test(s)
const bytes = (s: string) => new TextEncoder().encode(s).length
// eslint-disable-next-line no-control-regex
const CONTROL = /[\u0000-\u001f\u007f-\u009f]/

function list(field: string, v: unknown, ok: (s: string) => string | null, errors: string[]): string[] {
  if (v === undefined) return []
  if (!Array.isArray(v)) {
    errors.push(`${field}: must be a list`)
    return []
  }
  if (v.length > MAX_GRANTS) errors.push(`${field}: at most ${MAX_GRANTS}`)
  const out: string[] = []
  v.forEach((x, i) => {
    if (typeof x !== 'string') return errors.push(`${field}[${i}]: must be text`)
    const e = ok(x)
    if (e) errors.push(`${field}[${i}]: ${e}`)
    else if (out.includes(x)) errors.push(`${field}[${i}]: ${JSON.stringify(x)} is listed twice`)
    else out.push(x)
  })
  return out
}

/** Validate and normalize a code card (`height` filled in). */
export function validateCodeCard(input: unknown): Checked<CodeCard> {
  if (typeof input !== 'object' || !input || Array.isArray(input)) return { ok: false, errors: ['card: must be an object'] }
  const o = input as Record<string, unknown>
  const errors: string[] = []
  for (const k of Object.keys(o)) if (!KEYS.includes(k)) errors.push(`card: unknown key ${JSON.stringify(k)}`)
  if (!(typeof o.id === 'string' && validId(o.id))) errors.push('id: must be 1–40 lowercase letters, numbers, - or _')
  const name = typeof o.name === 'string' ? o.name.trim() : ''
  if (!name || [...name].length > 60 || CONTROL.test(name)) errors.push('name: must be 1–60 characters')
  if (typeof o.source !== 'string') errors.push('source: must be text')
  else if (!o.source.trim()) errors.push('source: is empty')
  else if (bytes(o.source) > MAX_SOURCE) errors.push(`source: larger than ${MAX_SOURCE >> 10} KiB`)
  const reads = list('reads', o.reads, (s) => (validGlob(s) ? null : `${JSON.stringify(s)} isn't an entity pattern like light.* or sensor.kitchen_*`), errors)
  const calls = list(
    'calls',
    o.calls,
    (s) =>
      !validService(s)
        ? `${JSON.stringify(s)} isn't a service like light.turn_on`
        : isSensitiveService(s)
          ? `${s} can't be called from code: use a button that asks to confirm`
          : actsBeyondTarget(s)
            ? `${s} can't be called from code: it runs other things or reaches outside the home`
            : null,
    errors,
  )
  const height = o.height === undefined ? DEFAULT_HEIGHT : o.height
  if (!(typeof height === 'number' && Number.isInteger(height) && height >= 1 && height <= 6)) errors.push('height: must be a whole number from 1 to 6')
  if (errors.length) return { ok: false, errors }
  return { ok: true, value: { id: o.id as string, name, source: o.source as string, reads, calls, height: height as number } }
}

/** Whether entity pattern `old` already allows everything `glob` does (`light.*` covers `light.kitchen_*`). */
export function globCovers(old: string, glob: string): boolean {
  if (!old.endsWith('*')) return old === glob
  return glob.startsWith(old.slice(0, -1))
}

/**
 * What `next` may read or call that `before` couldn't: the part to ask about before saving it.
 * A new card (no `before`) asks about everything.
 */
export function widened(before: Pick<CodeCard, 'reads' | 'calls'> | null, next: Pick<CodeCard, 'reads' | 'calls'>): { reads: string[]; calls: string[] } {
  return {
    reads: next.reads.filter((g) => !before?.reads.some((o) => globCovers(o, g))),
    calls: next.calls.filter((s) => !before?.calls.includes(s)),
  }
}

/** The entity ids among `ids` that pattern `glob` matches. */
export function matching(glob: string, ids: string[]): string[] {
  return glob.endsWith('*') ? ids.filter((id) => id.startsWith(glob.slice(0, -1))) : ids.filter((id) => id === glob)
}
