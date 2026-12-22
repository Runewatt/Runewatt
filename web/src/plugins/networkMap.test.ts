import { describe, expect, it } from 'vitest'
import { hostArt } from '@/art/network'
import type { HassEntity } from '@/ha/types'
import { mockNetwork, mockNetworkFacts } from './mockNetwork'
import { networkRows } from './networkGroups'
import { buildMap, layoutMap, networkFacts, noFacts, wirePath, type Box, type MapMode } from './networkMap'
import type { NetworkHost } from './types'

const host = (address: string, fields: Partial<NetworkHost> = {}): NetworkHost => ({ address, kind: 'unknown', services: [], ...fields })
const entity = (entity_id: string, state: string, attributes: Record<string, unknown>) =>
  ({ entity_id, state, attributes, last_changed: '', last_updated: '', context: { id: '' } }) as unknown as HassEntity
const rows = networkRows([
  host('192.168.1.1', { kind: 'router', name: 'Router', mac: '02:00:00:00:00:01' }),
  host('192.168.1.2', { kind: 'this', mac: '00:00:00:00:00:02' }),
  host('192.168.1.10', { kind: 'hub', name: 'Bridge', mac: '00:00:00:00:00:10' }),
  host('192.168.1.11', { kind: 'tv', name: 'TV', mac: '00:00:00:00:00:11' }),
  host('192.168.1.12', { kind: 'printer', name: 'Printer' }),
  host('172.18.0.2', { name: 'database', network: { kind: 'container', evidence: 'interface', interface: 'br-1' } }),
  host('172.30.0.9', { name: 'elsewhere', network: { kind: 'container', evidence: 'mac' } }),
])
const areas = [{ area_id: 'lounge', name: 'Lounge' }]
const devices = [
  { id: 'gw', name: 'Gateway', connections: [['mac', '00:00:00:00:00:aa']] as [string, string][] },
  { id: 'ap', name: 'Loft', connections: [['mac', '00:00:00:00:00:bb']] as [string, string][] },
  { id: 'bridge', name: 'Bridge', area_id: 'lounge', connections: [['mac', '00:00:00:00:00:10']] as [string, string][] },
  { id: 'lamp', name: 'Lamp', name_by_user: 'Reading lamp', via_device_id: 'bridge' },
  { id: 'fan', name: 'Fan', via_device_id: 'bridge' },
  { id: 'tv', name: 'TV', via_device_id: 'bridge', connections: [['mac', '00-00-00-00-00-11']] as [string, string][] },
]
const unifi = Object.fromEntries([
  entity('sensor.gw', 'online', { device_id: 'u-gw', mac_address: '00:00:00:00:00:aa', model: 'UDM Pro', ip_address: '203.0.113.9', site_id: 's' }),
  entity('sensor.ap', 'online', { device_id: 'u-ap', mac_address: '00:00:00:00:00:bb', model: 'U6 Pro', ip_address: '192.168.1.5', site_id: 's' }),
  entity('device_tracker.tv', 'home', { mac: '00:00:00:00:00:11', uplink_device_id: 'u-ap', connection_type: 'WIRELESS' }),
  entity('device_tracker.bridge', 'home', { mac: '00:00:00:00:00:10', uplink_device_id: 'u-gw', connection_type: 'WIRED' }),
  entity('device_tracker.gone', 'not_home', { mac: '00:00:00:00:00:12', uplink_device_id: 'u-ap', connection_type: 'WIRED' }),
].map((e) => [e.entity_id, e]))
const facts = networkFacts(devices, areas, unifi)
const names = (mode: MapMode, f = facts) => buildMap(rows, f, mode).panels.map((p) => [p.id, p.nodes.map((n) => n.title)])

describe('what plugins know', () => {
  it('reads rooms, what is behind a hub, and uplinks', () => {
    expect(facts.areas.get('000000000010')).toBe('Lounge')
    // The TV has its own address on the network, so it isn't drawn behind the bridge.
    expect(facts.children.get('000000000010')!.map((c) => c.name)).toEqual(['Fan', 'Reading lamp'])
    expect(facts.uplinks.get('000000000011')).toEqual({ to: '0000000000bb', wired: false })
    expect(facts.uplinks.has('000000000012')).toBe(false)
  })
})

