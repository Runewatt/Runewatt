// Scoped `runewatt_` access tokens. Shapes follow docs/contracts/v0.3-api.md section 1.
import { t, type Key } from '@/i18n'

export type Risk = 'low' | 'review' | 'high'
/** `session`: someone signed in with a password (docs/accounts.md); made by signing in, never here. */
export type TokenKind = 'user' | 'mcp' | 'card' | 'share' | 'session'

export interface ScopeInfo {
  /** Template, e.g. "states:read:<glob>" when `pattern` is true, else the literal scope ("config:read"). */
  scope: string
  title: string
  description: string
  risk: Risk
  pattern: boolean
}

export interface TokenRecord {
  id: string
  name: string
  hint: string
  scopes: string[]
  created_at: string
  created_by: string
  expires_at: string | null
  last_used_at: string | null
  kind: TokenKind
  /** Share links: whether the link has a PIN for locks, alarms and doors. */
  pin?: boolean
  /** The token that minted this one (an agent or script making its own tokens); null when you
   *  made it. A child can do no more than its parent, and goes when its parent is revoked. */
  parent_id?: string | null
}

/** Tokens minted by `id`, and by those, all the way down (what revoking `id` also revokes). */
export function descendants(list: TokenRecord[], id: string): TokenRecord[] {
  const out: TokenRecord[] = []
  const seen = new Set([id])
  for (let i = -1; i < out.length; i++) {
    const parent = i < 0 ? id : out[i]!.id
    for (const t of list) {
      if (t.parent_id === parent && !seen.has(t.id)) {
        seen.add(t.id)
        out.push(t)
      }
    }
  }
  return out
}

/** Who made a token: you, a token still in the list, or one that's gone. */
export function madeBy(list: TokenRecord[], t: TokenRecord): { kind: 'you' } | { kind: 'token'; token: TokenRecord } | { kind: 'gone' } {
  if (!t.parent_id) return { kind: 'you' }
  const token = list.find((x) => x.id === t.parent_id)
  return token ? { kind: 'token', token } : { kind: 'gone' }
}

export interface CreateTokenRequest {
  name: string
  scopes: string[]
  expires_in_days?: number | 'never'
  kind?: TokenKind
  /** Share links only: 4-8 digits, asked for before locks, alarms and doors. */
  pin?: string
}

export interface CreateTokenResult {
  token: string
  record: TokenRecord
}

export const TOKEN_PREFIX = 'runewatt_'

/** Catalog used when the server doesn't offer `runewatt/tokens/scopes` (and by the demo house). */
export const DEFAULT_SCOPES: ScopeInfo[] = [
  { scope: 'states:read:<glob>', title: 'See devices', description: 'Read the state of matching devices and follow their changes.', risk: 'review', pattern: true },
  { scope: 'services:call:<domain>', title: 'Control devices', description: 'Run actions such as light.turn_on. Only on devices it can also see.', risk: 'review', pattern: true },
  { scope: 'events:subscribe:<glob>', title: 'Listen to events', description: 'Receive matching events from the event bus.', risk: 'review', pattern: true },
  { scope: 'events:fire:<glob>', title: 'Fire events', description: 'Put events on the bus that automations may react to.', risk: 'high', pattern: true },
  { scope: 'history:read', title: 'Read history', description: 'Past states of the devices it can see.', risk: 'review', pattern: false },
  { scope: 'registry:read', title: 'Read rooms and devices', description: 'Areas, devices and entity settings.', risk: 'low', pattern: false },
  { scope: 'registry:write', title: 'Edit rooms and devices', description: 'Rename, move, hide or remove entities and devices.', risk: 'high', pattern: false },
  { scope: 'config:read', title: 'Read home settings', description: 'Name, location, units and version.', risk: 'low', pattern: false },
  { scope: 'plugins:read', title: 'See plugins', description: 'Installed plugins, their status and permissions.', risk: 'low', pattern: false },
  { scope: 'plugins:manage', title: 'Manage plugins', description: 'Install, remove and change permissions of plugins.', risk: 'high', pattern: false },
  { scope: 'dashboards:read', title: 'Read dashboards', description: 'Dashboard layouts and themes.', risk: 'low', pattern: false },
  { scope: 'dashboards:write', title: 'Edit dashboards', description: 'Create and change dashboards.', risk: 'review', pattern: false },
  { scope: 'automations:read', title: 'Read automations', description: 'Automations and their traces, for automations whose devices it can see.', risk: 'low', pattern: false },
  { scope: 'automations:propose', title: 'Propose automations', description: 'Save automations as drafts that stay off until someone with Edit automations turns them on. Only with devices and actions it has itself.', risk: 'review', pattern: false },
  { scope: 'automations:write', title: 'Edit automations', description: 'Create, change, turn on and run automations. An automation can only use devices and actions this token has itself.', risk: 'review', pattern: false },
  { scope: 'tokens:manage', title: 'Manage tokens', description: 'Create and revoke tokens, never with more access than its own.', risk: 'high', pattern: false },
  { scope: 'mcp', title: 'Use the MCP endpoint', description: 'Lets an AI agent connect. What it can do is still limited by the other permissions.', risk: 'low', pattern: false },
  { scope: 'admin', title: 'Full admin', description: 'Everything, including security settings.', risk: 'high', pattern: false },
]

