// The network map: what the last scan found, with what Runewatt's plugins know about where each
// device is and what it's connected through, laid out for a given width. Pure, so the drawing
// (NetworkMap.vue) only draws, and the same home always gives the same map.
//
// Only what's known is drawn as known. Every host the scan found is on the network, so a wire
// from the router to its group is true; which access point or switch it hangs off is said only
// when a router plugin reports it.
import { childArt, hostArt, type MapArtKind } from '@/art/network'
import { deviceName, type DeviceRegistryEntry } from '@/ha/registry'
import type { AreaRegistryEntry, HassEntities } from '@/ha/types'
import { consoleStatus, hostTitle } from './network'
import { deviceIdentity } from './deviceIdentity'
import { networkGroup, type NetworkGroup, type NetworkRow } from './networkGroups'

export type MapMode = 'kind' | 'room' | 'link'

/** Something reached through a hub on the network: a bulb behind its bridge. */
export interface MapChild {
  id: string
  name: string
  art: MapArtKind
  /** A container the scan found, which can be looked at closer. */
  host?: NetworkRow
}
/** What a host is connected through, as its router's plugin says. */
export interface Uplink {
  /** The access point's, switch's or router's MAC address. */
  to: string
  wired?: boolean
}
/** A router, switch or access point a router plugin runs, whether or not the scan heard it. */
export interface Equipment {
  name?: string
  model?: string
  address?: string
}
/** What plugins know about hosts, by MAC address. */
export interface NetworkFacts {
  equipment: Map<string, Equipment>
  areas: Map<string, string>
  uplinks: Map<string, Uplink>
  children: Map<string, MapChild[]>
}
export const noFacts = (): NetworkFacts => ({ equipment: new Map(), areas: new Map(), uplinks: new Map(), children: new Map() })

export interface MapNode {
  /** Its address, the same id the scan gives it. */
  id: string
  host: NetworkRow
  title: string
  sub: string
  art: MapArtKind
  /** The last scan heard it, so it can be looked at closer. */
  scanned: boolean
  macs: string[]
  /** Lit in the drawing: false only when it said it's resting. */
  on: boolean
  wired?: boolean
  children: MapChild[]
}
export interface MapPanel {
  id: string
  /** What its title says: a kind of device, a room, or the access point or switch in `head`. */
  title: { group: NetworkGroup } | { room: string } | { rest: 'room' | 'link' } | { head: string }
  head?: MapNode
  /** The equipment `head` is itself connected through, when that isn't the router. */
  through?: string
  nodes: MapNode[]
  /** How this panel's devices are connected isn't known. */
  guess: boolean
}
export interface NetworkMapModel {
  gateway: MapNode | null
  panels: MapPanel[]
  /** Some device's access point or switch is known, so grouping by connection says something. */
  linked: boolean
  /** Some device's room is known. */
  roomed: boolean
}

const mac = (s: unknown): string | null => {
  if (typeof s !== 'string') return null
  const hex = s.replace(/[:\-. ]/g, '').toLowerCase()
  return /^[0-9a-f]{12}$/.test(hex) && hex !== '000000000000' && hex !== 'ffffffffffff' ? hex : null
}

