import { describe, expect, it } from 'vitest'
import { HassConnection } from './client'
import { mockSocketFactory } from './mock'
import { photoIdOf } from './areaPhotos'
import type { AreaRegistryEntry } from './types'

describe('area photos', () => {
  it('reads only photo ids from an area picture', () => {
    const id = 'ab'.repeat(32)
    expect(photoIdOf(`photo:${id}`)).toBe(id)
    expect(photoIdOf('https://example.com/kitchen.jpg')).toBeNull()
    expect(photoIdOf('photo:../secrets')).toBeNull()
    expect(photoIdOf(`photo:${id.toUpperCase()}`)).toBeNull()
    expect(photoIdOf(null)).toBeNull()
  })

  it('the demo sets, reads and clears them like the server', async () => {
    const c = new HassConnection({ url: 'demo://', token: 'demo', socketFactory: mockSocketFactory, pingInterval: 0 })
    await c.connect()
    const areas = await c.sendMessagePromise<AreaRegistryEntry[]>({ type: 'config/area_registry/list' })
    // Some demo rooms come with a photo, some without.
    expect(photoIdOf(areas.find((a) => a.area_id === 'kitchen')?.picture)).not.toBeNull()
    expect(areas.find((a) => a.area_id === 'office')?.picture ?? null).toBeNull()

    const jpeg = btoa('\xff\xd8\xff\xe0 a tiny made-up jpeg')
    const set = await c.sendMessagePromise<AreaRegistryEntry>({ type: 'runewatt/areas/set_photo', area_id: 'office', data: jpeg })
    const id = photoIdOf(set.picture)
    expect(id).not.toBeNull()
    const got = await c.sendMessagePromise<{ photo_id: string; data: string }>({ type: 'runewatt/areas/photo', area_id: 'office' })
    expect(got).toMatchObject({ photo_id: id, data: jpeg })

    const svg = btoa('<svg xmlns="http://www.w3.org/2000/svg"/>')
    const err = (await c.sendMessagePromise({ type: 'runewatt/areas/set_photo', area_id: 'office', data: svg }).catch((e: unknown) => e)) as { code: string }
    expect(err.code).toBe('invalid_format')

    const cleared = await c.sendMessagePromise<AreaRegistryEntry>({ type: 'runewatt/areas/clear_photo', area_id: 'office' })
    expect(cleared.picture).toBeNull()
    const gone = (await c.sendMessagePromise({ type: 'runewatt/areas/photo', area_id: 'office' }).catch((e: unknown) => e)) as { code: string }
    expect(gone.code).toBe('not_found')
    c.close()
  })
})
