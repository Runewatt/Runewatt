// parity.json is shared with the Rust validator (crates/runewatt-pkg/src/code_card.rs), so both
// accept and refuse the same cards.
import { describe, expect, it } from 'vitest'
import parity from '../../../crates/runewatt-pkg/tests/fixtures/code-cards/parity.json'
import { MAX_SOURCE, globCovers, matching, validateCodeCard, widened } from './model'

describe('shared parity cases', () => {
  it.each(parity.accept.map((c) => [c.why, c] as const))('accepts: %s', (_why, c) => {
    const r = validateCodeCard(c.card)
    expect(r.ok ? [] : r.errors).toEqual([])
    if (r.ok && 'normalized' in c) expect(r.value).toEqual(c.normalized)
  })
  it.each(parity.reject.map((c) => [c.why, c.card] as const))('refuses: %s', (_why, card) => {
    expect(validateCodeCard(card).ok).toBe(false)
  })
})

describe('source size', () => {
  const card = (source: string) => ({ id: 'c', name: 'C', source })
  it('is counted in UTF-8 bytes', () => {
    expect(validateCodeCard(card('x'.repeat(MAX_SOURCE))).ok).toBe(true)
    expect(validateCodeCard(card('x'.repeat(MAX_SOURCE + 1))).ok).toBe(false)
    expect(validateCodeCard(card('€'.repeat(MAX_SOURCE / 3 + 1))).ok).toBe(false)
  })
})

describe('what to ask about', () => {
  const card = (reads: string[], calls: string[] = []) => ({ reads, calls })
  it('asks about everything a new card does', () => {
    expect(widened(null, card(['light.*'], ['light.toggle']))).toEqual({ reads: ['light.*'], calls: ['light.toggle'] })
  })
  it('doesn’t ask about what was already allowed', () => {
    expect(widened(card(['light.*'], ['light.toggle']), card(['light.kitchen_*', 'light.hall'], ['light.toggle']))).toEqual({ reads: [], calls: [] })
    expect(widened(card(['light.kitchen'], []), card([], []))).toEqual({ reads: [], calls: [] })
  })
  it('asks when a pattern widens or a service is new', () => {
    expect(widened(card(['light.kitchen_*']), card(['light.*']))).toEqual({ reads: ['light.*'], calls: [] })
    expect(widened(card(['light.kitchen']), card(['light.kitchen_*']))).toEqual({ reads: ['light.kitchen_*'], calls: [] })
    expect(widened(card([], ['light.turn_on']), card([], ['light.turn_on', 'light.turn_off']))).toEqual({ reads: [], calls: ['light.turn_off'] })
  })
  it('matches patterns against entity ids', () => {
    expect(globCovers('*', 'sensor.x')).toBe(true)
    expect(matching('light.k*', ['light.kitchen', 'light.hall', 'switch.k'])).toEqual(['light.kitchen'])
    expect(matching('light.hall', ['light.hall', 'light.hall_2'])).toEqual(['light.hall'])
  })
})