/** Each known scope's title and description in the app's language; a scope the app doesn't know keeps the server's English. */
const SCOPE_TEXT: Record<string, [Key, Key]> = {
  'states:read:<glob>': ['tk.s_states', 'tk.d_states'],
  'services:call:<domain>': ['tk.s_call', 'tk.d_call'],
  'events:subscribe:<glob>': ['tk.s_sub', 'tk.d_sub'],
  'events:fire:<glob>': ['tk.s_fire', 'tk.d_fire'],
  'history:read': ['tk.s_history', 'tk.d_history'],
  'registry:read': ['tk.s_reg_r', 'tk.d_reg_r'],
  'registry:write': ['tk.s_reg_w', 'tk.d_reg_w'],
  'config:read': ['tk.s_config', 'tk.d_config'],
  'plugins:read': ['tk.s_plug_r', 'tk.d_plug_r'],
  'plugins:manage': ['tk.s_plug_m', 'tk.d_plug_m'],
  'dashboards:read': ['tk.s_dash_r', 'tk.d_dash_r'],
  'dashboards:write': ['tk.s_dash_w', 'tk.d_dash_w'],
  'automations:read': ['tk.s_auto_r', 'tk.d_auto_r'],
  'automations:propose': ['tk.s_auto_p', 'tk.d_auto_p'],
  'automations:write': ['tk.s_auto_w', 'tk.d_auto_w'],
  'tokens:manage': ['tk.s_tokens', 'tk.d_tokens'],
  mcp: ['tk.s_mcp', 'tk.d_mcp'],
  admin: ['tk.s_admin', 'tk.d_admin'],
}
export const scopeTitle = (info: ScopeInfo): string => (SCOPE_TEXT[info.scope] ? t(SCOPE_TEXT[info.scope]![0]) : info.title)
export const scopeDescription = (info: ScopeInfo): string => (SCOPE_TEXT[info.scope] ? t(SCOPE_TEXT[info.scope]![1]) : info.description)

/** Domains where control means physical security: calling their actions is always high risk. */
export const SENSITIVE_DOMAINS = ['lock', 'alarm_control_panel', 'cover', 'valve', 'siren', 'camera'] as const

const RANK: Record<Risk, number> = { low: 0, review: 1, high: 2 }
export const maxRisk = (rs: Risk[]): Risk => rs.reduce<Risk>((a, b) => (RANK[b] > RANK[a] ? b : a), 'low')

/** Split "states:read:light.*" into its template ("states:read:<glob>") and argument ("light.*"). */
export function parseScope(scope: string, catalog: ScopeInfo[] = DEFAULT_SCOPES): { info: ScopeInfo | null; arg: string | null } {
  const exact = catalog.find((c) => !c.pattern && c.scope === scope)
  if (exact) return { info: exact, arg: null }
  for (const c of catalog) {
    if (!c.pattern) continue
    const prefix = c.scope.slice(0, c.scope.indexOf('<'))
    if (scope.startsWith(prefix) && scope.length > prefix.length) return { info: c, arg: scope.slice(prefix.length) }
  }
  return { info: null, arg: null }
}

/** Risk of one concrete scope, applying the contract's argument-specific rules on top of the catalog. */
export function scopeRisk(scope: string, catalog: ScopeInfo[] = DEFAULT_SCOPES): Risk {
  // Requirements published by the API that aren't grantable scopes.
  if (scope === 'authenticated' || scope === 'none') return 'low'
  // "states:read:<glob> | registry:read": either one is enough, so the lower bar applies.
  if (scope.includes(' | ')) {
    const parts = scope.split(' | ').map((p) => scopeRisk(p.trim(), catalog))
    return parts.reduce<Risk>((a, b) => (RANK[b] < RANK[a] ? b : a), 'high')
  }
  const { info, arg } = parseScope(scope, catalog)
  if (!info) return 'high' // unknown scopes are treated as dangerous
  if (scope.startsWith('services:call:')) {
    const domain = (arg ?? '').split('.')[0] ?? ''
    if (domain === '*' || (SENSITIVE_DOMAINS as readonly string[]).includes(domain)) return 'high'
    return maxRisk([info.risk, 'review'])
  }
  // Changes and actions are filtered to the devices it can see, codes removed.
  if (scope.startsWith('events:subscribe:')) return ['state_changed', 'state_reported', 'call_service'].includes(arg ?? '') ? 'low' : 'review'
  // Contract: reading everything needs a look; reading a narrow set is low risk.
  if (scope.startsWith('states:read:')) return arg === '*' ? 'review' : 'low'
  return info.risk
}

