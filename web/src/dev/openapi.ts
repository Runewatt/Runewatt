// The slice of OpenAPI 3.1 the developer page reads, plus Runewatt's extensions
// (`x-runewatt-scope`, `x-runewatt-websocket`). See docs/contracts/v0.3-api.md section 2.

export interface Schema {
  $ref?: string
  type?: string | string[]
  description?: string
  properties?: Record<string, Schema>
  required?: string[]
  items?: Schema
  enum?: unknown[]
  oneOf?: Schema[]
  anyOf?: Schema[]
  additionalProperties?: boolean | Schema
  format?: string
  example?: unknown
  nullable?: boolean
}

export interface Parameter {
  name: string
  in: 'path' | 'query' | 'header'
  required?: boolean
  description?: string
  schema?: Schema
}

export interface Operation {
  operationId?: string
  summary?: string
  description?: string
  tags?: string[]
  parameters?: Parameter[]
  requestBody?: { required?: boolean; content?: Record<string, { schema?: Schema }> }
  responses?: Record<string, { description?: string; content?: Record<string, { schema?: Schema }> }>
  'x-runewatt-scope'?: string
}

export interface WsCommand {
  name: string
  summary?: string
  scope: string
  params?: Schema
  result?: Schema
  subscription?: boolean
}

export interface OpenApiDoc {
  openapi: string
  info: { title: string; version: string; description?: string }
  tags?: { name: string; description?: string }[]
  paths: Record<string, Partial<Record<HttpMethod, Operation>>>
  components?: { schemas?: Record<string, Schema> }
  'x-runewatt-websocket'?: WsCommand[]
}

export const HTTP_METHODS = ['get', 'post', 'put', 'patch', 'delete'] as const
export type HttpMethod = (typeof HTTP_METHODS)[number]

export interface FlatOperation extends Operation {
  method: HttpMethod
  path: string
  area: string
}

/** Every operation as a flat list, each assigned to its first tag (its "area"). */
export function flattenOperations(doc: OpenApiDoc): FlatOperation[] {
  const out: FlatOperation[] = []
  for (const [path, item] of Object.entries(doc.paths ?? {})) {
    for (const method of HTTP_METHODS) {
      const op = item?.[method]
      if (!op) continue
      out.push({ ...op, method, path, area: op.tags?.[0] ?? 'other' })
    }
  }
  return out
}

export interface Area {
  name: string
  description: string
  count: number
}

export function areasOf(doc: OpenApiDoc, ops = flattenOperations(doc)): Area[] {
  const desc = new Map((doc.tags ?? []).map((t) => [t.name, t.description ?? '']))
  const counts = new Map<string, number>()
  for (const o of ops) counts.set(o.area, (counts.get(o.area) ?? 0) + 1)
  const order = (doc.tags ?? []).map((t) => t.name)
  return [...counts.entries()]
    .sort(([a], [b]) => (order.indexOf(a) + 1 || 999) - (order.indexOf(b) + 1 || 999) || a.localeCompare(b))
    .map(([name, count]) => ({ name, count, description: desc.get(name) ?? '' }))
}

/** Case-insensitive match over path, summary, operationId and scope. */
export function matchesQuery(op: FlatOperation, q: string): boolean {
  if (!q.trim()) return true
  const hay = `${op.method} ${op.path} ${op.summary ?? ''} ${op.operationId ?? ''} ${op['x-runewatt-scope'] ?? ''}`.toLowerCase()
  return q.toLowerCase().split(/\s+/).filter(Boolean).every((w) => hay.includes(w))
}

/** Follow a local `#/components/schemas/X` reference. Cycles stop at `depth`. */
export function deref(doc: OpenApiDoc, s: Schema | undefined): Schema | undefined {
  if (!s?.$ref) return s
  const m = /^#\/components\/schemas\/(.+)$/.exec(s.$ref)
  return m ? doc.components?.schemas?.[m[1]!] : undefined
}

export function refName(s: Schema | undefined): string | null {
  const m = s?.$ref ? /([^/]+)$/.exec(s.$ref) : null
  return m ? m[1]! : null
}

export function typeLabel(doc: OpenApiDoc, s: Schema | undefined): string {
  if (!s) return 'any'
  const name = refName(s)
  if (name) return name
  if (s.enum) return s.enum.map((v) => JSON.stringify(v)).join(' | ')
  if (s.oneOf || s.anyOf) return (s.oneOf ?? s.anyOf)!.map((x) => typeLabel(doc, x)).join(' | ')
  const t = Array.isArray(s.type) ? s.type.join(' | ') : s.type
  if (t === 'array') return `${typeLabel(doc, s.items)}[]`
  if (t === 'object' && !s.properties && s.additionalProperties && typeof s.additionalProperties === 'object')
    return `map<string, ${typeLabel(doc, s.additionalProperties)}>`
  return (t ?? 'object') + (s.format ? ` (${s.format})` : '')
}

/** Where to fetch the live document. Any valid token may read it (contract section 2). */
export async function fetchOpenApi(baseUrl: string, token: string, signal?: AbortSignal): Promise<OpenApiDoc> {
  const res = await fetch(`${baseUrl}/api/openapi.json`, { headers: { Authorization: `Bearer ${token}` }, signal })
  if (res.status === 404) throw new Error('This server does not publish an API description yet.')
  if (!res.ok) throw new Error(`The server answered ${res.status} for /api/openapi.json.`)
  const body = (await res.json()) as OpenApiDoc
  if (!body || typeof body !== 'object' || !body.paths) throw new Error('The API description is not a valid OpenAPI document.')
  return body
}

export interface McpTool {
  name: string
  summary: string
  input: string
}

/** The MCP tools. Reads and changes are separate tools so an MCP client can allow reads and confirm changes. */
export const MCP_TOOLS: McpTool[] = [
  { name: 'list_api_areas', summary: 'Lists the API areas with a one-line description and how many operations each has.', input: '{}' },
  { name: 'describe_api', summary: 'Shows the operations in an area, or one operation’s parameters, body, response and required permission.', input: '{ "area"?: string, "operation_id"?: string }' },
  { name: 'read_api', summary: 'Runs one read-only (GET) operation as the token: states, history, registries. Changes nothing, so an MCP client can allow it without asking.', input: '{ "operation_id": string, "path_params"?: {…}, "query"?: {…} }' },
  { name: 'run_api', summary: 'Runs one operation that changes something as the token: control a device, edit a dashboard. Permissions are checked by the server.', input: '{ "operation_id": string, "path_params"?: {…}, "query"?: {…}, "body"?: {…} }' },
  { name: 'find_entities', summary: 'Searches the devices the token can see by name, type or room.', input: '{ "query": string, "domain"?: string, "area"?: string, "limit"?: number }' },
]
