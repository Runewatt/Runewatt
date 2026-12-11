import type { EntityRegistryEntry } from '@/ha/registry'
import type { HassEntities } from '@/ha/types'
import type { Block } from './types'

export interface DeviceAction {
  deviceId: string
  entityId: string
  domain: string
  type: string
  subtype: string
}

export function actionKey(action: Pick<DeviceAction, 'domain' | 'type' | 'subtype'>): string {
  return JSON.stringify([action.domain, action.type, action.subtype])
}

export function discoveredActions(registry: EntityRegistryEntry[], states: HassEntities): DeviceAction[] {
  const found = new Map<string, DeviceAction>()
  for (const entity of registry) {
    if (!entity.device_id || entity.disabled_by || !entity.entity_id.startsWith('event.')) continue
    const definitions = states[entity.entity_id]?.attributes.device_triggers
    if (!Array.isArray(definitions) || definitions.length > 256) continue
    for (const value of definitions) {
      if (!value || typeof value !== 'object' || !['domain', 'type', 'subtype'].every((key) => typeof value[key] === 'string' && value[key].trim() && new TextEncoder().encode(value[key]).length <= 255 && !/[\u0000-\u001f\u007f-\u009f]/u.test(value[key]))) continue
      const action: DeviceAction = { deviceId: entity.device_id, entityId: entity.entity_id, domain: value.domain, type: value.type, subtype: value.subtype }
      found.set(JSON.stringify([action.deviceId, actionKey(action)]), action)
    }
  }
  return [...found.values()].sort((a, b) => a.deviceId.localeCompare(b.deviceId) || actionKey(a).localeCompare(actionKey(b)))
}

export function actionWords(action: Pick<DeviceAction, 'type' | 'subtype'>): string {
  return `${action.subtype.replaceAll('_', ' ')} · ${action.type.replaceAll('_', ' ')}`
}

export function chooseAction(block: Block, action: DeviceAction): Block {
  const next = { ...block, trigger: 'device', device_id: action.deviceId, domain: action.domain, type: action.type, subtype: action.subtype }
  delete (next as Block).entity_id
  delete (next as Block).for
  return next
}
