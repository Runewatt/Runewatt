import { describe as group, expect, it } from 'vitest'
import {
  blankAutomation,
  blocks,
  describe,
  describeAction,
  describeCondition,
  describeTrigger,
  formatDuration,
  generalProblems,
  kindOf,
  lineDiff,
  missingText,
  move,
  pathLabel,
  problemsUnder,
  setPath,
  slugify,
  VALID_ID,
  withBlocks,
} from './model'
import type { Problem } from './types'
import { chooseLanguage, loadLanguage } from '@/i18n'
import { HassConnection } from '@/ha/client'
import { mockSocketFactory } from '@/ha/mock'
import type { AutomationDetail, AutomationSummary, ReplayResult, SaveResult, TraceSummary, ValidateResult } from './types'

const NAMES: Record<string, string> = { 'light.porch': 'Porch light', 'binary_sensor.hallway_motion': 'Hallway motion' }
const name = (id: string) => NAMES[id] ?? id

group('plain sentences', () => {
  it('says what triggers do', () => {
    expect(describeTrigger({ trigger: 'mqtt', topic: 'home/+/button' }, name)).toBe('When an MQTT message arrives on home/+/button')
    expect(describeTrigger({ trigger: 'state', entity_id: 'binary_sensor.hallway_motion', to: 'on', for: 120 }, name)).toBe('When Hallway motion changes to “on” for 2 min')
    expect(describeTrigger({ trigger: 'numeric_state', entity_id: 'sensor.x', above: 20, below: 30 }, name)).toBe('When sensor.x goes above 20 and below 30')
    expect(describeTrigger({ trigger: 'sun', event: 'sunset', offset: -900 }, name)).toBe('At sunset (before by 15 min)')
    expect(describeTrigger({ trigger: 'time', at: ['07:00:00', '19:00:00'] }, name)).toBe('At 07:00:00 or 19:00:00')
    expect(describeTrigger({ trigger: 'time', at: ['07:00:00', { entity_id: 'light.porch', offset: '-00:15:00' }] }, name)).toBe(
      'At 07:00:00 or the time in Porch light (before by 15 min)',
    )
    expect(describeTrigger({ trigger: 'time', at: 'input_datetime.wake' }, name)).toBe('At the time in input_datetime.wake')
    expect(describeTrigger({ trigger: 'mode', from: 'home', to: 'away' }, name)).toBe('When the home mode changes from home to away')
    expect(describeTrigger({ trigger: 'webhook', webhook_id: 'hook-abcdefghijk' }, name)).toBe('When webhook hook-abc… is called')
    expect(describeTrigger({ trigger: 'state', entity_id: ['a.1', 'a.2', 'a.3', 'a.4', 'a.5'] }, name)).toBe('When a.1, a.2, a.3 and 2 more changes')
    expect(describeTrigger({ trigger: 'state', entity_id: "{{ 'light.x' }}" }, name)).toBe('When entities picked by a template changes')
    expect(describeTrigger({ trigger: 'zone', entity_id: 'person.ann', zone: 'zone.home', event: 'leave' }, name)).toBe('When person.ann leaves zone.home')
    expect(describeTrigger({ trigger: 'calendar', entity_id: 'calendar.family', event: 'start', offset: '-00:15:00' }, name)).toBe('When an event on calendar.family starts (before by 15 min)')
    expect(describeTrigger({ trigger: 'device', device_id: 'd1', entity_id: 'light.porch', type: 'turned_off', for: 60 }, name)).toBe('When Porch light turns off for 1 min')
    expect(describeTrigger({ trigger: 'tag', tag_id: ['kitchen', 'hall'] }, name)).toBe('When tag “kitchen” or “hall” is scanned')
    expect(describeTrigger({ trigger: 'tag', tag_id: 'kitchen', device_id: 'phone_1' }, name)).toBe('When tag “kitchen” is scanned by the chosen device')
    expect(describeTrigger({ trigger: 'persistent_notification', notification_id: 'freezer', update_type: ['removed'] }, name)).toBe('When notification “freezer” is dismissed')
    expect(describeTrigger({ trigger: 'persistent_notification' }, name)).toBe('When a notification is shown, replaced, or dismissed')
    expect(describeTrigger({ trigger: 'conversation', command: ['good night', "[it's] party time"] }, name)).toBe("When someone says “good night” or “[it's] party time”")
    expect(describeTrigger({ trigger: 'conversation', command: 'good night' }, name)).toBe('When someone says “good night”')
  })

  it('says what conditions and actions do', () => {
    expect(describeCondition({ condition: 'state', entity_id: 'light.porch', state: ['on', 'off'] }, name)).toBe('Porch light is “on” or “off”')
    expect(describeCondition({ condition: 'mode', mode: ['home', 'guests'] }, name)).toBe('The home is in home or guests mode')
    expect(describeCondition({ condition: 'and', conditions: [{}, {}] }, name)).toBe('All of 2 conditions hold')
    expect(describeAction({ action: 'light.turn_on', target: { entity_id: 'light.porch' } }, name)).toBe('Turn on (light) on Porch light')
    expect(describeAction({ action: 'persistent_notification.create', data: { title: 'Door', message: 'Open' } }, name)).toBe('Send the notification “Door”')
    expect(describeAction({ action: 'notify.phone', data: { message: '{{ trigger.to_state.name }} is open' } }, name)).toBe('Send a notification')
    expect(describeAction({ action: 'light.turn_on', target: { floor_id: 'upstairs' } }, name)).toBe('Turn on (light) on upstairs')
    expect(describeAction({ action: 'light.turn_off', target: { entity_id: '', area_id: 'kitchen', label_id: ['cozy', 'kids'] } }, name)).toBe(
      'Turn off (light) in kitchen and on what has cozy, kids',
    )
    expect(describeAction({ action: 'light.turn_on', target: { entity_id: 'light.porch', floor_id: 'up' } }, name)).toBe('Turn on (light) on Porch light and on up')
    expect(describeAction({ action: 'light.turn_on', target: { entity_id: '' } }, name)).toBe('Turn on (light) on something')
    expect(describeAction({ action: 'select.select_option', target: { entity_id: 'select.home_mode' }, data: { option: 'night' } }, name)).toBe('Set the home mode to night')
    expect(describeAction({ set_mode: 'away' }, name)).toBe('Set the home mode to away')
    expect(describeAction({ delay: '00:01:30' }, name)).toBe('Wait 1 min 30 s')
    expect(describeAction({ condition: 'state', entity_id: 'light.porch', state: 'on' }, name)).toBe('Continue only if porch light is “on”')
    expect(describe('actions', { repeat: { count: 3, sequence: [] } }, name)).toBe('Repeat 3 times')
    expect(describeAction({ if: [{ condition: 'trigger', id: 'dusk' }], then: [{ action: 'light.turn_on', target: { entity_id: 'light.porch' } }], else: [{ delay: 5 }] }, name)).toBe(
      'If it was started by trigger dusk: Turn on (light) on Porch light; otherwise wait 5 s',
    )
    expect(describeAction({ choose: [{ conditions: [], sequence: [{ stop: 'x' }] }, { conditions: [], sequence: [] }, { conditions: [], sequence: [] }] }, name)).toBe('Choose between 3 options')
    expect(describeCondition({ condition: 'zone', entity_id: 'person.ann', zone: 'zone.home' }, name)).toBe('person.ann is in zone.home')
    expect(describeCondition({ condition: 'device', device_id: 'd1', entity_id: 'light.porch', type: 'is_on' }, name)).toBe('Porch light is on')
    expect(describeAction({ scene: 'scene.movie_night' }, name)).toBe('Turn on scene.movie_night')
    expect(describeAction({ device_id: 'd1', entity_id: 'light.porch', type: 'turn_off' }, name)).toBe('Turn off Porch light')
    expect(describeAction({ parallel: [{}, {}] }, name)).toBe('Do 2 things at once')
    expect(missingText({ entities: ['light.old'], services: ['hue.x'] })).toBe('light.old and action hue.x are gone')
    expect(missingText({ floors: ['attic'], labels: ['cozy'] })).toBe('floor attic and label cozy are gone')
    expect(missingText(null)).toBe('')
  })

  it('knows the kind of a block', () => {
    expect(kindOf('triggers', { platform: 'state' })).toBe('state')
    expect(kindOf('actions', { service: 'light.turn_on' })).toBe('action')
    expect(kindOf('actions', { choose: [] })).toBe('choose')
    expect(kindOf('actions', {})).toBe('')
    expect(kindOf('actions', { device_id: 'd1', entity_id: 'light.porch', type: 'turn_on' })).toBe('device')
    expect(kindOf('actions', { scene: 'scene.x' })).toBe('scene')
    expect(kindOf('actions', { parallel: [] })).toBe('parallel')
  })
})

