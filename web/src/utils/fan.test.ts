import { describe, expect, it } from 'vitest'
import type { HassEntity } from '@/ha/types'
import { FAN, fanCan, fanPct, fanSpeeds, speedOf } from './fan'

const fan = (state: string, attributes: Record<string, unknown>) => ({ entity_id: 'fan.x', state, attributes }) as unknown as HassEntity

describe('fans', () => {
  it('reads features, with speeds implied by a percentage', () => {
    expect(fanCan(fan('on', { supported_features: 1 | 4 }), FAN.DIRECTION)).toBe(true)
    expect(fanCan(fan('on', { supported_features: 1 }), FAN.OSCILLATE)).toBe(false)
    expect(fanCan(fan('on', { percentage: 30 }), FAN.SET_SPEED)).toBe(true)
    expect(fanCan(fan('on', {}), FAN.SET_SPEED)).toBe(false)
  })
  it('counts speeds from the step or the count', () => {
    expect(fanSpeeds(fan('on', { percentage_step: 100 / 6 }))).toBe(6)
    expect(fanSpeeds(fan('on', { speed_count: 3 }))).toBe(3)
    expect(fanSpeeds(fan('on', { percentage_step: 1 }))).toBeNull()
    expect(speedOf(33, 6)).toBe(2)
    expect(speedOf(100, 6)).toBe(6)
    expect(speedOf(0, 6)).toBe(0)
    expect(speedOf(1, 3)).toBe(1)
  })
  it('is at 0 while off', () => {
    expect(fanPct(fan('off', { percentage: 50 }))).toBe(0)
    expect(fanPct(fan('on', {}))).toBe(100)
  })
})
