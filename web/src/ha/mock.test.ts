import { describe, expect, it } from 'vitest'
import { HassConnection } from './client'
import { applyEntitiesMessage } from './entities'
import { mockSocketFactory } from './mock'
import type { HassConfig, HassEntities } from './types'
import type { SettingsView } from '@/settings/model'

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
})
