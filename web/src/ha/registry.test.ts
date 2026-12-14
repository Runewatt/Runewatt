import { describe, expect, it } from 'vitest'
import { HassConnection } from './client'
import { applyEntitiesMessage } from './entities'
import { mockSocketFactory } from './mock'
import { aliasList, canChangeId, entityPatch, formFor, helperEntityId, helperFields, validEntityId, voiceExposed, type EntityRegistryEntry, type HelperItem } from './registry'
import type { AreaRegistryEntry, HassEntities } from './types'

const wait = (ms: number) => new Promise((r) => setTimeout(r, ms))

const entry = (over: Partial<EntityRegistryEntry> = {}): EntityRegistryEntry => ({
  entity_id: 'light.lamp',
  platform: 'demo',
  unique_id: 'lamp',
  name: null,
  icon: null,
  area_id: null,
  device_id: null,
  disabled_by: null,
  hidden_by: null,
  original_name: 'Lamp',
  ...over,
})

describe('entity settings form', () => {
  it('sends only what changed, with empty text clearing', () => {
    const e = entry({ name: 'Desk', area_id: 'office' })
    const f = formFor(e)
    expect(entityPatch(e, f)).toBeNull()
    expect(entityPatch(e, { ...f, name: '  Desk  ' })).toBeNull()
    expect(entityPatch(e, { ...f, name: '' })).toEqual({ name: null })
    expect(entityPatch(e, { ...f, icon: 'mdi:lamp', area_id: '' })).toEqual({ icon: 'mdi:lamp', area_id: null })
    expect(entityPatch(e, { ...f, shown: false })).toEqual({ hidden_by: 'user' })
    expect(entityPatch(entry({ hidden_by: 'user' }), { ...formFor(entry({ hidden_by: 'user' })), shown: true })).toEqual({ hidden_by: null })
    expect(entityPatch(e, { ...f, entity_id: 'light.desk' })).toEqual({ new_entity_id: 'light.desk' })
  })

  it('sends labels only when they change', () => {
    const e = entry({ labels: ['cozy'] })
    const f = formFor(e)
    expect(f.labels).toEqual(['cozy'])
    expect(entityPatch(e, f)).toBeNull()
    expect(entityPatch(e, { ...f, labels: ['cozy', 'kids'] })).toEqual({ labels: ['cozy', 'kids'] })
    expect(entityPatch(e, { ...f, labels: [] })).toEqual({ labels: [] })
    expect(entityPatch(entry(), formFor(entry()))).toBeNull()
  })

  it('says what voice sees, and sends aliases and the voice switch only when they change', () => {
    expect(voiceExposed(entry())).toBe(true)
    expect(voiceExposed(entry({ entity_id: 'lock.front' }))).toBe(false)
    expect(voiceExposed(entry({ entity_id: 'cover.garage' }), 'garage')).toBe(false)
    expect(voiceExposed(entry({ entity_id: 'cover.blind' }), 'blind')).toBe(true)
    expect(voiceExposed(entry({ entity_category: 'config' }))).toBe(false)
    expect(voiceExposed(entry({ hidden_by: 'user' }))).toBe(false)
    expect(voiceExposed(entry({ entity_id: 'lock.front', options: { conversation: { should_expose: true } } }))).toBe(true)
    expect(voiceExposed(entry({ options: { conversation: { should_expose: false } } }))).toBe(false)
    expect(aliasList(' big lamp, , reading light,big lamp ')).toEqual(['big lamp', 'reading light'])

    const e = entry({ aliases: ['big lamp'] })
    const f = formFor(e)
    expect(f.voice).toBe(true)
    expect(f.aliases).toBe('big lamp')
    expect(entityPatch(e, { ...f, aliases: 'big lamp ,' })).toBeNull()
    expect(entityPatch(e, { ...f, aliases: 'big lamp, desk light' })).toEqual({ aliases: ['big lamp', 'desk light'] })
    expect(entityPatch(e, { ...f, voice: false })).toEqual({ options_domain: 'conversation', options: { should_expose: false } })
    const lock = entry({ entity_id: 'lock.front' })
    expect(entityPatch(lock, { ...formFor(lock), voice: true })).toEqual({ options_domain: 'conversation', options: { should_expose: true } })
    // Hidden, it's hidden from voice too: the switch isn't sent.
    expect(entityPatch(e, { ...f, shown: false, voice: false })).toEqual({ hidden_by: 'user' })
  })

  it('offers a new id only to helpers and to entities nothing provides', () => {
    expect(canChangeId(entry(), false)).toBe(false)
    expect(canChangeId(entry(), true)).toBe(true)
    expect(canChangeId(entry({ entity_id: 'input_boolean.away', platform: 'input_boolean' }), false)).toBe(true)
    expect(validEntityId('light.desk_2', 'light')).toBe(true)
    for (const bad of ['switch.desk', 'light.Desk', 'light.', 'light.a__b', 'light.desk_']) expect(validEntityId(bad, 'light')).toBe(false)
  })

  it('turns the helper form into settings, in words when something is wrong', () => {
    expect(helperFields('input_boolean', { name: ' ' })).toBe('Give it a name.')
    expect(helperFields('input_number', { name: 'T', min: '10', max: '5' })).toMatch(/below/)
    expect(helperFields('input_number', { name: 'T', min: 'x', max: '5' })).toMatch(/number/)
    expect(helperFields('input_number', { name: 'T', min: '10', max: '30', step: '0.5', unit_of_measurement: '°C' })).toEqual({
      name: 'T', min: 10, max: 30, step: 0.5, unit_of_measurement: '°C',
    })
    expect(helperFields('input_select', { name: 'Mode', options: 'Home\n\n Away \nHome' })).toMatch(/once/)
    expect(helperFields('input_select', { name: 'Mode', options: 'Home\n Away ' })).toEqual({ name: 'Mode', options: ['Home', 'Away'] })
    expect(helperFields('counter', { name: 'Cups', initial: '', step: '2' })).toEqual({ name: 'Cups', step: 2 })
  })

  it("finds a helper's entity after it has been given a new id", () => {
    const item: HelperItem = { id: 'away', name: 'Away' }
    expect(helperEntityId('input_boolean', item, [])).toBe('input_boolean.away')
    const moved = entry({ entity_id: 'input_boolean.on_holiday', platform: 'input_boolean', unique_id: 'away' })
    expect(helperEntityId('input_boolean', item, [moved])).toBe('input_boolean.on_holiday')
  })
})

