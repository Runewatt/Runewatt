import { describe, expect, it } from 'vitest'
import { entityName, tileCode } from './entity'
import type { HassEntity } from '@/ha/types'

describe('tileCode', () => {
  it('is the domain letter and two digits that stay put', () => {
    expect(tileCode('light.ceiling')).toBe('L-05')
    expect(tileCode('light.ceiling')).toBe(tileCode('light.ceiling'))
    expect(tileCode('climate.living_room')).toMatch(/^C-\d\d$/)
  })
  it('copes with an id without a domain', () => {
    expect(tileCode('ceiling')).toMatch(/^X-\d\d$/)
    expect(tileCode('.x')).toMatch(/^X-\d\d$/)
  })
})

describe('entityName', () => {
  const named = (friendly_name: string) => ({ entity_id: 'cover.x', state: 'open', attributes: { friendly_name } }) as unknown as HassEntity
  it('leaves the area off under its area', () => {
    expect(entityName(named('Kitchen Lamp'), 'Kitchen')).toBe('Lamp')
    expect(entityName(named('Kitchen door'), 'kitchen')).toBe('Door')
    expect(entityName(named('Kitchen Lamp'))).toBe('Kitchen Lamp')
  })
  it('keeps the area when only a number would be left', () => {
    expect(entityName(named('Kitchen 1'), 'Kitchen')).toBe('Kitchen 1')
    expect(entityName(named('Playroom #2'), 'Playroom')).toBe('Playroom #2')
  })
  it('says a doubled first word once', () => {
    expect(entityName(named('Pool Pool Heater'))).toBe('Pool Heater')
    expect(entityName(named('Pool Pool Heater'), 'Pool')).toBe('Heater')
    expect(entityName(named('Pool Pool'))).toBe('Pool Pool')
  })
})
