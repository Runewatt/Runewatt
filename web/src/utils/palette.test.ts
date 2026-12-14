import { describe, expect, it } from 'vitest'
import { placeCommands, rank, searchable, type Command, type Places } from './palette'

const none: Places = { dashboards: [], areas: [], devices: [], automations: [], scripts: [], plugins: [], settingsPages: [], settings: [] }
const cmd = (id: string, title: string, group: Command['group'], weight = 0, more?: string): Command => ({ id, title, group, weight, more, icon: 'list', run: () => {} })

describe('quick actions search', () => {
  it('opens each kind of place at its own path', () => {
    const went: string[] = []
    const all = placeCommands(
      {
        dashboards: [{ id: 'home', title: 'Home' }, { id: 'garden', title: 'Garden' }],
        areas: [{ id: 'living_room', name: 'Living room', aliases: ['lounge'] }],
        devices: [{ id: 'tv 1', name: 'Big TV', area: 'Living room', maker: 'Acme', model: 'X1' }],
        automations: [{ id: 'night', alias: 'Night', description: 'Locks up' }],
        scripts: [{ id: 'movie', name: 'Movie time' }],
        plugins: [{ id: 'runewatt.kasa', name: 'Plugs', summary: 'Smart plugs' }],
        settingsPages: [{ id: 'areas', to: '/settings/areas', label: 'Areas', blurb: 'Rooms', icon: 'home' }],
        settings: [{ key: 'unit_system', page: 'home', label: 'Units', help: 'Metric or US', section: 'Region', pageLabel: 'Home' }],
      },
      (to) => went.push(to),
    )
    for (const c of all) c.run()
    expect(went).toEqual([
      '/',
      '/d/garden',
      '/entities?area=living_room',
      '/automations/night',
      '/scripts/movie',
      '/entities?device=tv%201',
      '/plugins?plugin=runewatt.kasa',
      '/settings/areas',
      '/settings/home',
    ])
    expect(all.find((c) => c.id === 'dev-tv 1')!.hint).toBe('Living room')
    expect(all.find((c) => c.id === 'setting-unit_system')!.hint).toBe('Home')
  })

  it('ranks names first, finds descriptions only by whole words, and ignores case and accents', () => {
    const items = placeCommands(
      {
        ...none,
        areas: [{ id: 'kitchen', name: 'Kitchen', aliases: ['cocina'] }],
        automations: [{ id: 'a', alias: 'Morning lights', description: 'Turns on the kitchen lights at dawn' }, { id: 'b', alias: 'Café closing', description: '' }],
        settings: [{ key: 'k', page: 'home', label: 'Elevation', help: 'Height above the sea, for sunrise times', section: 'Location', pageLabel: 'Home' }],
      },
      () => {},
    ).map(searchable)
    const titles = (q: string) => rank(q, items).map((c) => c.title)
    expect(titles('kitchen')).toEqual(['Kitchen', 'Morning lights'])
    expect(titles('cocina')).toEqual(['Kitchen'])
    expect(titles('CAFE')).toEqual(['Café closing'])
    expect(titles('sunrise')).toEqual(['Elevation'])
    // A typo-ish subsequence still finds a name, but a scattered one in a long description doesn't.
    expect(titles('mrng')).toEqual(['Morning lights'])
    expect(titles('ksdn')).toEqual([])
    expect(titles('  ')).toEqual([])
  })

  it('keeps a few of each group so one big group cannot hide the rest', () => {
    const lights = Array.from({ length: 50 }, (_, i) => cmd(`l${i}`, `Turn on Hall light ${i}`, 'controls', 10))
    const items = [...lights, cmd('auto', 'Hall lights at night', 'automations', 7)].map(searchable)
    const found = rank('hall', items)
    expect(found.filter((c) => c.group === 'controls')).toHaveLength(8)
    expect(found.map((c) => c.id)).toContain('auto')
    expect(rank('hall', items, 3).length).toBe(3)
  })

  it('finds the one entity among thousands', () => {
    const many = Array.from({ length: 6000 }, (_, i) => cmd(`e${i}`, `Show Sensor ${i} temperature`, 'details', 0)).map(searchable)
    expect(rank('sensor 5999', many)[0]!.id).toBe('e5999')
    expect(rank('temp', many)).toHaveLength(8)
  })
})
