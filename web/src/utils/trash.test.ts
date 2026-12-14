import { afterEach, beforeEach, describe, expect, it } from 'vitest'
import { createPinia, disposePinia, setActivePinia, type Pinia } from 'pinia'
import { copyName, freeId } from './trash'
import { useHass } from '@/stores/hass'
import { useAutomations } from '@/stores/automations'
import { useScripts } from '@/stores/scripts'
import { useScenes } from '@/stores/scenes'
import { useToasts } from '@/stores/toasts'

describe('copy names and ids', () => {
  it('names a copy and finds an id nothing has', () => {
    expect(copyName('Movie time')).toBe('Movie time copy')
    const taken = new Set(['movie_time_copy', 'movie_time_copy_2'])
    expect(freeId('Movie time copy', (x) => taken.has(x))).toBe('movie_time_copy_3')
    expect(freeId('Movie time copy', () => false)).toBe('movie_time_copy')
    expect(freeId('!!!', () => false, 'scene')).toBe('scene')
    expect(freeId('x'.repeat(100), () => false).length).toBeLessThanOrEqual(64)
  })
})

describe('duplicate and undoable delete (demo)', () => {
  let pinia: Pinia
  beforeEach(async () => {
    pinia = createPinia()
    setActivePinia(pinia)
    await useHass().connectDemo()
  })
  afterEach(() => disposePinia(pinia))

  /** Runs the Undo in the newest toast. */
  const undo = () => {
    const last = useToasts().items.at(-1)!
    expect(last.action).toBeDefined()
    last.action!.run()
  }
  const until = async (cond: () => boolean) => {
    const end = Date.now() + 10_000
    while (!cond() && Date.now() < end) await new Promise((r) => setTimeout(r, 20))
    expect(cond()).toBe(true)
  }

  it('duplicates an automation turned off and brings a deleted one back with Undo', async () => {
    const store = useAutomations()
    await store.refresh()
    const id = await store.duplicate('porch_light_at_sunset')
    expect(id).toBe('porch_light_at_sunset_copy')
    await store.refresh()
    const copy = store.list.find((a) => a.id === id)!
    expect(copy.alias).toBe('Porch light at sunset copy')
    expect(copy.enabled).toBe(false)
    // A second copy gets the next free id.
    expect(await store.duplicate('porch_light_at_sunset')).toBe('porch_light_at_sunset_copy_2')

    expect(await store.remove('good_night')).toBe(true)
    expect(store.list.some((a) => a.id === 'good_night')).toBe(false)
    expect(store.trashed.map((x) => x.id)).toContain('good_night')
    undo()
    await until(() => store.list.some((a) => a.id === 'good_night') && !store.trashed.some((x) => x.id === 'good_night'))
    // It comes back with its versions.
    expect((await store.versions('good_night')).length).toBeGreaterThan(0)
  })

  it('restores and purges deleted scripts', async () => {
    const hass = useHass()
    const store = useScripts()
    await store.refresh()
    const id = await store.duplicate('movie_time')
    expect(id).toBe('movie_time_copy')
    await until(() => hass.entities['script.movie_time_copy']?.attributes.friendly_name === 'Movie time copy')

    await store.remove('movie_time')
    expect(hass.entities['script.movie_time']).toBeUndefined()
    await store.loadTrash()
    expect(store.trashed[0]).toMatchObject({ id: 'movie_time', name: 'Movie time' })
    expect(await store.restore('movie_time')).toBe(true)
    await until(() => hass.entities['script.movie_time'] !== undefined)

    await store.remove('movie_time_copy')
    expect(await store.purge('movie_time_copy')).toBe(true)
    await store.loadTrash()
    expect(store.trashed.some((x) => x.id === 'movie_time_copy')).toBe(false)
    expect(await store.restore('movie_time_copy')).toBe(false)
  })

  it('duplicates a scene and undoes its delete', async () => {
    const hass = useHass()
    const store = useScenes()
    await store.refresh()
    const id = await store.duplicate('movie_night')
    expect(id).toBe('movie_night_copy')
    await until(() => hass.entities['scene.movie_night_copy'] !== undefined)

    await store.remove('movie_night')
    expect(hass.entities['scene.movie_night']).toBeUndefined()
    undo()
    await until(() => hass.entities['scene.movie_night'] !== undefined)
  })
})
