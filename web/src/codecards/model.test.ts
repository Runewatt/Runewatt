// parity.json is shared with the Rust validator (crates/runewatt-pkg/src/code_card.rs), so both
// accept and refuse the same cards.
import { describe, expect, it } from 'vitest'
import parity from '../../../crates/runewatt-pkg/tests/fixtures/code-cards/parity.json'
import { MAX_SOURCE, validateCodeCard } from './model'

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
