// The card types, tap actions, visibility rules and layout options added for Lovelace parity.
// parity.json is shared with the Rust validator (crates/runewatt-pkg/src/dashboard.rs), so the
// two sides accept and refuse the same documents.
import { describe, expect, it } from 'vitest'
import parity from '../../../crates/runewatt-pkg/tests/fixtures/dashboards/parity.json'
import showcase from './demo/showcase.json'
import type { HassEntities, HassEntity } from '@/ha/types'
import { allHold, cardEntities, computeStat, conditionHolds, dashboardActions, parseMarkdown, screenOf, validateDashboard, type ConditionContext } from './model'
import { validateDashboardTheme } from './theme'
import type { Card, Condition, Dashboard, Section } from './types'

const wrap = (cards: unknown[], section: Record<string, unknown> = {}, fields: Record<string, unknown> = {}) => ({
  format: 1,
  id: 'p',
  title: 'Parity',
  ...fields,
  sections: [{ id: 's', cards, ...section }],
})

describe('shared parity cases', () => {
  it('accepts every accept case', () => {
    const r = validateDashboard(wrap(parity.accept_cards))
    expect(r.ok ? [] : r.errors).toEqual([])
    const s = validateDashboard({ format: 1, id: 'p', title: 'P', ...parity.accept_dashboard, sections: parity.accept_sections })
    expect(s.ok ? [] : s.errors).toEqual([])
  })
  it.each(parity.reject_cards.map((c) => [c.why, c.card] as const))('refuses: %s', (_why, card) => {
    expect(validateDashboard(wrap([card])).ok).toBe(false)
  })
  it.each(parity.reject_sections.map((c) => [c.why, c.section] as const))('refuses: %s', (_why, section) => {
    expect(validateDashboard({ format: 1, id: 'p', title: 'P', sections: [section] }).ok).toBe(false)
  })
  it.each(parity.reject_dashboards.map((c) => [c.why, c.fields] as const))('refuses: %s', (_why, fields) => {
    expect(validateDashboard(wrap([], {}, fields)).ok).toBe(false)
  })
})

describe('showcase', () => {
  it('every demo dashboard and theme is valid', () => {
    for (const t of showcase.themes) {
      const r = validateDashboardTheme(t, null)
      expect(r.ok ? [] : r.errors, t.id).toEqual([])
    }
    for (const d of showcase.dashboards) {
      const r = validateDashboard(d)
      expect(r.ok ? [] : r.errors, d.id).toEqual([])
    }
  })
  it('uses every card type', async () => {
    const { CARD_TYPES } = await import('./types')
    const used = new Set((showcase.dashboards as unknown as Dashboard[]).flatMap((d) => d.sections.flatMap((s) => s.cards.map((c) => c.type))))
    // Code cards run on a server with a card stored, so the demo house has none.
    expect(CARD_TYPES.filter((t) => !used.has(t) && t !== 'code')).toEqual([])
  })
})

const ent = (id: string, state: string): HassEntity => ({ entity_id: id, state, attributes: {}, last_changed: '', last_updated: '', context: { id: 'x', parent_id: null, user_id: null } })
const ctx = (over: Partial<ConditionContext> = {}): ConditionContext => {
  const entities: HassEntities = { 'lock.door': ent('lock.door', 'unlocked'), 'sensor.t': ent('sensor.t', '12.5'), 'light.a': ent('light.a', 'on') }
  return { entities, screen: 'desktop', minute: 9 * 60, ...over }
}