group('durations', () => {
  it('reads every way HA writes one', () => {
    expect(formatDuration(45)).toBe('45 s')
    expect(formatDuration(3600)).toBe('1 h')
    expect(formatDuration('01:02:03')).toBe('1 h 2 min 3 s')
    expect(formatDuration({ minutes: 5 })).toBe('5 min')
    expect(formatDuration('{{ x }}')).toBe('{{ x }}')
    expect(formatDuration(undefined)).toBe('')
  })
})

group('paths and problems', () => {
  it('labels JSON pointers in words', () => {
    expect(pathLabel('')).toBe('The automation')
    expect(pathLabel('/alias')).toBe('alias')
    expect(pathLabel('/triggers/0/entity_id')).toBe('When, trigger 1 › entity id')
    expect(pathLabel('/actions/2/choose/0/sequence/1')).toBe('Then, step 3 › option 1 › step 2')
    expect(pathLabel('/conditions/1/conditions/0')).toBe('And if, condition 2 › condition 1')
  })

  it('says it all in the language picked', async () => {
    chooseLanguage('de')
    await loadLanguage('de')
    try {
      expect(describeTrigger({ trigger: 'state', entity_id: 'binary_sensor.hallway_motion', to: 'on', for: 120 }, name)).toBe('Wenn sich Hallway motion auf „on“ ändert (für 2 Min.)')
      expect(describeTrigger({ trigger: 'mode', to: 'away' }, name)).toBe('Wenn sich der Hausmodus auf „Abwesend“ ändert')
      expect(describe('actions', { repeat: { count: 3, sequence: [] } }, name)).toBe('3-mal wiederholen')
      expect(describeCondition({ condition: 'time', after: '18:00', weekday: ['mon', 'tue'] }, name)).toMatch(/^Es ist nach 18:00 am Mo\.? und Di\.?$/)
      expect(pathLabel('/actions/2/choose/0/sequence/1')).toBe('Dann, Schritt 3 › Möglichkeit 1 › Schritt 2')
      expect(pathLabel('/actions/2', false)).toBe('Schritt 3')
    } finally {
      chooseLanguage('')
    }
  })

  it('finds the problems that belong to a block', () => {
    const ps: Problem[] = [
      { path: '/actions/1', message: 'a', severity: 'error' },
      { path: '/actions/1/target/entity_id', message: 'b', severity: 'error' },
      { path: '/actions/10', message: 'c', severity: 'error' },
      { path: '/alias', message: 'd', severity: 'error' },
      { path: '', message: 'e', severity: 'warning' },
    ]
    expect(problemsUnder(ps, '/actions/1').map((p) => p.message)).toEqual(['a', 'b'])
    expect(generalProblems(ps).map((p) => p.message)).toEqual(['d', 'e'])
  })
})