describe('demo server edits its registries', () => {
  it('areas, entity names, disabling, helpers and new ids', async () => {
    const c = new HassConnection({ url: 'demo://', token: 'demo', socketFactory: mockSocketFactory, pingInterval: 0 })
    await c.connect()
    let ents: HassEntities = {}
    await c.subscribeEntities((m) => (ents = applyEntitiesMessage(ents, m)))
    const events: string[] = []
    await c.subscribeEvents((e: { event_type: string }) => events.push(e.event_type), 'entity_registry_updated')
    await wait(50)
    const err = async (msg: Record<string, unknown> & { type: string }) =>
      ((await c.sendMessagePromise(msg).catch((e: unknown) => e)) as { code: string }).code

    // Areas.
    const a = await c.sendMessagePromise<AreaRegistryEntry>({ type: 'config/area_registry/create', name: 'Attic' })
    expect(a.area_id).toBe('attic')
    expect(await err({ type: 'config/area_registry/create', name: 'attic' })).toBe('invalid_format')
    await c.sendMessagePromise({ type: 'config/area_registry/update', area_id: 'attic', name: 'Loft' })

    // A name shows in the state and stays when the light changes; clearing brings back its own.
    const lamp = 'light.kitchen_pendants'
    const own = ents[lamp]!.attributes.friendly_name
    await c.sendMessagePromise({ type: 'config/entity_registry/update', entity_id: lamp, name: 'Over the island', area_id: 'attic' })
    await wait(20)
    expect(ents[lamp]!.attributes.friendly_name).toBe('Over the island')
    await c.callService('light', 'toggle', {}, { entity_id: lamp })
    await wait(20)
    expect(ents[lamp]!.attributes.friendly_name).toBe('Over the island')
    expect(await err({ type: 'config/entity_registry/update', entity_id: lamp, new_entity_id: 'light.island' })).toBe('not_supported')
    await c.sendMessagePromise({ type: 'config/entity_registry/update', entity_id: lamp, name: null })
    await wait(20)
    expect(ents[lamp]!.attributes.friendly_name).toBe(own)

    // Deleting the area takes it off the lamp.
    await c.sendMessagePromise({ type: 'config/area_registry/delete', area_id: 'attic' })
    const got = await c.sendMessagePromise<EntityRegistryEntry>({ type: 'config/entity_registry/get', entity_id: lamp })
    expect(got.area_id).toBeNull()

    // Disabled: no state until it's turned back on.
    await c.sendMessagePromise({ type: 'config/entity_registry/update', entity_id: lamp, disabled_by: 'user' })
    await wait(20)
    expect(ents[lamp]).toBeUndefined()
    await c.sendMessagePromise({ type: 'config/entity_registry/update', entity_id: lamp, disabled_by: null })
    await wait(20)
    expect(ents[lamp]).toBeDefined()

    // Helpers: made, used, given a new id, deleted.
    const h = await c.sendMessagePromise<HelperItem>({ type: 'input_boolean/create', name: 'Guests staying' })
    expect(h.id).toBe('guests_staying')
    await wait(20)
    expect(ents['input_boolean.guests_staying']?.state).toBe('off')
    await c.callService('input_boolean', 'toggle', {}, { entity_id: 'input_boolean.guests_staying' })
    await wait(20)
    expect(ents['input_boolean.guests_staying']?.state).toBe('on')
    await c.sendMessagePromise({ type: 'config/entity_registry/update', entity_id: 'input_boolean.guests_staying', new_entity_id: 'input_boolean.guests' })
    await wait(20)
    expect(ents['input_boolean.guests_staying']).toBeUndefined()
    expect(ents['input_boolean.guests']?.state).toBe('on')
    expect(await err({ type: 'input_number/create', name: 'T', min: 5, max: 1 })).toBe('invalid_format')
    await c.sendMessagePromise({ type: 'input_boolean/delete', input_boolean_id: 'guests_staying' })
    await wait(20)
    expect(ents['input_boolean.guests']).toBeUndefined()
    expect(await c.sendMessagePromise<HelperItem[]>({ type: 'input_boolean/list' })).toEqual([])
    expect(events.length).toBeGreaterThan(3)
    c.close()
  })
})