describe('visibility', () => {
  const holds = (c: Condition, o?: Partial<ConditionContext>) => conditionHolds(c, ctx(o))
  it('state, numeric, screen, time and any', () => {
    expect(holds({ state: 'lock.door', is: ['unlocked'] })).toBe(true)
    expect(holds({ state: 'lock.door', not: ['unlocked'] })).toBe(false)
    expect(holds({ state: 'lock.missing', is: ['unavailable'] })).toBe(true)
    expect(holds({ numeric: 'sensor.t', above: 10, below: 13 })).toBe(true)
    expect(holds({ numeric: 'sensor.t', above: 12.5 })).toBe(false)
    expect(holds({ numeric: 'lock.door', above: 0 })).toBe(false)
    expect(holds({ screen: ['phone'] })).toBe(false)
    expect(holds({ screen: ['phone'] }, { screen: 'phone' })).toBe(true)
    expect(holds({ time: { after: '08:00', before: '10:00' } })).toBe(true)
    expect(holds({ time: { after: '22:00', before: '06:00' } })).toBe(false)
    expect(holds({ time: { after: '22:00', before: '06:00' } }, { minute: 23 * 60 })).toBe(true)
    expect(holds({ time: { after: '22:00', before: '06:00' } }, { minute: 5 * 60 })).toBe(true)
    expect(holds({ any: [{ screen: ['phone'] }, { state: 'light.a', is: ['on'] }] })).toBe(true)
    expect(allHold([{ screen: ['desktop'] }, { state: 'light.a', is: ['off'] }], ctx())).toBe(false)
    expect(allHold(undefined, ctx())).toBe(true)
  })
  it('screen classes', () => {
    expect([390, 800, 1440].map(screenOf)).toEqual(['phone', 'tablet', 'desktop'])
  })
})

describe('markdown subset', () => {
  it('parses blocks and runs, and never produces markup', () => {
    const b = parseMarkdown('# Title\nSome **bold** and *em* and `code`.\n\n- one\n- two\n1. first\n> quoted\n---\n<script>alert(1)</script> [link](https://x)')
    expect(b.map((x) => x.kind)).toEqual(['h', 'p', 'ul', 'ol', 'quote', 'hr', 'p'])
    expect(b[1]).toEqual({ kind: 'p', runs: [{ text: 'Some ' }, { text: 'bold', strong: true }, { text: ' and ' }, { text: 'em', em: true }, { text: ' and ' }, { text: 'code', code: true }, { text: '.' }] })
    // Tags and links stay literal text.
    expect(b[6]).toEqual({ kind: 'p', runs: [{ text: '<script>alert(1)</script> [link](https://x)' }] })
  })
})

describe('statistics', () => {
  const pts = [
    { t: 0, v: 10 },
    { t: 1000, v: 20 },
    { t: 3000, v: 5 },
  ]
  it('time-weighted mean, min, max, change, current', () => {
    expect(computeStat(pts, 'mean')).toBeCloseTo((10 * 1000 + 20 * 2000) / 3000)
    expect(computeStat(pts, 'min')).toBe(5)
    expect(computeStat(pts, 'max')).toBe(20)
    expect(computeStat(pts, 'change')).toBe(-5)
    expect(computeStat(pts, 'current')).toBe(5)
    expect(computeStat([], 'mean')).toBeNull()
  })
})

describe('consent and entity lists', () => {
  it('lists tap/hold calls and alarm services as actions', () => {
    const card: Card = {
      id: 'b',
      type: 'button',
      tap_action: { action: 'call', call: { label: 'Off', service: 'light.turn_off', target: { entity_id: ['light.a'] } } },
      hold_action: { action: 'call', call: { label: 'Unlock', service: 'lock.unlock', target: { entity_id: ['lock.door'] }, confirm: true } },
    }
    const alarm: Card = { id: 'a', type: 'alarm-panel', entity: 'alarm_control_panel.home', options: { modes: ['night'] } }
    const d: Dashboard = { format: 1, id: 'd', title: 'D', sections: [{ id: 's', cards: [card, alarm] } as Section] }
    expect(dashboardActions(d)).toEqual([
      { service: 'light.turn_off', sensitive: false },
      { service: 'lock.unlock', sensitive: true },
      { service: 'alarm_control_panel.alarm_arm_night', sensitive: true },
      { service: 'alarm_control_panel.alarm_disarm', sensitive: true },
    ])
    expect(cardEntities({ ...card, visible: [{ numeric: 'sensor.t', above: 1 }] }).sort()).toEqual(['light.a', 'lock.door', 'sensor.t'])
    expect(cardEntities({ id: 'm', type: 'markdown', options: { text: '{{ state(sensor.x) }}' } })).toEqual(['sensor.x'])
  })
})
