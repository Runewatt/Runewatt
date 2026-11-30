import { describe, expect, it } from 'vitest'
import { PRESETS, TOKEN_PREFIX, descendants, madeBy, type TokenRecord, describeScope, generateTokenSecret, isValidArg, makeScope, parseScope, scopeRisk, tokenRisk, DEFAULT_SCOPES } from './model'

describe('scope risk', () => {
  it.each([
    ['states:read:*', 'review'],
    ['states:read:light.*', 'low'],
    ['states:read:sensor.kitchen_temperature', 'low'],
    ['services:call:light', 'review'],
    ['services:call:light.turn_on', 'review'],
    ['services:call:lock', 'high'],
    ['services:call:lock.unlock', 'high'],
    ['services:call:alarm_control_panel', 'high'],
    ['services:call:cover', 'high'],
    ['services:call:*', 'high'],
    ['events:subscribe:state_changed', 'low'],
    ['events:subscribe:call_service', 'low'],
    ['events:subscribe:zha_event', 'review'],
    ['events:subscribe:*', 'review'],
    ['events:fire:my_event', 'high'],
    ['config:read', 'low'],
    ['mcp', 'low'],
    ['registry:write', 'high'],
    ['tokens:manage', 'high'],
    ['admin', 'high'],
    ['something:unknown', 'high'],
  ])('%s is %s', (scope, risk) => {
    expect(scopeRisk(scope)).toBe(risk)
  })

  it('a token is as risky as its riskiest scope', () => {
    expect(tokenRisk(['config:read', 'mcp'])).toBe('low')
    expect(tokenRisk(['config:read', 'states:read:*'])).toBe('review')
    expect(tokenRisk(['config:read', 'services:call:lock'])).toBe('high')
  })
})

describe('presets', () => {
  const byId = Object.fromEntries(PRESETS.map((p) => [p.id, p]))
  it('read-only dashboard can see everything and change nothing', () => {
    expect(byId.readonly!.scopes).toContain('states:read:*')
    expect(byId.readonly!.scopes.some((s) => s.startsWith('services:call:'))).toBe(false)
    expect(tokenRisk(byId.readonly!.scopes)).toBe('review')
  })
  it('lights preset is limited to lights and switches', () => {
    expect(byId.lights!.scopes).toEqual(['states:read:light.*', 'states:read:switch.*', 'services:call:light', 'services:call:switch', 'config:read'])
  })
  it('MCP preset includes the mcp scope and only light control', () => {
    expect(byId.mcp!.kind).toBe('mcp')
    expect(byId.mcp!.scopes).toEqual(['mcp', 'states:read:*', 'config:read', 'services:call:light'])
  })
  it('AI assistant presets are MCP tokens, and only the home one controls devices', () => {
    const agents = PRESETS.filter((p) => p.id.startsWith('mcp'))
    expect(agents.map((p) => p.id)).toEqual(['mcp-look', 'mcp', 'mcp-automations', 'mcp-home'])
    for (const p of agents) expect([p.kind, p.scopes[0]]).toEqual(['mcp', 'mcp'])
    expect(byId['mcp-look']!.scopes.some((s) => s.startsWith('services:call:'))).toBe(false)
    expect(byId['mcp-automations']!.scopes).toContain('automations:propose')
    expect(byId['mcp-automations']!.scopes.some((s) => s.startsWith('services:call:'))).toBe(false)
    expect(byId['mcp-home']!.scopes).toContain('services:call:*')
    expect(byId['mcp-home']!.scopes).not.toContain('admin')
  })
  it('full admin is a single admin scope and high risk', () => {
    expect(byId.admin!.scopes).toEqual(['admin'])
    expect(tokenRisk(byId.admin!.scopes)).toBe('high')
  })
  it('every preset scope is known to the catalog', () => {
    for (const p of PRESETS) for (const s of p.scopes) expect(parseScope(s).info, s).not.toBeNull()
  })
})

describe('scope helpers', () => {
  const read = DEFAULT_SCOPES.find((c) => c.scope === 'states:read:<glob>')!
  const call = DEFAULT_SCOPES.find((c) => c.scope === 'services:call:<domain>')!
  it('builds and parses pattern scopes', () => {
    expect(makeScope(read, 'light.*')).toBe('states:read:light.*')
    expect(parseScope('states:read:light.*')).toEqual({ info: read, arg: 'light.*' })
  })
  it('validates arguments', () => {
    expect(isValidArg(read, 'light.*')).toBe(true)
    expect(isValidArg(read, '*')).toBe(true)
    expect(isValidArg(read, 'sensor.kitchen_*')).toBe(true)
    expect(isValidArg(read, '../etc')).toBe(false)
    expect(isValidArg(call, 'light')).toBe(true)
    expect(isValidArg(call, 'light.turn_on')).toBe(true)
    expect(isValidArg(call, 'light.*.x')).toBe(false)
  })
  it('describes scopes in plain words', () => {
    expect(describeScope('states:read:*')).toBe('See every device')
    expect(describeScope('services:call:light')).toBe('Control light devices')
    expect(describeScope('services:call:lock.unlock')).toBe('Run lock.unlock')
    expect(describeScope('config:read')).toBe('Read home settings')
  })
  it('generates runewatt_ tokens with 256 bits of base64url', () => {
    const t = generateTokenSecret()
    expect(t.startsWith(TOKEN_PREFIX)).toBe(true)
    expect(t.slice(TOKEN_PREFIX.length)).toMatch(/^[A-Za-z0-9_-]{43}$/)
    expect(generateTokenSecret()).not.toBe(t)
  })
})

describe('requirements published by the API', () => {
  it('treats non-grantable requirements as low risk', () => {
    expect(scopeRisk('authenticated')).toBe('low')
    expect(scopeRisk('none')).toBe('low')
    expect(describeScope('authenticated')).toBe('Any valid token')
  })
  it('uses the lower bar for "either" requirements', () => {
    expect(scopeRisk('states:read:<glob> | registry:read')).toBe('low')
    expect(describeScope('states:read:<glob> | registry:read')).toContain(' or ')
  })
})

describe('token lineage', () => {
  const tok = (id: string, parent_id: string | null = null): TokenRecord => ({ id, name: id, hint: 'x', scopes: ['config:read'], created_at: '', created_by: 'owner', expires_at: null, last_used_at: null, kind: 'user', parent_id })
  const list = [tok('a'), tok('b', 'a'), tok('c', 'b'), tok('d', 'a'), tok('e'), tok('f', 'zzz')]

  it('finds every token a token made, all the way down', () => {
    expect(descendants(list, 'a').map((t) => t.id).sort()).toEqual(['b', 'c', 'd'])
    expect(descendants(list, 'b').map((t) => t.id)).toEqual(['c'])
    expect(descendants(list, 'e')).toEqual([])
  })

  it('stops on a loop instead of spinning', () => {
    const loop = [tok('x', 'y'), tok('y', 'x')]
    expect(descendants(loop, 'x').map((t) => t.id)).toEqual(['y'])
  })

  it('says who made a token', () => {
    expect(madeBy(list, list[0]!)).toEqual({ kind: 'you' })
    expect(madeBy(list, list[1]!)).toEqual({ kind: 'token', token: list[0] })
    expect(madeBy(list, list[5]!)).toEqual({ kind: 'gone' })
  })
})
