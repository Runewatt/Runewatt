import { expect, it } from 'vitest'
import { atEntries, atValue, timeEntityIds, timeInput, timeOutput } from './timeAt'
import type { HassEntity } from '@/ha/types'

it('reads times and entities from at, and writes them back', () => {
  const at = ['07:00:00', 'input_datetime.wake', { entity_id: 'sensor.next_alarm', offset: '-00:30:00' }, { entity_id: 'sensor.x', offset: 0 }]
  const rows = atEntries(at)
  expect(rows).toEqual([
    { kind: 'time', time: '07:00:00' },
    { kind: 'entity', entity_id: 'input_datetime.wake', offset: '' },
    { kind: 'entity', entity_id: 'sensor.next_alarm', offset: '-00:30:00' },
    { kind: 'entity', entity_id: 'sensor.x', offset: '' },
  ])
  expect(atValue(rows)).toEqual(['07:00:00', 'input_datetime.wake', { entity_id: 'sensor.next_alarm', offset: '-00:30:00' }, 'sensor.x'])
  // One entry alone isn't a list; a number of seconds stays a number.
  expect(atValue([{ kind: 'entity', entity_id: 'sensor.a', offset: '-60' }])).toEqual({ entity_id: 'sensor.a', offset: -60 })
  expect(atEntries('22:00')).toEqual([{ kind: 'time', time: '22:00' }])
  expect(atEntries(undefined)).toEqual([])
})

it('offers date and time helpers and timestamp sensors only', () => {
  const e = (entity_id: string, attributes: Record<string, unknown> = {}) =>
    [entity_id, { entity_id, state: '', attributes, last_changed: '', last_updated: '', context: { id: '', parent_id: null, user_id: null } } as HassEntity] as const
  const entities = Object.fromEntries([
    e('sensor.next_alarm', { device_class: 'timestamp' }),
    e('sensor.temperature', { device_class: 'temperature' }),
    e('input_datetime.wake'),
    e('light.porch'),
  ])
  expect(timeEntityIds(entities)).toEqual(['input_datetime.wake', 'sensor.next_alarm'])
})

it('turns times into time inputs and back', () => {
  expect(timeInput('7:30:00')).toBe('07:30')
  expect(timeInput('07:30:15')).toBe('07:30:15')
  expect(timeInput('soon')).toBe('')
  expect(timeOutput('06:15')).toBe('06:15:00')
  expect(timeOutput('06:15:20')).toBe('06:15:20')
})
