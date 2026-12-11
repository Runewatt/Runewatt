import { expect, it } from 'vitest'
import { mdi, resolveIcon } from './catalog'
import { iconFor } from '@/utils/entity'
import type { HassEntity } from '@/ha/types'

const entity = (entity_id: string, attributes: Record<string, unknown> = {}): HassEntity =>
  ({ entity_id, state: 'off', attributes, last_changed: '', last_updated: '', context: { id: '', parent_id: null, user_id: null } }) as HassEntity

it('draws the default entity icons before the whole catalog has loaded', () => {
  expect(Object.keys(mdi.value).length).toBeLessThan(1000)
  const shown = [
    entity('light.kitchen'),
    entity('binary_sensor.front_door', { device_class: 'door' }),
    entity('binary_sensor.hall', { device_class: 'motion' }),
    entity('sensor.outside', { device_class: 'temperature' }),
    entity('climate.living_room'),
    entity('cover.garage', { device_class: 'garage' }),
    entity('alarm_control_panel.home'),
    entity('binary_sensor.remote_battery', { device_class: 'battery' }),
    entity('sensor.office_pm25', { device_class: 'pm25' }),
    entity('cover.office', { device_class: 'shade' }),
  ]
  for (const e of shown) expect(resolveIcon(iconFor(e)).missing, iconFor(e)).toBe(false)
})

it('draws matched device shapes and brand badges without loading the full packs', () => {
  for (const name of ['si:playstation5', 'si:hp', 'si:apple', 'lucide:smartphone', 'lucide:laptop', 'mdi:printer']) {
    expect(resolveIcon(name).missing, name).toBe(false)
  }
})

it('picks an icon by device class, not a door for every binary sensor', () => {
  expect(iconFor(entity('binary_sensor.remote_battery', { device_class: 'battery' }))).toBe('mdi:battery-alert')
  expect(iconFor(entity('binary_sensor.printer_error', { device_class: 'problem' }))).toBe('mdi:alert-circle-outline')
  expect(iconFor(entity('binary_sensor.thing'))).toBe('mdi:checkbox-blank-circle-outline')
  expect(iconFor(entity('media_player.living_room', { device_class: 'tv' }))).toBe('mdi:television')
})