group('documents', () => {
  it('edits nested keys and drops empty parents', () => {
    const b = setPath({ action: 'light.turn_on' }, 'target.entity_id', 'light.porch')
    expect(b).toEqual({ action: 'light.turn_on', target: { entity_id: 'light.porch' } })
    expect(setPath(b, 'target.entity_id', undefined)).toEqual({ action: 'light.turn_on' })
  })

  it('makes ids from names', () => {
    expect(slugify('Porch light at sunset!')).toBe('porch_light_at_sunset')
    expect(slugify('Café à la maison')).toBe('cafe_a_la_maison')
    expect(slugify('***')).toBe('automation')
    expect(VALID_ID.test(slugify('x'.repeat(100)))).toBe(true)
  })

  it('reads sections that are a single block, and moves blocks', () => {
    expect(blocks({ triggers: { trigger: 'state' } as never }, 'triggers')).toHaveLength(1)
    expect(blocks(blankAutomation(), 'actions')).toEqual([])
    expect(withBlocks(blankAutomation(), 'actions', [{ delay: 1 }]).actions).toEqual([{ delay: 1 }])
    expect(move([1, 2, 3], 0, 2)).toEqual([2, 3, 1])
    expect(move([1, 2, 3], 0, 5)).toEqual([1, 2, 3])
  })

  it('diffs line by line', () => {
    const d = lineDiff('a\nb\nc', 'a\nx\nc\nd')
    expect(d).toEqual([
      { op: ' ', text: 'a' },
      { op: '-', text: 'b' },
      { op: '+', text: 'x' },
      { op: ' ', text: 'c' },
      { op: '+', text: 'd' },
    ])
    expect(lineDiff('', 'a')).toEqual([{ op: '+', text: 'a' }])
  })
})