describe('the map', () => {
  it('groups by kind, with the router on top and this machine’s containers inside it', () => {
    const m = buildMap(rows, noFacts(), 'kind')
    expect(m.gateway?.title).toBe('Router')
    expect([m.linked, m.roomed]).toEqual([false, false])
    expect(m.panels.map((p) => p.id)).toEqual(['kind:server', 'kind:home', 'kind:entertainment', 'kind:printers', 'kind:virtual'])
    expect(m.panels[0]!.nodes[0]!.children.map((c) => c.name)).toEqual(['database'])
    expect(m.panels.at(-1)!.nodes.map((n) => n.title)).toEqual(['elsewhere'])
  })
  it('falls back to kinds when rooms or connections aren’t known', () => {
    expect(names('room', noFacts())).toEqual(names('kind', noFacts()))
    expect(names('link', noFacts())).toEqual(names('kind', noFacts()))
  })
  it('groups by room, with the rest last', () => {
    expect(names('room')[0]).toEqual(['room:Lounge', ['Bridge']])
    expect(names('room').at(-1)![0]).toBe('rest')
  })
  it('groups by connection, and never guesses one', () => {
    const m = buildMap(rows, facts, 'link')
    // The plugin's router has another MAC address than the scan heard; it's the one router.
    expect(m.gateway).toMatchObject({ title: 'Gateway', id: '192.168.1.1', scanned: true })
    expect(m.panels.map((p) => [p.head?.title, p.nodes.map((n) => n.title), p.guess])).toEqual([
      ['Gateway', ['Bridge'], false],
      ['Loft', ['TV'], true],
      [undefined, ['elsewhere', '192.168.1.2', 'Printer'], true],
    ])
    expect(m.panels[1]!.head!.scanned).toBe(false)
    expect(m.panels[1]!.nodes[0]!.wired).toBe(false)
    // The address the plugin gives its router is the one on the internet side: never shown.
    expect(JSON.stringify(m)).not.toContain('203.0.113.9')
  })
  it('draws a home with no router found', () => {
    expect(buildMap(networkRows([host('10.0.0.4')]), noFacts(), 'kind').gateway).toBeNull()
    expect(layoutMap(buildMap([], noFacts(), 'kind'), 900).panels).toEqual([])
  })
})

describe('the layout', () => {
  const apart = (a: Box, b: Box) => a.x + a.w <= b.x + 0.01 || b.x + b.w <= a.x + 0.01 || a.y + a.h <= b.y + 0.01 || b.y + b.h <= a.y + 0.01
  const everyPair = (boxes: Box[]) => boxes.every((a, i) => boxes.slice(i + 1).every((b) => apart(a, b)))
  const demo = networkRows(mockNetwork().hosts)
  for (const width of [328, 700, 1100, 1900]) for (const mode of ['kind', 'room', 'link'] as MapMode[]) {
    it(`keeps everything inside and apart at ${width} by ${mode}`, () => {
      const model = buildMap(demo, mockNetworkFacts(), mode)
      const map = layoutMap(model, width)
      expect(everyPair([map.cloud, map.gateway, ...map.panels])).toBe(true)
      for (const p of map.panels) {
        expect(p.x).toBeGreaterThanOrEqual(0)
        expect(p.x + p.w).toBeLessThanOrEqual(width + 0.01)
        expect(p.y + p.h).toBeLessThanOrEqual(map.height + 0.01)
        const inside = [...p.nodes, ...p.children]
        expect(everyPair(inside)).toBe(true)
        for (const b of inside) {
          expect(b.w).toBeGreaterThan(80)
          expect(b.x + b.w).toBeLessThanOrEqual(p.w)
          expect(b.y + b.h).toBeLessThanOrEqual(p.h)
        }
      }
      // Every host is on the map once: the router, a panel's head, a tile, or a container.
      const heads = mode === 'link' ? model.panels.flatMap((p) => (p.head && p.head !== model.gateway ? [p.head.id] : [])) : []
      const drawn = [model.gateway!.id, ...heads, ...model.panels.flatMap((p) => p.nodes.flatMap((n) => [n.id, ...n.children.flatMap((c) => (c.host ? [c.id] : []))]))]
      expect(drawn.sort()).toEqual(demo.map((h) => h.address).sort())
    })
  }
  it('rounds a wire’s corners and skips repeated points', () => {
    expect(wirePath([[0, 0], [0, 0], [0, 50], [80, 50]], 10)).toBe('M0,0 L0,40 Q0,50 10,50 L80,50')
  })
})

it('picks a drawing by what a host is and says', () => {
  const art = (fields: Partial<NetworkHost>) => hostArt(host('192.168.1.9', fields))
  expect(art({ kind: 'router', model: 'USW Lite 8 PoE' })).toBe('switch')
  expect(art({ kind: 'router', model: 'U6 Pro' })).toBe('ap')
  expect(art({ kind: 'router', model: 'UDR' })).toBe('router')
  expect(art({ kind: 'game', model: 'Steam Deck' })).toBe('handheld')
  expect(art({ kind: 'smart', name: 'garage-door' })).toBe('garage')
  expect(art({})).toBe('unknown')
})