/** Read rooms, hub children and uplinks out of the registries and the router plugins' entities. */
export function networkFacts(devices: DeviceRegistryEntry[], areas: AreaRegistryEntry[], entities: HassEntities): NetworkFacts {
  const facts = noFacts()
  const areaName = new Map(areas.map((a) => [a.area_id, a.name]))
  const macs = new Map<string, string[]>()
  const names = new Map<string, string>()
  for (const d of devices) {
    const own = [...new Set((d.connections ?? []).filter(([k]) => k === 'mac').map(([, v]) => mac(v)).filter((m) => m !== null))]
    macs.set(d.id, own)
    for (const m of own) names.set(m, deviceName(d))
    const area = d.area_id ? areaName.get(d.area_id) : undefined
    if (area) for (const m of own) facts.areas.set(m, area)
  }
  for (const d of devices) {
    // A device with its own network address is its own host, whatever it's grouped under.
    if (!d.via_device_id || macs.get(d.id)?.length) continue
    const child = { id: d.id, name: deviceName(d), art: childArt([d.name, d.name_by_user, d.model].filter(Boolean).join(' ')) }
    for (const m of macs.get(d.via_device_id) ?? []) facts.children.set(m, [...(facts.children.get(m) ?? []), child])
  }
  for (const list of facts.children.values()) list.sort((a, b) => a.name.localeCompare(b.name))
  // UniFi: its devices' status sensors give `device_id` and `mac_address`, its clients' trackers
  // the `uplink_device_id` they're connected through.
  const equipment = new Map<string, string>()
  const text = (v: unknown) => (typeof v === 'string' && v.trim() ? v.trim() : undefined)
  for (const e of Object.values(entities)) {
    const m = mac(e.attributes.mac_address)
    if (!m || typeof e.attributes.device_id !== 'string' || !('site_id' in e.attributes)) continue
    equipment.set(e.attributes.device_id, m)
    facts.equipment.set(m, { name: names.get(m), model: text(e.attributes.model), address: text(e.attributes.ip_address) })
  }
  for (const e of Object.values(entities)) {
    const own = mac(e.attributes.mac ?? e.attributes.mac_address)
    const to = equipment.get(String(e.attributes.uplink_device_id ?? ''))
    if (!own || !to || own === to || e.state === 'not_home' || e.state === 'unavailable') continue
    const how = String(e.attributes.connection_type ?? '').toUpperCase()
    facts.uplinks.set(own, { to, wired: how === 'WIRED' ? true : how === 'WIRELESS' ? false : undefined })
  }
  return facts
}

const about = (h: NetworkRow) => consoleStatus(h) ?? deviceIdentity(h).product ?? h.model ?? h.maker ?? (hostTitle(h) === h.address ? '' : h.address)
/** Equipment other devices connect through. */
const passes = (n: MapNode) => n.art === 'router' || n.art === 'switch' || n.art === 'ap'

/** What a map has under any of a host's MAC addresses. */
const first = <T>(macs: string[], from: Map<string, T>): T | undefined => macs.map((m) => from.get(m)).find((v) => v !== undefined)

interface Known { host: NetworkRow; scanned: boolean; macs: string[] }

/** The hosts, with what a router plugin calls its equipment, and any equipment the scan missed. */
function withEquipment(hosts: NetworkRow[], equipment: NetworkFacts['equipment']): Known[] {
  const out = hosts.map((host): Known => {
    const m = mac(host.mac)
    return { host, scanned: true, macs: m ? [m] : [] }
  })
  const drawn = (e: Equipment) => hostArt({ address: '', name: e.name, model: e.model, kind: 'router', services: [] })
  const gateway = out.find((k) => k.host.kind === 'router' && hostArt(k.host) === 'router')
  for (const [m, e] of equipment) {
    const known = out.find((k) => k.macs.includes(m)) ?? out.find((k) => k.scanned && !!e.address && k.host.address === e.address)
      // A router has a MAC address on each network, and its plugin may name another than the scan heard.
      ?? (drawn(e) === 'router' ? gateway : undefined)
    if (known) {
      if (!known.macs.includes(m)) known.macs.push(m)
      // The server itself can be a router; it's still shown as this machine.
      if (known.host.kind !== 'this') known.host = { ...known.host, kind: 'router', name: e.name ?? known.host.name, model: e.model ?? known.host.model }
      continue
    }
    const address = e.address ?? m
    out.push({ host: { address, addresses: [address], mac: m, name: e.name, model: e.model, kind: 'router', services: [] }, scanned: false, macs: [m] })
  }
  return out
}