group('demo server automations', () => {
  it('keeps broken saves pending, reviews proposals, switches modes and replays', async () => {
    const c = new HassConnection({ url: 'demo://', token: 'demo', socketFactory: mockSocketFactory, pingInterval: 0 })
    await c.connect()
    const send = <T,>(msg: Record<string, unknown>) => c.sendMessagePromise<T>(msg as { type: string })

    const list = await send<AutomationSummary[]>({ type: 'runewatt/automations/list' })
    const proposal = list.find((a) => a.proposed)!
    expect(proposal.enabled).toBe(false)
    expect(proposal.edited.via).toBe('mcp')

    // A broken edit is kept as the pending version; the live one keeps running.
    const live = await send<AutomationDetail>({ type: 'runewatt/automations/get', automation_id: 'coffee_machine_off' })
    const broken = { ...live.config, actions: [{ action: 'light.turn_on', target: { entity_id: 'light.nope' } }] }
    const r = await send<SaveResult>({ type: 'runewatt/automations/save', automation: broken })
    expect(r.live).toBe(false)
    expect(r.problems[0]!.path).toBe('/actions/0/target/entity_id')
    const after = await send<AutomationDetail>({ type: 'runewatt/automations/get', automation_id: 'coffee_machine_off' })
    expect(after.live).toBe(true)
    expect(after.config?.actions).toEqual(live.config?.actions)
    expect(after.pending?.problems).toHaveLength(1)

    const v = await send<ValidateResult>({ type: 'runewatt/automations/validate', automation: { alias: 'x', actions: [{ set_mode: 'away' }] } })
    expect(v.valid).toBe(true)
    expect(v.scopes).toContain('services:call:select')

    // Approving a proposal turns it on.
    await send({ type: 'runewatt/automations/enable', automation_id: proposal.id, enabled: true })
    const approved = await send<AutomationDetail>({ type: 'runewatt/automations/get', automation_id: proposal.id })
    expect(approved.proposed).toBe(false)
    expect(approved.enabled).toBe(true)

    // The home mode is a select entity.
    await c.callService('select', 'select_option', { option: 'night' }, { entity_id: 'select.home_mode' })
    const bad = (await c.callService('select', 'select_option', { option: 'party' }, { entity_id: 'select.home_mode' }).catch((e: unknown) => e)) as { code: string }
    expect(bad.code).toBe('invalid_format')

    // Replay over the demo history: the kitchen counter light turned on twice in the last day.
    const end = new Date()
    const start = new Date(end.getTime() - 86_400_000)
    const rep = await send<ReplayResult>({
      type: 'runewatt/automations/replay',
      automation: { alias: 'Counter', triggers: [{ trigger: 'state', entity_id: 'light.kitchen_counter', to: 'on' }], actions: [{ action: 'light.turn_off', target: { entity_id: 'light.kitchen_counter' } }] },
      start: start.toISOString(),
      end: end.toISOString(),
    })
    expect(rep.report.fired).toBe(2)
    expect(rep.report.runs.every((t) => t.dry_run)).toBe(true)

    // The new kinds save and run; an automation using something that's gone needs attention.
    const list2 = await send<AutomationSummary[]>({ type: 'runewatt/automations/list' })
    expect(list2.find((a) => a.id === 'garden_lights_at_dusk')?.missing?.entities).toEqual(['light.garden_path'])
    expect(list2.find((a) => a.id === 'welcome_home')?.missing).toBeNull()
    const kinds = await send<ValidateResult>({
      type: 'runewatt/automations/validate',
      automation: {
        alias: 'Kinds',
        triggers: [{ trigger: 'zone', entity_id: 'person.alex', zone: 'zone.home', event: 'leave' }, { trigger: 'device', device_id: 'd', entity_id: 'light.porch', type: 'turned_on' }],
        conditions: [{ condition: 'zone', entity_id: 'person.alex', zone: 'zone.home' }],
        actions: [{ parallel: [{ scene: 'scene.movie_night' }, { device_id: 'd', entity_id: 'light.porch', type: 'turn_off' }] }],
      },
    })
    expect(kinds.problems).toEqual([])
    const wrong = await send<ValidateResult>({ type: 'runewatt/automations/validate', automation: { alias: 'x', actions: [{ device_id: 'd', entity_id: 'light.porch', type: 'lock' }] } })
    expect(wrong.problems[0]?.message).toBe("lock doesn't work on light.porch.")

    // Runs page back with `before`.
    for (let i = 0; i < 3; i++) await send({ type: 'runewatt/automations/trigger', automation_id: 'welcome_home' })
    const page1 = await send<TraceSummary[]>({ type: 'runewatt/automations/traces', automation_id: 'welcome_home', limit: 2 })
    const page2 = await send<TraceSummary[]>({ type: 'runewatt/automations/traces', automation_id: 'welcome_home', limit: 2, before: page1[1]!.run_id })
    expect([page1.length, page2.length]).toEqual([2, 1])
    expect(page2[0]!.run_id).not.toBe(page1[1]!.run_id)
    c.close()
  })
})
