import { describe, expect, it } from 'vitest'
import { SAMPLE_OPENAPI } from './sampleOpenapi'
import { areasOf, deref, flattenOperations, matchesQuery, typeLabel } from './openapi'
import { parseScope } from '@/tokens/model'

describe('OpenAPI helpers (sample document)', () => {
  const ops = flattenOperations(SAMPLE_OPENAPI)

  it('groups operations into the contract areas, in tag order', () => {
    expect(areasOf(SAMPLE_OPENAPI).map((a) => a.name)).toEqual(['states', 'services', 'events', 'config', 'history', 'registries', 'plugins', 'dashboards', 'tokens', 'mcp'])
  })
  it('every operation names a permission the token model understands', () => {
    for (const o of ops) {
      const scope = o['x-runewatt-scope']!
      expect(scope, `${o.method} ${o.path}`).toBeTruthy()
      const concrete = scope.replace(/<[^>]+>/, 'x')
      expect(parseScope(concrete).info, scope).not.toBeNull()
    }
  })
  it('every WebSocket command names a permission too', () => {
    for (const c of SAMPLE_OPENAPI['x-runewatt-websocket']!) expect(parseScope(c.scope.replace(/<[^>]+>/, 'x')).info, c.name).not.toBeNull()
  })
  it('search matches path, summary and scope words', () => {
    expect(ops.filter((o) => matchesQuery(o, 'tokens post')).map((o) => o.operationId)).toEqual(['create_token'])
    expect(ops.filter((o) => matchesQuery(o, 'services:call')).map((o) => o.operationId)).toEqual(['call_service'])
  })
  it('resolves references and labels types', () => {
    const state = deref(SAMPLE_OPENAPI, { $ref: '#/components/schemas/State' })
    expect(state?.required).toContain('entity_id')
    expect(typeLabel(SAMPLE_OPENAPI, { type: 'array', items: { $ref: '#/components/schemas/State' } })).toBe('State[]')
    expect(deref(SAMPLE_OPENAPI, { $ref: 'https://evil.example/schema' })).toBeUndefined()
  })
  it('token revoke does not reuse the WebSocket message id field', () => {
    const revoke = SAMPLE_OPENAPI['x-runewatt-websocket']!.find((c) => c.name === 'runewatt/tokens/revoke')!
    expect(Object.keys(revoke.params?.properties ?? {})).toEqual(['token_id'])
  })
})
