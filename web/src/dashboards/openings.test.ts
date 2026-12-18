import { describe, expect, it } from 'vitest'
import type { HassEntity } from '@/ha/types'
import { openHouseOpenings } from './openings'

function ent(entity_id: string, state: string, attributes: Record<string, unknown> = {}): HassEntity {
  return { entity_id, state, attributes, last_changed: '', last_updated: '', context: { id: '', parent_id: null, user_id: null } } as HassEntity
}

describe('open doors and windows of the house', () => {
  it('leave out appliance doors, hidden sensors and closed ones', () => {
    const ents = [
      ent('binary_sensor.front_door', 'on', { device_class: 'door', friendly_name: 'Front door' }),
      ent('binary_sensor.office_window', 'on', { device_class: 'window', friendly_name: 'Office window' }),
      ent('binary_sensor.back_door', 'off', { device_class: 'door', friendly_name: 'Back door' }),
      ent('binary_sensor.side_gate', 'on', { device_class: 'opening', friendly_name: 'Side gate' }),
      // Named like an appliance.
      ent('binary_sensor.miele_dishwasher_door', 'on', { device_class: 'door', friendly_name: 'Miele Dishwasher Door' }),
      // Renamed, but its device reports a program's remaining time.
      ent('binary_sensor.kitchen_left_door', 'on', { device_class: 'door', friendly_name: 'Kitchen left door' }),
      ent('sensor.kitchen_left_remaining', '12', { device_class: 'duration', unit_of_measurement: 'min' }),
      // A contact sensor's battery doesn't make it an appliance.
      ent('sensor.front_door_battery', '80', { device_class: 'battery' }),
      ent('binary_sensor.motion', 'on', { device_class: 'motion' }),
    ]
    const deviceOf = { 'binary_sensor.kitchen_left_door': 'oven', 'sensor.kitchen_left_remaining': 'oven', 'binary_sensor.front_door': 'contact', 'sensor.front_door_battery': 'contact' }
    const open = openHouseOpenings(ents, new Set(['binary_sensor.side_gate']), deviceOf)
    expect(open.map((e) => e.entity_id)).toEqual(['binary_sensor.front_door', 'binary_sensor.office_window'])
  })
})
