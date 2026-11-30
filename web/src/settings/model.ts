// Server settings (`runewatt/settings/get`). The server declares every setting (page, section,
// label, help, the values it takes), so the Settings pages are built from that and adding a
// setting needs no web code.

import { formatCoordinates, parseCoordinates } from './coordinates'

export type SettingKind =
  | { type: 'bool' }
  | { type: 'int'; min: number; max: number }
  | { type: 'float'; min: number; max: number }
  | { type: 'text'; min_len: number; max_len: number; format: string | null }
  | { type: 'choice'; choices: { value: string; label: string }[] }
  | { type: 'ip' }
  | { type: 'ip_list' }
  | { type: 'host_list' }
  | { type: 'lines'; max_items: number; max_len: number }
  /** Latitude and longitude as one value ("52.37313, 4.89031"), from whatever is pasted (coordinates.ts). */
  | { type: 'coordinates' }
  /** A password or token: never read back; `saved` says whether one is set. */
  | { type: 'secret'; max_len: number }

/** When a change takes effect: now, after running plugins restart (done for you), or when Runewatt restarts. */
export type Applies = 'now' | 'plugins' | 'restart'

export type SettingValue = boolean | number | string | string[]

export interface Setting {
  key: string
  page: string
  section: string
  label: string
  help: string
  unit: string | null
  kind: SettingKind
  applies: Applies
  value: SettingValue
  default: SettingValue
  /** Set here rather than coming from a startup flag (or, for the home, differs from the default). */
  saved: boolean
  /** Something about this setting that needs looking at (a proxy that isn't listed, say). */
  notice?: string
}

export interface SettingsPage {
  id: string
  label: string
  blurb: string
}

export interface StartupValue {
  label: string
  value: string
  flag: string
}

export interface SettingsView {
  pages: SettingsPage[]
  settings: Setting[]
  /** Keys changed since Runewatt started that only apply after a restart. */
  restart_pending: string[]
  startup: StartupValue[]
}

/** Settings of one page, grouped by section in declaration order. */
export function sections(view: SettingsView, page: string): { title: string; settings: Setting[] }[] {
  const out: { title: string; settings: Setting[] }[] = []
  for (const s of view.settings) {
    if (s.page !== page) continue
    let sec = out.find((x) => x.title === s.section)
    if (!sec) out.push((sec = { title: s.section, settings: [] }))
    sec.settings.push(s)
  }
  return out
}

/** Lower case without accents, for the settings search ("Résumé" finds "resume"). */
export function fold(s: string): string {
  return s.normalize('NFD').replace(/\p{M}/gu, '').toLowerCase()
}

/** The words of a search query, folded. */
export function queryWords(q: string): string[] {
  return fold(q).split(/\s+/).filter(Boolean)
}

/** True if `text` contains every word. */
export function matchesAll(text: string, words: string[]): boolean {
  const t = fold(text)
  return words.every((w) => t.includes(w))
}

/** How a value reads in an input, and the default hint. */
export function display(v: SettingValue, kind: SettingKind): string {
  if (Array.isArray(v)) return v.join('\n')
  if (typeof v === 'boolean') return v ? 'On' : 'Off'
  if (kind.type === 'secret') return v ? 'set' : 'none'
  if (kind.type === 'choice') return kind.choices.find((c) => c.value === v)?.label ?? String(v)
  return String(v)
}

const IPV4 = /^(25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d)(\.(25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d)){3}$/
const isIp = (s: string) => IPV4.test(s) || (s.includes(':') && /^[0-9a-fA-F:.]+$/.test(s))
const isHost = (s: string) => isIp(s) || (s.length <= 253 && s.split('.').every((l) => /^[A-Za-z0-9-]{1,63}$/.test(l)))

/** Entries of a list typed one per line (or comma-separated). */
export function splitList(text: string): string[] {
  return text
    .split(/[\n,]/)
    .map((s) => s.trim())
    .filter(Boolean)
}

/**
 * Turn what was typed into the value to send, or explain what's wrong. The server checks
 * again; this only catches mistakes before a round trip.
 */
export function parse(raw: string | boolean, kind: SettingKind): { ok: true; value: SettingValue } | { ok: false; error: string } {
  const err = (error: string) => ({ ok: false as const, error })
  switch (kind.type) {
    case 'bool':
      return { ok: true, value: Boolean(raw) }
    case 'int':
    case 'float': {
      const s = String(raw).trim()
      const n = Number(s)
      if (s === '' || !Number.isFinite(n)) return err('Enter a number.')
      if (kind.type === 'int' && !Number.isInteger(n)) return err('Enter a whole number.')
      if (n < kind.min || n > kind.max) return err(`From ${kind.min} to ${kind.max}.`)
      return { ok: true, value: n }
    }
    case 'text': {
      const s = String(raw).trim()
      if (s.length < kind.min_len) return err(kind.min_len === 1 ? "Can't be empty." : `At least ${kind.min_len} characters.`)
      if (s.length > kind.max_len) return err(`At most ${kind.max_len} characters.`)
      if (kind.format === 'url' && s && !/^https?:\/\//.test(s)) return err('Start with http:// or https://.')
      return { ok: true, value: s }
    }
    case 'choice':
      return kind.choices.some((c) => c.value === raw) ? { ok: true, value: String(raw) } : err('Pick one of the options.')
    case 'ip': {
      const s = String(raw).trim()
      return s === '' || isIp(s) ? { ok: true, value: s } : err(`${s} isn't an IP address.`)
    }
    case 'ip_list':
    case 'host_list': {
      const items = splitList(String(raw))
      const bad = items.find((s) => !(kind.type === 'ip_list' ? isIp(s) : isHost(s)))
      if (bad) return err(`${bad} isn't ${kind.type === 'ip_list' ? 'an IP address' : 'a host name or IP address'}.`)
      return { ok: true, value: [...new Set(items)] }
    }
    case 'secret': {
      const s = String(raw).trim()
      if (s.length > kind.max_len) return err(`At most ${kind.max_len} characters.`)
      if (/\s/.test(s)) return err('No spaces.')
      return { ok: true, value: s }
    }
    case 'lines': {
      const items = splitList(String(raw))
      if (items.length > kind.max_items) return err(`At most ${kind.max_items} entries.`)
      if (items.some((s) => s.length > kind.max_len)) return err(`Each entry at most ${kind.max_len} characters.`)
      return { ok: true, value: [...new Set(items)] }
    }
    case 'coordinates': {
      const p = parseCoordinates(String(raw))
      return p ? { ok: true, value: formatCoordinates(...p) } : err('Paste coordinates such as 52.37313, 4.89031, or a link from a map.')
    }
  }
}

export const sameValue = (a: SettingValue, b: SettingValue) => JSON.stringify(a) === JSON.stringify(b)