export const tokenRisk = (scopes: string[], catalog?: ScopeInfo[]): Risk => maxRisk(scopes.map((s) => scopeRisk(s, catalog)))

/** Plain-language one-liner for a concrete scope, for chips and the summary. */
export function describeScope(scope: string, catalog: ScopeInfo[] = DEFAULT_SCOPES): string {
  if (scope === 'authenticated') return t('tk.any_token')
  if (scope === 'none') return t('tk.no_token')
  if (scope.includes(' | ')) return scope.split(' | ').map((p) => describeScope(p.trim(), catalog)).join(` ${t('tk.or')} `)
  const { info, arg } = parseScope(scope, catalog)
  if (!info) return scope
  if (!arg) return scopeTitle(info)
  const all = arg === '*'
  if (scope.startsWith('states:read:')) return all ? t('tk.see_all') : t('tk.see', { what: arg })
  if (scope.startsWith('services:call:')) return all ? t('tk.control_all') : arg.includes('.') ? t('tk.run', { what: arg }) : t('tk.control', { domain: arg })
  if (scope.startsWith('events:subscribe:')) return all ? t('tk.listen_all') : t('tk.listen', { what: arg })
  if (scope.startsWith('events:fire:')) return all ? t('tk.fire_all') : t('tk.fire', { what: arg })
  return `${scopeTitle(info)}: ${arg}`
}

export const PRESET_IDS = ['readonly', 'lights', 'mcp-look', 'mcp', 'mcp-automations', 'mcp-home', 'admin'] as const

export interface Preset {
  id: (typeof PRESET_IDS)[number]
  name: string
  blurb: string
  kind: TokenKind
  scopes: string[]
}

export const PRESETS: Preset[] = [
  { id: 'readonly', get name() { return t('tk.p_readonly') }, get blurb() { return t('tk.b_readonly') }, kind: 'user', scopes: ['states:read:*', 'history:read', 'config:read', 'dashboards:read'] },
  { id: 'lights', get name() { return t('tk.p_lights') }, get blurb() { return t('tk.b_lights') }, kind: 'user', scopes: ['states:read:light.*', 'states:read:switch.*', 'services:call:light', 'services:call:switch', 'config:read'] },
  { id: 'mcp-look', get name() { return t('tk.p_mcp_look') }, get blurb() { return t('tk.b_mcp_look') }, kind: 'mcp', scopes: ['mcp', 'states:read:*', 'config:read', 'history:read'] },
  { id: 'mcp', get name() { return t('tk.p_mcp') }, get blurb() { return t('tk.b_mcp') }, kind: 'mcp', scopes: ['mcp', 'states:read:*', 'config:read', 'services:call:light'] },
  { id: 'mcp-automations', get name() { return t('tk.p_mcp_auto') }, get blurb() { return t('tk.b_mcp_auto') }, kind: 'mcp', scopes: ['mcp', 'states:read:*', 'config:read', 'history:read', 'automations:propose'] },
  { id: 'mcp-home', get name() { return t('tk.p_mcp_home') }, get blurb() { return t('tk.b_mcp_home') }, kind: 'mcp', scopes: ['mcp', 'states:read:*', 'config:read', 'history:read', 'services:call:*'] },
  { id: 'admin', get name() { return t('tk.p_admin') }, get blurb() { return t('tk.b_admin') }, kind: 'user', scopes: ['admin'] },
]

/** Is `scope` acceptable input for the template `info` (used by the custom builder)? */
export function isValidArg(info: ScopeInfo, arg: string): boolean {
  if (!info.pattern) return arg === ''
  if (info.scope.startsWith('services:call:')) return /^(\*|[a-z_][a-z0-9_]*(\.[a-z_][a-z0-9_]*)?)$/.test(arg)
  return /^(\*|[a-z_][a-z0-9_]*(\.(\*|[a-z0-9_]+\*?))?|[a-z_][a-z0-9_]*\*)$/.test(arg)
}

export function makeScope(info: ScopeInfo, arg?: string): string {
  return info.pattern ? info.scope.slice(0, info.scope.indexOf('<')) + (arg ?? '') : info.scope
}

export function generateTokenSecret(): string {
  const bytes = new Uint8Array(32)
  crypto.getRandomValues(bytes)
  let bin = ''
  for (const b of bytes) bin += String.fromCharCode(b)
  return TOKEN_PREFIX + btoa(bin).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '')
}
