import { describe, expect, it } from 'vitest'
import { HassConnection } from './client'
import { applyEntitiesMessage } from './entities'
import { mockSocketFactory } from './mock'
import type { HassConfig, HassEntities } from './types'
import type { SettingsView } from '@/settings/model'
import type { AutomationSummary, RunSearch } from '@/automations/types'
import type { ScriptSummary } from '@/scripts/types'
import type { SceneSummary } from '@/scenes/types'

const wait = (ms: number) => new Promise((r) => setTimeout(r, ms))

describe('demo server speaks the real protocol', () => {
  it('streams entities and applies call_service results as compressed diffs', async () => {
    const c = new HassConnection({ url: 'demo://', token: 'demo', socketFactory: mockSocketFactory, pingInterval: 0 })
    await c.connect()
    let ents: HassEntities = {}
    await c.subscribeEntities((m) => (ents = applyEntitiesMessage(ents, m)))
    await wait(50)
    expect(ents['light.kitchen_pendants']?.state).toBe('off')
    await c.callService('light', 'turn_on', { brightness_pct: 50 }, { entity_id: 'light.kitchen_pendants' })
    await wait(50)
    expect(ents['light.kitchen_pendants']?.state).toBe('on')
    expect(ents['light.kitchen_pendants']?.attributes.brightness).toBe(128)
    const err = (await c.callService('light', 'explode', {}, { entity_id: 'light.kitchen_pendants' }).catch((e: unknown) => e)) as { code: string }
    expect(err.code).toBe('not_found')
    const plugins = await c.sendMessagePromise<unknown[]>({ type: 'runewatt/plugins/list' })
    expect(plugins.length).toBeGreaterThan(0)
    c.close()
  })

  it("answers a sentence the way the server's conversation agent does, by name or alias", async () => {
    const c = new HassConnection({ url: 'demo://', token: 'demo', socketFactory: mockSocketFactory, pingInterval: 0 })
    await c.connect()
    let ents: HassEntities = {}
    await c.subscribeEntities((m) => (ents = applyEntitiesMessage(ents, m)))
    await wait(50)
    type Said = { response: { response_type: string; speech: { plain: { speech: string } } } }
    const say = (text: string) => c.sendMessagePromise<Said>({ type: 'conversation/process', text })
    const r = await say('Turn on the pendants')
    expect(r.response.response_type).toBe('action_done')
    expect(r.response.speech.plain.speech).toBe('Turned on Pendants.')
    await wait(50)
    expect(ents['light.kitchen_pendants']?.state).toBe('on')

    await c.sendMessagePromise({ type: 'config/entity_registry/update', entity_id: 'light.kitchen_pendants', aliases: ['island lights'] })
    expect((await say('switch the island lights off')).response.response_type).toBe('action_done')
    await wait(50)
    expect(ents['light.kitchen_pendants']?.state).toBe('off')

    await c.sendMessagePromise({ type: 'config/entity_registry/update', entity_id: 'light.kitchen_pendants', options_domain: 'conversation', options: { should_expose: false } })
    expect((await say('turn on the island lights')).response.response_type).toBe('error')
    expect((await say('make me a sandwich')).response.response_type).toBe('error')
    c.close()
  })

  it('makes and deletes backups, and shows the key once', async () => {
    const c = new HassConnection({ url: 'demo://', token: 'demo', socketFactory: mockSocketFactory, pingInterval: 0 })
    await c.connect()
    type List = { backups: { name: string }[]; key: { shown: boolean } }
    const list = () => c.sendMessagePromise<List>({ type: 'runewatt/backups/list' })
    const before = (await list()).backups.length
    const made = await c.sendMessagePromise<{ name: string }>({ type: 'runewatt/backups/create', history: true })
    expect((await list()).backups[0]?.name).toBe(made.name)
    await c.sendMessagePromise({ type: 'runewatt/backups/delete', name: made.name })
    expect((await list()).backups.length).toBe(before)
    expect((await list()).key.shown).toBe(false)
    await c.sendMessagePromise({ type: 'runewatt/backups/key' })
    expect((await list()).key.shown).toBe(true)
    const err = (await c.sendMessagePromise({ type: 'runewatt/backups/key' }).catch((e: unknown) => e)) as { code: string }
    expect(err.code).toBe('not_allowed')
    c.close()
  })

  it('changes settings, refuses bad ones, and resets to the default', async () => {
    const c = new HassConnection({ url: 'demo://', token: 'demo', socketFactory: mockSocketFactory, pingInterval: 0 })
    await c.connect()
    const v = await c.sendMessagePromise<SettingsView>({ type: 'runewatt/settings/get' })
    const get = (view: SettingsView, k: string) => view.settings.find((s) => s.key === k)!
    expect(get(v, 'max_entities').value).toBe(500)
    let next = await c.sendMessagePromise<SettingsView>({ type: 'runewatt/settings/update', changes: { max_entities: 20, demo: false, location_name: 'Cabin' } })
    expect(get(next, 'max_entities')).toMatchObject({ value: 20, saved: true })
    expect(next.restart_pending).toEqual(['demo'])
    expect((await c.sendMessagePromise<HassConfig>({ type: 'get_config' })).location_name).toBe('Cabin')
    const err = (await c.sendMessagePromise({ type: 'runewatt/settings/update', changes: { max_entities: 0 } }).catch((e: unknown) => e)) as { code: string }
    expect(err.code).toBe('invalid_format')
    next = await c.sendMessagePromise<SettingsView>({ type: 'runewatt/settings/update', changes: { max_entities: null, demo: null } })
    expect(get(next, 'max_entities')).toMatchObject({ value: 500, saved: false })
    expect(next.restart_pending).toEqual([])
    c.close()
  })

  it('shows temperatures in the units the home uses, both ways', async () => {
    const c = new HassConnection({ url: 'demo://', token: 'demo', socketFactory: mockSocketFactory, pingInterval: 0 })
    await c.connect()
    let ents: HassEntities = {}
    await c.subscribeEntities((m) => (ents = applyEntitiesMessage(ents, m)))
    await wait(50)
    const celsius = Number(ents['sensor.living_room_temperature']?.state)
    expect(ents['climate.living_room']?.attributes.temperature_unit).toBe('°C')
    await c.sendMessagePromise({ type: 'runewatt/settings/update', changes: { unit_system: 'us_customary' } })
    await wait(50)
    const room = ents['sensor.living_room_temperature']!
    expect(room.attributes.unit_of_measurement).toBe('°F')
    expect(Number(room.state)).toBeCloseTo((celsius * 9) / 5 + 32, -1)
    expect(ents['climate.living_room']?.attributes).toMatchObject({ temperature_unit: '°F', target_temp_step: 1, max_temp: 86 })
    expect(ents['weather.home']?.attributes.temperature_unit).toBe('°F')
    // 72 °F is 22.2 °C, which the thermostat takes in half degrees: 22 °C, shown as 72 °F.
    await c.callService('climate', 'set_temperature', { temperature: 72 }, { entity_id: 'climate.living_room' })
    await wait(50)
    expect(ents['climate.living_room']?.attributes.temperature).toBe(72)
    await c.sendMessagePromise({ type: 'runewatt/settings/update', changes: { unit_system: null } })
    await wait(50)
    expect(ents['climate.living_room']?.attributes).toMatchObject({ temperature: 22, temperature_unit: '°C' })
    c.close()
  })

  it('saves, runs and deletes scripts, with fields as variables', async () => {
    const c = new HassConnection({ url: 'demo://', token: 'demo', socketFactory: mockSocketFactory, pingInterval: 0 })
    await c.connect()
    let ents: HassEntities = {}
    await c.subscribeEntities((m) => (ents = applyEntitiesMessage(ents, m)))
    const bad = (await c.sendMessagePromise({ type: 'runewatt/scripts/save', script_id: 'turn_on', script: { alias: 'x', sequence: [{ delay: 1 }] } }).catch((e: unknown) => e)) as { code: string }
    expect(bad.code).toBe('invalid_format')
    const empty = (await c.sendMessagePromise({ type: 'runewatt/scripts/save', script_id: 'empty', script: { alias: 'Empty' } }).catch((e: unknown) => e)) as { message: string }
    expect(empty.message).toContain('/sequence: Add at least one step.')
    const dim = { alias: 'Dim it', fields: { level: {} }, sequence: [{ action: 'light.turn_on', target: { entity_id: 'light.kitchen_pendants' }, data: { brightness: '{{ level }}' } }] }
    await c.sendMessagePromise({ type: 'runewatt/scripts/save', script_id: 'dim_it', script: dim })
    await wait(30)
    expect(ents['script.dim_it']?.attributes.friendly_name).toBe('Dim it')
    await c.callService('script', 'dim_it', { level: 51 })
    await wait(30)
    expect(ents['light.kitchen_pendants']?.attributes.brightness).toBe(51)
    await c.callService('script', 'turn_on', { variables: { level: 12 } }, { entity_id: 'script.dim_it' })
    await wait(30)
    expect(ents['light.kitchen_pendants']?.attributes.brightness).toBe(12)
    const traces = await c.sendMessagePromise<{ outcome: string }[]>({ type: 'runewatt/scripts/traces', script_id: 'dim_it' })
    expect(traces.map((t) => t.outcome)).toEqual(['finished', 'finished'])
    const list = await c.sendMessagePromise<ScriptSummary[]>({ type: 'runewatt/scripts/list' })
    expect(list.find((s) => s.id === 'dim_it')?.scopes).toContain('services:call:light')
    const services = await c.sendMessagePromise<Record<string, Record<string, unknown>>>({ type: 'get_services' })
    expect(Object.keys(services.script!)).toEqual(expect.arrayContaining(['turn_on', 'dim_it']))
    await c.sendMessagePromise({ type: 'runewatt/scripts/delete', script_id: 'dim_it' })
    await wait(30)
    expect(ents['script.dim_it']).toBeUndefined()
    c.close()
  })

  it('saves, turns on, snapshots and deletes scenes, changing only what differs', async () => {
    const c = new HassConnection({ url: 'demo://', token: 'demo', socketFactory: mockSocketFactory, pingInterval: 0 })
    await c.connect()
    let ents: HassEntities = {}
    await c.subscribeEntities((m) => (ents = applyEntitiesMessage(ents, m)))
    const calls: string[] = []
    await c.subscribeEvents((e: { data: Record<string, unknown> }) => calls.push(`${String(e.data.domain)}.${String(e.data.service)}`), 'call_service')
    // The samples are real scenes now.
    const list = await c.sendMessagePromise<SceneSummary[]>({ type: 'runewatt/scenes/list' })
    expect(list.map((s) => s.id).sort()).toEqual(['good_night', 'morning', 'movie_night'])
    expect(ents['scene.morning']?.attributes.entity_id).toContain('switch.coffee_machine')
    const bad = (await c
      .sendMessagePromise({ type: 'runewatt/scenes/save', scene_id: 'oops', scene: { name: 'Oops', entities: { 'light.porch': 'dim', 'sensor.office_co2': '400' } } })
      .catch((e: unknown) => e)) as { message: string }
    expect(bad.message).toContain('/entities/light.porch')
    expect(bad.message).toContain("can't set sensor")
    const reserved = (await c.sendMessagePromise({ type: 'runewatt/scenes/save', scene_id: 'apply', scene: { name: 'x', entities: { 'light.porch': 'on' } } }).catch((e: unknown) => e)) as { code: string }
    expect(reserved.code).toBe('invalid_format')

    const r = await c.sendMessagePromise<{ scopes: string[] }>({
      type: 'runewatt/scenes/save',
      scene_id: 'reading',
      scene: { name: 'Reading', entities: { 'light.porch': { state: 'on', brightness: 30 }, 'switch.office_monitor': 'off' } },
    })
    expect(r.scopes).toEqual(['services:call:light.turn_on', 'services:call:switch.turn_off', 'states:read:light.porch', 'states:read:switch.office_monitor'])
    await wait(30)
    expect(ents['scene.reading']?.state).toBe('unknown')
    await c.callService('scene', 'turn_on', {}, { entity_id: 'scene.reading' })
    await wait(30)
    expect(ents['light.porch']?.attributes.brightness).toBe(30)
    expect(ents['switch.office_monitor']?.state).toBe('off')
    expect(Date.parse(ents['scene.reading']!.state)).not.toBeNaN()
    // Again: nothing differs, so nothing but the scene is called.
    calls.length = 0
    await c.callService('scene', 'turn_on', {}, { entity_id: 'scene.reading' })
    await wait(30)
    expect(calls).toEqual(['scene.turn_on'])

    // A snapshot puts things back; scene.delete removes only those.
    await c.callService('scene', 'create', { scene_id: 'before', snapshot_entities: ['light.porch'] })
    await c.callService('scene', 'apply', { entities: { 'light.porch': { state: 'on', brightness: 200 } } })
    await wait(30)
    expect(ents['light.porch']?.attributes.brightness).toBe(200)
    await c.callService('scene', 'turn_on', {}, { entity_id: 'scene.before' })
    await wait(30)
    expect(ents['light.porch']?.attributes.brightness).toBe(30)
    expect((await c.sendMessagePromise<SceneSummary[]>({ type: 'runewatt/scenes/list' })).map((s) => s.id)).not.toContain('before')
    await expect(c.callService('scene', 'delete', {}, { entity_id: 'scene.reading' })).rejects.toBeTruthy()
    await c.callService('scene', 'delete', {}, { entity_id: 'scene.before' })
    await wait(30)
    expect(ents['scene.before']).toBeUndefined()

    const cap = await c.sendMessagePromise<{ entities: Record<string, unknown> }>({ type: 'runewatt/scenes/capture', entity_ids: ['light.porch', 'switch.office_monitor'] })
    expect(cap.entities).toEqual({ 'light.porch': expect.objectContaining({ state: 'on', brightness: 30 }), 'switch.office_monitor': { state: 'off' } })
    await c.sendMessagePromise({ type: 'runewatt/scenes/delete', scene_id: 'reading' })
    await wait(30)
    expect(ents['scene.reading']).toBeUndefined()
    c.close()
  })

  it('searches runs for one entity and says what watches it', async () => {
    const c = new HassConnection({ url: 'demo://', token: 'demo', socketFactory: mockSocketFactory, pingInterval: 0 })
    await c.connect()
    const list = await c.sendMessagePromise<AutomationSummary[]>({ type: 'runewatt/automations/list' })
    const porch = list.find((a) => a.alias === 'Porch light at sunset')!
    const search = (q: Record<string, unknown>) => c.sendMessagePromise<RunSearch>({ type: 'runewatt/automations/search_runs', ...q })
    const before = await search({ entity_id: 'light.porch' })
    expect(before.automations?.map((a) => a.id)).toContain(porch.id)
    const { run_id } = await c.sendMessagePromise<{ run_id: string }>({ type: 'runewatt/automations/trigger', automation_id: porch.id })
    const after = await search({ entity_id: 'light.porch' })
    expect(after.runs.find((r) => r.run_id === run_id)).toMatchObject({ automation_id: porch.id, alias: porch.alias })
    expect(after.automations?.find((a) => a.id === porch.id)?.runs).toBe((before.automations?.find((a) => a.id === porch.id)?.runs ?? 0) + 1)
    const motion = (await search({ entity_id: 'binary_sensor.hallway_motion' })).automations?.find((a) => a.alias === 'Hallway light on motion')
    expect(motion?.trigger_changes).toHaveProperty(['binary_sensor.hallway_motion'])
    expect((await search({ entity_id: 'light.nowhere' })).automations).toEqual([])
    const err = (await search({ start: '2026-01-01T00:00:00Z', end: '2026-03-01T00:00:00Z' }).catch((e: unknown) => e)) as { code: string }
    expect(err.code).toBe('invalid_format')
    c.close()
  })
})
