import { describe, expect, it } from 'vitest'
import { DashboardsMock, MockError, demoAssetId } from './mock'
import { validateDashboard } from './model'
import type { ArtworkEntry, Dashboard, PackArtwork, PictureDeleteResult, TemplateEntry, UserPicture } from './types'
import type { InstalledPlugin } from '@/plugins/types'

const HANA = 'runewatt.theme_hana'
const SHIPBOARD = 'runewatt.theme_shipboard'

function mockWith(ids: string[]) {
  const installed = { ids }
  const m = new DashboardsMock(() => installed.ids.map((id) => ({ id, kind: 'theme', status: 'running' }) as unknown as InstalledPlugin))
  return { m, installed }
}

const heroOf = (d: Dashboard) => d.sections.flatMap((s) => s.cards).find((c) => c.type === 'image' && (c.options?.layout === 'hero' || c.options?.layout === 'poster'))

const board = (asset: string): Dashboard => ({
  format: 1, id: 'art', title: 'Art',
  sections: [{ id: 'main', cards: [{ id: 'pic', type: 'image', w: 4, h: 3, title: 'Window', options: { asset, layout: 'hero', subtitle: 'Golden hour' } }] }],
} as Dashboard)

describe('pack artwork on image cards', () => {
  it('turns a template’s own image into the installed asset id', async () => {
    const { m } = mockWith([HANA, SHIPBOARD])
    const list = (await m.handle({ type: 'runewatt/dashboards/templates/list' })) as TemplateEntry[]
    const hana = list.find((t) => t.pack_id === HANA)!
    const ship = list.find((t) => t.pack_id === SHIPBOARD)!
    expect(heroOf(hana.dashboard)?.options?.asset).toBe(`asset:${demoAssetId(HANA, 'assets/window.webp')}`)
    expect(heroOf(ship.dashboard)?.options?.asset).toBe(`asset:${demoAssetId(SHIPBOARD, 'assets/deck-plan.webp')}`)
    // A hero card needs no device, and both validators take the rewritten template.
    expect(heroOf(hana.dashboard)?.entity).toBeUndefined()
    expect(validateDashboard(hana.dashboard).ok).toBe(true)
  })

  it('lists the installed packs’ pictures, never their icons', async () => {
    const { m } = mockWith([HANA])
    const art = (await m.handle({ type: 'runewatt/dashboards/assets/list' })) as PackArtwork[]
    expect(art.map((a) => a.path)).toEqual(['assets/window.webp'])
    expect(art[0]).toMatchObject({ source: 'pack', pack_id: HANA, pack_name: 'Hana', asset_id: demoAssetId(HANA, 'assets/window.webp') })
  })

  it('saves only artwork that is installed, and keeps what a dashboard already showed', async () => {
    const { m, installed } = mockWith([HANA])
    const window = `asset:${demoAssetId(HANA, 'assets/window.webp')}`
    const deck = `asset:${demoAssetId(SHIPBOARD, 'assets/deck-plan.webp')}`
    await expect(m.handle({ type: 'runewatt/dashboards/save', dashboard: board(deck) })).rejects.toBeInstanceOf(MockError)
    await m.handle({ type: 'runewatt/dashboards/save', dashboard: board(window) })
    // The pack goes away: the dashboard still saves and duplicates, but takes no new artwork.
    installed.ids = []
    await m.handle({ type: 'runewatt/dashboards/save', dashboard: { ...board(window), title: 'Renamed' } })
    await m.handle({ type: 'runewatt/dashboards/duplicate', dashboard_id: 'art' })
    await expect(m.handle({ type: 'runewatt/dashboards/save', dashboard: board(deck) })).rejects.toThrow(/not an installed theme-pack image/)
  })

  it('refuses anything but an asset id outside a pack', () => {
    for (const asset of ['https://example.com/a.png', 'assets/../a.png', 'asset:ABC', 'blob:x']) {
      expect(validateDashboard(board(asset)).ok, asset).toBe(false)
    }
    expect(validateDashboard({ ...board(`asset:${'0'.repeat(64)}`) }).ok).toBe(true)
  })
})

// A tiny PNG's first bytes are all the demo looks at (it has no decoder under test).
const PNG = btoa(String.fromCharCode(0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 13, 0x49, 0x48, 0x44, 0x52, 1, 2, 3))

describe('the picture library, in the demo', () => {
  it('adds a picture, lists it before pack artwork and shows it on a card', async () => {
    const { m } = mockWith([HANA])
    const p = (await m.handle({ type: 'runewatt/dashboards/pictures/upload', data: PNG, name: '  Back   garden ' })) as UserPicture
    expect(p).toMatchObject({ source: 'user', name: 'Back garden', content_type: 'image/png', used_by: [] })
    // The same bytes again are the same picture.
    expect(((await m.handle({ type: 'runewatt/dashboards/pictures/upload', data: PNG })) as UserPicture).asset_id).toBe(p.asset_id)
    const art = (await m.handle({ type: 'runewatt/dashboards/assets/list' })) as ArtworkEntry[]
    expect(art.map((a) => a.source)).toEqual(['user', 'pack'])
    await m.handle({ type: 'runewatt/dashboards/save', dashboard: board(`asset:${p.asset_id}`) })
    const listed = ((await m.handle({ type: 'runewatt/dashboards/assets/list' })) as ArtworkEntry[])[0] as UserPicture
    expect(listed.used_by).toEqual([{ kind: 'dashboard', id: 'art', title: 'Art' }])
    const renamed = (await m.handle({ type: 'runewatt/dashboards/pictures/rename', asset_id: p.asset_id, name: 'Garden' })) as UserPicture
    expect(renamed.name).toBe('Garden')
  })

  it('refuses SVG and anything that isn’t a picture', async () => {
    const { m } = mockWith([])
    const svg = btoa('<svg xmlns="http://www.w3.org/2000/svg"></svg>')
    await expect(m.handle({ type: 'runewatt/dashboards/pictures/upload', data: svg })).rejects.toThrow(/SVG images are not allowed/)
    await expect(m.handle({ type: 'runewatt/dashboards/pictures/upload', data: btoa('hello') })).rejects.toThrow(/not a PNG, WebP or JPEG/)
  })

  it('says where a picture is shown before removing it, and removes it when told to', async () => {
    const { m } = mockWith([])
    const p = (await m.handle({ type: 'runewatt/dashboards/pictures/upload', data: PNG })) as UserPicture
    await m.handle({ type: 'runewatt/dashboards/save', dashboard: board(`asset:${p.asset_id}`) })
    const asked = (await m.handle({ type: 'runewatt/dashboards/pictures/delete', asset_id: p.asset_id })) as PictureDeleteResult
    expect(asked).toEqual({ deleted: false, used_by: [{ kind: 'dashboard', id: 'art', title: 'Art' }] })
    const done = (await m.handle({ type: 'runewatt/dashboards/pictures/delete', asset_id: p.asset_id, force: true })) as PictureDeleteResult
    expect(done.deleted).toBe(true)
    expect(await m.handle({ type: 'runewatt/dashboards/assets/list' })).toEqual([])
  })
})