/** Sort the hosts into the map's panels. */
export function buildMap(hosts: NetworkRow[], facts: NetworkFacts, mode: MapMode): NetworkMapModel {
  const all = withEquipment(hosts, facts.equipment).map(({ host: h, scanned, macs }): MapNode => {
    return {
      id: h.address,
      host: h,
      scanned,
      title: hostTitle(h),
      sub: about(h),
      art: hostArt(h),
      on: h.console?.state !== 'standby',
      wired: first(macs, facts.uplinks)?.wired,
      macs,
      children: [...(first(macs, facts.children) ?? [])],
    }
  })
  // Containers on this machine's own virtual networks are inside it, not beside it.
  const inside = (h: NetworkRow) => h.network?.kind === 'container' && h.network.evidence === 'interface'
  const me = all.find((n) => n.host.kind === 'this')
  const nodes = me ? all.filter((n) => !inside(n.host)) : all
  if (me) me.children = [...me.children, ...all.filter((n) => inside(n.host)).map((n) => ({ id: n.id, name: n.title, art: n.art, host: n.host }))]
  const gateway = nodes.find((n) => n.art === 'router') ?? null
  const rest = nodes.filter((n) => n !== gateway)
  const byMac = new Map(nodes.flatMap((n) => n.macs.map((m) => [m, n] as const)))
  const uplinkOf = (n: MapNode) => { const up = first(n.macs, facts.uplinks); return up && byMac.get(up.to) }
  const areaOf = (n: MapNode) => first(n.macs, facts.areas)
  const model = {
    gateway,
    linked: rest.some((n) => uplinkOf(n) !== undefined),
    roomed: rest.some((n) => areaOf(n) !== undefined),
  }
  const panels: MapPanel[] = []
  if (mode === 'room' && model.roomed) {
    const rooms = [...new Set(rest.map(areaOf).filter((a) => a !== undefined))].sort((a, b) => a.localeCompare(b))
    for (const room of rooms) panels.push({ id: `room:${room}`, title: { room }, nodes: rest.filter((n) => areaOf(n) === room), guess: false })
    const others = rest.filter((n) => areaOf(n) === undefined)
    if (others.length) panels.push({ id: 'rest', title: { rest: 'room' }, nodes: others, guess: false })
  } else if (mode === 'link' && model.linked) {
    const heads = [...(gateway ? [gateway] : []), ...rest.filter(passes)]
    for (const head of heads) {
      const mine = rest.filter((n) => !passes(n) && uplinkOf(n) === head)
      if (!mine.length && head === gateway) continue
      const up = uplinkOf(head)
      panels.push({
        id: `link:${head.id}`, title: { head: head.title }, head, nodes: mine,
        through: up && up !== gateway ? up.title : undefined,
        guess: head !== gateway && !up,
      })
    }
    const others = rest.filter((n) => !passes(n) && uplinkOf(n) === undefined)
    if (others.length) panels.push({ id: 'rest', title: { rest: 'link' }, nodes: others, guess: true })
  } else {
    const order: NetworkGroup[] = ['server', 'computers', 'home', 'entertainment', 'personal', 'infrastructure', 'printers', 'virtual', 'unknown']
    for (const group of order) {
      const mine = rest.filter((n) => networkGroup(n.host) === group)
      if (mine.length) panels.push({ id: `kind:${group}`, title: { group }, nodes: mine, guess: false })
    }
  }
  return { ...model, panels }
}

export interface Box { x: number; y: number; w: number; h: number }
export interface PlacedNode extends Box { node: MapNode }
export interface PlacedChild extends Box { child: MapChild }
export interface PlacedPanel extends Box {
  panel: MapPanel
  head: number
  nodes: PlacedNode[]
  children: PlacedChild[]
  /** Short wires from a hub to what's behind it. */
  twigs: string[]
}
export interface MapLayout {
  width: number
  height: number
  cloud: Box
  gateway: Box
  panels: PlacedPanel[]
  uplink: string
  wires: { panel: string; d: string; guess: boolean; end: [number, number] }[]
}

const PAD = 14
const GAP = 8
const TILE = 112
const TILE_H = 122
const CHILD = 138
const CHILD_H = 40
const HEAD = 46
const HEAD_ART = 92

/** A path through points with rounded corners. */
export function wirePath(points: [number, number][], r = 12): string {
  const p = points.filter(([x, y], i) => i === 0 || x !== points[i - 1]![0] || y !== points[i - 1]![1])
  let d = `M${p[0]![0]},${p[0]![1]}`
  for (let i = 1; i < p.length; i++) {
    const [x, y] = p[i]!
    const next = p[i + 1]
    if (!next) { d += ` L${x},${y}`; break }
    const [px, py] = p[i - 1]!
    const toward = (ax: number, ay: number) => {
      const len = Math.hypot(ax - x, ay - y)
      const k = Math.min(r, len / 2) / len
      return `${+(x + (ax - x) * k).toFixed(1)},${+(y + (ay - y) * k).toFixed(1)}`
    }
    d += ` L${toward(px, py)} Q${x},${y} ${toward(next[0], next[1])}`
  }
  return d
}

