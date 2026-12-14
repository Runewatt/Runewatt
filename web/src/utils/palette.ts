import type { IconName } from '@/components/icons'
import type { Key } from '@/i18n'
import { fold, queryWords } from '@/settings/model'
import { fuzzyScore } from './fuzzy'

/** A command's group: a stable id the logic tests, shown through GROUP_LABEL. */
export type Group =
  | 'go'
  | 'actions'
  | 'scenes'
  | 'controls'
  | 'dashboards'
  | 'areas'
  | 'devices'
  | 'automations'
  | 'scripts'
  | 'helpers'
  | 'plugins'
  | 'settings'
  | 'details'
  | 'themes'
  | 'account'
  | 'voice'

export const GROUP_LABEL: Record<Group, Key> = {
  go: 'pal.g_go',
  actions: 'pal.g_actions',
  scenes: 'nav.scenes',
  controls: 'pal.g_controls',
  dashboards: 'nav.dashboards',
  areas: 'settings.page.areas',
  devices: 'pal.g_devices',
  automations: 'nav.automations',
  scripts: 'nav.scripts',
  helpers: 'settings.page.helpers',
  plugins: 'nav.plugins',
  settings: 'nav.settings',
  details: 'pal.g_details',
  themes: 'pal.g_themes',
  account: 'pal.g_account',
  voice: 'pal.g_voice',
}

export interface Command {
  id: string
  title: string
  hint?: string
  icon: IconName
  group: Group
  run: () => void
  /** Added to the match score: breaks ties between equally good matches. */
  weight?: number
  /** Matched like the title (entity ids, aliases, makers). */
  keywords?: string
  /** Longer text (a description, a setting's help) found only when it holds every typed word. */
  more?: string
}

/** A command with its text folded (case and accents dropped) once, not on every keystroke. */
export interface Searchable {
  c: Command
  text: string
  more: string
}

export function searchable(c: Command): Searchable {
  return { c, text: fold(`${c.title} ${c.hint ?? ''} ${c.keywords ?? ''}`), more: c.more ? fold(c.more) : '' }
}

/** What a match only in `more` scores: below the name holding the typed text, above its letters scattered through a name. */
const MORE_SCORE = 400
/** How many of one group show, so a few hundred lights don't hide the one automation. */
export const PER_GROUP = 8
export const LIMIT = 30

/** The best commands for `query`, best first: name matches by score plus weight, at most PER_GROUP of a group. */
export function rank(query: string, items: readonly Searchable[], limit = LIMIT, perGroup = PER_GROUP): Command[] {
  const q = fold(query).trim()
  if (!q) return []
  const words = queryWords(query)
  const found: { c: Command; s: number }[] = []
  for (const it of items) {
    let s = fuzzyScore(q, it.text)
    if (s < 0 && it.more && words.every((w) => it.more.includes(w))) s = MORE_SCORE
    if (s >= 0) found.push({ c: it.c, s: s + (it.c.weight ?? 0) })
  }
  found.sort((a, b) => b.s - a.s || a.c.title.localeCompare(b.c.title))
  const out: Command[] = []
  const taken = new Map<Group, number>()
  for (const { c } of found) {
    const n = taken.get(c.group) ?? 0
    if (n >= perGroup) continue
    taken.set(c.group, n + 1)
    out.push(c)
    if (out.length >= limit) break
  }
  return out
}

/** The home's places and things, from what the stores already hold. */
export interface Places {
  dashboards: { id: string; title: string }[]
  areas: { id: string; name: string; aliases?: string[] }[]
  devices: { id: string; name: string; area?: string; maker?: string | null; model?: string | null }[]
  automations: { id: string; alias: string; description?: string }[]
  scripts: { id: string; name: string; description?: string }[]
  plugins: { id: string; name: string; summary?: string; publisher?: string }[]
  settingsPages: { id: string; to: string; label: string; blurb: string; icon: IconName }[]
  /** Server settings, each with the label of the page it's on. */
  settings: { key: string; page: string; label: string; help: string; section: string; pageLabel: string }[]
}

/** Commands that open each place: `go` follows an app path. */
export function placeCommands(p: Places, go: (to: string) => void): Command[] {
  const out: Command[] = []
  for (const d of p.dashboards) {
    const to = d.id === 'home' ? '/' : `/d/${encodeURIComponent(d.id)}`
    out.push({ id: `dash-${d.id}`, title: d.title, icon: 'dashboard', group: 'dashboards', run: () => go(to), weight: 9 })
  }
  for (const a of p.areas) {
    out.push({ id: `area-${a.id}`, title: a.name, icon: 'home', group: 'areas', keywords: (a.aliases ?? []).join(' '), run: () => go(`/entities?area=${encodeURIComponent(a.id)}`), weight: 8 })
  }
  for (const a of p.automations) {
    out.push({ id: `auto-${a.id}`, title: a.alias || a.id, icon: 'bolt', group: 'automations', more: a.description, run: () => go(`/automations/${encodeURIComponent(a.id)}`), weight: 7 })
  }
  for (const s of p.scripts) {
    out.push({ id: `script-${s.id}`, title: s.name, icon: 'code', group: 'scripts', more: s.description, run: () => go(`/scripts/${encodeURIComponent(s.id)}`), weight: 7 })
  }
  for (const d of p.devices) {
    const keywords = [d.maker, d.model].filter(Boolean).join(' ')
    out.push({ id: `dev-${d.id}`, title: d.name, hint: d.area ?? (keywords || undefined), icon: 'cpu', group: 'devices', keywords, run: () => go(`/entities?device=${encodeURIComponent(d.id)}`), weight: 6 })
  }
  for (const x of p.plugins) {
    out.push({ id: `plugin-${x.id}`, title: x.name, icon: 'package', group: 'plugins', keywords: x.publisher, more: x.summary, run: () => go(`/plugins?plugin=${encodeURIComponent(x.id)}`), weight: 5 })
  }
  for (const s of p.settingsPages) {
    out.push({ id: `set-${s.id}`, title: s.label, icon: s.icon, group: 'settings', more: s.blurb, run: () => go(s.to), weight: 4 })
  }
  for (const s of p.settings) {
    out.push({ id: `setting-${s.key}`, title: s.label, hint: s.pageLabel, icon: 'sliders', group: 'settings', more: `${s.section} ${s.help}`, run: () => go(`/settings/${encodeURIComponent(s.page)}`), weight: 1 })
  }
  return out
}
