// Floors and labels: areas grouped by floor, and the entities a floor or label reaches, the same
// way the server resolves `floor_id` and `label_id` targets (runewatt-core's resolve_targets).

import { findDevice, type DeviceRegistryEntry, type EntityRegistryEntry } from './registry'
import type { AreaRegistryEntry, FloorRegistryEntry } from './types'

/** Floors from the lowest up (no level last), then by name. */
export function sortFloors(floors: readonly FloorRegistryEntry[]): FloorRegistryEntry[] {
  return [...floors].sort((a, b) => (a.level ?? Infinity) - (b.level ?? Infinity) || a.name.localeCompare(b.name))
}

export interface FloorGroup {
  /** null: the areas on no floor (or on one that's gone). */
  floor: FloorRegistryEntry | null
  areas: AreaRegistryEntry[]
}

/** Areas by floor, each sorted by name: every floor (empty ones too), then the areas on none. */
export function floorGroups(areas: readonly AreaRegistryEntry[], floors: readonly FloorRegistryEntry[]): FloorGroup[] {
  const byName = [...areas].sort((a, b) => a.name.localeCompare(b.name))
  const known = new Set(floors.map((f) => f.floor_id))
  const out: FloorGroup[] = sortFloors(floors).map((floor) => ({ floor, areas: byName.filter((a) => a.floor_id === floor.floor_id) }))
  const none = byName.filter((a) => !a.floor_id || !known.has(a.floor_id))
  if (none.length) out.push({ floor: null, areas: none })
  return out
}

/** The ids of the areas on a floor. */
export const floorAreaIds = (floorId: string, areas: readonly AreaRegistryEntry[]) =>
  areas.filter((a) => a.floor_id === floorId).map((a) => a.area_id)

/** Whether an indirect target (a device, area, floor or label) reaches the entity. */
const reachable = (e: EntityRegistryEntry) => !e.disabled_by && !e.hidden_by && !e.entity_category

/**
 * The entities a `label_id` target reaches: entities with the label, the entities of devices
 * with it, and what's in areas with it. Disabled, hidden and config/diagnostic ones aren't.
 */
export function labelEntityIds(
  labelId: string,
  registry: readonly EntityRegistryEntry[],
  devices: DeviceRegistryEntry[],
  areas: readonly AreaRegistryEntry[],
): string[] {
  const labeledAreas = new Set(areas.filter((a) => a.labels?.includes(labelId)).map((a) => a.area_id))
  return registry
    .filter(reachable)
    .filter((e) => {
      if (e.labels?.includes(labelId)) return true
      const d = e.device_id ? findDevice(devices, e.device_id) : undefined
      if (d?.labels?.includes(labelId)) return true
      const area = e.area_id ?? d?.area_id
      return !!area && labeledAreas.has(area)
    })
    .map((e) => e.entity_id)
}

/** How many entities, devices and areas have a label. */
export function labelUses(
  labelId: string,
  registry: readonly EntityRegistryEntry[],
  devices: readonly DeviceRegistryEntry[],
  areas: readonly AreaRegistryEntry[],
): number {
  const has = (x: { labels?: string[] }) => !!x.labels?.includes(labelId)
  return registry.filter(has).length + devices.filter(has).length + areas.filter(has).length
}
