import type { ActivityEntry } from './activity'
import { DEFAULT_SCOPES, generateTokenSecret, type CreateTokenRequest, type CreateTokenResult, type TokenRecord } from './model'

const DAY = 86_400_000
const iso = (msAgo: number) => new Date(Date.now() - msAgo).toISOString()

export function initialTokens(): TokenRecord[] {
  return [
    { id: 'tok_01JDKX9Q4Z8M2T6V0B3N5R7P1C', name: 'Hallway tablet', hint: 'k3Vq', scopes: ['states:read:*', 'history:read', 'config:read', 'dashboards:read'], created_at: iso(41 * DAY), created_by: 'owner', expires_at: new Date(Date.now() + 324 * DAY).toISOString(), last_used_at: iso(4 * 60_000), kind: 'user' },
    { id: 'tok_01JDKXA7M1F4Q9W2E6R8T0Y3U5', name: 'Bedside remote', hint: 'Q8xL', scopes: ['states:read:light.*', 'states:read:switch.*', 'services:call:light', 'services:call:switch', 'config:read'], created_at: iso(12 * DAY), created_by: 'owner', expires_at: null, last_used_at: iso(9 * 3_600_000), kind: 'user' },
    { id: 'tok_01JDKXB2C5V8B1N4M7Q0W3E6R9', name: 'Assistant on my laptop', hint: 'z1Ra', scopes: ['mcp', 'states:read:*', 'config:read', 'services:call:light'], created_at: iso(2 * DAY), created_by: 'owner', expires_at: new Date(Date.now() + 28 * DAY).toISOString(), last_used_at: iso(26 * 60_000), kind: 'mcp' },
    { id: 'tok_01JDKXC9T2Y5U8I1O4P7A0S3D6', name: 'Backup script', hint: 'Mn7e', scopes: ['admin'], created_at: iso(97 * DAY), created_by: 'owner', expires_at: null, last_used_at: iso(20 * DAY), kind: 'user' },
    // The assistant made itself a narrower token for one job.
    { id: 'tok_01JDKXD4G7H0J3K6L9Z2X5C8V1', name: 'Porch light helper', hint: 'Wd2s', scopes: ['states:read:light.porch', 'services:call:light'], created_at: iso(DAY), created_by: 'owner', expires_at: new Date(Date.now() + 6 * DAY).toISOString(), last_used_at: iso(3 * 3_600_000), kind: 'user', parent_id: 'tok_01JDKXB2C5V8B1N4M7Q0W3E6R9' },
  ]
}

let seq = 0
export function mockCreate(req: CreateTokenRequest): CreateTokenResult {
  const token = generateTokenSecret()
  const days = req.expires_in_days
  const record: TokenRecord = {
    id: `tok_01JDM${String(Date.now()).slice(-8)}${(seq++).toString(36).toUpperCase().padStart(4, '0')}`,
    name: req.name.trim() || 'Untitled token',
    hint: token.slice(-4),
    scopes: [...req.scopes],
    created_at: new Date().toISOString(),
    created_by: 'owner',
    expires_at: days === 'never' || days === undefined ? null : new Date(Date.now() + days * DAY).toISOString(),
    last_used_at: null,
    kind: req.kind ?? 'user',
  }
  return { token, record }
}

export const mockScopes = () => DEFAULT_SCOPES

/** Demo activity: the MCP token turned on the porch light and started a scene. */
/** Settings changes and server starts, as Settings › Audit log lists them. */
export function mockAudit(before?: string): ActivityEntry[] {
  const owner: ActivityEntry['actor'] = { user_name: 'Owner', token_kind: 'user', via: 'websocket' }
  const system: ActivityEntry['actor'] = { user_name: 'Runewatt', token_kind: 'system', via: 'system', token_id: 'system', token_name: 'Runewatt' }
  const change = (minAgo: number, command: string, target: NonNullable<ActivityEntry['target']>, fields: string[] = [], error?: string): ActivityEntry => ({
    time: iso(minAgo * 60_000), kind: 'change', context_id: `a${minAgo}`, direct: true, actor: owner, command, target, fields, ok: !error, ...(error ? { error } : {}),
  })
  const all: ActivityEntry[] = [
    change(4, 'config/entity_registry/update', { entity_id: 'light.porch', name: 'Porch' }, ['icon']),
    change(12, 'runewatt/dashboards/save', { 'dashboard.id': 'home', 'dashboard.title': 'Home' }, ['dashboard.sections']),
    change(40, 'runewatt/plugins/install', { ref: 'runewatt.hue' }),
    change(41, 'config/area_registry/delete', { area_id: 'attic' }, [], 'Area not found'),
    change(90, 'runewatt/tokens/create', { name: 'Claude', kind: 'mcp' }),
    { time: iso(180 * 60_000), kind: 'system', context_id: 's1', direct: true, actor: system, event: 'updated', detail: { version: '0.8.9', previous: '0.8.1' } },
  ]
  return before ? all.filter((e) => e.time < before) : all
}

export function mockActivity(tokens: TokenRecord[], tokenId?: string): ActivityEntry[] {
  const out: ActivityEntry[] = []
  for (const t of tokens) {
    if (tokenId && t.id !== tokenId) continue
    const actor: ActivityEntry['actor'] = { user_name: 'Owner', token_kind: t.kind, via: t.kind === 'mcp' ? 'mcp' : 'websocket', token_id: t.id, token_name: t.name }
    const at = (minAgo: number) => iso(minAgo * 60_000)
    if (t.kind === 'mcp') {
      out.push(
        { time: at(26), kind: 'state_changed', context_id: 'c1', direct: true, actor, entity_id: 'light.porch', from: 'off', to: 'on' },
        { time: at(26.01), kind: 'service_call', context_id: 'c1', direct: true, actor, domain: 'light', service: 'turn_on', entity_ids: ['light.porch'] },
        { time: at(31), kind: 'state_changed', context_id: 'c2', direct: false, actor, entity_id: 'light.living_room_lamp', from: 'on', to: 'off' },
        { time: at(31.01), kind: 'service_call', context_id: 'c2', direct: true, actor, domain: 'scene', service: 'turn_on', entity_ids: ['scene.movie_night'] },
      )
    } else if (t.last_used_at && Date.now() - Date.parse(t.last_used_at) < 3_600_000) {
      out.push({ time: t.last_used_at, kind: 'service_call', context_id: `c-${t.id}`, direct: true, actor, domain: 'light', service: 'toggle', entity_ids: ['light.kitchen'] })
    }
  }
  return out.sort((a, b) => b.time.localeCompare(a.time))
}
