import type { HassEntity } from '@/ha/types'

export const OPENING_CLASSES = new Set(['door', 'window', 'garage_door', 'opening'])
// An appliance reports its own door (a dishwasher's or an oven's), which isn't a way into the house.
const APPLIANCE_WORDS = /\b(dish ?washer|washer|washing machine|dryer|oven|fridge|refrigerator|freezer|microwave|cooker|cooktop|coffee|appliance)\b/i

/**
 * The house's open doors and windows: open opening sensors that aren't hidden and aren't an
 * appliance's door. An appliance door is named like one, or shares its device with a sensor
 * reporting a duration (a program's remaining time), which a door or window contact never has.
 */
export function openHouseOpenings(ents: HassEntity[], hidden: Set<string>, deviceOf: Record<string, string>): HassEntity[] {
  const timed = new Set<string>()
  for (const e of ents) {
    const dev = deviceOf[e.entity_id]
    if (dev && e.entity_id.startsWith('sensor.') && e.attributes.device_class === 'duration') timed.add(dev)
  }
  return ents.filter((e) => {
    if (!e.entity_id.startsWith('binary_sensor.') || e.state !== 'on' || !OPENING_CLASSES.has(String(e.attributes.device_class))) return false
    if (hidden.has(e.entity_id)) return false
    const dev = deviceOf[e.entity_id]
    if (dev && timed.has(dev)) return false
    return !APPLIANCE_WORDS.test(String(e.attributes.friendly_name ?? e.entity_id.replace(/_/g, ' ')))
  })
}
