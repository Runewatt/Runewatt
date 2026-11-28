// A realistic OpenAPI document for demo mode, matching docs/contracts/v0.3-api.md.
// The live server generates its own from code; this sample only exists so the developer page
// has something truthful-looking to show without a backend.
import type { OpenApiDoc, Operation, Parameter, Schema } from './openapi'

const ref = (name: string): Schema => ({ $ref: `#/components/schemas/${name}` })
const json = (schema: Schema, description = 'OK') => ({ description, content: { 'application/json': { schema } } })
const path = (name: string, description: string): Parameter => ({ name, in: 'path', required: true, description, schema: { type: 'string' } })
const body = (schema: Schema) => ({ required: true, content: { 'application/json': { schema } } })

function op(tag: string, operationId: string, summary: string, scope: string, extra: Partial<Operation> = {}): Operation {
  return { tags: [tag], operationId, summary, 'x-runewatt-scope': scope, responses: { '200': json({ type: 'object' }) }, ...extra }
}

export const SAMPLE_OPENAPI: OpenApiDoc = {
  openapi: '3.1.0',
  info: { title: 'Runewatt API', version: '0.3.0', description: 'Home Assistant compatible REST API plus Runewatt extensions. Every operation names the permission it needs.' },
  tags: [
    { name: 'states', description: 'Read and set entity states' },
    { name: 'services', description: 'List and call actions (services)' },
    { name: 'events', description: 'List and fire events' },
    { name: 'config', description: 'Home settings and server status' },
    { name: 'history', description: 'Past states of entities' },
    { name: 'registries', description: 'Areas, devices and entity settings' },
    { name: 'plugins', description: 'Installed plugins and the catalog' },
    { name: 'dashboards', description: 'Dashboard layouts and themes' },
    { name: 'tokens', description: 'Scoped access tokens' },
    { name: 'mcp', description: 'Model Context Protocol endpoint for AI agents' },
  ],
  paths: {
    '/api/': { get: op('config', 'api_status', 'Check the API is running', 'config:read', { responses: { '200': json({ type: 'object', properties: { message: { type: 'string', example: 'API running.' } } }) } }) },
    '/api/config': { get: op('config', 'get_config', 'Home name, location, units, version and loaded components', 'config:read', { responses: { '200': json(ref('Config')) } }) },
    '/api/core/state': { get: op('config', 'get_core_state', 'Whether the server is starting, running or stopping', 'config:read') },
    '/api/states': { get: op('states', 'list_states', 'Every entity the token can see', 'states:read:<entity_id>', { responses: { '200': json({ type: 'array', items: ref('State') }) } }) },
    '/api/states/{entity_id}': {
      get: op('states', 'get_state', 'One entity’s current state', 'states:read:<entity_id>', { parameters: [path('entity_id', 'For example light.kitchen')], responses: { '200': json(ref('State')), '404': { description: 'Unknown or not visible to this token' } } }),
      post: op('states', 'set_state', 'Set an entity’s state record (does not control the device)', 'admin', { parameters: [path('entity_id', 'Entity to write')], requestBody: body(ref('StateWrite')), responses: { '200': json(ref('State')), '201': json(ref('State'), 'Created') } }),
      delete: op('states', 'remove_state', 'Remove an entity’s state record', 'admin', { parameters: [path('entity_id', 'Entity to remove')] }),
    },
    '/api/services': { get: op('services', 'list_services', 'Actions grouped by domain, with their fields', 'config:read') },
    '/api/services/{domain}/{service}': {
      post: op('services', 'call_service', 'Run an action, such as light.turn_on', 'services:call:<domain>', {
        parameters: [path('domain', 'For example light'), path('service', 'For example turn_on'), { name: 'return_response', in: 'query', description: 'Include the action’s response data', schema: { type: 'boolean' } }],
        requestBody: body(ref('ServiceData')),
        responses: { '200': json({ type: 'array', items: ref('State') }, 'States changed by the call') },
      }),
    },
    '/api/events': { get: op('events', 'list_events', 'Event types with listener counts', 'events:subscribe:*') },
    '/api/events/{event_type}': { post: op('events', 'fire_event', 'Fire an event', 'events:fire:<event_type>', { parameters: [path('event_type', 'Event type to fire')], requestBody: body({ type: 'object', additionalProperties: true }) }) },
    '/api/history/period/{timestamp}': {
      get: op('history', 'history_period', 'State history from a point in time', 'history:read', {
        parameters: [path('timestamp', 'ISO 8601 start time'), { name: 'filter_entity_id', in: 'query', required: true, description: 'Comma-separated entity ids', schema: { type: 'string' } }, { name: 'end_time', in: 'query', schema: { type: 'string', format: 'date-time' } }],
        responses: { '200': json({ type: 'array', items: { type: 'array', items: ref('State') } }) },
      }),
    },
    '/api/runewatt/registry/areas': { get: op('registries', 'list_areas', 'Areas (rooms)', 'registry:read', { responses: { '200': json({ type: 'array', items: ref('Area') }) } }) },
    '/api/runewatt/registry/devices': { get: op('registries', 'list_devices', 'Devices, in Home Assistant’s 2026.8 shape', 'registry:read') },
    '/api/runewatt/registry/entities/{entity_id}': { patch: op('registries', 'update_entity', 'Rename, move, hide or disable an entity', 'registry:write', { parameters: [path('entity_id', 'Entity to change')], requestBody: body({ type: 'object', properties: { name: { type: 'string' }, area_id: { type: 'string' }, hidden: { type: 'boolean' } } }) }) },
    '/api/runewatt/plugins': { get: op('plugins', 'list_plugins', 'Installed plugins with status and resource use', 'plugins:read') },
    '/api/runewatt/plugins/install': { post: op('plugins', 'install_plugin', 'Install a plugin with the permissions you grant', 'plugins:manage', { requestBody: body({ type: 'object', required: ['ref', 'grants'], properties: { ref: { type: 'string' }, grants: { type: 'array', items: { type: 'string' } }, accept_changes: { type: 'boolean' } } }) }) },
    '/api/runewatt/plugins/{plugin_id}': { delete: op('plugins', 'uninstall_plugin', 'Uninstall a plugin', 'plugins:manage', { parameters: [path('plugin_id', 'Reverse-DNS plugin id')] }) },
    '/api/runewatt/dashboards': { get: op('dashboards', 'list_dashboards', 'Dashboards you can open', 'dashboards:read') },
    '/api/runewatt/dashboards/{dashboard_id}': {
      get: op('dashboards', 'get_dashboard', 'One dashboard’s layout and theme', 'dashboards:read', { parameters: [path('dashboard_id', 'Dashboard id')] }),
      put: op('dashboards', 'save_dashboard', 'Save a dashboard', 'dashboards:write', { parameters: [path('dashboard_id', 'Dashboard id')], requestBody: body({ type: 'object' }) }),
    },
    '/api/runewatt/tokens': {
      get: op('tokens', 'list_tokens', 'Tokens you created (never the secret)', 'tokens:manage', { responses: { '200': json({ type: 'array', items: ref('TokenRecord') }) } }),
      post: op('tokens', 'create_token', 'Create a token. The secret is returned once.', 'tokens:manage', { requestBody: body(ref('CreateTokenRequest')), responses: { '200': json(ref('CreateTokenResult')) } }),
    },
    '/api/runewatt/tokens/scopes': { get: op('tokens', 'list_scopes', 'Every permission a token can hold, with its risk', 'tokens:manage', { responses: { '200': json({ type: 'array', items: ref('ScopeInfo') }) } }) },
    '/api/runewatt/tokens/{token_id}': { delete: op('tokens', 'revoke_token', 'Revoke a token and close its live sessions', 'tokens:manage', { parameters: [path('token_id', 'Token id (tok_…)')] }) },
    '/api/mcp': { post: op('mcp', 'mcp', 'MCP Streamable HTTP transport (JSON-RPC 2.0)', 'mcp', { requestBody: body({ type: 'object', description: 'A JSON-RPC 2.0 request or batch' }) }) },
  },
  components: {
    schemas: {
      Context: { type: 'object', required: ['id'], properties: { id: { type: 'string', description: 'ULID' }, parent_id: { type: ['string', 'null'] }, user_id: { type: ['string', 'null'] } } },
      State: {
        type: 'object',
        required: ['entity_id', 'state', 'attributes', 'last_changed', 'last_updated', 'context'],
        properties: {
          entity_id: { type: 'string', example: 'light.kitchen' },
          state: { type: 'string', description: 'At most 255 characters', example: 'on' },
          attributes: { type: 'object', additionalProperties: true },
          last_changed: { type: 'string', format: 'date-time', description: 'Moves only when the state string changes' },
          last_reported: { type: 'string', format: 'date-time' },
          last_updated: { type: 'string', format: 'date-time', description: 'Moves when state or attributes change' },
          context: ref('Context'),
        },
      },
      StateWrite: { type: 'object', required: ['state'], properties: { state: { type: 'string' }, attributes: { type: 'object', additionalProperties: true }, force_update: { type: 'boolean' } } },
      ServiceData: { type: 'object', description: 'Action fields plus an optional target', properties: { entity_id: { oneOf: [{ type: 'string' }, { type: 'array', items: { type: 'string' } }] }, area_id: { type: 'string' }, device_id: { type: 'string' } }, additionalProperties: true },
      Config: { type: 'object', properties: { location_name: { type: 'string' }, latitude: { type: 'number' }, longitude: { type: 'number' }, unit_system: { type: 'object' }, time_zone: { type: 'string' }, version: { type: 'string' }, components: { type: 'array', items: { type: 'string' } } } },
      Area: { type: 'object', properties: { area_id: { type: 'string' }, name: { type: 'string' }, floor_id: { type: ['string', 'null'] }, icon: { type: ['string', 'null'] } } },
      ScopeInfo: { type: 'object', required: ['scope', 'title', 'risk', 'pattern'], properties: { scope: { type: 'string', example: 'states:read:<glob>' }, title: { type: 'string' }, description: { type: 'string' }, risk: { enum: ['low', 'review', 'high'] }, pattern: { type: 'boolean' } } },
      TokenRecord: {
        type: 'object',
        properties: {
          id: { type: 'string', example: 'tok_01JD…' },
          name: { type: 'string' },
          hint: { type: 'string', description: 'Last 4 characters' },
          scopes: { type: 'array', items: { type: 'string' } },
          created_at: { type: 'string', format: 'date-time' },
          created_by: { type: 'string' },
          expires_at: { type: ['string', 'null'], format: 'date-time' },
          last_used_at: { type: ['string', 'null'], format: 'date-time' },
          kind: { enum: ['user', 'mcp', 'card'] },
        },
      },
      CreateTokenRequest: { type: 'object', required: ['name', 'scopes'], properties: { name: { type: 'string' }, scopes: { type: 'array', items: { type: 'string' } }, expires_in_days: { oneOf: [{ type: 'integer' }, { enum: ['never'] }] }, kind: { enum: ['user', 'mcp', 'card'] } } },
      CreateTokenResult: { type: 'object', properties: { token: { type: 'string', description: 'runewatt_…, shown once' }, record: ref('TokenRecord') } },
    },
  },
  'x-runewatt-websocket': [
    { name: 'get_states', summary: 'Every visible entity', scope: 'states:read:<entity_id>', result: { type: 'array', items: ref('State') } },
    { name: 'subscribe_entities', summary: 'Compressed state stream (a / c / r diffs)', scope: 'states:read:<entity_id>', subscription: true, params: { type: 'object', properties: { entity_ids: { type: 'array', items: { type: 'string' } } } } },
    { name: 'call_service', summary: 'Run an action', scope: 'services:call:<domain>', params: { type: 'object', required: ['domain', 'service'], properties: { domain: { type: 'string' }, service: { type: 'string' }, service_data: { type: 'object' }, target: { type: 'object' }, return_response: { type: 'boolean' } } }, result: { type: 'object', properties: { context: ref('Context'), response: { type: 'object' } } } },
    { name: 'subscribe_events', summary: 'Events of one type (all types needs events:subscribe:*)', scope: 'events:subscribe:<event_type>', subscription: true, params: { type: 'object', properties: { event_type: { type: 'string' } } } },
    { name: 'fire_event', summary: 'Fire an event', scope: 'events:fire:<event_type>', params: { type: 'object', required: ['event_type'], properties: { event_type: { type: 'string' }, event_data: { type: 'object' } } } },
    { name: 'get_config', summary: 'Home settings', scope: 'config:read', result: ref('Config') },
    { name: 'get_services', summary: 'Actions by domain', scope: 'config:read' },
    { name: 'config/entity_registry/list_for_display', summary: 'Compact entity registry for UIs', scope: 'registry:read' },
    { name: 'history/history_during_period', summary: 'State history in a time window', scope: 'history:read', params: { type: 'object', required: ['start_time', 'entity_ids'], properties: { start_time: { type: 'string', format: 'date-time' }, end_time: { type: 'string', format: 'date-time' }, entity_ids: { type: 'array', items: { type: 'string' } } } } },
    { name: 'runewatt/plugins/list', summary: 'Installed plugins', scope: 'plugins:read' },
    { name: 'runewatt/plugins/install', summary: 'Install with grants', scope: 'plugins:manage', params: { type: 'object', required: ['ref', 'grants'], properties: { ref: { type: 'string' }, grants: { type: 'array', items: { type: 'string' } } } } },
    { name: 'runewatt/plugins/subscribe', summary: 'Live plugin status and resource use', scope: 'plugins:read', subscription: true },
    { name: 'runewatt/tokens/scopes', summary: 'Permission catalog', scope: 'tokens:manage', result: { type: 'array', items: ref('ScopeInfo') } },
    { name: 'runewatt/tokens/list', summary: 'Your tokens', scope: 'tokens:manage', result: { type: 'array', items: ref('TokenRecord') } },
    { name: 'runewatt/tokens/create', summary: 'Create a token (secret returned once)', scope: 'tokens:manage', params: ref('CreateTokenRequest'), result: ref('CreateTokenResult') },
    { name: 'runewatt/tokens/revoke', summary: 'Revoke a token', scope: 'tokens:manage', params: { type: 'object', required: ['token_id'], properties: { token_id: { type: 'string', description: 'Not `id`, which is the message id' } } } },
  ],
}
