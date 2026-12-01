// Scripts in the web app: the editor reuses the automation action cards for the sequence, so
// problem paths move between `/sequence` (the script) and `/actions` (the cards).

import type { Block, Problem } from '@/automations/types'
import { pathLabel } from '@/automations/model'
import { locale, t } from '@/i18n'
import type { ScriptDoc, ScriptField } from './types'

/** Ids the shared `script.*` services use. */
export const RESERVED_IDS = ['turn_on', 'turn_off', 'toggle', 'reload']

export function blankScript(alias = t('sp.new')): ScriptDoc {
  return { alias, mode: 'single', sequence: [] }
}

/** The sequence as a list (HA allows a single step on its own). */
export function steps(doc: ScriptDoc): Block[] {
  const v = doc.sequence
  if (Array.isArray(v)) return v
  if (v && typeof v === 'object') return [v]
  return []
}

/** Problems as the action cards expect them (`/sequence/0` → `/actions/0`). */
export function toCards(problems: Problem[]): Problem[] {
  return problems.map((p) => ({ ...p, path: p.path.replace(/^\/sequence(?=\/|$)/, '/actions') }))
}

/** Where a problem is, in words. */
export function scriptPathLabel(path: string): string {
  if (!path) return t('spe.the_script')
  if (path === '/sequence') return t('spe.steps')
  if (!path.startsWith('/sequence/')) return pathLabel(path)
  const words = pathLabel(path.replace(/^\/sequence/, '/actions'), false)
  return words.charAt(0).toLocaleUpperCase(locale.value) + words.slice(1)
}

/** Problems not shown on a step card. */
export function otherProblems(problems: Problem[]): Problem[] {
  return problems.filter((p) => !/^\/sequence\/\d+/.test(p.path))
}

/** The fields, in order, with a label each. */
export function fieldList(doc: ScriptDoc): { key: string; label: string; field: ScriptField }[] {
  const f = doc.fields
  if (!f || typeof f !== 'object') return []
  return Object.entries(f).map(([key, field]) => ({ key, label: field?.name || key.replace(/_/g, ' '), field: field ?? {} }))
}

export type FieldInput = 'number' | 'boolean' | 'text' | 'entity' | 'select' | 'json'

/** The form control a field's selector asks for. */
export function inputFor(field: ScriptField): FieldInput {
  const s = field.selector ?? {}
  if ('number' in s) return 'number'
  if ('boolean' in s) return 'boolean'
  if ('entity' in s) return 'entity'
  if ('select' in s) return 'select'
  if ('object' in s) return 'json'
  return 'text'
}

/** A select field's options, as values and labels. */
export function selectOptions(field: ScriptField): { value: string; label: string }[] {
  const sel = (field.selector?.select ?? {}) as { options?: unknown[] }
  return (sel.options ?? []).map((o) =>
    o && typeof o === 'object' ? { value: String((o as { value: unknown }).value), label: String((o as { label?: unknown }).label ?? (o as { value: unknown }).value) } : { value: String(o), label: String(o) },
  )
}

/** The values a run form starts with: each field's default. */
export function startingValues(doc: ScriptDoc): Record<string, unknown> {
  const out: Record<string, unknown> = {}
  for (const { key, field } of fieldList(doc)) if (field.default !== undefined) out[key] = field.default
  return out
}

/**
 * The run form's values as a call's data: empty ones left out, numbers as numbers, JSON parsed.
 * Throws with the field's name when a required one is empty or JSON doesn't parse.
 */
export function runData(doc: ScriptDoc, values: Record<string, unknown>): Record<string, unknown> {
  const out: Record<string, unknown> = {}
  for (const { key, label, field } of fieldList(doc)) {
    let v = values[key]
    const kind = inputFor(field)
    if (typeof v === 'string' && v.trim() === '') v = undefined
    if (v !== undefined && kind === 'number') v = Number(v)
    if (v !== undefined && kind === 'json' && typeof v === 'string') {
      try {
        v = JSON.parse(v)
      } catch {
        throw new Error(t('sp.field_json', { label }))
      }
    }
    if (v === undefined) {
      if (field.required) throw new Error(t('hp.e_needed', { label }))
      continue
    }
    out[key] = v
  }
  return out
}