describe('timers and dates', () => {
  it('reads the form for a timer and a date and time', () => {
    expect(helperFields('timer', { name: 'Tea', duration: '0:04:00', restore: 'true' })).toEqual({ name: 'Tea', duration: '0:04:00', restore: true })
    expect(helperFields('timer', { name: 'Tea', duration: '240' })).toEqual({ name: 'Tea', duration: 240 })
    expect(helperFields('timer', { name: 'Tea', duration: 'four minutes' })).toMatch(/0:05:00/)
    expect(helperFields('input_datetime', { name: 'Alarm' })).toEqual({ name: 'Alarm', has_date: true, has_time: true })
    expect(helperFields('input_datetime', { name: 'Wake', has: 'time' })).toEqual({ name: 'Wake', has_date: false, has_time: true })
  })

  it('the demo runs a timer and sets a time', async () => {
    const c = new HassConnection({ url: 'demo://', token: 'demo', socketFactory: mockSocketFactory, pingInterval: 0 })
    await c.connect()
    let ents: HassEntities = {}
    await c.subscribeEntities((m) => (ents = applyEntitiesMessage(ents, m)))
    const finished: string[] = []
    await c.subscribeEvents((e: { data: { entity_id: string } }) => finished.push(e.data.entity_id), 'timer.finished')
    await c.sendMessagePromise({ type: 'timer/create', name: 'Egg', duration: '0:00:01' })
    await wait(20)
    expect(ents['timer.egg']?.attributes.duration).toBe('0:00:01')
    await c.callService('timer', 'start', {}, { entity_id: 'timer.egg' })
    await wait(20)
    expect(ents['timer.egg']?.state).toBe('active')
    await wait(1100)
    expect(ents['timer.egg']?.state).toBe('idle')
    expect(finished).toEqual(['timer.egg'])
    await c.sendMessagePromise({ type: 'input_datetime/create', name: 'Alarm', has_date: true, has_time: true })
    await c.callService('input_datetime', 'set_datetime', { date: '2026-12-24', time: '07:30' }, { entity_id: 'input_datetime.alarm' })
    await wait(20)
    expect(ents['input_datetime.alarm']?.state).toBe('2026-12-24 07:30:00')
    c.close()
  })
})

