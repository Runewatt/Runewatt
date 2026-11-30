import { describe, expect, it } from 'vitest'
import { changedBy, describeActivity, type ActivityEntry } from './activity'
import { initialTokens, mockActivity } from './mockTokens'

const actor = { user_name: 'Owner', token_kind: 'mcp', via: 'mcp' } as const
const base = { time: '2026-11-26T10:00:00Z', context_id: 'c', direct: true, actor }

describe('describeActivity', () => {
  const names: Record<string, string> = { 'light.porch': 'Porch', 'lock.door': 'Front door' }
  const nameOf = (id: string) => names[id] ?? id

  it('says what a service call did and to what', () => {
    const e: ActivityEntry = { ...base, kind: 'service_call', domain: 'light', service: 'turn_on', entity_ids: ['light.porch'] }
    expect(describeActivity(e, nameOf)).toBe('Called light.turn_on for Porch')
    const many: ActivityEntry = { ...e, entity_ids: ['light.a', 'light.b', 'light.c', 'light.d', 'light.e'] }
    expect(describeActivity(many, nameOf)).toBe('Called light.turn_on for light.a, light.b, light.c and 2 more')
    expect(describeActivity({ ...e, domain: 'notify', service: 'phone', entity_ids: [] })).toBe('Called notify.phone')
  })

  it('describes state changes, appearances and removals', () => {
    const e: ActivityEntry = { ...base, kind: 'state_changed', entity_id: 'lock.door', from: 'locked', to: 'unlocked' }
    expect(describeActivity(e, nameOf)).toBe('Front door: locked → unlocked')
    expect(describeActivity({ ...e, from: null, to: 'heat_cool' }, nameOf)).toBe('Front door appeared as heat cool')
    expect(describeActivity({ ...e, to: null }, nameOf)).toBe('Front door was removed')
  })

  it('names fired events', () => {
    expect(describeActivity({ ...base, kind: 'event', event_type: 'garage_opened' })).toBe('Fired garage opened')
  })
})

describe('mockActivity', () => {
  it('lists only the asked token, newest first', () => {
    const tokens = initialTokens()
    const agent = tokens.find((t) => t.kind === 'mcp')!
    const list = mockActivity(tokens, agent.id)
    expect(list.length).toBeGreaterThan(0)
    expect(list.every((e) => e.actor.token_id === agent.id && e.actor.via === 'mcp')).toBe(true)
    expect([...list].sort((a, b) => b.time.localeCompare(a.time))).toEqual(list)
  })
})

describe('changedBy', () => {
  const entry = (actor: Partial<ActivityEntry['actor']>): ActivityEntry => ({
    time: '2026-11-28T12:00:00Z',
    kind: 'state_changed',
    context_id: 'c',
    direct: true,
    actor: { user_name: 'Sam', token_kind: 'user', via: 'websocket', ...actor },
  })
  it('says who and how', () => {
    expect(changedBy(entry({}))).toBe('by Sam, from the app')
    expect(changedBy(entry({ via: 'rest' }))).toBe('by Sam, through the REST API')
    expect(changedBy(entry({ via: 'mcp', token_kind: 'mcp', token_name: 'Claude' }))).toBe('by Claude over MCP')
    expect(changedBy(entry({ via: 'automation', token_kind: 'automation', token_name: 'Porch at sunset' }))).toBe('by the Porch at sunset automation')
    expect(changedBy(entry({ token_kind: 'share' }))).toBe('from a shared dashboard')
    expect(changedBy(entry({ via: 'automation', token_kind: 'script', token_name: 'Movie night' }))).toBe('by the Movie night script')
    expect(changedBy(entry({ via: 'voice', token_kind: 'satellite', token_name: 'Kitchen' }))).toBe('by voice, on Kitchen')
    expect(changedBy(entry({ via: 'voice', token_kind: 'satellite' }))).toBe('by voice')
  })
})
