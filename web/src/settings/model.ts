// Server settings (`runewatt/settings/get`). The server declares every setting (page, section,
// label, help, the values it takes), so the Settings pages are built from that and adding a
// setting needs no web code.

import { formatCoordinates, parseCoordinates } from './coordinates'
import { common, t as tr, tOr } from '@/i18n'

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

/** A key part made from English text ("Off-site copies" → "off_site_copies"). */
export const slug = (s: string) => s.toLowerCase().replace(/[^a-z0-9]+/g, '_').replace(/^_|_$/g, '')

/**
 * The server writes its settings in English; this is the same view in the app's language. Each piece is looked up by
 * its key (`sset.<key>`, `sset.<key>.help`, `sset.<key>.<choice>`, `spage.<id>`, `spage.<id>.blurb`,
 * `ssec.<section>`, `sstart.<flag>`, `sval.<value>`) and keeps the server's text when there's no translation, as
 * for a choice a plugin adds.
 */
export function localize(view: SettingsView): SettingsView {
  return {
    ...view,
    // Tolerates a partial view (an older server's, or a test's).
    pages: view.pages?.map((p) => ({ ...p, label: tOr(`spage.${p.id}`, p.label), blurb: tOr(`spage.${p.id}.blurb`, p.blurb) })),
    settings: view.settings?.map((s) => ({
      ...s,
      section: s.section && tOr(`ssec.${slug(s.section)}`, s.section),
      label: tOr(`sset.${s.key}`, s.label),
      help: s.help && tOr(`sset.${s.key}.help`, s.help),
      kind: s.kind?.type === 'choice' ? { ...s.kind, choices: s.kind.choices.map((c) => ({ ...c, label: tOr(`sset.${s.key}.${c.value}`, c.label) })) } : s.kind,
    })),
    startup: view.startup?.map((u) => ({ ...u, label: tOr(`sstart.${slug(u.flag ?? '')}`, u.label), value: typeof u.value === 'string' ? tOr(`sval.${slug(u.value)}`, u.value) : u.value })),
  }
}

/** Settings of one page, grouped by section in declaration order. */
/**
 * Why the server refused a change, in the app's language: by its `srv.err.<key>`, with the app's own
 * label for the setting it's about (`setting` among the placeholders). The server's English when
 * the app has no text for the key, as from a newer server.
 */
export function refusalText(e: unknown): string {
  if (!(e instanceof Error)) return String(e)
  const { translationKey: key, placeholders: p = {} } = e as Error & { translationKey?: string; placeholders?: Record<string, string | number> }
  const why = key ? tOr(key, '', p) : ''
  if (!why) return e.message
  if (p.setting === undefined) return why
  return tr('srv.err.field', { label: tOr(`sset.${p.setting}`, String(p.label ?? p.setting)), why })
}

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
  if (typeof v === 'boolean') return v ? (common('state.on') ?? 'On') : (common('state.off') ?? 'Off')
  if (kind.type === 'secret') return v ? tr('sv.secret_set') : tr('sv.secret_none')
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
      if (s === '' || !Number.isFinite(n)) return err(tr('sv.number'))
      if (kind.type === 'int' && !Number.isInteger(n)) return err(tr('sv.whole'))
      if (n < kind.min || n > kind.max) return err(tr('sv.range', { min: kind.min, max: kind.max }))
      return { ok: true, value: n }
    }
    case 'text': {
      const s = String(raw).trim()
      if (s.length < kind.min_len) return err(kind.min_len === 1 ? tr('sv.not_empty') : tr('sv.min_chars', { count: kind.min_len }))
      if (s.length > kind.max_len) return err(tr('sv.max_chars', { count: kind.max_len }))
      if (kind.format === 'url' && s && !/^https?:\/\//.test(s)) return err(tr('sv.url'))
      return { ok: true, value: s }
    }
    case 'choice':
      return kind.choices.some((c) => c.value === raw) ? { ok: true, value: String(raw) } : err(tr('sv.pick'))
    case 'ip': {
      const s = String(raw).trim()
      return s === '' || isIp(s) ? { ok: true, value: s } : err(tr('sv.not_ip', { value: s }))
    }
    case 'ip_list':
    case 'host_list': {
      const items = splitList(String(raw))
      const bad = items.find((s) => !(kind.type === 'ip_list' ? isIp(s) : isHost(s)))
      if (bad) return err(tr(kind.type === 'ip_list' ? 'sv.not_ip' : 'sv.not_host', { value: bad }))
      return { ok: true, value: [...new Set(items)] }
    }
    case 'secret': {
      const s = String(raw).trim()
      if (s.length > kind.max_len) return err(tr('sv.max_chars', { count: kind.max_len }))
      if (/\s/.test(s)) return err(tr('sv.no_spaces'))
      return { ok: true, value: s }
    }
    case 'lines': {
      const items = splitList(String(raw))
      if (items.length > kind.max_items) return err(tr('sv.max_entries', { count: kind.max_items }))
      if (items.some((s) => s.length > kind.max_len)) return err(tr('sv.entry_max', { count: kind.max_len }))
      return { ok: true, value: [...new Set(items)] }
    }
    case 'coordinates': {
      const p = parseCoordinates(String(raw))
      return p ? { ok: true, value: formatCoordinates(...p) } : err(tr('sv.coords', { example: '52.37313, 4.89031' }))
    }
  }
}

export const sameValue = (a: SettingValue, b: SettingValue) => JSON.stringify(a) === JSON.stringify(b)