describe('schedules', () => {
  it('reads each day’s times, sorted, and says what’s wrong with them', async () => {
    const { dayBlocks, dayText } = await import('./registry')
    expect(dayBlocks('17:00 - 22:30, 7-9')).toEqual([
      { from: '07:00:00', to: '09:00:00' },
      { from: '17:00:00', to: '22:30:00' },
    ])
    expect(dayBlocks('22:00 to 24:00')).toEqual([{ from: '22:00:00', to: '24:00:00' }])
    expect(dayBlocks('')).toEqual([])
    expect(dayBlocks('9:00-8:00')).toMatch(/before/)
    expect(dayBlocks('7:00-9:00, 8:00-10:00')).toMatch(/overlaps/)
    expect(dayBlocks('morning')).toMatch(/isn't like/)
    expect(dayBlocks('25:00-26:00')).toMatch(/isn't like/)
    expect(dayText([{ from: '07:00:00', to: '09:00:00' }, { from: '17:00:00', to: '22:30:15' }])).toBe('07:00-09:00, 17:00-22:30:15')
  })

  it('makes a schedule from the week’s fields', () => {
    expect(helperFields('schedule', { name: 'Heating' })).toMatch(/at least one day/)
    expect(helperFields('schedule', { name: 'Heating', tuesday: 'soon' })).toMatch(/^Tuesday: /)
    const f = helperFields('schedule', { name: 'Heating', monday: '7:00-9:00', saturday: '10-12' }) as Record<string, unknown>
    expect(f.monday).toEqual([{ from: '07:00:00', to: '09:00:00' }])
    expect(f.saturday).toEqual([{ from: '10:00:00', to: '12:00:00' }])
    expect(f.sunday).toEqual([])
  })
})

describe('template sensors', () => {
  it('reads the form, and its entity is a sensor or a binary sensor', async () => {
    const { helperEntityDomain } = await import('./registry')
    expect(helperFields('template', { name: 'T' })).toMatch(/template/)
    expect(helperFields('template', { name: 'T', template_type: 'sensor', state: ' {{ 1 }} ', unit_of_measurement: 'W' })).toEqual({
      name: 'T', template_type: 'sensor', state: '{{ 1 }}', unit_of_measurement: 'W',
    })
    // A binary sensor has no unit.
    expect(helperFields('template', { name: 'T', template_type: 'binary_sensor', state: '{{ true }}', unit_of_measurement: 'W' })).toEqual({
      name: 'T', template_type: 'binary_sensor', state: '{{ true }}',
    })
    expect(helperEntityDomain('template', { template_type: 'binary_sensor' })).toBe('binary_sensor')
    expect(helperEntityDomain('template', {})).toBe('sensor')
    expect(helperEntityId('template', { id: 'warmest', name: 'Warmest' }, [])).toBe('sensor.warmest')
    const entry = { entity_id: 'sensor.warmest', platform: 'template', unique_id: 'warmest' } as EntityRegistryEntry
    expect(canChangeId(entry, false)).toBe(true)
  })
})

describe('groups', () => {
  it('reads the form, and its entity is in its members’ domain', async () => {
    const { helperEntityDomain } = await import('./registry')
    expect(helperFields('group', { name: 'G', group_type: 'light' })).toMatch(/member/)
    expect(helperFields('group', { name: 'G', group_type: 'light', entities: 'light.a\nlight.b\nlight.a', all: 'true', aggregate: 'max' })).toEqual({
      name: 'G', group_type: 'light', entities: ['light.a', 'light.b'], all: true,
    })
    expect(helperFields('group', { name: 'G', group_type: 'sensor', entities: 'sensor.a', aggregate: 'max', all: 'true', unit_of_measurement: '°C' })).toEqual({
      name: 'G', group_type: 'sensor', entities: ['sensor.a'], aggregate: 'max', unit_of_measurement: '°C',
    })
    expect(helperEntityDomain('group', { group_type: 'fan' })).toBe('fan')
    expect(helperEntityId('group', { id: 'downstairs', name: 'Downstairs', group_type: 'light' }, [])).toBe('light.downstairs')
    expect(canChangeId({ entity_id: 'light.downstairs', platform: 'group', unique_id: 'downstairs' } as EntityRegistryEntry, false)).toBe(true)
  })
})

describe('editing a helper', () => {
  it('fills the form from its settings and sends them back unchanged', async () => {
    const { helperForm, helperPatch } = await import('./registry')
    const num: HelperItem = { id: 'target', name: 'Target', icon: 'mdi:thermometer', min: 15, max: 25, step: 0.5, mode: 'box', unit_of_measurement: '°C', initial: 20 }
    const f = helperForm('input_number', num)
    expect(f).toEqual({ name: 'Target', icon: 'mdi:thermometer', min: '15', max: '25', step: '0.5', mode: 'box', unit_of_measurement: '°C', initial: '20' })
    expect(helperPatch('input_number', num, f)).toEqual({ name: 'Target', icon: 'mdi:thermometer', min: 15, max: 25, step: 0.5, mode: 'box', unit_of_measurement: '°C', initial: 20 })
  })

  it('clears what the form leaves empty, so the server goes back to its default', async () => {
    const { helperForm, helperPatch } = await import('./registry')
    const num: HelperItem = { id: 'target', name: 'Target', icon: 'mdi:x', min: 0, max: 10, step: 1, mode: 'box', unit_of_measurement: 'W' }
    const f = { ...helperForm('input_number', num), icon: '', mode: '', unit_of_measurement: '' }
    expect(helperPatch('input_number', num, f)).toEqual({ name: 'Target', min: 0, max: 10, step: 1, icon: null, mode: null, unit_of_measurement: null })
    const ctr: HelperItem = { id: 'cups', name: 'Cups', initial: 0, step: 1, restore: false }
    expect(helperForm('counter', ctr).restore).toBe('false')
    expect(helperPatch('counter', ctr, { ...helperForm('counter', ctr), restore: '' })).toMatchObject({ restore: null })
    const tmr: HelperItem = { id: 'tea', name: 'Tea', duration: '2 days, 1:00:00', restore: true }
    expect(helperForm('timer', tmr)).toEqual({ name: 'Tea', duration: '49:00:00', restore: 'true' })
  })

  it('keeps the kind-specific settings each kind edits', async () => {
    const { helperForm, helperPatch } = await import('./registry')
    const sel: HelperItem = { id: 'mode', name: 'Mode', options: ['Home', 'Away'], initial: 'Away' }
    const f = helperForm('input_select', sel)
    expect(f).toMatchObject({ options: 'Home\nAway', initial: 'Away' })
    expect(helperPatch('input_select', sel, { ...f, options: 'Home\nNight' })).toBe('It must start on one of the options.')
    expect(helperPatch('input_select', sel, { ...f, options: 'Home\nNight', initial: '' })).toEqual({ name: 'Mode', options: ['Home', 'Night'], initial: null })
    const dt: HelperItem = { id: 'alarm', name: 'Alarm', has_date: false, has_time: true, initial: '07:00:00' }
    expect(helperForm('input_datetime', dt)).toMatchObject({ has: 'time', initial: '07:00:00' })
    const b: HelperItem = { id: 'guests', name: 'Guests', initial: true }
    expect(helperPatch('input_boolean', b, helperForm('input_boolean', b))).toEqual({ name: 'Guests', initial: true })
    expect(helperPatch('input_boolean', b, { name: 'Guests' })).toEqual({ name: 'Guests', initial: null })
    expect(helperFields('input_number', { name: 'N', min: '0', max: '10', initial: '11' })).toBe('The starting value must be between the lowest and highest.')
  })

  it('keeps the data a schedule time carries when its times stay', async () => {
    const { helperForm, helperPatch } = await import('./registry')
    const s: HelperItem = { id: 'heat', name: 'Heat', monday: [{ from: '07:00:00', to: '09:00:00', data: { temperature: 21 } }] }
    const f = helperForm('schedule', s)
    expect(f.monday).toBe('07:00-09:00')
    const out = helperPatch('schedule', s, { ...f, monday: '7:00-9:00, 17:00-18:00' }) as Record<string, unknown>
    expect(out.monday).toEqual([
      { from: '07:00:00', to: '09:00:00', data: { temperature: 21 } },
      { from: '17:00:00', to: '18:00:00' },
    ])
  })

  it('keeps a group’s members and options', async () => {
    const { helperForm, helperPatch } = await import('./registry')
    const g: HelperItem = { id: 'down', name: 'Down', group_type: 'light', entities: ['light.a', 'light.b'], all: true }
    const f = helperForm('group', g)
    expect(f).toMatchObject({ group_type: 'light', entities: 'light.a\nlight.b', all: 'true' })
    expect(helperPatch('group', g, { ...f, all: '' })).toEqual({ name: 'Down', group_type: 'light', entities: ['light.a', 'light.b'], all: null })
  })
})

describe('alarms', () => {
  it('reads the form into modes, sends a code only when one is typed, and never shows one back', async () => {
    const { helperEntityDomain, helperForm, helperPatch } = await import('./registry')
    expect(helperFields('alarm', { name: 'House' })).toMatch(/mode/)
    expect(helperFields('alarm', { name: 'House', away_on: 'true', code: '123' })).toMatch(/4 to 64/)
    expect(helperFields('alarm', { name: 'House', away_on: 'true', away_delay: '1.5' })).toMatch(/Away: Time to disarm.*0 to 3600/)
    expect(helperFields('alarm', { name: 'House', away_on: 'true', away_trigger: '90000' })).toMatch(/86400/)
    const made = helperFields('alarm', {
      name: 'House', code: '0042', away_on: 'true', away_arming: '30', away_delay: '0',
      away_sensors: 'binary_sensor.door\nbinary_sensor.hall\nbinary_sensor.door', night_on: '', night_arming: '5', code_arm_required: 'false',
    })
    expect(made).toEqual({
      name: 'House', code: '0042', code_arm_required: false, disarm_after_trigger: false, trigger_again: true,
      modes: { away: { arming_time: 30, delay_time: 0, sensors: ['binary_sensor.door', 'binary_sensor.hall'] } },
    })
    expect(helperEntityDomain('alarm', {})).toBe('alarm_control_panel')
    expect(helperEntityId('alarm', { id: 'house', name: 'House' }, [])).toBe('alarm_control_panel.house')
    expect(canChangeId({ entity_id: 'alarm_control_panel.house', platform: 'alarm', unique_id: 'house' } as EntityRegistryEntry, false)).toBe(true)

    // As the server lists it: only whether there's a code, never the code or its hash.
    const item: HelperItem = {
      id: 'house', name: 'House', code_format: 'number', code_arm_required: false, disarm_after_trigger: true, trigger_again: true, trigger_time: 120,
      modes: { away: { arming_time: 30, delay_time: 0, trigger_time: 120, sensors: ['binary_sensor.door'] } },
    }
    const f = helperForm('alarm', item)
    expect(f).toEqual({
      name: 'House', has_code: 'number', code_arm_required: 'false', disarm_after_trigger: 'true',
      away_on: 'true', away_arming: '30', away_delay: '0', away_trigger: '120', away_sensors: 'binary_sensor.door',
    })
    const kept = helperPatch('alarm', item, f) as Record<string, unknown>
    expect(kept).not.toHaveProperty('code')
    expect(kept).not.toHaveProperty('remove_code')
    expect(kept.modes).toEqual({ away: { arming_time: 30, delay_time: 0, trigger_time: 120, sensors: ['binary_sensor.door'] } })
    expect(helperPatch('alarm', item, { ...f, remove_code: 'true' })).toMatchObject({ remove_code: true })
    expect(helperPatch('alarm', item, { ...f, code: 'open sesame', remove_code: 'true' })).toMatchObject({ code: 'open sesame' })
  })

  it('the demo makes an alarm panel and keeps no code', async () => {
    const conn = new HassConnection({ url: 'demo://', token: 'demo', socketFactory: mockSocketFactory, pingInterval: 0 })
    await conn.connect()
    const made = await conn.sendMessagePromise<HelperItem>({ type: 'alarm/create', name: 'House', code: '2468', modes: { away: { sensors: [] }, night: {} } })
    expect(made).not.toHaveProperty('code')
    expect(made.code_format).toBe('number')
    const listed = await conn.sendMessagePromise<HelperItem[]>({ type: 'alarm/list' })
    expect(JSON.stringify(listed)).not.toContain('2468')
    conn.close()
  })
})