function placePanel(panel: MapPanel, w: number): PlacedPanel {
  const inner = w - PAD * 2
  const cols = Math.max(1, Math.floor((inner + GAP) / (TILE + GAP)))
  const tw = (inner - GAP * (cols - 1)) / cols
  const head = panel.head ? HEAD_ART : HEAD
  const out: PlacedPanel = { x: 0, y: 0, w, h: 0, panel, head, nodes: [], children: [], twigs: [] }
  let y = head
  // Hubs first, each with what's behind it beside it; then the rest in a grid.
  for (const node of panel.nodes.filter((n) => n.children.length)) {
    const kx = PAD + tw + 26
    const room = w - PAD - kx
    const kc = Math.max(1, Math.floor((room + GAP) / (CHILD + GAP)))
    const kw = (room - GAP * (kc - 1)) / kc
    const rows = Math.ceil(node.children.length / kc)
    const h = Math.max(TILE_H, rows * (CHILD_H + 6) - 6)
    out.nodes.push({ x: PAD, y, w: tw, h: TILE_H, node })
    node.children.forEach((child, i) => {
      const cy = y + Math.floor(i / kc) * (CHILD_H + 6)
      out.children.push({ x: kx + (i % kc) * (kw + GAP), y: cy, w: kw, h: CHILD_H, child })
      if (i % kc === 0) out.twigs.push(wirePath([[PAD + tw, y + TILE_H / 2], [kx - 13, y + TILE_H / 2], [kx - 13, cy + CHILD_H / 2], [kx, cy + CHILD_H / 2]], 8))
    })
    y += h + GAP
  }
  const plain = panel.nodes.filter((n) => !n.children.length)
  plain.forEach((node, i) => out.nodes.push({ x: PAD + (i % cols) * (tw + GAP), y: y + Math.floor(i / cols) * (TILE_H + GAP), w: tw, h: TILE_H, node }))
  y += Math.ceil(plain.length / cols) * (TILE_H + GAP)
  out.h = y - (panel.nodes.length ? GAP : 0) + PAD
  return out
}

/** Place everything for a width in pixels. */
export function layoutMap(model: NetworkMapModel, width: number): MapLayout {
  const cols = Math.min(Math.max(1, model.panels.length), width < 640 ? 1 : width < 1040 ? 2 : width < 1560 ? 3 : 4)
  const gutter = cols === 1 ? 22 : 34
  const cw = (width - gutter * cols) / cols
  const cx = width / 2
  const cloud: Box = { x: cx - 62, y: 0, w: 124, h: 70 }
  const gateway: Box = { x: cx - 135, y: 96, w: 270, h: 104 }
  const bus = gateway.y + gateway.h + 24
  const top = bus + 24
  const bottoms = Array.from({ length: cols }, () => top)
  const panels = model.panels.map((panel) => {
    const c = bottoms.indexOf(Math.min(...bottoms))
    const p = placePanel(panel, cw)
    p.x = c * (cw + gutter) + gutter
    p.y = bottoms[c]!
    bottoms[c] = p.y + p.h + 18
    return p
  })
  const wires = panels.map((p) => {
    const trunk = p.x - gutter / 2
    const at = p.y + Math.min(p.head, HEAD) / 2 + 2
    return {
      panel: p.panel.id,
      guess: p.panel.guess,
      end: [p.x, at] as [number, number],
      d: wirePath([[cx, gateway.y + gateway.h], [cx, bus], [trunk, bus], [trunk, at], [p.x, at]]),
    }
  })
  return {
    width, cloud, gateway, panels, wires,
    height: Math.max(...bottoms) - 18,
    uplink: `M${cx},${cloud.y + cloud.h - 8} L${cx},${gateway.y}`,
  }
}
